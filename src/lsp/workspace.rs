//! Only tracked source blobs and generated, non-executable configuration enter the server tree.
mod fallback;
mod javascript;
mod projects;

use super::{LanguageAdapter as Adapter, Revision, SessionKey};
use anyhow::{Result, ensure};
use git2::{Oid, Repository, Tree};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ffi::OsStr,
    fs,
    io::Write,
    os::unix::ffi::OsStrExt,
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use url::Url;

type RustImports = BTreeMap<PathBuf, BTreeMap<String, PathBuf>>;

pub struct Workspace {
    imports: RustImports,
    dir: tempfile::TempDir,
    root: PathBuf,
    sources: HashSet<PathBuf>,
    symbols: HashMap<PathBuf, fallback::Symbols>,
    go_modules: HashMap<PathBuf, String>,
}

fn tree<'a>(repo: &'a Repository, revision: &Revision) -> Result<Tree<'a>> {
    Ok(repo.revparse_single(&revision.commit)?.peel_to_tree()?)
}

pub fn project_root(revision: &Revision, path: &Path, adapter: Adapter) -> Result<PathBuf> {
    ensure!(
        path.components()
            .all(|part| matches!(part, Component::Normal(_))),
        "Invalid document path"
    );
    let repo = Repository::open(&revision.repo)?;
    let tree = tree(&repo, revision)?;
    let has = |dir: &Path, name: &str| {
        tree.get_path(&dir.join(name))
            .is_ok_and(|e| matches!(e.filemode(), 0o100644 | 0o100755))
    };
    for dir in path.ancestors().skip(1) {
        if adapter.markers().iter().any(|name| has(dir, name)) {
            if adapter == Adapter::Rust {
                for parent in dir.ancestors().skip(1) {
                    if let Ok(entry) = tree.get_path(&parent.join("Cargo.toml"))
                        && matches!(entry.filemode(), 0o100644 | 0o100755)
                        && let Ok(blob) = repo.find_blob(entry.id())
                        && let Ok(text) = std::str::from_utf8(blob.content())
                        && let Ok(config) = toml::from_str::<Value>(text)
                        && projects::workspace_member(
                            &config["workspace"],
                            dir.strip_prefix(parent)?,
                        )
                    {
                        return Ok(parent.to_owned());
                    }
                }
            }
            return Ok(dir.to_owned());
        }
    }
    if adapter == Adapter::Kotlin
        && let Some(root) = projects::kotlin_source_root(path)
    {
        return Ok(root.to_owned());
    }
    if adapter == Adapter::Swift
        && let Some(sources) = path.ancestors().find(|p| p.ends_with("Sources"))
    {
        return Ok(sources.parent().unwrap_or(Path::new("")).to_owned());
    }
    if adapter == Adapter::Python
        && let Some(src) = path.ancestors().find(|p| p.ends_with("src"))
    {
        return Ok(src.to_owned());
    }
    Ok(path.parent().unwrap_or(Path::new("")).to_owned())
}

// Shared only by sessions for one (repository, reviewed commit). A cancelled
// builder never publishes its partial result to another startup.
#[derive(Default)]
pub(super) struct Discovery(Mutex<Option<Arc<Catalog>>>);

#[derive(Default)]
struct Catalog {
    files: BTreeMap<PathBuf, Oid>,
    manifests: BTreeMap<PathBuf, Value>,
    go: HashMap<PathBuf, String>,
}

fn check(stopped: &AtomicBool) -> Result<()> {
    ensure!(
        !stopped.load(Ordering::Relaxed),
        "Workspace preparation cancelled"
    );
    Ok(())
}

impl Catalog {
    fn scan(
        &mut self,
        repo: &Repository,
        tree: &Tree<'_>,
        dir: &Path,
        stopped: &AtomicBool,
    ) -> Result<()> {
        for entry in tree {
            check(stopped)?;
            let name = Path::new(OsStr::from_bytes(entry.name_bytes()));
            ensure!(
                name.file_name() == Some(name.as_os_str()),
                "Invalid Git tree path"
            );
            let path = dir.join(name);
            let file = name.to_str().unwrap_or("");
            match entry.filemode() {
                0o040000 => {
                    if !matches!(
                        file.to_ascii_lowercase().as_str(),
                        ".git"
                            | "node_modules"
                            | ".gradle"
                            | ".cargo"
                            | ".venv"
                            | ".idea"
                            | ".build"
                            | "__pycache__"
                            | ".swiftpm"
                    ) {
                        self.scan(repo, &repo.find_tree(entry.id())?, &path, stopped)?;
                    }
                }
                0o100644 | 0o100755 => {
                    self.files.insert(path.clone(), entry.id());
                    let config = match file {
                        "go.mod" | "go.work" => {
                            if let Some(text) = self.text(repo, &path) {
                                self.go.insert(path, text);
                            }
                            continue;
                        }
                        "Cargo.toml" | "pyproject.toml" | "ty.toml" => self
                            .text(repo, &path)
                            .and_then(|s| toml::from_str::<Value>(&s).ok()),
                        "pnpm-workspace.yaml" => self
                            .text(repo, &path)
                            .and_then(|s| serde_yaml::from_str(&s).ok()),
                        "package.json" | "rush.json" | "tsconfig.json" | "jsconfig.json"
                        | "pyrightconfig.json" => {
                            self.text(repo, &path).and_then(|s| javascript::jsonc(&s))
                        }
                        _ => continue,
                    };
                    if let Some(config) = config {
                        self.manifests.insert(path, config);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
    fn text(&self, repo: &Repository, path: &Path) -> Option<String> {
        let id = *self.files.get(path)?;
        if repo.odb().ok()?.read_header(id).ok()?.0 > 2 * 1024 * 1024 {
            return None;
        }
        let blob = repo.find_blob(id).ok()?;
        std::str::from_utf8(blob.content()).ok().map(str::to_owned)
    }
    fn get(&self, dir: &Path, name: &str) -> &Value {
        self.manifests.get(&dir.join(name)).unwrap_or(&Value::Null)
    }
    fn dirs<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Path> {
        self.manifests
            .keys()
            .filter(move |p| p.file_name() == Some(OsStr::new(name)))
            .filter_map(|p| p.parent())
    }
}

// Resolve config-relative paths lexically within the Git tree. Never follow
// checkout symlinks or pass arbitrary paths from reviewed configuration on.
fn local(dir: &Path, raw: &str) -> Option<PathBuf> {
    if raw.contains(['\\', '\0', ':', '\n', '\r']) {
        return None;
    }
    let mut path = dir.to_owned();
    for part in Path::new(raw).components() {
        match part {
            Component::Normal(p) => path.push(p),
            Component::CurDir => {}
            Component::ParentDir => {
                if !path.pop() {
                    return None;
                }
            }
            _ => return None,
        }
    }
    Some(path)
}

fn relative(dir: &Path, path: &Path) -> String {
    let common = dir.iter().zip(path).take_while(|(a, b)| a == b).count();
    let mut result = PathBuf::from(".");
    for _ in dir.iter().skip(common) {
        result.push("..")
    }
    result.extend(path.iter().skip(common));
    result.to_string_lossy().into_owned()
}

fn matches_glob(pattern: &str, path: &Path) -> bool {
    globset::GlobBuilder::new(pattern.trim_start_matches("./").trim_end_matches('/'))
        .literal_separator(true)
        .build()
        .is_ok_and(|g| g.compile_matcher().is_match(path))
}

#[derive(Default)]
struct Plan {
    imports: RustImports,
    go_modules: HashMap<PathBuf, String>,
    roots: BTreeSet<PathBuf>,
    generated: BTreeMap<PathBuf, String>,
    excluded: HashSet<PathBuf>,
}
impl Plan {
    fn build(
        key: &SessionKey,
        catalog: &Catalog,
        repo: &Repository,
        stopped: &AtomicBool,
    ) -> Result<Self> {
        let mut plan = Self::default();
        let dir = &key.project;
        plan.roots.insert(dir.clone());
        match key.adapter {
            Adapter::TypeScript => javascript::configure(catalog, repo, dir, &mut plan, stopped)?,
            Adapter::Go => projects::go(catalog, dir, &mut plan),
            Adapter::Rust => projects::rust(catalog, dir, &mut plan),
            Adapter::Python => projects::python(catalog, dir, &mut plan),
            Adapter::Kotlin => projects::kotlin(catalog, dir, &mut plan),
            Adapter::Swift => {
                for path in catalog
                    .files
                    .keys()
                    .filter(|p| p.ends_with("Package.swift"))
                {
                    if let Some(sub) = path.parent()
                        && sub != dir
                        && sub.starts_with(dir)
                    {
                        plan.excluded.insert(sub.to_owned());
                    }
                }
            }
        }
        Ok(plan)
    }
    fn includes(&self, path: &Path) -> bool {
        for dir in path.ancestors() {
            if self.excluded.contains(dir) {
                return false;
            }
            if self.roots.contains(dir) {
                return true;
            }
        }
        false
    }
}

struct SourceExport<'a> {
    directory: &'a Path,
    stopped: &'a AtomicBool,
}

impl SourceExport<'_> {
    fn write_sources(&self, repo: &Repository, files: &[(&Path, Oid)]) -> Result<()> {
        let mut created = HashSet::new();
        for &(path, id) in files {
            check(self.stopped)?;
            let parent = path.parent().unwrap();
            if created.insert(parent) {
                fs::create_dir_all(self.directory.join(parent))?;
            }
            let blob = repo.find_blob(id)?;
            fs::File::create_new(self.directory.join(path))?.write_all(blob.content())?;
        }
        Ok(())
    }
}

impl Workspace {
    #[cfg(test)]
    pub fn open(key: &SessionKey, stopped: &AtomicBool) -> Result<Self> {
        Self::prepare(key, stopped, &Discovery::default())
    }

    pub(super) fn prepare(
        key: &SessionKey,
        stopped: &AtomicBool,
        discovery: &Discovery,
    ) -> Result<Self> {
        check(stopped)?;
        ensure!(
            key.project
                .components()
                .all(|c| matches!(c, Component::Normal(_))),
            "Invalid project"
        );
        let repo = Repository::open(&key.revision.repo)?;
        let catalog = {
            let mut cache = discovery.0.lock().unwrap();
            if cache.is_none() {
                let mut catalog = Catalog::default();
                catalog.scan(&repo, &tree(&repo, &key.revision)?, Path::new(""), stopped)?;
                *cache = Some(Arc::new(catalog));
            }
            cache.as_ref().unwrap().clone()
        };
        check(stopped)?;
        let plan = Plan::build(key, &catalog, &repo, stopped)?;
        let dir = tempfile::Builder::new()
            .prefix("diffuse-lsp-")
            .tempdir_in(std::env::temp_dir().canonicalize()?)?;
        let root = dir.path().join(&key.project);
        fs::create_dir_all(&root)?;
        let export = SourceExport {
            directory: dir.path(),
            stopped,
        };
        let mut files = Vec::new();
        for (path, id) in &catalog.files {
            check(stopped)?;
            if (key.adapter == Adapter::Python && path.ends_with("setup.py"))
                || (key.adapter == Adapter::Rust && path.ends_with("build.rs"))
                || (key.adapter == Adapter::Kotlin && path.iter().any(|part| part == "buildSrc"))
            {
                continue;
            }
            if Adapter::detect(path).is_some_and(|(a, _)| a == key.adapter) && plan.includes(path) {
                files.push((path.as_path(), *id));
            }
        }
        export.write_sources(&repo, &files)?;
        for (path, text) in plan.generated {
            check(stopped)?;
            let dest = dir.path().join(path);
            fs::create_dir_all(dest.parent().unwrap())?;
            fs::File::create_new(dest)?.write_all(text.as_bytes())?;
        }
        let sources: HashSet<_> = files.into_iter().map(|(p, _)| p.to_owned()).collect();
        let mut imports = plan.imports;
        for deps in imports.values_mut() {
            deps.retain(|_, file| sources.contains(file));
        }
        Ok(Self {
            dir,
            root,
            sources,
            imports,
            go_modules: plan.go_modules,
            symbols: HashMap::new(),
        })
    }

    pub(super) fn rust_dependencies(&self, path: &Path) -> Option<&BTreeMap<String, PathBuf>> {
        self.imports.get(path).or_else(|| {
            let mut matching = self
                .imports
                .iter()
                .filter(|(root, _)| root.parent().is_some_and(|dir| path.starts_with(dir)));
            let (_, deps) = matching.next()?;
            matching.next().is_none().then_some(deps)
        })
    }

    pub fn path(&self) -> &Path {
        &self.root
    }
    fn source_path(&self, path: &Path) -> Result<PathBuf> {
        ensure!(
            self.sources.contains(path),
            "This file is excluded from restricted language analysis"
        );
        Ok(self.dir.path().join(path))
    }
    pub fn read(&self, path: &Path) -> Result<String> {
        Ok(fs::read_to_string(self.source_path(path)?)?)
    }
    pub fn uri(&self, path: &Path) -> Result<Url> {
        Url::from_file_path(self.source_path(path)?)
            .map_err(|_| anyhow::anyhow!("Invalid document URI"))
    }
    pub fn target(&self, uri: &str) -> Option<PathBuf> {
        let url = Url::parse(uri).ok()?;
        if url.scheme() != "file" || url.host().is_some() {
            return None;
        }
        let file = url.to_file_path().ok()?.canonicalize().ok()?;
        let path = file.strip_prefix(self.dir.path()).ok()?;
        self.sources.contains(path).then(|| path.to_owned())
    }
}

//! Only tracked source blobs and generated, non-executable configuration enter the server tree.
mod fallback;
mod javascript;
mod projects;

use super::{LanguageAdapter as Adapter, Revision, SessionKey};
use anyhow::{Result, ensure};
use git2::{Oid, Repository, Tree};
use rayon::prelude::*;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ffi::OsStr,
    fs,
    io::Write,
    path::{Component, Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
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
    let repo = Repository::open(&revision.repo)?;
    let tree = tree(&repo, revision)?;
    let regular = |path: &Path| {
        tree.get_path(path)
            .ok()
            .filter(|e| matches!(e.filemode(), 0o100644 | 0o100755))
    };
    locate_project(
        path,
        adapter,
        |marker| regular(marker).is_some(),
        |parent, member| {
            let Some(entry) = regular(&parent.join("Cargo.toml")) else {
                return false;
            };
            repo.find_blob(entry.id())
                .ok()
                .and_then(|blob| {
                    toml::from_str::<Value>(std::str::from_utf8(blob.content()).ok()?).ok()
                })
                .is_some_and(|config| projects::workspace_member(&config["workspace"], member))
        },
    )
}

fn locate_project(
    path: &Path,
    adapter: Adapter,
    tracked: impl Fn(&Path) -> bool,
    rust_member: impl Fn(&Path, &Path) -> bool,
) -> Result<PathBuf> {
    ensure!(
        path.components()
            .all(|part| matches!(part, Component::Normal(_))),
        "Invalid document path"
    );
    for dir in path.ancestors().skip(1) {
        if adapter
            .markers()
            .iter()
            .any(|name| tracked(&dir.join(name)))
        {
            if adapter == Adapter::Rust {
                for parent in dir.ancestors().skip(1) {
                    if rust_member(parent, dir.strip_prefix(parent)?) {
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
pub(super) struct Discovery {
    listing: Option<crate::snapshot::ListingRequest>,
    catalog: Mutex<Option<Arc<Catalog>>>,
}

impl Discovery {
    pub(super) fn from_listing(listing: crate::snapshot::ListingRequest) -> Self {
        Self {
            listing: Some(listing),
            ..Self::default()
        }
    }

    pub(super) fn project_root(
        &self,
        revision: &Revision,
        path: &Path,
        adapter: Adapter,
    ) -> Result<PathBuf> {
        // Never block the dispatcher on a listing or another worker's scan.
        // After the first export, even a new directory needs no Git I/O.
        let ready = self.catalog.try_lock().ok().and_then(|cache| cache.clone());
        if let Some(catalog) = ready {
            return locate_project(
                path,
                adapter,
                |marker| catalog.files.contains_key(marker),
                |parent, member| {
                    projects::workspace_member(
                        &catalog.get(parent, "Cargo.toml")["workspace"],
                        member,
                    )
                },
            );
        }
        if adapter != Adapter::Rust
            && let Some(listing) = self.listing.as_ref().and_then(|request| request.ready())
        {
            return locate_project(
                path,
                adapter,
                |marker| {
                    listing
                        .entry(marker)
                        .and_then(|e| e.regular_oid())
                        .is_some()
                },
                |_, _| false,
            );
        }
        project_root(revision, path, adapter)
    }

    fn get(
        &self,
        repo: &Repository,
        revision: &Revision,
        stopped: &AtomicBool,
    ) -> Result<Arc<Catalog>> {
        let mut cache = self.catalog.lock().unwrap();
        check(stopped)?;
        if let Some(catalog) = cache.as_ref() {
            return Ok(catalog.clone());
        }
        let entries = match &self.listing {
            Some(listing) => {
                let (root, commit) = listing.revision();
                ensure!(
                    root == &revision.repo && commit == &revision.commit,
                    "Stale source listing"
                );
                listing.shared_entries().map_err(anyhow::Error::msg)?
            }
            None => crate::snapshot::entries(&revision.repo, &revision.commit)?.into(),
        };
        let catalog = Arc::new(Catalog::scan(repo, &entries, stopped)?);
        check(stopped)?;
        *cache = Some(catalog.clone());
        Ok(catalog)
    }
}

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

fn excluded_directory(dir: &OsStr) -> bool {
    [
        ".git",
        "node_modules",
        ".gradle",
        ".cargo",
        ".venv",
        ".idea",
        ".build",
        "__pycache__",
        ".swiftpm",
    ]
    .iter()
    .any(|name| dir.as_encoded_bytes().eq_ignore_ascii_case(name.as_bytes()))
}

impl Catalog {
    fn scan(
        repo: &Repository,
        entries: &[crate::snapshot::Entry],
        stopped: &AtomicBool,
    ) -> Result<Self> {
        let mut catalog = Self::default();
        for entry in entries {
            check(stopped)?;
            let Some(oid) = entry.regular_oid() else {
                continue;
            };
            let path = &entry.path;
            ensure!(
                path.components().all(|c| matches!(c, Component::Normal(_))),
                "Invalid Git tree path"
            );
            if path
                .parent()
                .is_some_and(|parent| parent.iter().any(excluded_directory))
            {
                continue;
            }
            catalog.files.insert(path.clone(), Oid::from_str(oid)?);
            let file = path.file_name().and_then(OsStr::to_str).unwrap_or("");
            let config = match file {
                "go.mod" | "go.work" => {
                    if let Some(text) = catalog.text(repo, path) {
                        catalog.go.insert(path.clone(), text);
                    }
                    continue;
                }
                "Cargo.toml" | "pyproject.toml" | "ty.toml" => catalog
                    .text(repo, path)
                    .and_then(|s| toml::from_str::<Value>(&s).ok()),
                "pnpm-workspace.yaml" => catalog
                    .text(repo, path)
                    .and_then(|s| serde_yaml::from_str(&s).ok()),
                "package.json" | "rush.json" | "tsconfig.json" | "jsconfig.json"
                | "pyrightconfig.json" => {
                    catalog.text(repo, path).and_then(|s| javascript::jsonc(&s))
                }
                _ => continue,
            };
            if let Some(config) = config {
                catalog.manifests.insert(path.clone(), config);
            }
        }
        Ok(catalog)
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

// All windows and language sessions share the same four export workers.
static EXPORT_POOL: LazyLock<Result<rayon::ThreadPool, rayon::ThreadPoolBuildError>> =
    LazyLock::new(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(4)
            .thread_name(|n| format!("lsp-export-{n}"))
            .build()
    });

impl SourceExport<'_> {
    fn write_sources(&self, repo: &Repository, files: &[(&Path, Oid)]) -> Result<()> {
        let db = repo.odb()?;
        let pool = EXPORT_POOL
            .as_ref()
            .map_err(|err| anyhow::anyhow!("{err}"))?;
        pool.install(|| {
            files.par_chunks(32).try_for_each(|batch| {
                let mut created = HashSet::new();
                for &(path, id) in batch {
                    check(self.stopped)?;
                    let parent = path.parent().unwrap();
                    if created.insert(parent) {
                        fs::create_dir_all(self.directory.join(parent))?;
                    }
                    let blob = db.read(id)?;
                    ensure!(blob.kind() == git2::ObjectType::Blob, "Invalid source blob");
                    fs::File::create_new(self.directory.join(path))?.write_all(blob.data())?;
                }
                Ok(())
            })
        })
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
        #[cfg(test)]
        let started = std::time::Instant::now();
        let repo = Repository::open(&key.revision.repo)?;
        let catalog = discovery.get(&repo, &key.revision, stopped)?;
        check(stopped)?;
        let plan = Plan::build(key, &catalog, &repo, stopped)?;
        let dir = tempfile::Builder::new()
            .prefix("ziff-lsp-")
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
        #[cfg(test)]
        let export_started = std::time::Instant::now();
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
        check(stopped)?;
        #[cfg(test)]
        if std::env::var_os("DIFFUSE_TEST_TSGO").is_some() {
            eprintln!(
                "workspace ({} files) discovery + planning {:?}, export + indexing {:?}, total {:?}",
                sources.len(),
                export_started.duration_since(started),
                export_started.elapsed(),
                started.elapsed()
            );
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

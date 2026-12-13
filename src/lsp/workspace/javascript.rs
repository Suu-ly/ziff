use super::*;

// Strip comments outside strings and remove only commas followed by a closing
// bracket. Keeping whitespace prevents comments from joining adjacent tokens.
pub(super) fn jsonc(text: &str) -> Option<Value> {
    let mut bytes = text.trim_start_matches('\u{feff}').as_bytes().to_vec();
    let mut comma = None;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                comma = None;
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    if bytes[i] == b'\\' {
                        i += 1
                    }
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && !matches!(bytes[i], b'\n' | b'\r') {
                    bytes[i] = b' ';
                    i += 1
                }
                continue;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let end = bytes[i + 2..].windows(2).position(|s| s == b"*/")? + i + 4;
                bytes[i..end].fill(b' ');
                i = end;
                continue;
            }
            b',' => comma = Some(i),
            b'}' | b']' => {
                if let Some(pos) = comma.take() {
                    bytes[pos] = b' '
                }
            }
            b if !b.is_ascii_whitespace() => comma = None,
            _ => {}
        }
        i += 1;
    }
    serde_json::from_slice(&bytes).ok()
}

fn strings(value: &Value) -> impl Iterator<Item = &str> {
    value
        .as_array()
        .map_or(std::slice::from_ref(value), Vec::as_slice)
        .iter()
        .filter_map(Value::as_str)
}

fn members(catalog: &Catalog, root: &Path) -> BTreeSet<PathBuf> {
    let package = catalog.get(root, "package.json");
    let mut dirs = BTreeSet::new();
    if let Some(projects) = catalog.get(root, "rush.json")["projects"].as_array() {
        dirs.extend(
            projects
                .iter()
                .filter_map(|p| local(root, p["projectFolder"].as_str()?)),
        );
    }
    let mut exclusions = BTreeSet::new();
    for pattern in strings(&package["workspaces"])
        .chain(strings(&package["workspaces"]["packages"]))
        .chain(strings(
            &catalog.get(root, "pnpm-workspace.yaml")["packages"],
        ))
    {
        let glob = pattern
            .trim_start_matches('!')
            .trim_start_matches("./")
            .trim_end_matches('/');
        let Ok(g) = globset::GlobBuilder::new(glob)
            .literal_separator(true)
            .build()
        else {
            continue;
        };
        let matcher = g.compile_matcher();
        let target = if pattern.starts_with('!') {
            &mut exclusions
        } else {
            &mut dirs
        };
        target.extend(
            catalog
                .dirs("package.json")
                .filter(|dir| dir.strip_prefix(root).is_ok_and(|p| matcher.is_match(p)))
                .map(Path::to_owned),
        );
    }
    dirs.retain(|dir| !exclusions.contains(dir));
    dirs
}

type Packages = BTreeMap<String, PathBuf>;
fn packages(catalog: &Catalog, project: &Path) -> Packages {
    for ancestor in project.ancestors() {
        let dirs = members(catalog, ancestor);
        if dirs.is_empty()
            || !(project == ancestor || dirs.iter().any(|dir| project.starts_with(dir)))
        {
            continue;
        }
        let mut result = Packages::new();
        let mut duplicates = HashSet::new();
        for dir in dirs {
            if let Some(name) = catalog.get(&dir, "package.json")["name"].as_str()
                && result.insert(name.to_owned(), dir).is_some()
            {
                duplicates.insert(name);
            }
        }
        result.retain(|name, _| !duplicates.contains(name.as_str()));
        return result;
    }
    Packages::new()
}

fn config_file(catalog: &Catalog, path: &Path) -> Option<PathBuf> {
    [
        path.to_owned(),
        PathBuf::from(format!("{}.json", path.display())),
        path.join("tsconfig.json"),
        path.join("jsconfig.json"),
    ]
    .into_iter()
    .find(|p| p.extension() == Some(OsStr::new("json")) && catalog.files.contains_key(p))
}

#[derive(Default)]
struct Config {
    options: BTreeMap<String, Value>,
    base: Option<Option<PathBuf>>,
    paths: Option<(PathBuf, Value)>,
    references: Vec<PathBuf>,
    scope: BTreeMap<String, Vec<PathBuf>>,
}
impl Config {
    fn inherit(&mut self, parent: Self) {
        self.options.extend(parent.options);
        self.scope.extend(parent.scope);
        if parent.base.is_some() {
            self.base = parent.base;
        }
        if parent.paths.is_some() {
            self.paths = parent.paths;
        }
    }
    fn apply(&mut self, dir: &Path, value: &Value) {
        let opts = &value["compilerOptions"];
        for key in [
            "strict",
            "strictNullChecks",
            "module",
            "moduleResolution",
            "target",
            "esModuleInterop",
            "allowSyntheticDefaultImports",
            "jsx",
            "checkJs",
            "experimentalDecorators",
            "allowImportingTsExtensions",
        ] {
            if opts[key].is_boolean() || opts[key].is_string() {
                self.options.insert(key.into(), opts[key].clone());
            }
        }
        if let Some(base) = opts["baseUrl"].as_str() {
            self.base = Some(local(dir, base));
        }
        if opts["paths"].is_object() {
            self.paths = Some((dir.to_owned(), opts["paths"].clone()));
        }
        for field in ["files", "include", "exclude"] {
            if let Some(raw) = value[field].as_array() {
                let local_paths: Vec<_> =
                    raw.iter().filter_map(|p| local(dir, p.as_str()?)).collect();
                if raw.is_empty() || !local_paths.is_empty() {
                    self.scope.insert(field.into(), local_paths);
                }
            }
        }
        if let Some(refs) = value["references"].as_array() {
            self.references
                .extend(refs.iter().filter_map(|r| local(dir, r["path"].as_str()?)));
        }
    }
}

struct Resolver<'a> {
    catalog: &'a Catalog,
    repo: &'a Repository,
    packages: Packages,
}

impl Resolver<'_> {
    fn config(&self, path: &Path, visited: &mut HashSet<PathBuf>) -> Config {
        let mut config = Config::default();
        if visited.len() >= 64 || !visited.insert(path.to_owned()) {
            return config;
        }
        let dir = path.parent().unwrap_or(Path::new(""));
        let value = self
            .catalog
            .manifests
            .get(path)
            .cloned()
            .or_else(|| self.catalog.text(self.repo, path).and_then(|s| jsonc(&s)))
            .unwrap_or_default();
        for base in strings(&value["extends"]) {
            let path = if base.starts_with('.') {
                local(dir, base)
            } else {
                self.packages.iter().find_map(|(name, pkg)| {
                    let suffix = base.strip_prefix(name)?;
                    if suffix.is_empty() {
                        return local(
                            pkg,
                            self.catalog.get(pkg, "package.json")["tsconfig"]
                                .as_str()
                                .unwrap_or("tsconfig.json"),
                        );
                    }
                    local(pkg, suffix.strip_prefix('/')?)
                })
            };
            if let Some(parent) = path.and_then(|p| config_file(self.catalog, &p)) {
                config.inherit(self.config(&parent, visited));
            }
        }
        config.apply(dir, &value);
        config
    }
    fn dependencies(&self, dir: &Path) -> BTreeMap<&str, &Path> {
        let mut result = BTreeMap::new();
        let Some(pkg) = dir
            .ancestors()
            .find(|d| self.catalog.files.contains_key(&d.join("package.json")))
        else {
            return result;
        };
        let manifest = self.catalog.get(pkg, "package.json");
        for field in [
            "dependencies",
            "devDependencies",
            "peerDependencies",
            "optionalDependencies",
        ] {
            if let Some(deps) = manifest[field].as_object() {
                for (name, version) in deps {
                    let Some(spec) = version.as_str() else {
                        continue;
                    };
                    let target = if let Some(path) = spec
                        .strip_prefix("file:")
                        .or_else(|| spec.strip_prefix("link:"))
                    {
                        local(pkg, path).and_then(|dir| {
                            self.catalog
                                .manifests
                                .get_key_value(&dir.join("package.json"))?
                                .0
                                .parent()
                        })
                    } else {
                        self.packages.get(name).map(PathBuf::as_path)
                    };
                    if let Some(target) = target {
                        result.insert(name.as_str(), target);
                    }
                }
            }
        }
        result
    }
}

fn targets(value: &Value, paths: &mut Vec<String>) {
    match value {
        Value::String(s) => paths.push(s.clone()),
        Value::Object(_) => {
            for key in [
                "source", "types", "import", "default", "require", "node", "browser",
            ] {
                targets(&value[key], paths);
            }
        }
        Value::Array(items) => {
            for item in items {
                targets(item, paths)
            }
        }
        _ => {}
    }
}

fn package_paths(catalog: &Catalog, dir: &Path, name: &str) -> BTreeMap<String, Vec<PathBuf>> {
    let manifest = catalog.get(dir, "package.json");
    let exports = &manifest["exports"];
    let mut entries: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Some(keys) = exports
        .as_object()
        .filter(|e| e.keys().any(|k| k.starts_with('.')))
    {
        for (key, value) in keys {
            if (key == "." || key.starts_with("./")) && !value.is_null() {
                targets(value, entries.entry(key[1..].into()).or_default());
            }
        }
    } else {
        targets(exports, entries.entry(String::new()).or_default());
    }
    if let Some(root) = entries.get_mut("") {
        for key in ["source", "types", "typings", "module", "main"] {
            targets(&manifest[key], root);
        }
        root.extend(["src/index".into(), "index".into()]);
    }
    if exports.is_null() {
        entries.insert("/*".into(), vec!["*".into(), "src/*".into()]);
    }
    let mut result = BTreeMap::new();
    for (suffix, mut raw) in entries {
        if let Some(sub) = suffix.strip_prefix('/') {
            raw.push(format!("src/{sub}"));
        }
        let mut paths = vec![];
        for target in raw {
            let Some(p) = local(dir, &target).filter(|p| p.starts_with(dir)) else {
                continue;
            };
            if target.contains('*') || catalog.files.contains_key(&p) {
                paths.push(p);
            } else if let Some(source) = tracked_source(catalog, &p) {
                paths.push(source);
            } else if let Some(out) = target
                .trim_start_matches("./")
                .strip_prefix("dist/")
                .or_else(|| target.trim_start_matches("./").strip_prefix("lib/"))
            {
                let stem = out.trim_end_matches(".d.ts").trim_end_matches(".js");
                if let Some(path) =
                    local(&dir.join("src"), stem).and_then(|p| tracked_source(catalog, &p))
                {
                    paths.push(path);
                }
            }
        }
        if !paths.is_empty() {
            result.insert(format!("{name}{suffix}"), paths);
        }
    }
    result
}

fn tracked_source(catalog: &Catalog, stem: &Path) -> Option<PathBuf> {
    [stem.to_owned(), stem.join("index")]
        .into_iter()
        .flat_map(|p| {
            ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs", "d.ts"]
                .map(|ext| PathBuf::from(format!("{}.{ext}", p.display())))
        })
        .find(|p| catalog.files.contains_key(p))
}

fn add_scope(plan: &mut Plan, catalog: &Catalog, path: &Path) {
    let prefix = path
        .iter()
        .take_while(|s| !s.to_string_lossy().contains('*'))
        .collect::<PathBuf>();
    if let Some(file) = tracked_source(catalog, &prefix) {
        plan.roots.insert(file);
    }
    plan.roots.insert(prefix);
}

fn config_output(file: &Path) -> PathBuf {
    let name = file.file_name().unwrap().to_string_lossy();
    if matches!(&*name, "tsconfig.json" | "jsconfig.json") {
        file.with_file_name("tsconfig.json")
    } else {
        file.with_file_name(format!("tsconfig.diffuse-{name}"))
    }
}

type Mappings = BTreeMap<String, Vec<PathBuf>>;

impl Config {
    fn aliases(&self, catalog: &Catalog, plan: &mut Plan) -> Mappings {
        let mut aliases = BTreeMap::new();
        if let Some((origin, paths)) = &self.paths
            && let Some(base) = self.base.as_ref().map_or(Some(origin), Option::as_ref)
        {
            for (pattern, values) in paths.as_object().unwrap() {
                if pattern.matches('*').count() > 1 || !values.is_array() {
                    continue;
                }
                let paths: Vec<_> = strings(values)
                    .filter(|s| s.matches('*').count() <= 1)
                    .filter_map(|raw| local(base, raw))
                    .collect();
                for path in &paths {
                    add_scope(plan, catalog, path);
                }
                if !paths.is_empty() {
                    aliases.insert(pattern.clone(), paths);
                }
            }
        }
        if let Some(Some(base)) = &self.base {
            plan.roots.insert(base.clone());
        }
        aliases
    }

    fn sanitized(self, dir: &Path, mappings: Mappings, references: Vec<Value>) -> String {
        let base = self.base.flatten();
        let mut opts =
            json!({"allowJs":true,"noEmit":true,"skipLibCheck":true,"jsx":"preserve","types":[]});
        opts.as_object_mut().unwrap().extend(self.options);
        if let Some(path) = &base {
            opts["baseUrl"] = json!(relative(dir, path));
        }
        let from = base.as_deref().unwrap_or(dir);
        let mut paths = json!({});
        for (name, list) in &mappings {
            paths[name] = json!(list.iter().map(|p| relative(from, p)).collect::<Vec<_>>());
        }
        opts["paths"] = paths;
        let mut sanitized = json!({"compilerOptions":opts,"typeAcquisition":{"enable":false}});
        if !references.is_empty() {
            sanitized["references"] = json!(references);
        }
        for (field, files) in self.scope {
            sanitized[field] = json!(files.iter().map(|p| relative(dir, p)).collect::<Vec<_>>());
        }
        sanitized.to_string()
    }
}

pub(super) fn configure(
    catalog: &Catalog,
    repo: &Repository,
    project: &Path,
    plan: &mut Plan,
    stopped: &AtomicBool,
) -> Result<()> {
    let resolver = Resolver {
        catalog,
        repo,
        packages: packages(catalog, project),
    };
    let mut pending = vec![(project.to_owned(), None)];
    let mut seen = HashSet::new();
    let mut outputs = BTreeSet::new();
    while let Some((dir, explicit)) = pending.pop() {
        check(stopped)?;
        let output = explicit
            .as_deref()
            .map(config_output)
            .unwrap_or_else(|| dir.join("tsconfig.json"));
        if !outputs.insert(output.clone()) {
            continue;
        }
        seen.insert(dir.clone());
        plan.roots.insert(dir.clone());
        let file = explicit.or_else(|| {
            dir.ancestors().find_map(|d| {
                ["tsconfig.json", "jsconfig.json"]
                    .into_iter()
                    .map(|n| d.join(n))
                    .find(|p| catalog.files.contains_key(p))
            })
        });
        let config = file
            .map(|f| resolver.config(&f, &mut HashSet::new()))
            .unwrap_or_default();
        let mut references = vec![];
        for path in &config.references {
            if let Some(file) = config_file(catalog, path) {
                let dest = config_output(&file);
                if dest != output {
                    references.push(json!({"path":relative(&dir,&dest)}));
                    pending.push((file.parent().unwrap().to_owned(), Some(file)));
                }
            }
        }
        let mut mappings = BTreeMap::new();
        for (name, dep) in resolver.dependencies(&dir) {
            pending.push((dep.to_owned(), None));
            mappings.extend(package_paths(catalog, dep, name));
        }
        mappings.extend(config.aliases(catalog, plan));
        plan.generated
            .insert(output, config.sanitized(&dir, mappings, references));
    }
    for package in catalog.dirs("package.json") {
        if !seen.contains(package) && !project.starts_with(package) && !plan.roots.contains(package)
        {
            plan.excluded.insert(package.to_owned());
        }
    }
    Ok(())
}

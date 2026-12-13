use super::*;

fn strings(value: &Value) -> impl Iterator<Item = &str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

#[derive(Default)]
struct GoModule {
    name: String,
    members: Vec<PathBuf>,
    replacements: BTreeMap<String, PathBuf>,
}
fn go_word(raw: &str) -> bool {
    !raw.is_empty()
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/~".contains(&b))
}
fn go_manifest(dir: &Path, text: &str) -> GoModule {
    let mut module = GoModule::default();
    let mut block = None;
    for line in text.lines() {
        let fields: Vec<_> = line
            .split("//")
            .next()
            .unwrap()
            .split_whitespace()
            .map(|s| s.trim_matches(['"', '`']))
            .collect();
        let (kind, args) = match fields.as_slice() {
            [kind, "("] => {
                block = Some(*kind);
                continue;
            }
            [")"] => {
                block = None;
                continue;
            }
            [] => continue,
            [kind, args @ ..] => block.map_or((*kind, args), |k| (k, fields.as_slice())),
        };
        match (kind, args) {
            ("module", [name]) if go_word(name) => module.name = (*name).into(),
            ("use", [path]) => module.members.extend(local(dir, path)),
            ("replace", [name, .., "=>", path]) if go_word(name) && path.starts_with('.') => {
                if let Some(dest) = local(dir, path) {
                    module.replacements.insert((*name).into(), dest);
                }
            }
            _ => {}
        }
    }
    module
}

pub(super) fn go(c: &Catalog, dir: &Path, plan: &mut Plan) {
    let read = |root: &Path, name: &str| {
        c.go.get(&root.join(name))
            .map(|s| go_manifest(root, s))
            .unwrap_or_default()
    };
    let main = read(dir, "go.mod");
    let mut links = main.replacements;
    if let Some(root) = dir
        .ancestors()
        .find(|p| c.go.contains_key(&p.join("go.work")))
    {
        let work = read(root, "go.work");
        if root == dir || work.members.iter().any(|p| dir == p) {
            for member in work.members {
                let info = read(&member, "go.mod");
                if !info.name.is_empty() {
                    links.entry(info.name).or_insert(member);
                }
                links.extend(info.replacements);
            }
            links.extend(work.replacements);
        }
    }
    let mut module = format!(
        "module {}\ngo 1.22\n",
        if main.name.is_empty() {
            "diffuse.local/review"
        } else {
            &main.name
        }
    );
    for (name, path) in links {
        let dest = relative(dir, &path);
        if path == dir || !go_word(&dest) || !c.go.contains_key(&path.join("go.mod")) {
            continue;
        }
        plan.go_modules.insert(path.clone(), name.clone());
        let major = name
            .rsplit('/')
            .next()
            .and_then(|s| s.strip_prefix('v'))
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|v| *v >= 2)
            .unwrap_or(0);
        module += &format!("require {name} v{major}.0.0\nreplace {name} => {dest}\n");
        plan.generated
            .insert(path.join("go.mod"), format!("module {name}\ngo 1.22\n"));
        plan.roots.insert(path);
    }
    plan.go_modules.insert(dir.to_owned(), main.name);
    plan.generated.insert(dir.join("go.mod"), module);
}

pub(super) fn workspace_member(work: &Value, rel: &Path) -> bool {
    strings(&work["members"]).any(|pattern| matches_glob(pattern, rel))
        && !strings(&work["exclude"]).any(|pattern| matches_glob(pattern, rel))
}

fn cargo_workspace<'a>(c: &Catalog, dir: &'a Path) -> Option<&'a Path> {
    dir.ancestors().find(|p| {
        let ws = &c.get(p, "Cargo.toml")["workspace"];
        ws.is_object() && (*p == dir || workspace_member(ws, dir.strip_prefix(p).unwrap()))
    })
}

fn rust_dependencies(c: &Catalog, dir: &Path) -> BTreeMap<String, PathBuf> {
    let manifest = c.get(dir, "Cargo.toml");
    let mut deps = BTreeMap::new();
    for key in ["dependencies", "dev-dependencies"] {
        let Some(table) = manifest[key].as_object() else {
            continue;
        };
        for (name, dependency) in table {
            let (base, spec) = if dependency["workspace"] == true {
                let Some(root) = cargo_workspace(c, dir) else {
                    continue;
                };
                (
                    root,
                    &c.get(root, "Cargo.toml")["workspace"]["dependencies"][name],
                )
            } else {
                (dir, dependency)
            };
            if let Some(path) = spec["path"].as_str().and_then(|p| local(base, p))
                && c.files.contains_key(&path.join("Cargo.toml"))
            {
                deps.insert(name.replace('-', "_"), path);
            }
        }
    }
    deps
}

pub(super) fn rust(c: &Catalog, dir: &Path, plan: &mut Plan) {
    let mut pending = vec![dir.to_owned()];
    let mut seen = BTreeSet::new();
    let mut crates = vec![];
    let mut libraries = HashMap::new();
    let mut dependencies = vec![];
    let mut paths = vec![];
    let root = &c.get(dir, "Cargo.toml")["workspace"];
    if root.is_object() {
        pending.extend(
            c.dirs("Cargo.toml")
                .filter(|p| {
                    p.strip_prefix(dir)
                        .is_ok_and(|rel| workspace_member(root, rel))
                })
                .map(Path::to_owned),
        );
    }
    while let Some(pkg) = pending.pop() {
        if !seen.insert(pkg.clone()) {
            continue;
        }
        let manifest = c.get(&pkg, "Cargo.toml");
        plan.excluded.insert(pkg.join("build.rs"));
        if let Some(build) = manifest["package"]["build"]
            .as_str()
            .and_then(|p| local(&pkg, p))
        {
            plan.excluded.insert(build);
        }
        if manifest["lib"]["proc-macro"] == true {
            plan.excluded.insert(pkg);
            continue;
        }
        plan.roots.insert(pkg.clone());
        let edition = manifest["package"]["edition"]
            .as_str()
            .or_else(|| {
                let ws = cargo_workspace(c, &pkg)?;
                c.get(ws, "Cargo.toml")["workspace"]["package"]["edition"].as_str()
            })
            .filter(|s| matches!(*s, "2015" | "2018" | "2021" | "2024"))
            .unwrap_or("2021");
        let deps = rust_dependencies(c, &pkg);
        pending.extend(deps.values().cloned());
        let lib = manifest["lib"]["path"]
            .as_str()
            .and_then(|p| local(&pkg, p))
            .or_else(|| {
                ["src/lib.rs", "lib.rs"]
                    .iter()
                    .map(|p| pkg.join(p))
                    .find(|p| c.files.contains_key(p))
            });
        let bins = ["src/main.rs", "main.rs"]
            .map(|p| pkg.join(p))
            .into_iter()
            .chain(
                manifest["bin"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| local(&pkg, v["path"].as_str()?)),
            );
        for path in lib
            .iter()
            .cloned()
            .chain(bins)
            .filter(|p| c.files.contains_key(p) && !plan.excluded.contains(p))
        {
            let mut edges = deps.clone();
            if lib.as_ref() == Some(&path) {
                libraries.insert(pkg.clone(), crates.len());
            } else if let Some(name) = manifest["lib"]["name"]
                .as_str()
                .or_else(|| manifest["package"]["name"].as_str())
            {
                edges.insert(name.replace('-', "_"), pkg.clone());
            }
            dependencies.push(edges);
            paths.push(path.clone());
            let name = manifest["package"]["name"]
                .as_str()
                .unwrap_or("review")
                .replace('-', "_");
            crates.push(json!({"display_name":name,"root_module":relative(dir,&path),"edition":edition,"deps":[],"is_workspace_member":true}));
        }
    }
    for other in c.dirs("Cargo.toml").filter(|p| !seen.contains(*p)) {
        plan.excluded.insert(other.to_owned());
    }
    for (path, deps) in paths.iter().zip(&dependencies) {
        let targets = deps
            .iter()
            .filter_map(|(name, pkg)| Some((name.clone(), paths[*libraries.get(pkg)?].clone())))
            .collect();
        plan.imports.insert(path.clone(), targets);
    }
    let crates = ordered_crates(crates, &dependencies, &libraries);
    if !crates.is_empty() {
        plan.generated.insert(
            dir.join("rust-project.json"),
            json!({"crates":crates}).to_string(),
        );
    }
}

fn ordered_crates(
    mut crates: Vec<Value>,
    dependencies: &[BTreeMap<String, PathBuf>],
    libraries: &HashMap<PathBuf, usize>,
) -> Vec<Value> {
    // Emit libraries before their consumers, including the package binary's own library.
    let mut emitted = HashMap::new();
    let mut ordered = Vec::new();
    while ordered.len() < crates.len() {
        let before = ordered.len();
        for (index, edges) in dependencies.iter().enumerate() {
            if emitted.contains_key(&index) {
                continue;
            }
            let mut deps = vec![];
            let mut ready = true;
            for (name, path) in edges {
                let Some(dep) = libraries.get(path) else {
                    continue;
                };
                let Some(target) = emitted.get(dep) else {
                    ready = false;
                    break;
                };
                deps.push(json!({"name":name,"crate":target}));
            }
            if ready {
                let mut krate = crates[index].take();
                krate["deps"] = Value::Array(deps);
                emitted.insert(index, ordered.len());
                ordered.push(krate);
            }
        }
        if before == ordered.len() {
            break;
        }
    }
    ordered
}

pub(super) fn python(c: &Catalog, dir: &Path, plan: &mut Plan) {
    let mut packages = BTreeSet::from([dir.to_owned()]);
    let mut paths = BTreeSet::new();
    for ancestor in dir.ancestors() {
        let manifest = c.get(ancestor, "pyproject.toml");
        let uv = &manifest["tool"]["uv"];
        let ws = &uv["workspace"];
        for pkg in c.dirs("pyproject.toml") {
            if pkg
                .strip_prefix(ancestor)
                .is_ok_and(|rel| workspace_member(ws, rel))
            {
                packages.insert(pkg.to_owned());
            }
        }
        for field in [&uv["sources"], &manifest["tool"]["poetry"]["dependencies"]] {
            if let Some(table) = field.as_object() {
                packages.extend(
                    table
                        .values()
                        .filter_map(|v| local(ancestor, v["path"].as_str()?)),
                );
            }
        }
        for field in [
            &manifest["tool"]["ty"]["environment"]["extra-paths"],
            &c.get(ancestor, "ty.toml")["environment"]["extra-paths"],
            &manifest["tool"]["pyright"]["extraPaths"],
            &c.get(ancestor, "pyrightconfig.json")["extraPaths"],
        ] {
            paths.extend(strings(field).filter_map(|p| local(ancestor, p)));
        }
        let setup = &manifest["tool"]["setuptools"];
        paths.extend(
            strings(&setup["packages"]["find"]["where"]).filter_map(|p| local(ancestor, p)),
        );
        if let Some(p) = setup["package-dir"][""]
            .as_str()
            .and_then(|p| local(ancestor, p))
        {
            paths.insert(p);
        }
    }
    for pkg in packages {
        paths.insert(pkg.join("src"));
        paths.insert(pkg);
    }
    paths.retain(|p| {
        c.files
            .range(p.clone()..)
            .next()
            .is_some_and(|(k, _)| k.starts_with(p))
    });
    let extra = paths.iter().map(|p| relative(dir, p)).collect::<Vec<_>>();
    plan.roots.extend(paths);
    if let Ok(config) = toml::to_string(&json!({"environment":{"extra-paths":extra}})) {
        plan.generated.insert(dir.join("ty.toml"), config);
    }
}

pub(super) fn kotlin_source_root(path: &Path) -> Option<&Path> {
    path.ancestors().find(|p| {
        p.ends_with("src/main/kotlin")
            || p.ends_with("src/main/java")
            || p.ends_with("src/commonMain/kotlin")
    })
}

pub(super) fn kotlin(c: &Catalog, dir: &Path, plan: &mut Plan) {
    if let Some(root) = dir.ancestors().find(|p| {
        ["settings.gradle", "settings.gradle.kts"]
            .iter()
            .any(|name| c.files.contains_key(&p.join(name)))
    }) {
        for path in c
            .files
            .keys()
            .filter(|p| p.starts_with(root) && p.extension() == Some(OsStr::new("kt")))
        {
            if let Some(src) = kotlin_source_root(path) {
                plan.roots.insert(src.to_owned());
            }
        }
    }
}

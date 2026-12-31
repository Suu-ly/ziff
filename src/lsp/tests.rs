use super::*;
use LanguageAdapter as Adapter;
use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

#[test]
fn detects_adapters_and_lsp_document_languages() {
    for (extensions, adapter, language) in [
        ("ts mts cts", Adapter::TypeScript, "typescript"),
        ("js mjs cjs", Adapter::TypeScript, "javascript"),
        ("TSX", Adapter::TypeScript, "typescriptreact"),
        ("jsx", Adapter::TypeScript, "javascriptreact"),
        ("go", Adapter::Go, "go"),
        ("rs", Adapter::Rust, "rust"),
        ("swift", Adapter::Swift, "swift"),
        ("py pyi", Adapter::Python, "python"),
        ("kt kts", Adapter::Kotlin, "kotlin"),
    ] {
        for ext in extensions.split_whitespace() {
            let path = format!("folder/index.{ext}");
            assert_eq!(Adapter::detect(Path::new(&path)), Some((adapter, language)));
        }
    }
    for path in [
        "README.md",
        "Package.swift",
        "a/Package@swift-5.9.swift",
        "build.gradle.kts",
        "a/settings.gradle.kts",
        "run.main.kts",
    ] {
        assert_eq!(Adapter::detect(Path::new(path)), None, "{path}");
    }
}

pub(crate) fn fixture(files: &[(&str, &str)]) -> (tempfile::TempDir, Revision) {
    let dir = tempfile::tempdir().unwrap();
    let repo = git2::Repository::init(dir.path()).unwrap();
    let mut index = repo.index().unwrap();
    for (name, text) in files {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
        index.add_path(Path::new(name)).unwrap();
    }
    index.write().unwrap();
    let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
    let author = git2::Signature::now("Reviewer", "review@example.invalid").unwrap();
    let commit = repo
        .commit(Some("HEAD"), &author, &author, "fixture", &tree, &[])
        .unwrap();
    let revision = Revision {
        repo: dir.path().into(),
        commit: commit.to_string(),
    };
    (dir, revision)
}

fn symbol(revision: &Revision, path: &str, line: usize, utf16: usize) -> Symbol {
    let position = Position { line, utf16 };
    Symbol {
        document: DocumentKey {
            revision: revision.clone(),
            path: path.into(),
        },
        position,
        range: position..Position {
            line,
            utf16: utf16 + 1,
        },
    }
}

#[test]
fn isolated_workspaces_ignore_local_edits_build_scripts_and_other_projects() {
    let (dir, revision) = fixture(&[
        ("a/src/main.rs", "fn main(){}"),
        ("a/build.rs", "compile_error!(\"must not run\");"),
        ("a/Cargo.toml", "[package]\nbuild='build.rs'"),
        ("a/.cargo/config.toml", "[build]"),
        ("b/src/main.rs", "other project"),
        ("a/asset.bin", "data"),
        ("a/file.swift", "let a = 1"),
        ("a/Package.swift", "fatalError()"),
        ("a/build.gradle.kts", "error(\"must not run\")"),
        ("a/Main.kt", "val a=1"),
        ("a/main.ts", "const v=1"),
        (
            "a/tsconfig.json",
            r#"{"compilerOptions":{"plugins":[{"name":"disabled"}],"strict":true}}"#,
        ),
    ]);
    fs::write(dir.path().join("a/src/main.rs"), "changed").unwrap();
    for path in ["a/src/main.rs", "a/file.swift", "a/Main.kt", "a/main.ts"] {
        let (adapter, _) = Adapter::detect(Path::new(path)).unwrap();
        let project = workspace::project_root(&revision, Path::new(path), adapter).unwrap();
        assert_eq!(project, Path::new("a"));
        let key = SessionKey {
            revision: revision.clone(),
            project,
            adapter,
        };
        let ws = workspace::Workspace::open(&key, &Default::default()).unwrap();
        let uri = ws.uri(Path::new(path)).unwrap();
        assert_eq!(ws.target(uri.as_str()).unwrap(), Path::new(path));
        assert!(ws.target("file:///etc/hosts").is_none());
        for excluded in [
            "Cargo.toml",
            "build.rs",
            ".cargo",
            "Package.swift",
            "build.gradle.kts",
            "asset.bin",
            "b",
        ] {
            assert!(!ws.path().join(excluded).exists(), "{excluded}");
        }
        if adapter == Adapter::Rust {
            assert_eq!(
                fs::read_to_string(ws.path().join("src/main.rs")).unwrap(),
                "fn main(){}"
            );
            assert!(ws.path().join("rust-project.json").is_file());
        }
        if adapter == Adapter::TypeScript {
            let generated = url::Url::from_file_path(ws.path().join("tsconfig.json")).unwrap();
            assert!(ws.target(generated.as_str()).is_none());
            let config = fs::read_to_string(ws.path().join("tsconfig.json")).unwrap();
            assert!(config.contains("strict") && !config.contains("plugins"));
        }
    }
}

#[test]
#[ignore = "Set DIFFUSE_TEST_LSP_PACKAGES to a folder of verified native archives, or install servers locally"]
fn real_language_servers() {
    let packages = std::env::var_os("DIFFUSE_TEST_LSP_PACKAGES").map(PathBuf::from);
    let mut failed = Vec::new();
    for (adapter, path, source) in [
        (
            Adapter::TypeScript,
            "main.ts",
            "function answer() { return 42; }\nconst result = answer();",
        ),
        (
            Adapter::Go,
            "main.go",
            "package main\nfunc answer() int { return 42 }\nfunc main(){ _ = answer() }",
        ),
        (
            Adapter::Rust,
            "main.rs",
            "fn answer()->i32 { 42 }\nfn main(){ let x = answer(); }",
        ),
        (
            Adapter::Swift,
            "main.swift",
            "func answer() -> Int { 42 }\nlet result = answer()",
        ),
        (
            Adapter::Python,
            "main.py",
            "def answer() -> int: return 42\nresult = answer()",
        ),
        (
            Adapter::Kotlin,
            "Main.kt",
            "fun answer(): Int = 42\nfun main() { val x = answer() }",
        ),
    ] {
        if std::env::var("DIFFUSE_TEST_ADAPTER").is_ok_and(|name| name != adapter.id()) {
            continue;
        }
        let (_repo, rev) = fixture(&[(path, source)]);
        let data = tempfile::tempdir().unwrap();
        let tools = test_tools(adapter, &data, packages.as_ref());
        let mut servers = ServerRegistry::default();
        let (line, text) = source.lines().enumerate().last().unwrap();
        let item = symbol(&rev, path, line, text.find("answer").unwrap() + 1);
        let start = Instant::now();
        let mut hover = false;
        let mut definition = false;
        loop {
            let response = servers.hover(&tools, item.clone()).recv_blocking();
            match response {
                Ok(Ok(content)) => hover |= !content.is_empty(),
                err => {
                    eprintln!("{adapter:?} hover failed: {:?}", err.map(|v| v.map(|_| ())));
                    break;
                }
            }
            match servers
                .definitions(&tools, item.clone())
                .reply
                .recv_blocking()
            {
                Ok(Ok(results)) => {
                    definition |= results
                        .iter()
                        .any(|d| d.path == Path::new(path) && d.range.start.line < line)
                }
                err => {
                    eprintln!("{adapter:?} definition failed: {err:?}");
                    break;
                }
            }
            if (hover && definition) || start.elapsed() > Duration::from_secs(15) {
                break;
            }
            thread::sleep(Duration::from_millis(250));
        }
        eprintln!(
            "{adapter:?} hover={hover} definition={definition} elapsed={:?}",
            start.elapsed()
        );
        if !hover || !definition {
            failed.push(adapter)
        }
    }
    assert!(failed.is_empty(), "Failed language servers: {failed:?}");
}

pub(crate) fn mock_server(data: &Path) -> Tools {
    use std::os::unix::fs::PermissionsExt;
    let file = data.join("mock-server");
    fs::write(
        &file,
        r#"#!/usr/bin/python3
import pathlib,sys,json
log = open(__file__+'.log','a',buffering=1)
indexing=True
pathlib.Path(__file__+'.workspace').write_text(str(pathlib.Path.cwd()))
def send(**msg):
    body=json.dumps(dict(jsonrpc='2.0',**msg)).encode()
    sys.stdout.buffer.write(('Content-Length: %d\r\n\r\n'%len(body)).encode()+body)
    sys.stdout.buffer.flush()
while True:
    line=sys.stdin.buffer.readline()
    if not line:break
    size=int(line.split(b':')[1])
    sys.stdin.buffer.readline()
    msg=json.loads(sys.stdin.buffer.read(size))
    method=msg.get('method','')
    args=msg.get('params',{})
    print(method,file=log)
    if method=='textDocument/didOpen':
        print('opened '+args['textDocument']['uri'].rsplit('/',1)[-1],file=log)
        if args['textDocument']['uri'].endswith('/indexing.ts'):
            send(method='window/workDoneProgress/create',id='create',params={'token':'scan'})
    if msg.get('id')=='create':
        assert msg['result'] is None
        send(method='$/progress',params={'token':'scan','value':{'kind':'begin','title':'Indexing'}})
        send(method='$/progress',params={'token':'scan','value':{'kind':'report','percentage':42}})
        print('progress sent',file=log)
    if method=='initialize':
        assert args['capabilities']['window']['workDoneProgress']
        send(id=msg['id'],result={'capabilities':{'hoverProvider':True,'definitionProvider':True,'referencesProvider':True,'diagnosticProvider':{'interFileDependencies':True,'workspaceDiagnostics':False}}})
    elif method=='textDocument/references':
        assert args['context']['includeDeclaration']
        uri=args['textDocument']['uri']
        line=args['position']['line']
        if line==3: continue
        def hit(row, path=uri):
            return {'uri':path,'range':{'start':{'line':row,'character':0},'end':{'line':row,'character':6}}}
        send(id=msg['id'],result=[hit(1),hit(0),hit(0),hit(2,uri+'x')] if line<2 else [])
    elif method=='textDocument/diagnostic':
        assert 'position' not in args
        uri=args['textDocument']['uri']
        if uri.endswith('/slow.ts'): continue
        def item(tag,start,end):
            return {'tags':[tag],'range':{'start':{'line':2,'character':start},'end':{'line':2,'character':end}}}
        items=[item(1,0,3)]
        if '@deprecated' in pathlib.Path('main.ts').read_text(): items.append(item(2,4,10))
        send(id=msg['id'],result={'kind':'full','items':items})
    elif method=='textDocument/hover':
        line=args['position']['line']
        if line==3: continue
        if (line==6 and indexing) or line==7:
            indexing=False
            send(id=msg['id'],error={'code':-32801,'message':'content modified'})
            continue
        if line==4: send(id=msg['id'],error={'code':-32603,'message':'request failed'})
        elif line==5: sys.exit(2)
        else: send(id=msg['id'],result={'contents':'Result'})
    elif method=='textDocument/definition':
        url=args['textDocument']['uri']
        if url.endswith(('/indexing.ts','/pending.ts')): continue
        pos={'line':0,'character':6}
        r={'start':pos,'end':{'line':0,'character':12}}
        target=url.rsplit('/',1)[0]+'/target.ts'
        link={'targetUri':target,'targetSelectionRange':r,'targetRange':r}
        targets=[link,link,{'uri':'file:///etc/hosts','range':r}]
        if args['position']['line']==1:
            targets.append({'uri':url.rsplit('/',1)[0]+'/other.ts','range':r})
        send(id=msg['id'],result=[] if url.endswith('/target.ts') else targets)
    elif method=='$/cancelRequest':
        send(method='$/progress',params={'token':'scan','value':{'kind':'end'}})
        send(id=args['id'],error={'code':-32800,'message':'cancelled'})
    elif method=='shutdown':
        assert 'params' not in msg
        send(id=msg['id'],result=None)
    elif method=='exit':
        assert 'params' not in msg
        break
"#,
    )
    .unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    Tools::new(file)
}

pub(crate) fn wait_for(log: &Path, method: &str) -> Duration {
    let start = Instant::now();
    while !fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .any(|line| line == method)
    {
        assert!(start.elapsed() < Duration::from_secs(4), "Missing {method}");
        thread::sleep(Duration::from_millis(1));
    }
    start.elapsed()
}

#[test]
fn a_click_promotes_the_visible_documents_startup() {
    let data = tempfile::tempdir().unwrap();
    let tools = mock_server(data.path());
    let (_dir, rev) = fixture(&[("main.ts", "answer"), ("target.ts", "const answer = 42")]);
    let mut sessions = ServerRegistry::default();
    let item = symbol(&rev, "main.ts", 0, 0);
    let warm = sessions.warm(&tools, item.document.clone());
    let click = sessions.definitions(&tools, item);
    // Cancelling speculative jobs must leave the promoted worker alone.
    sessions.cancel_preparation();
    let target = click.reply.recv_blocking().unwrap().unwrap();
    warm.recv_blocking().unwrap().unwrap();
    assert_eq!(target[0].path, Path::new("target.ts"));
    let records = fs::read_to_string(data.path().join("mock-server.log")).unwrap();
    assert_eq!(records.matches("initialize\n").count(), 1);
    assert_eq!(records.matches("opened main.ts").count(), 1);
}

#[test]
fn background_work_preserves_interactive_sessions_and_their_recency() {
    let data = tempfile::tempdir().unwrap();
    let tools = mock_server(data.path());
    let log = data.path().join("mock-server.log");
    let files: Vec<_> = ["a", "b", "c", "d", "e"]
        .into_iter()
        .flat_map(|dir| {
            [
                (format!("{dir}/main.ts"), "answer"),
                (format!("{dir}/target.ts"), "const answer = 42;"),
            ]
        })
        .collect();
    let (_dir, rev) = fixture(
        &files
            .iter()
            .map(|(p, s)| (p.as_str(), *s))
            .collect::<Vec<_>>(),
    );
    let mut sessions = ServerRegistry::default();
    let item = |dir: &str| symbol(&rev, &format!("{dir}/main.ts"), 0, 0);
    let starts = || {
        fs::read_to_string(&log)
            .unwrap()
            .lines()
            .filter(|l| *l == "initialize")
            .count()
    };
    let lookup = |sessions: &mut ServerRegistry, dir: &str| {
        let targets = sessions
            .definitions(&tools, item(dir))
            .reply
            .recv_blocking()
            .unwrap()
            .unwrap();
        assert_eq!(targets[0].path, PathBuf::from(format!("{dir}/target.ts")));
    };
    for name in ["a", "b", "c"] {
        lookup(&mut sessions, name);
    }
    sessions
        .warm(&tools, item("d").document)
        .recv_blocking()
        .unwrap()
        .unwrap();
    // The newest worker only served a warm-up. Replacing it keeps A, B and C.
    lookup(&mut sessions, "e");
    lookup(&mut sessions, "a");
    assert_eq!(starts(), 5);
    assert!(
        sessions
            .warm(&tools, item("d").document)
            .recv_blocking()
            .is_err()
    );
    assert!(
        sessions
            .deprecated(&tools, item("d").document)
            .recv_blocking()
            .is_err()
    );
    // Updating diagnostics for B must not make it more recent than C, E or A.
    sessions
        .deprecated(&tools, item("b").document)
        .recv_blocking()
        .unwrap()
        .unwrap();
    assert_eq!(starts(), 5);
    lookup(&mut sessions, "d");
    for name in ["a", "c", "e"] {
        lookup(&mut sessions, name);
    }
    assert_eq!(starts(), 6);
    lookup(&mut sessions, "b");
    assert_eq!(starts(), 7);
}

#[test]
fn definition_cache_is_bounded_and_retired_with_the_session() {
    let data = tempfile::tempdir().unwrap();
    let tools = mock_server(data.path());
    let log = data.path().join("mock-server.log");
    let (_dir, rev) = fixture(&[
        ("main.ts", &"answer ".repeat(129)),
        ("target.ts", "const answer = 42"),
    ]);
    let mut sessions = ServerRegistry::default();
    let count = || {
        fs::read_to_string(&log)
            .unwrap()
            .matches("textDocument/definition")
            .count()
    };
    let resolve = |sessions: &mut ServerRegistry, index: usize| {
        let mut item = symbol(&rev, "main.ts", 0, index * 7);
        item.range.end.utf16 += 5;
        item.position.utf16 += index % 6;
        let result = sessions
            .definitions(&tools, item)
            .reply
            .recv_blocking()
            .unwrap()
            .unwrap();
        assert_eq!(result[0].path, Path::new("target.ts"));
    };
    for index in 0..129 {
        resolve(&mut sessions, index);
    }
    resolve(&mut sessions, 128);
    assert_eq!(count(), 129);
    resolve(&mut sessions, 0);
    assert_eq!(count(), 130);
    sessions.remove(Adapter::TypeScript);
    resolve(&mut sessions, 0);
    assert_eq!(count(), 131);
    sessions.retain(["other", "base"].map(|commit| Revision {
        repo: rev.repo.clone(),
        commit: commit.into(),
    }));
    resolve(&mut sessions, 0);
    assert_eq!(count(), 132);
    for _ in 0..2 {
        let missing = sessions
            .definitions(&tools, symbol(&rev, "target.ts", 0, 6))
            .reply
            .recv_blocking()
            .unwrap()
            .unwrap();
        assert!(missing.is_empty());
    }
    assert_eq!(count(), 134);
}

#[test]
fn dispatch_cancels_stale_requests_and_preserves_healthy_sessions() {
    let data = tempfile::tempdir().unwrap();
    let tools = mock_server(data.path());
    let log = data.path().join("mock-server.log");
    let (_dir, rev) = fixture(&[
        ("main.ts", "const x = 1\nanswer\nx\nslow\nerr\nexit"),
        ("target.ts", "const answer = 42"),
    ]);
    let mut sessions = ServerRegistry::default();
    let slow = symbol(&rev, "main.ts", 3, 0);
    let first = sessions.hover(&tools, slow.clone());
    let second = sessions.hover(&tools, slow);
    wait_for(&log, "textDocument/hover");
    let definition = sessions
        .definitions(&tools, symbol(&rev, "main.ts", 1, 0))
        .reply
        .recv_blocking()
        .unwrap()
        .unwrap();
    assert_eq!(definition.len(), 1);
    assert_eq!(definition[0].path, Path::new("target.ts"));
    assert_eq!(definition[0].range.start.utf16, 6);
    let repeated = sessions
        .definitions(&tools, symbol(&rev, "main.ts", 1, 0))
        .reply
        .recv_blocking()
        .unwrap()
        .unwrap();
    assert_eq!(repeated[0].path, definition[0].path);
    assert_eq!(
        fs::read_to_string(&log)
            .unwrap()
            .matches("textDocument/definition")
            .count(),
        1
    );
    drop(first);
    assert!(
        !fs::read_to_string(&log)
            .unwrap()
            .contains("$/cancelRequest")
    );
    drop(second);
    let delay = wait_for(&log, "$/cancelRequest");
    eprintln!("Cancellation dispatch and receipt: {delay:?}");
    assert!(delay < Duration::from_millis(250));
    assert!(
        sessions
            .hover(&tools, symbol(&rev, "main.ts", 4, 0))
            .recv_blocking()
            .unwrap()
            .is_err()
    );
    let ask = || symbol(&rev, "main.ts", 2, 0);
    let a = sessions
        .hover(&tools, ask())
        .recv_blocking()
        .unwrap()
        .unwrap();
    let b = sessions
        .hover(&tools, ask())
        .recv_blocking()
        .unwrap()
        .unwrap();
    assert!(Arc::ptr_eq(&a, &b));
    let recorded = fs::read_to_string(&log).unwrap();
    assert_eq!(recorded.matches("initialize\n").count(), 1);
    assert_eq!(recorded.matches("textDocument/hover").count(), 3);
    for line in [6, 7] {
        let result = sessions
            .hover(&tools, symbol(&rev, "main.ts", line, 0))
            .recv_blocking()
            .unwrap();
        assert_eq!(result.is_ok(), line == 6);
    }
    assert_eq!(
        fs::read_to_string(&log)
            .unwrap()
            .matches("textDocument/hover")
            .count(),
        7
    );
    assert_eq!(recorded.matches("textDocument/didOpen").count(), 1);
    let root =
        PathBuf::from(fs::read_to_string(data.path().join("mock-server.workspace")).unwrap());
    assert!(root.join("main.ts").is_file());
    sessions.shutdown();
    assert!(!root.exists(), "Review snapshot survived shutdown");
    wait_for(&log, "exit");
}

#[test]
fn closes_least_recently_used_documents_and_restarts_after_exit() {
    let data = tempfile::tempdir().unwrap();
    let tools = mock_server(data.path());
    let log = data.path().join("mock-server.log");
    let names: Vec<_> = (0..33).map(|i| format!("file{i}.ts")).collect();
    let files: Vec<_> = names.iter().map(|s| (s.as_str(), "const x = 1")).collect();
    let (_dir, rev) = fixture(&files);
    let mut sessions = ServerRegistry::default();
    for path in &names {
        sessions
            .warm(&tools, symbol(&rev, path, 0, 0).document)
            .recv_blocking()
            .unwrap()
            .unwrap();
    }
    wait_for(&log, "textDocument/didClose");
    assert_eq!(
        fs::read_to_string(&log)
            .unwrap()
            .matches("textDocument/didClose")
            .count(),
        1
    );
    let failure = sessions
        .hover(&tools, symbol(&rev, &names[1], 5, 0))
        .recv_blocking();
    assert!(failure.is_err() || failure.unwrap().is_err());
    let result = sessions
        .hover(&tools, symbol(&rev, &names[1], 0, 0))
        .recv_blocking()
        .unwrap()
        .unwrap();
    assert!(!result.is_empty());
    assert_eq!(
        fs::read_to_string(log)
            .unwrap()
            .matches("initialize\n")
            .count(),
        2
    );
}

fn test_tools(adapter: Adapter, data: &tempfile::TempDir, packages: Option<&PathBuf>) -> Tools {
    if adapter == Adapter::TypeScript
        && let Some(path) = std::env::var_os("DIFFUSE_TEST_TSGO")
    {
        return Tools::new(path.into());
    }
    let archive = packages.map(|root| {
        root.join(if adapter == Adapter::Kotlin {
            "kotlin"
        } else {
            adapter.id()
        })
    });

    if let Some(archive) = archive.filter(|p| p.is_file()) {
        let packages::Prepared::Managed(stage) = packages::prepare(
            adapter,
            data.path(),
            |_, file| {
                fs::copy(archive, file)?;
                Ok(())
            },
            |_| {},
        )
        .unwrap() else {
            unreachable!()
        };
        fs::rename(
            adapter.destination(stage.path()),
            adapter.destination(data.path()),
        )
        .unwrap();
        Tools::at(
            adapter,
            adapter.executable(data.path()),
            adapter.version().into(),
            true,
        )
    } else {
        packages::discover(adapter).unwrap_or_else(|| panic!("Missing {}", adapter.id()))
    }
}

fn local_imports(adapter: Adapter) -> Vec<(&'static str, &'static str)> {
    match adapter {
        Adapter::TypeScript => vec![
            (
                "apps/web/main.ts",
                "import { answer } from '@demo/library/math';\nimport { localValue } from '@src/value';\nconst result = answer() + localValue();",
            ),
            (
                "packages/library/src/math.ts",
                "export function answer() { return 42; }",
            ),
            ("package.json", r#"{"workspaces":["apps/*","packages/*"]}"#),
            (
                "apps/web/package.json",
                r#"{"dependencies":{"@demo/library":"workspace:^"}}"#,
            ),
            (
                "apps/web/tsconfig.json",
                r#"{ // config
                "extends":"../../configs/base", "references":[{"path":"../other"}],}"#,
            ),
            (
                "configs/base.json",
                r#"{"compilerOptions":{"baseUrl":"../apps/web", "plugins":[{"name":"unsafe"}], /* comment */
             "paths":{"@src/*":["src/*",], "unsafe/*":["../../../../outside/*"],},}}"#,
            ),
            (
                "apps/web/src/value.ts",
                "export function localValue(){return 1;}",
            ),
            ("apps/other/tsconfig.json", "{}"),
            ("apps/other/other.ts", "export const ref=1"),
            (
                "packages/library/package.json",
                r#"{"name":"@demo/library","exports":{"./math":{"types":"./dist/math.d.ts","import":"./src/math.ts"}}}"#,
            ),
            ("packages/unused/package.json", r#"{"name":"unused"}"#),
            ("packages/unused/private.ts", "const unused = 1;"),
        ],
        Adapter::Go => vec![
            (
                "app/main.go",
                "package main\nimport \"example.org/lib\"\nfunc main() { _ = lib.Answer() }",
            ),
            ("lib/lib.go", "package lib\nfunc Answer() int {return 42}"),
            ("go.work", "go 1.22\nuse (\n ./app\n ./lib\n)"),
            ("app/go.mod", "module example.org/app\ngo 1.22"),
            ("lib/go.mod", "module example.org/lib\ngo 1.22"),
        ],
        Adapter::Rust => vec![
            (
                "app/src/main.rs",
                "use renamed::answer;\nfn main(){ let _ = answer(); }",
            ),
            ("lib/src/lib.rs", "pub fn answer()->i32 {42}"),
            (
                "Cargo.toml",
                "[workspace]\nmembers=['app','lib']\n[workspace.dependencies]\nrenamed={package='demo',path='lib'}",
            ),
            (
                "app/Cargo.toml",
                "[package]\nname='app'\nedition='2021'\n[dependencies]\nrenamed.workspace=true",
            ),
            ("lib/Cargo.toml", "[package]\nname='demo'\nedition='2021'"),
        ],
        Adapter::Python => vec![
            (
                "app/src/main.py",
                "from demo import answer\nresult = answer()",
            ),
            ("lib/src/demo/__init__.py", "def answer() -> int: return 42"),
            (
                "pyproject.toml",
                "[tool.uv.workspace]\nmembers=['app','lib']",
            ),
            (
                "app/pyproject.toml",
                "[project]\nname='app'\ndependencies=['demo']",
            ),
            ("lib/pyproject.toml", "[project]\nname='demo'"),
        ],
        Adapter::Swift => vec![
            (
                "Sources/App/main.swift",
                "import Demo\nlet result = answer()",
            ),
            (
                "Sources/Demo/Answer.swift",
                "public func answer() -> Int { 42 }",
            ),
            ("Package.swift", "fatalError()"),
        ],
        Adapter::Kotlin => vec![
            (
                "app/src/main/kotlin/Main.kt",
                "import demo.answer\nfun main() { val result = answer() }",
            ),
            (
                "lib/src/main/kotlin/Answer.kt",
                "package demo\nfun answer(): Int = 42",
            ),
            ("settings.gradle.kts", "error(\"never run\")"),
            ("app/build.gradle.kts", "error(\"never run\")"),
        ],
    }
}

fn test_workspace(revision: &Revision, path: &str) -> workspace::Workspace {
    let adapter = Adapter::detect(Path::new(path)).unwrap().0;
    let project = workspace::project_root(revision, Path::new(path), adapter).unwrap();
    workspace::Workspace::open(
        &SessionKey {
            revision: revision.clone(),
            adapter,
            project,
        },
        &Default::default(),
    )
    .unwrap()
}

#[test]
fn tracked_import_graphs_are_scoped_and_safe() {
    for adapter in Adapter::ALL {
        let files = local_imports(adapter);
        let (_repo, rev) = fixture(&files);
        let ws = test_workspace(&rev, files[0].0);
        assert_eq!(
            ws.read(Path::new(files[1].0)).unwrap(),
            files[1].1,
            "{adapter:?}"
        );
        if adapter == Adapter::TypeScript {
            let ts = fs::read_to_string(ws.path().join("tsconfig.json")).unwrap();
            assert!(
                ts.contains("@src/*") && ts.contains("@demo/library/math"),
                "{ts}"
            );
            assert!(!ts.contains("unsafe") && !ts.contains("plugins"));
            assert!(ws.read(Path::new("apps/other/other.ts")).is_ok());
            assert!(ws.read(Path::new("packages/unused/private.ts")).is_err());
        }
    }
}

#[test]
#[ignore = "Uses native language servers and verified local archives"]
fn real_local_imports() {
    let packages = std::env::var_os("DIFFUSE_TEST_LSP_PACKAGES").map(PathBuf::from);
    let mut failed = vec![];
    for adapter in Adapter::ALL {
        if std::env::var("DIFFUSE_TEST_ADAPTER").is_ok_and(|name| name != adapter.id()) {
            continue;
        }
        let data = tempfile::tempdir().unwrap();
        let tools = test_tools(adapter, &data, packages.as_ref());
        let files = local_imports(adapter);
        let (_repo, rev) = fixture(&files);
        let (path, source) = files[0];
        let mut servers = ServerRegistry::default();
        let (line, text) = source.lines().enumerate().last().unwrap();
        let mut cases = vec![("answer", files[1].0)];
        if adapter == Adapter::TypeScript {
            cases.push(("localvalue", "apps/web/src/value.ts"));
        }
        for (name, target) in cases {
            let item = symbol(
                &rev,
                path,
                line,
                text.to_lowercase().find(name).unwrap() + 1,
            );
            if adapter == Adapter::Rust {
                let mut hovered = false;
                for _ in 0..20 {
                    let content = servers
                        .hover(&tools, item.clone())
                        .recv_blocking()
                        .unwrap()
                        .unwrap();
                    if !content.is_empty() {
                        hovered = true;
                        break;
                    }
                    thread::sleep(Duration::from_millis(250));
                }
                assert!(hovered, "No native hover for local Rust dependency");
            }
            let start = Instant::now();
            loop {
                let response = servers
                    .definitions(&tools, item.clone())
                    .reply
                    .recv_blocking();
                let found = matches!(&response, Ok(Ok(defs)) if defs.iter().any(|d|d.path==Path::new(target)));
                if found
                    || start.elapsed() > Duration::from_secs(10)
                    || !matches!(&response, Ok(Ok(_)))
                {
                    eprintln!("{adapter:?} {name} {response:?} {:?}", start.elapsed());
                    if !found {
                        failed.push((adapter, name))
                    }
                    break;
                }
                thread::sleep(Duration::from_millis(250));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
fn fallback_requires_unique_import_and_declaration() {
    for adapter in Adapter::ALL {
        let files = local_imports(adapter);
        let (_repo, rev) = fixture(&files);
        let (path, source) = files[0];
        let mut ws = test_workspace(&rev, path);
        let (line, text) = source.lines().enumerate().last().unwrap();
        let pos = Position {
            line,
            utf16: text.to_lowercase().find("answer").unwrap() + 1,
        };
        let actual = ws.fallback(Path::new(path), pos, || false);
        assert_eq!(
            actual.map(|d| d.path),
            Some(PathBuf::from(files[1].0)),
            "{adapter:?}"
        );
    }
    for src in [
        "import demo.answer\nfun main(){answer()}",
        "import demo.answer\nfun f(answer: Int){print(answer)}",
        "import demo.answer\n// answer()",
        "import demo.answer\nfun main(){x.answer()}",
    ] {
        let mut files = local_imports(Adapter::Kotlin);
        files[0].1 = src;
        if src.contains("main(){answer") {
            files.push((
                "lib/src/main/kotlin/Duplicate.kt",
                "package demo\nfun answer(i:Int)=i",
            ));
        }
        let (_repo, rev) = fixture(&files);
        let mut ws = test_workspace(&rev, files[0].0);
        let pos = Position {
            line: 1,
            utf16: src.lines().nth(1).unwrap().rfind("answer").unwrap() + 1,
        };
        assert!(
            ws.fallback(Path::new(files[0].0), pos, || false).is_none(),
            "{src}"
        );
    }
}

#[test]
fn workspace_formats_and_inherited_js_aliases_only_expose_declared_packages() {
    for (name, manifest, spec) in [
        (
            "package.json",
            r#"{"workspaces":{"packages":["apps/*","libs/*"]}}"#,
            "workspace:*",
        ),
        (
            "pnpm-workspace.yaml",
            "packages:\n  - 'apps/*'\n  - 'libs/*'",
            "workspace:^",
        ),
        (
            "rush.json",
            r#"{"projects":[{"projectFolder":"apps/main"},{"projectFolder":"libs/local"},],}"#,
            "workspace:~",
        ),
    ] {
        let pkg = format!(r#"{{"dependencies":{{"@org/dep":"{spec}"}}}}"#);
        let (_repo, revision) = fixture(&[
            (name, manifest),
            ("apps/main/package.json", &pkg),
            (
                "apps/main/jsconfig.json",
                r#"{"extends":["../../config/base.json"],}"#,
            ),
            (
                "config/base.json",
                r#"{"compilerOptions":{"paths":{"@src/*":["../apps/main/src/*"],"invalid/*":["/absolute/*"]},"plugins":["unsafe"]},"url":"https://example.org/a/*b*/"}"#,
            ),
            ("apps/main/main.js", "import { answer } from '@org/dep';"),
            ("apps/main/src/x.js", "const x = 1"),
            (
                "libs/local/package.json",
                r#"{"name":"@org/dep","main":"dist/index.js","dependencies":{"indirect":"workspace:*"}}"#,
            ),
            ("libs/local/src/index.ts", "export const answer = 42"),
            ("libs/other/package.json", r#"{"name":"indirect"}"#),
            ("libs/other/src/index.ts", "export const other = 1"),
        ]);
        let ws = test_workspace(&revision, "apps/main/main.js");
        let config: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(ws.path().join("tsconfig.json")).unwrap())
                .unwrap();
        let paths = &config["compilerOptions"]["paths"];
        assert_eq!(paths["@src/*"][0], "./src/*");
        assert!(
            paths["@org/dep"][0]
                .as_str()
                .unwrap()
                .ends_with("libs/local/src/index.ts"),
            "{config}"
        );
        assert!(paths["invalid/*"].is_null() && paths["indirect"].is_null());
        assert!(!ws.path().join("package.json").exists());
    }
}

#[test]
fn go_replacements_and_python_search_paths_stay_inside_revision() {
    let (_repo, revision) = fixture(&[
        (
            "app/go.mod",
            "module app.local/review\nreplace (\n example.org/math => ../math\n example.org/bad => ../../outside\n)",
        ),
        ("app/main.go", "package main"),
        ("math/go.mod", "module example.org/math\ntoolchain go1.99.0"),
        ("math/math.go", "package math"),
        (
            "app/ty.toml",
            "[environment]\nextra-paths=['../common','/tmp','../../outside']",
        ),
        ("app/main.py", "import helper"),
        ("common/helper.py", "value = 1"),
    ]);
    let go = test_workspace(&revision, "app/main.go");
    let manifest = fs::read_to_string(go.path().join("go.mod")).unwrap();
    assert!(manifest.contains("replace example.org/math") && !manifest.contains("bad"));
    assert!(go.read(Path::new("math/math.go")).is_ok());
    assert!(
        !fs::read_to_string(go.path().join("../math/go.mod"))
            .unwrap()
            .contains("toolchain")
    );
    let py = test_workspace(&revision, "app/main.py");
    let config = fs::read_to_string(py.path().join("ty.toml")).unwrap();
    assert!(config.contains("common") && !config.contains("/tmp") && !config.contains("outside"));
}

#[test]
fn swift_fallback_rejects_duplicate_exports_and_ignores_other_modules() {
    for second in ["Other", "Demo"] {
        let mut files = local_imports(Adapter::Swift);
        let path = format!("Sources/{second}/Duplicate.swift");
        files.push((&path, "public func answer(_ n: Int) -> Int { n }"));
        let (_repo, rev) = fixture(&files);
        let mut ws = test_workspace(&rev, files[0].0);
        let target = ws.fallback(
            Path::new(files[0].0),
            Position { line: 1, utf16: 14 },
            || false,
        );
        assert_eq!(target.is_some(), second == "Other");
    }
}

#[test]
fn ts_solution_keeps_referenced_settings_separate() {
    let (_repo, rev) = fixture(&[
        (
            "web/tsconfig.json",
            r#"{"files":[],"references":[{"path":"./tsconfig.app.json"}]}"#,
        ),
        (
            "web/tsconfig.app.json",
            r#"{"extends":"./base.json","include":["src"],"compilerOptions":{"plugins":[{"name":"unsafe"}]}}"#,
        ),
        (
            "web/base.json",
            r#"{"compilerOptions":{"paths":{"@src/*":["src/*"]}}}"#,
        ),
        ("web/src/index.ts", "export const value = 1"),
    ]);
    let ws = test_workspace(&rev, "web/src/index.ts");
    let read = |path: &str| {
        serde_json::from_str::<serde_json::Value>(
            &fs::read_to_string(ws.path().join(path)).unwrap(),
        )
        .unwrap()
    };
    let root = read("tsconfig.json");
    let child = read(root["references"][0]["path"].as_str().unwrap());
    assert!(root["compilerOptions"]["paths"]["@src/*"].is_null());
    assert_eq!(child["compilerOptions"]["paths"]["@src/*"][0], "./src/*");
    assert!(child["compilerOptions"]["plugins"].is_null());
    assert_eq!(child["include"][0], "./src");
}

#[test]
fn diagnostics_cancel_and_yield_to_interactive_requests() {
    let data = tempfile::tempdir().unwrap();
    let tools = mock_server(data.path());
    let (_dir, revision) = fixture(&[
        (
            "main.ts",
            "/** @deprecated */\nconst legacy = 1;\nuse(legacy)",
        ),
        ("slow.ts", "slow"),
    ]);
    let mut sessions = ServerRegistry::default();
    let log = data.path().join("mock-server.log");
    let slow = sessions.deprecated(&tools, symbol(&revision, "slow.ts", 0, 0).document);
    wait_for(&log, "textDocument/diagnostic");
    let item = symbol(&revision, "main.ts", 2, 5);
    let hover = sessions
        .hover(&tools, item.clone())
        .recv_blocking()
        .unwrap()
        .unwrap();
    assert!(!hover.is_empty());
    drop(slow);
    wait_for(&log, "$/cancelRequest");
    let found = sessions
        .deprecated(&tools, item.document)
        .recv_blocking()
        .unwrap()
        .unwrap();
    assert_eq!(
        found.as_ref(),
        &[Position { line: 2, utf16: 4 }..Position { line: 2, utf16: 10 }]
    );
}

#[test]
#[ignore = "requires tsgo or a local tsgo archive"]
fn real_typescript_deprecation_imports_and_shadowing() {
    let data = tempfile::tempdir().unwrap();
    let packages = std::env::var_os("DIFFUSE_TEST_LSP_PACKAGES").map(PathBuf::from);
    let tools = test_tools(Adapter::TypeScript, &data, packages.as_ref());
    let code = "import {legacy as alias} from './api';\nconsole.log(alias);\nfunction f(alias: string) { return alias; }";
    let (_dir, revision) = fixture(&[
        ("api.ts", "/** @deprecated */\nexport const legacy = 123;"),
        ("main.ts", code),
        ("tsconfig.json", "{}"),
    ]);
    let mut sessions = ServerRegistry::default();
    let found = sessions
        .deprecated(&tools, symbol(&revision, "main.ts", 0, 0).document)
        .recv_blocking()
        .unwrap()
        .unwrap();
    let marks = crate::syntax::deprecated::references(
        code,
        &tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        &found,
    );
    assert_eq!(
        marks
            .line(0)
            .iter()
            .map(|m| m.bytes.clone())
            .collect::<Vec<_>>(),
        [8..14, 18..23],
        "{found:?}"
    );
    assert_eq!(marks.line(1)[0].bytes, 12..17);
    assert!(marks.line(2).is_empty());
}

#[test]
fn references_do_not_share_hover_or_include_other_documents() {
    let data = tempfile::tempdir().unwrap();
    let tools = mock_server(data.path());
    let log = data.path().join("mock-server.log");
    let (_dir, rev) = fixture(&[("main.ts", "answer;\nanswer;\nother;\nslow;")]);
    let mut sessions = ServerRegistry::default();
    let item = symbol(&rev, "main.ts", 0, 1);
    let hover = sessions.hover(&tools, item.clone());
    let refs = sessions.references(&tools, item);
    assert!(!hover.recv_blocking().unwrap().unwrap().is_empty());
    let reply = refs.recv_blocking().unwrap().unwrap();
    assert_eq!(
        reply
            .ranges
            .iter()
            .map(|r| r.start.line)
            .collect::<Vec<_>>(),
        [1, 0, 0]
    );
    let slow = symbol(&rev, "main.ts", 3, 0);
    let pending = sessions.references(&tools, slow.clone());
    let hovering = sessions.hover(&tools, slow);
    let until = Instant::now() + Duration::from_secs(4);
    loop {
        let requests = fs::read_to_string(&log).unwrap();
        if requests.matches("textDocument/references").count() == 2
            && requests.matches("textDocument/hover").count() == 2
        {
            break;
        }
        assert!(Instant::now() < until, "{requests}");
        thread::sleep(Duration::from_millis(2));
    }
    drop(pending);
    wait_for(&log, "$/cancelRequest");
    assert!(hovering.is_empty());
}

#[test]
#[ignore = "requires tsgo or a local tsgo archive"]
fn real_typescript_references_exclude_shadowed_variables() {
    let data = tempfile::tempdir().unwrap();
    let packages = std::env::var_os("DIFFUSE_TEST_LSP_PACKAGES").map(PathBuf::from);
    let tools = test_tools(Adapter::TypeScript, &data, packages.as_ref());
    let code = "export const answer = 42;\nconsole.log('🦀', answer);\nfunction f(answer: string) { return answer; }\n// answer\n";
    let modules: Vec<_> = (0..300)
        .map(|n| {
            (
                format!("file{n}.ts"),
                format!(
                    "import {{answer}} from './main';\n{}",
                    "console.log(answer);\n".repeat(100)
                ),
            )
        })
        .collect();
    let mut files = vec![("main.ts", code), ("tsconfig.json", "{}")];
    files.extend(
        modules
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str())),
    );
    let (_dir, rev) = fixture(&files);
    let mut sessions = ServerRegistry::default();
    let item = symbol(&rev, "main.ts", 0, 14);
    sessions
        .warm(&tools, item.document.clone())
        .recv_blocking()
        .unwrap()
        .unwrap();
    for i in 0..7 {
        let now = Instant::now();
        let delay = if i % 2 == 0 {
            Duration::ZERO
        } else {
            Duration::from_millis(75)
        };
        thread::sleep(delay);
        let reply = sessions
            .references(&tools, item.clone())
            .recv_blocking()
            .unwrap()
            .unwrap();
        eprintln!(
            "references {i} including {delay:?} delay: {:?}",
            now.elapsed()
        );
        let mut rows: Vec<_> = reply.ranges.iter().map(|r| r.start.line).collect();
        rows.sort_unstable();
        assert_eq!(rows, [0, 1]);
    }
}

//! Exercise the shipped launcher and executable without a checkout or running viewer.
use serde_json::Value;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::Command,
};

const BINARY: &str = env!("CARGO_BIN_EXE_ziff");

fn run(command: &Path, home: &Path, args: &[&str]) -> String {
    let result = Command::new(command)
        .args(args)
        .current_dir(home)
        .env("HOME", home)
        .output()
        .unwrap();
    assert!(result.status.success(), "{args:?}: {result:?}");
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn installed_launcher_discovers_commands_after_the_bundle_changes() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let macos = home.join("Applications/Ziff.app/Contents/MacOS");
    fs::create_dir_all(&macos).unwrap();
    let executable = macos.join("Ziff");
    fs::write(&executable, "#!/bin/sh\nprintf 'old build\\n'\n").unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
    let launcher = home.join("ziff");
    fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/ziff"),
        &launcher,
    )
    .unwrap();
    let ziff = |args: &[&str]| run(&launcher, home, args);

    assert_eq!(ziff(&["--version"]), "old build\n");
    fs::remove_file(&executable).unwrap();
    symlink(BINARY, executable).unwrap();

    let help = ziff(&["--help"]);
    assert!(help.contains("ziff actions --json"));
    assert_eq!(help, run(Path::new(BINARY), home, &["-h"]));
    let version = ziff(&["--version"]);
    assert!(version.contains(env!("CARGO_PKG_VERSION")));
    assert!(version.contains("standard"));
    let catalog: Value = serde_json::from_str(&ziff(&["actions", "--json"])).unwrap();
    let build: Value = serde_json::from_str(&ziff(&["--json", "-V"])).unwrap();
    for field in ["edition", "cli_version", "version"] {
        assert_eq!(build[field], catalog[field]);
    }
    assert_eq!(build["cli_version"], env!("CARGO_PKG_VERSION"));
    for action in catalog["actions"].as_array().unwrap() {
        let example = action["example"].as_str().unwrap();
        assert!(help.contains(example), "{example}");
        assert!(action["requires"].is_string());
        assert!(action["result_schema"].is_object());
        assert_eq!(action["starts_viewer"], action["name"] == "compare");
    }
    assert_eq!(
        catalog["error_schema"]["properties"]["error"]["required"],
        serde_json::json!(["code", "message"])
    );
    assert!(!home.join("Library").exists());
}

#[test]
fn scoped_help_accepts_both_spellings_and_reports_unknown_topics_locally() {
    let temp = tempfile::tempdir().unwrap();
    let ziff = |args: &[&str]| run(Path::new(BINARY), temp.path(), args);
    let note = ziff(&["note", "add", "--help"]);
    assert_eq!(note, ziff(&["-C", ".", "help", "note", "add"]));
    assert_eq!(note, ziff(&["note", "add", "--review", "demo", "-h"]));
    assert!(note.contains("--columns"));
    assert!(!note.contains("--if-version"));
    let group = ziff(&["group", "-h"]);
    assert!(group.contains("group list") && group.contains("group apply"));
    assert!(ziff(&["actions", "--help"]).contains("schemas"));
    let catalog: Value = serde_json::from_str(&ziff(&["compare", "--help", "--json"])).unwrap();
    assert_eq!(catalog["actions"].as_array().unwrap().len(), 1);
    let schema = &catalog["actions"][0]["result_schema"]["properties"];
    assert_eq!(schema["status"]["const"], "ready");
    assert_eq!(schema["source"]["properties"]["commit"]["type"], "string");
    let bad = Command::new(BINARY)
        .args(["help", "missing", "--json"])
        .current_dir(temp.path())
        .output()
        .unwrap();
    assert!(!bad.status.success());
    let error: Value = serde_json::from_slice(&bad.stdout).unwrap();
    assert!(
        error["error"]["message"]
            .as_str()
            .unwrap()
            .contains("missing")
    );
}

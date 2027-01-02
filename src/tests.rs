mod automatic;
mod automation;
mod color_picker;
mod context;
mod files;
mod groups;
mod hover_styles;
mod integration;
mod interactions;
mod keyboard;
mod notes;
mod panels;
mod performance;
mod recovery;
mod resume;
mod source;
mod stale;
mod svg;
mod typography;
mod worktree;
use super::{
    git::{self, Kind},
    snapshot::OpenMode,
    store::*,
    theme::{ColorChoice, ColorSetting, InterfaceColors, Palette, THEMES},
};
use gpui::Focusable;
use std::{fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{:?}: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}
fn revision_id(root: &Path, name: &str) -> String {
    String::from_utf8(git::git(root, &["rev-parse", "--verify", name]).unwrap())
        .unwrap()
        .trim()
        .to_owned()
}

fn commit(root: &Path, message: &str) {
    run(root, &["add", "--all"]);
    run(root, &["commit", "--quiet", "-m", message]);
}
fn repository() -> tempfile::TempDir {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    run(root, &["init", "-qb", "main"]);
    run(root, &["config", "user.name", "Reviewer"]);
    run(root, &["config", "user.email", "review@example.invalid"]);
    run(root, &["config", "commit.gpgsign", "false"]);
    repo
}

fn open_view<'a>(
    repo: &impl AsRef<Path>,
    cx: &'a mut gpui::TestAppContext,
) -> (
    tempfile::TempDir,
    gpui::Entity<crate::viewer::Viewer>,
    &'a mut gpui::VisualTestContext,
) {
    open_with(repo, None, cx)
}

fn open_with<'a>(
    repo: &impl AsRef<Path>,
    integration: Option<crate::integration::Integration>,
    cx: &'a mut gpui::TestAppContext,
) -> (
    tempfile::TempDir,
    gpui::Entity<crate::viewer::Viewer>,
    &'a mut gpui::VisualTestContext,
) {
    let data = tempfile::tempdir().unwrap();
    State::for_repo(repo.as_ref()).save(data.path()).unwrap();
    let (view, cx) = open_profile(data.path(), integration, cx);
    (data, view, cx)
}

fn open_profile<'a>(
    data: &Path,
    integration: Option<crate::integration::Integration>,
    cx: &'a mut gpui::TestAppContext,
) -> (
    gpui::Entity<crate::viewer::Viewer>,
    &'a mut gpui::VisualTestContext,
) {
    use crate::viewer::Viewer;
    use gpui::{prelude::*, px, size};
    cx.update(|cx| {
        crate::fonts::register(cx).unwrap();
        gpui_component::init(cx);
        crate::bind_review_keys(cx);
    });
    let mut view = None;
    let (_, cx) = cx.add_window_view(|w, cx| {
        let v = cx.new(|cx| {
            Viewer::for_checkout(
                crate::viewer::Startup::temporary(data.into(), integration),
                w,
                cx,
            )
        });
        v.read(cx).state.shortcuts.clone().install(cx);
        view = Some(v.clone());
        gpui_component::Root::new(v, w, cx)
    });
    let view = view.unwrap();
    cx.simulate_resize(size(px(1220.), px(900.)));
    cx.run_until_parked();
    (view, cx)
}

#[test]
fn branch_picker_keeps_local_and_remote_groups_in_recency_order() {
    use crate::navigation::FilePicker;
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    run(root, &["init", "-qb", "topic"]);
    run(root, &["config", "user.name", "Reviewer"]);
    run(root, &["config", "user.email", "review@example.invalid"]);
    run(root, &["config", "commit.gpgsign", "false"]);
    let commit_at = |date: &str| {
        assert!(
            Command::new("git")
                .current_dir(root)
                .args(["commit", "-q", "--allow-empty", "-m", "update"])
                .env("GIT_COMMITTER_DATE", date)
                .env("GIT_AUTHOR_DATE", "2020-01-01T00:00:00Z")
                .status()
                .unwrap()
                .success()
        );
    };
    commit_at("2024-01-01T00:00:00Z");
    run(root, &["branch", "topic-a"]);
    run(
        root,
        &["update-ref", "refs/remotes/origin/old-topic", "HEAD"],
    );
    run(root, &["switch", "-qc", "topic-z"]);
    commit_at("2024-02-01T00:00:00Z");
    run(root, &["update-ref", "refs/remotes/origin/topic", "HEAD"]);
    run(
        root,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/topic",
        ],
    );

    let mut picker = FilePicker::new(None);
    let mut review = git::compare(root, "topic", "topic-z").unwrap();
    let names = |picker: &FilePicker, r: &git::Review| {
        picker
            .results
            .iter()
            .map(|&i| r.refs[i].name.clone())
            .collect::<Vec<_>>()
    };
    picker.branches = review.refs.clone();
    picker.search_branches("");
    let initial = names(&picker, &review);
    assert_eq!(
        initial,
        [
            "topic-z",
            "topic",
            "topic-a",
            "origin/topic",
            "origin/old-topic"
        ]
    );
    picker.search_branches("topic");
    let filtered = names(&picker, &review);
    assert_eq!(filtered, initial);
    let rank = |name| filtered.iter().position(|s| s == name).unwrap();
    assert!(rank("topic-z") < rank("topic-a"));
    picker.search_branches("  ");
    assert_eq!(names(&picker, &review), initial);
    run(root, &["switch", "-q", "topic-a"]);
    commit_at("2024-03-01T00:00:00Z");
    review = git::compare(root, "topic", "topic-z").unwrap();
    picker.branches = review.refs.clone();
    picker.search_branches("");
    assert_eq!(names(&picker, &review)[0], "topic-a");
}

#[test]
fn merge_base_stats_layout_notes_and_refresh() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    run(root, &["init", "-q", "-b", "main"]);
    run(root, &["config", "user.name", "Reviewer"]);
    run(root, &["config", "user.email", "review@example.invalid"]);
    run(root, &["config", "commit.gpgsign", "false"]);
    fs::write(root.join("old name.ts"), "const stable = 1;\n").unwrap();
    fs::write(root.join("delete.ts"), "previous\n").unwrap();
    fs::write(root.join("edit.ts"), "const a = 0;\nconst b = 0;\n").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    fs::rename(root.join("old name.ts"), root.join("new name.tsx")).unwrap();
    fs::remove_file(root.join("delete.ts")).unwrap();
    fs::write(root.join("bin"), [0, 0, 1, 2]).unwrap();
    fs::write(root.join("a\tb\nc"), "text").unwrap();
    fs::write(root.join("edit.ts"), "const a = 'é';\nconst b = 2;\n").unwrap();
    commit(root, "change");
    run(root, &["switch", "-q", "main"]);
    fs::write(root.join("target-only"), "target\n").unwrap();
    commit(root, "diverge");
    let r = git::compare(root, "feature", "main").unwrap();
    let mut total = Totals::default();
    for file in &r.files {
        total.record(file.counts(true));
    }
    assert_eq!((total.files, total.added, total.removed), (5, 3, 3));
    let deleted = r.files.iter().find(|f| f.status == 'D').unwrap();
    assert_eq!(crate::file_icons::artwork(deleted, true), "typescript.svg");
    let renamed = r.files.iter().find(|f| f.status == 'R').unwrap();
    assert_eq!(crate::file_icons::artwork(renamed, true), "reactts.svg");
    assert!(crate::editor::EditorTarget::from_review(&r, deleted, 1).is_none());
    let location = crate::editor::EditorTarget::from_review(&r, renamed, 1).unwrap();
    assert_eq!(
        location.destination().unwrap_err().to_string(),
        "Couldn’t open new name.tsx. No local copy was found."
    );
    run(root, &["switch", "-q", "feature"]);
    assert_eq!(location.resolve().unwrap(), r.root.join("new name.tsx"));
    assert!(
        location
            .location()
            .unwrap()
            .to_string_lossy()
            .ends_with("new name.tsx:1")
    );
    assert!(
        r.files
            .iter()
            .any(|f| f.status == 'R' && f.before.ends_with("old name.ts"))
    );
    assert!(r.files.iter().any(|f| f.binary));
    assert!(r.files.iter().any(|f| f.path.ends_with("a\tb\nc")));
    let (fi, f) = r
        .files
        .iter()
        .enumerate()
        .find(|(_, f)| f.name() == "edit.ts")
        .unwrap();
    let start = f.lines.iter().position(|l| l.kind == Kind::Add).unwrap();
    assert!(!f.lines[start].tokens.is_empty());
    assert!(
        f.paired
            .iter()
            .any(|&(a, b)| a.is_some_and(|i| f.lines[i].kind == Kind::Delete) && b == Some(start))
    );
    let a = Pos {
        file: fi,
        side: Side::Source,
        line: start,
        byte: 6,
    };
    let b = Pos {
        line: start + 1,
        byte: 7,
        ..a
    };
    let mut note = Note::from_range(&r, b, a).unwrap();
    note.comment = "Use a named constant.".into();
    assert_eq!(note.excerpt, "a = 'é';\nconst b");
    assert!(
        note.format(&r, note.locate(&r))
            .contains("File: edit.ts:1-2\nReviewer note: Use a named constant.")
    );
    run(root, &["switch", "-q", "feature"]);
    fs::write(
        root.join("edit.ts"),
        "// shifted\nconst a = 'é';\nconst b = 2;\n",
    )
    .unwrap();
    commit(root, "shift");
    let updated = git::compare(root, "feature", "main").unwrap();
    assert!(
        note.format(&updated, note.locate(&updated))
            .contains("edit.ts:2-3")
    );
    fs::write(root.join("edit.ts"), "const a = 'x';\n").unwrap();
    commit(root, "replace");
    let updated = git::compare(root, "feature", "main").unwrap();
    assert!(note.locate(&updated).is_none());
    let current = crate::editor::EditorTarget::from_note(&updated, &note, None).unwrap();
    assert_eq!(current.line, 1);
    assert_eq!(
        fs::read_to_string(current.resolve().unwrap()).unwrap(),
        "const a = 'x';\n"
    );
    assert_eq!(
        note.format(&updated, None),
        "File: edit.ts:1-2\nReviewer note: Use a named constant."
    );
    assert!(git::compare(root, "main", "main").unwrap().pins.automatic());

    let line = f.lines.iter().position(|line| line.old == Some(1)).unwrap();
    let start = Pos {
        file: fi,
        side: Side::Base,
        line,
        byte: 0,
    };
    let mut base_note = Note::from_range(&r, start, Pos { byte: 5, ..start }).unwrap();
    base_note.comment = "Review the declaration.".into();
    let expected = |line, base: &str| {
        format!(
            "File: edit.ts:{line}\nBase: main (merge base {base})\nReviewer note: Review the declaration."
        )
    };
    assert_eq!(
        base_note.format(&r, base_note.locate(&r)),
        expected(1, &r.base)
    );

    run(root, &["switch", "-q", "main"]);
    fs::write(
        root.join("edit.ts"),
        "// header\nconst a = 0;\nconst b = 0;\n",
    )
    .unwrap();
    commit(root, "shift base");
    run(root, &["switch", "-q", "feature"]);
    run(root, &["merge", "--no-edit", "-s", "ours", "main"]);
    let refreshed = git::compare(root, "feature", "main").unwrap();
    assert_ne!(r.base, refreshed.base);
    let relocated = base_note.locate(&refreshed).expect("base note reanchored");
    assert_eq!(
        crate::editor::EditorTarget::from_note(&refreshed, &base_note, Some(relocated))
            .unwrap()
            .line,
        1
    );
    assert_eq!(
        base_note.format(&refreshed, Some(relocated)),
        expected(2, &refreshed.base)
    );
    assert_eq!(base_note.format(&refreshed, None), expected(1, &r.base));
}
#[test]
fn worktrees_resolve_live_historical_and_unmatched_files() {
    use crate::editor::EditorTarget;
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().canonicalize().unwrap();
    let root = dir.join("primary");
    fs::create_dir(&root).unwrap();
    let linked = dir.join("feature worktree\nwith newline");
    let detached = dir.join("historical");
    use crate::editor::Destination::ConfirmLocal;
    run(&root, &["init", "-q", "-b", "main"]);
    run(&root, &["config", "user.name", "Reviewer"]);
    run(&root, &["config", "user.email", "review@example.invalid"]);
    run(&root, &["config", "commit.gpgsign", "false"]);
    fs::write(root.join("old.ts"), "same on both sides\n").unwrap();
    fs::write(root.join("remove.ts"), "retired\n").unwrap();
    fs::write(root.join("unchanged.ts"), "first\nsecond\n").unwrap();
    fs::write(root.join("edit.ts"), "base\n").unwrap();
    commit(&root, "base");
    run(&root, &["switch", "-qc", "feature"]);
    fs::rename(root.join("old.ts"), root.join("new.ts")).unwrap();
    fs::remove_file(root.join("remove.ts")).unwrap();
    fs::write(root.join("edit.ts"), "feature\n").unwrap();
    commit(&root, "feature edits");
    run(&root, &["switch", "-q", "main"]);
    fs::write(root.join("edit.ts"), "unrelated target edit\n").unwrap();
    commit(&root, "target diverges");
    let r = git::compare(&root, "feature", "main").unwrap();
    let target = |review: &git::Review, name: &str| {
        EditorTarget::from_review(
            review,
            review.files.iter().find(|f| f.name() == name).unwrap(),
            7,
        )
    };
    assert!(r.source_worktree.is_none());
    let tip = target(&r, "edit.ts").unwrap();
    assert_eq!(
        tip.destination().unwrap(),
        ConfirmLocal(root.join("edit.ts"))
    );
    assert!(target(&r, "new.ts").unwrap().destination().is_err());
    run(
        &root,
        &["worktree", "add", "-q", linked.to_str().unwrap(), "feature"],
    );
    fs::write(linked.join("edit.ts"), "local unsaved work\n").unwrap();
    assert_eq!(
        tip.location().unwrap(),
        format!("{}:7", linked.join("edit.ts").display()).as_str()
    );
    assert_eq!(
        target(&r, "new.ts").unwrap().resolve().unwrap(),
        linked.join("new.ts")
    );
    assert!(target(&r, "remove.ts").is_none());
    run(&root, &["remote", "add", "origin", root.to_str().unwrap()]);
    run(&root, &["update-ref", "refs/remotes/origin/topic", &r.head]);
    run(
        &root,
        &["branch", "--set-upstream-to=origin/topic", "feature"],
    );
    let remote = git::compare(&root, "origin/topic", "main").unwrap();
    assert_eq!(remote.source_worktree.as_ref(), Some(&linked));
    assert!(
        git::compare(&root, "main", "feature")
            .unwrap()
            .source_worktree
            .is_none()
    );
    assert_eq!(
        target(&remote, "edit.ts").unwrap().resolve().unwrap(),
        linked.join("edit.ts")
    );

    let pinned = git::compare_revisions(
        &root,
        "feature",
        "main",
        git::RevisionPins {
            source: Some(r.head.clone()),
            target: Some(r.base.clone()),
        },
    )
    .unwrap();
    assert_eq!(pinned.source_worktree.as_ref(), Some(&linked));
    let past = target(&pinned, "edit.ts").unwrap();
    assert_eq!(
        past.destination().unwrap(),
        ConfirmLocal(linked.join("edit.ts"))
    );
    run(
        &root,
        &[
            "worktree",
            "add",
            "--detach",
            "-q",
            detached.to_str().unwrap(),
            &r.base,
        ],
    );
    let historical_source = git::compare_revisions(
        &root,
        "feature",
        "main",
        git::RevisionPins {
            source: Some(r.base.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(historical_source.source_worktree.as_ref(), Some(&detached));
    let pinned_file = EditorTarget::source_file(&historical_source, Path::new("edit.ts"), 1);
    assert_eq!(pinned_file.resolve().unwrap(), detached.join("edit.ts"));
    fs::write(detached.join("edit.ts"), "local at detached revision").unwrap();
    assert_eq!(
        pinned_file.destination().unwrap(),
        ConfirmLocal(detached.join("edit.ts"))
    );
    fs::write(detached.join("edit.ts"), "base\n").unwrap();
    run(
        &root,
        &["worktree", "remove", "--force", linked.to_str().unwrap()],
    );
    let moved = dir.join("linked worktree moved");
    run(
        &root,
        &["worktree", "add", "-q", linked.to_str().unwrap(), "feature"],
    );
    run(
        &root,
        &[
            "worktree",
            "move",
            linked.to_str().unwrap(),
            moved.to_str().unwrap(),
        ],
    );
    let launcher = dir.join("editor-stub");
    fs::write(
        &launcher,
        "#!/bin/sh\nprintf '%s\\0' \"$@\" > \"$0.args\"\n",
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
    let unchanged = EditorTarget::source_file(&r, Path::new("unchanged.ts"), 2);
    for (open, path, line) in [
        (&tip, moved.join("edit.ts"), 7),
        (&unchanged, moved.join("unchanged.ts"), 2),
        (&pinned_file, detached.join("edit.ts"), 1),
    ] {
        crate::editor::launch(&launcher, open).unwrap();
        let received = fs::read(dir.join("editor-stub.args")).unwrap();
        let expected = format!("--reuse-window\0--goto\0{}:{line}\0", path.display());
        assert_eq!(received, expected.as_bytes());
    }
    run(&root, &["worktree", "remove", moved.to_str().unwrap()]);
    assert_eq!(
        past.destination().unwrap(),
        ConfirmLocal(root.join("edit.ts"))
    );
    assert!(target(&pinned, "new.ts").unwrap().destination().is_err());
}

#[test]
fn history_preserves_committer_time_and_recomputes_age() {
    use crate::commit_time::{exact, relative_time};
    let repo = repository();
    assert!(
        Command::new("git")
            .current_dir(repo.path())
            .env("GIT_AUTHOR_DATE", "2025-10-11T09:30:00-03:00")
            .env("GIT_COMMITTER_DATE", "2026-12-21T21:43:00+05:30")
            .args(["commit", "--allow-empty", "-qm", "Rebased changes"])
            .status()
            .unwrap()
            .success()
    );
    let commit = crate::history::read_commit(repo.path(), "HEAD").unwrap();
    assert_eq!(exact(commit.committed), "21 Dec 2026 at 9:43 PM");
    assert_eq!(commit.committed.offset().local_minus_utc(), 5 * 3600 + 1800);
    let stamp = commit.committed.timestamp();
    assert_eq!(relative_time(stamp, stamp + 15), "just now");
    assert_eq!(relative_time(stamp, stamp + 2 * 86400), "2 days ago");
}

#[test]
fn full_history_stats_and_exact_revisions() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    run(root, &["init", "-q", "-b", "main"]);
    run(root, &["config", "user.name", "Reviewer"]);
    run(root, &["config", "user.email", "review@example.invalid"]);
    run(root, &["config", "commit.gpgsign", "false"]);
    fs::write(root.join("base.txt"), "1\n2\n").unwrap();
    fs::write(root.join("binary"), [0u8, 4, 2]).unwrap();
    commit(root, "root");
    run(root, &["switch", "-qc", "topic"]);
    fs::write(root.join("topic"), "topic\n").unwrap();
    commit(root, "nested branch");
    run(root, &["switch", "-q", "main"]);
    fs::rename(root.join("base.txt"), root.join("base renamed.txt")).unwrap();
    commit(root, "rename only");
    run(root, &["merge", "--no-ff", "-qm", "merge subject", "topic"]);
    let baseline = git::compare(root, "main", "main").unwrap().default_branch;
    let commits = crate::history::branch_history(root, "main", baseline.as_ref())
        .unwrap()
        .commits;
    let merged = crate::history::branch_history(root, "topic", baseline.as_ref()).unwrap();
    assert!(merged.commits.is_empty() && merged.notice.is_some());
    assert_eq!(merged.tip.subject, "nested branch");
    assert_eq!(commits.len(), 4);
    assert_eq!(commits[0].subject, "merge subject");
    for c in &commits {
        assert_eq!(c.author, "Reviewer");
        let added = match c.subject.as_str() {
            "root" => 2,
            "rename only" => 0,
            "merge subject" | "nested branch" => 1,
            other => panic!("{other}"),
        };
        assert_eq!(crate::history::line_counts(root, c).unwrap(), (added, 0));
    }
    let root_sha = &commits.iter().find(|c| c.subject == "root").unwrap().sha;
    run(root, &["switch", "-qc", "other", root_sha]);
    fs::write(root.join("separate"), "target only\n").unwrap();
    commit(root, "target diverged");
    run(root, &["update-ref", "refs/remotes/origin/trunk", "main"]);
    run(
        root,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/trunk",
        ],
    );
    run(root, &["branch", "trunk", "main"]);
    let branch = git::compare(root, "main", "other").unwrap();
    let default = branch.default_branch.as_ref().unwrap();
    assert!(default.includes("trunk") && default.includes("origin/trunk"));
    assert!(!default.includes("other"));
    let scoped = crate::history::branch_history(root, "other", Some(default)).unwrap();
    assert_eq!(scoped.commits.len(), 1);
    assert_eq!(scoped.commits[0].subject, "target diverged");
    let unknown = crate::history::branch_history(root, "other", None).unwrap();
    assert!(unknown.commits.is_empty() && unknown.notice.is_some());
    assert_eq!(unknown.tip.sha, scoped.tip.sha);
    assert!(!branch.files.iter().any(|f| f.name() == "separate"));
    let exact = git::compare_revisions(
        root,
        "main",
        "other",
        git::RevisionPins {
            source: Some(commits[0].sha.clone()),
            target: None,
        },
    )
    .unwrap();
    assert!(
        exact
            .files
            .iter()
            .any(|f| f.name() == "separate" && f.status == 'D')
    );
    let fi = exact
        .files
        .iter()
        .position(|f| f.name() == "separate")
        .unwrap();
    let pos = Pos {
        file: fi,
        line: exact.files[fi]
            .lines
            .iter()
            .position(|l| l.old == Some(1))
            .unwrap(),
        byte: 0,
        side: Side::Base,
    };
    let note = Note::from_range(&exact, pos, Pos { byte: 2, ..pos }).unwrap();
    assert!(
        note.format(&exact, note.locate(&exact))
            .contains(&format!("Base: other (target commit {})", exact.base))
    );
    assert!(
        note.format(&branch, None)
            .contains(&format!("target commit {}", exact.base))
    );
    let pinned_target = git::compare_revisions(
        root,
        "main",
        "other",
        git::RevisionPins {
            source: None,
            target: Some(root_sha.clone()),
        },
    )
    .unwrap();
    assert_eq!(pinned_target.base, *root_sha);
    assert_eq!(pinned_target.head, commits[0].sha);
}
#[test]
fn layout_default_and_saved_choices() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let fresh = State::load(path).unwrap();
    assert!(fresh.split && fresh.show_folder_line_counts);
    assert!(!fresh.always_open_definitions_in_file_view);
    assert!(!fresh.cycle_recent_tabs);
    fs::write(path.join("review.json"), r#"{"theme":"Monokai"}"#).unwrap();
    let mut state = State::load(path).unwrap();
    assert!(state.split && state.show_folder_line_counts);
    assert!(!state.always_open_definitions_in_file_view);
    assert!(!state.cycle_recent_tabs);
    for split in [false, true] {
        state.split = split;
        state.save(path).unwrap();
        assert_eq!(State::load(path).unwrap().split, split);
    }
}

#[test]
fn background_migrates_once_from_the_saved_accent() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        State::load(dir.path()).unwrap().interface_colors,
        InterfaceColors::default()
    );
    for choice in ColorChoice::PRESETS
        .into_iter()
        .chain([ColorChoice::Custom(0x773abc)])
    {
        let legacy = serde_json::json!({"accent": choice, "theme": "Solarized Light"});
        fs::write(dir.path().join("review.json"), legacy.to_string()).unwrap();
        let mut saved = State::load(dir.path()).unwrap();
        assert_eq!(
            saved.interface_colors,
            InterfaceColors {
                accent: choice,
                background: choice
            }
        );
        saved.interface_colors.accent = ColorChoice::Blue;
        saved.save(dir.path()).unwrap();
        let reopened = State::load(dir.path()).unwrap();
        assert_eq!(
            reopened.interface_colors,
            InterfaceColors {
                accent: ColorChoice::Blue,
                background: choice
            }
        );
        assert_eq!(reopened.theme, "Solarized Light");
    }
}

#[test]
fn nested_filters_braces_and_cleared_preferences() {
    let mut state: State = serde_json::from_str("{}").unwrap();
    assert!(!state.show_line_signs);
    assert_eq!(state.interface_colors.accent, ColorChoice::Theme);
    assert_eq!(
        state.interface_font,
        crate::fonts::InterfaceFont::GoogleSans
    );
    let old: State = serde_json::from_value(
        serde_json::json!({"exclude":"*.json,*.har,*.map,*.log,*.spec.ts,*.md"}),
    )
    .unwrap();
    assert_eq!(old.exclude, "*.json,*.har,*.map,*.log,*.spec.ts,*.md");
    assert!(state.exclude.is_empty());
    let filter = Filter::new(&state).unwrap();
    assert!(filter.accepts(Path::new("nested/foo.json")));
    for path in [
        "foo.spec.ts",
        "ui/a.test.tsx",
        ".agents/skills/foo/SKILL.md",
        "common/config/pnpm-lock.yaml",
        "a/.gitignore",
    ] {
        assert!(!filter.accepts(Path::new(path)), "{path}")
    }
    state.exclude.clear();
    state.presets = [false; 5];
    state.include = "src/{one,two}/**,*.tsx".into();
    state.exclude = "**/vendor/**".into();
    let filter = Filter::new(&state).unwrap();
    for path in ["src/one/a.ts", "src/two/b.md", "ui/f.tsx"] {
        assert!(filter.accepts(Path::new(path)), "{path}")
    }
    assert!(!filter.accepts(Path::new("src/two/vendor/x.ts")));
    assert!(!filter.accepts(Path::new("src/other/c.ts")));
    state.exclude.clear();
    let saved = serde_json::to_string(&state).unwrap();
    let restored: State = serde_json::from_str(&saved).unwrap();
    assert!(restored.exclude.is_empty());
    state.include = "{dangling".into();
    assert!(Filter::new(&state).is_err());
}

#[test]
fn folder_line_counts_follow_review_filters_and_note_reveals() {
    use crate::navigation::{Entry, FileTree};
    let changed = |path: &str, added, removed| git::File {
        versions: String::new(),
        path: path.into(),
        before: path.into(),
        status: 'M',
        added,
        removed,
        binary: false,
        lines: vec![],
        max_line_number: 0,
        gaps: vec![],
        compact: None,
        paired: vec![],
    };
    let files = [
        git::File {
            status: 'R',
            before: "legacy/page.ts".into(),
            ..changed("src/nested/api/page.ts", 5, 2)
        },
        git::File {
            status: 'D',
            ..changed("src/nested/api/retired.ts", 0, 7)
        },
        git::File {
            binary: true,
            ..changed("src/image.bin", 0, 0)
        },
        changed("src/local.ts", 3, 1),
        changed("src/hidden.spec.ts", 109, 8),
    ];
    let folders = |tree: &FileTree| {
        tree.rows()
            .iter()
            .filter_map(|row| match &row.entry {
                Entry::Directory { path, counts, .. } => {
                    Some((path.display().to_string(), counts.added, counts.removed))
                }
                Entry::File(_) => None,
            })
            .collect::<Vec<_>>()
    };
    let shown = [0, 1, 2, 3];
    let mut tree = FileTree::default();
    tree.update(&files, &shown, Some(4));
    assert_eq!(
        folders(&tree),
        [("src".into(), 8, 10), ("src/nested/api".into(), 5, 9)]
    );
    tree.toggle(Path::new("src"));
    assert_eq!(tree.rows()[0].depth, 0);
    assert_eq!(folders(&tree), [("src".into(), 8, 10)]);
    tree.toggle(Path::new("src"));
    assert_eq!(tree.matching_count, 4);
    assert!(tree.matches().contains(&4));

    tree.update(&files, &[0], Some(3));
    assert_eq!(tree.matching_count, 1);
    assert_eq!(tree.matches(), [0, 3]);
    assert_eq!(
        folders(&tree),
        [("src".into(), 5, 2), ("src/nested/api".into(), 5, 2)]
    );
    tree.update(&files, &[0], Some(0));
    assert_eq!(folders(&tree), [("src/nested/api".into(), 5, 2)]);
    tree.update(&files, &[], Some(4));
    assert_eq!(folders(&tree), [("src".into(), 0, 0)]);
    tree.update(&files, &[2], None);
    assert_eq!(folders(&tree), [("src".into(), 0, 0)]);
}
#[test]
fn themes_have_distinct_code_colors() {
    for &theme in THEMES {
        let p = Palette::new(theme, false);
        assert_ne!(p.bg, p.text);
        assert_ne!(p.token(0), p.token(1));
    }
    let names = ["Monokai", "VS Code Dark+", "Material Ocean", "Ayu Dark"];
    let mut colors = std::collections::HashSet::new();
    for name in names {
        assert!(colors.insert(Palette::new(name, false).token(3)))
    }
}
#[gpui::test]
fn native_review_workflow(cx: &mut gpui::TestAppContext) {
    use crate::{
        navigation::{PickerKind, RefSide},
        viewer::{LoadTrigger, Viewer},
    };
    use gpui::{MouseButton, VisualTestContext, point, prelude::*, px};
    use gpui_component::Root;

    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    run(root, &["init", "-q", "-b", "main"]);
    run(root, &["config", "user.name", "Reviewer"]);
    run(root, &["config", "user.email", "review@example.invalid"]);
    run(root, &["config", "commit.gpgsign", "false"]);
    fs::write(
        root.join("z-retired.ts"),
        (0..80)
            .map(|n| format!("retired_{n}();\n"))
            .collect::<String>(),
    )
    .unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    fs::write(
        root.join("review.ts"),
        "const first = 1;\nconst second = 2;\n",
    )
    .unwrap();
    fs::remove_file(root.join("z-retired.ts")).unwrap();
    fs::write(
        root.join("zz-tail.ts"),
        (0..80)
            .map(|n| format!("export const new_{n} = {n};\n"))
            .collect::<String>(),
    )
    .unwrap();
    commit(root, "source");
    run(root, &["commit", "--allow-empty", "-qm", "branch tip"]);
    let transient = "review/removed-between-opening-the-picker-and-choosing-the-branch";
    run(root, &["branch", transient]);
    let unicode_branch = "比較/非常に長いブランチ名を表示するテスト/édition-λ";
    for branch in ["i", unicode_branch] {
        run(root, &["branch", branch, "main"]);
    }
    let published = format!("{}/{}", "長い名前".repeat(15), "abcdef".repeat(24));
    let remote_branch = format!("origin/{published}");
    run(root, &["branch", &published, "main"]);
    run(root, &["remote", "add", "origin", root.to_str().unwrap()]);
    run(
        root,
        &[
            "update-ref",
            &format!("refs/remotes/{remote_branch}"),
            "main",
        ],
    );
    run(
        root,
        &[
            "branch",
            "--set-upstream-to",
            &remote_branch,
            unicode_branch,
        ],
    );
    let data = tempfile::tempdir().unwrap();
    State::for_repo(root).save(data.path()).unwrap();
    cx.update(|cx| {
        crate::fonts::register(cx).unwrap();
        gpui_component::init(cx);
        crate::bind_review_keys(cx);
    });
    let mut view = None;
    let (_root, cx) = cx.add_window_view(|window, cx| {
        let v = cx.new(|cx| Viewer::new(data.path().to_owned(), window, cx));
        view = Some(v.clone());
        Root::new(v, window, cx)
    });
    let view = view.unwrap();
    cx.simulate_resize(gpui::size(px(1220.), px(800.)));
    cx.run_until_parked();
    let click = |cx: &mut VisualTestContext, name: &'static str| {
        let bounds = cx
            .debug_bounds(name)
            .unwrap_or_else(|| panic!("Missing control {name}"));
        cx.simulate_click(bounds.center(), Default::default());
        cx.run_until_parked()
    };
    assert_eq!(cx.update(|_, cx| view.read(cx).shown.len()), 3);
    let first_title = cx.debug_bounds("card-title-0").unwrap();
    assert_eq!(first_title.size.height, px(40.));
    assert_eq!(
        cx.debug_bounds("Files changed heading").unwrap().bottom(),
        first_title.bottom()
    );
    click(cx, "review-file-0");
    assert!(cx.update(|_, cx| view.read(cx).reviewed.contains(&0)));
    assert!(cx.update(|_, cx| !view.read(cx).collapsed.contains(&0)));
    click(cx, "Filters");
    finish_transition(cx, crate::motion::FILTER_DURATION);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.reviewed_slide.is_open());
        for (i, slide) in v.preset_slides.iter().enumerate() {
            assert_eq!(slide.is_open(), !v.state.presets[i]);
            assert!(!slide.moving_at(cx.background_executor().now()));
        }
    });
    for visible in [true, false] {
        click(cx, PRESETS[0].0);
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.preset_slides[0].is_open(), visible);
            assert_eq!(!v.state.presets[0], visible);
            assert_eq!(State::load(data.path()).unwrap().presets, v.state.presets);
        });
    }
    click(cx, "Reviewed files");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(!v.reviewed_slide.is_open());
        assert_eq!(v.shown, [1, 2]);
        assert_eq!(v.tree.matching_count, 2);
        assert!(!v.rows.iter().any(|row| row.file() == 0));
        assert!(
            State::load(data.path())
                .unwrap()
                .reviewed
                .matching(&v.review)
                .contains(&0)
        );
    });
    cx.simulate_keystrokes("cmd-p");
    cx.run_until_parked();
    assert!(!cx.update(|_, cx| view.read(cx).picker.as_ref().unwrap().results.contains(&0)));
    cx.simulate_keystrokes("escape");
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            let start = Pos {
                file: 0,
                side: Side::Source,
                line: 0,
                byte: 0,
            };
            v.state
                .notes
                .push(Note::from_range(&v.review, start, Pos { byte: 5, ..start }).unwrap());
            v.anchors();
            v.go_to_note(0, w, cx);
            assert!(v.rows.contains(&crate::viewer::Row::Header(0)));
            assert!(v.tree.matches().contains(&0));
            assert!(!v.shown.contains(&0));
            assert_eq!(v.tree.matching_count, 2);
            v.delete_note(0, cx);
        })
    });
    cx.run_until_parked();
    click(cx, "Reviewed files");
    click(cx, "Filters");
    finish_transition(cx, crate::motion::FILTER_DURATION);
    cx.update(|_, cx| view.update(cx, |v, cx| v.jump(0, None, cx)));
    cx.run_until_parked();
    click(cx, "review-file-0");
    assert!(cx.update(|_, cx| view.read(cx).reviewed.is_empty()));
    click(cx, "code-0-0-source");
    assert_eq!(
        cx.update(|_, cx| view
            .read(cx)
            .blame
            .as_ref()
            .map(|b| b.details.as_ref())
            .map(|b| b.subject.clone())),
        Some("source".into())
    );
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.blame_line(1, Side::Base, 1, cx);
            v.blame_line(0, Side::Source, 2, cx);
        })
    });
    cx.run_until_parked();
    assert!(cx.update(|_, cx| {
        view.read(cx)
            .blame
            .as_ref()
            .map(|b| b.details.as_ref())
            .is_some_and(|b| b.subject == "source")
    }));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.blame_line(0, Side::Source, 1, cx);
            v.scroll.scroll_to(gpui::ListOffset {
                item_ix: v.rows.len() - 2,
                offset_in_item: px(0.),
            });
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).blame.is_none()));
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.scroll.scroll_to(gpui::ListOffset::default());
            v.selection = None;
            w.focus(&v.focus);
            cx.notify();
        })
    });
    cx.run_until_parked();
    // Exercise the native command actions using the same focused GPUI views as the menus.
    use crate::menus as edit;
    use crate::shortcuts::Command as Shortcut;
    cx.update(|w, cx| assert!(!w.is_action_available(&edit::MenuCut, cx)));
    cx.simulate_keystrokes("cmd-a cmd-c");
    let diff_copy = cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap());
    assert_eq!(diff_copy, "const first = 1;\nconst second = 2;");
    cx.simulate_keystrokes("cmd-f");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).ui.find.read(cx).value().to_string()),
        diff_copy
    );
    assert_eq!(cx.update(|_, cx| view.read(cx).hits.len()), 1);
    cx.simulate_keystrokes("enter");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).ui.find.read(cx).value().to_string()),
        diff_copy
    );
    cx.simulate_keystrokes("cmd-a");
    cx.update(|w, cx| assert!(!w.is_action_available(&edit::MenuUndo, cx)));
    cx.simulate_input("hello");
    cx.dispatch_action(edit::MenuUndo);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).ui.find.read(cx).value().to_string()),
        diff_copy
    );
    cx.dispatch_action(edit::MenuRedo);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).ui.find.read(cx).value().to_string()),
        "hello"
    );
    cx.dispatch_action(edit::MenuSelectAll);
    cx.dispatch_action(edit::MenuCut);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).ui.find.read(cx).value().to_string()),
        ""
    );
    cx.dispatch_action(crate::viewer::PastePlain);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).ui.find.read(cx).value().to_string()),
        "hello"
    );
    cx.dispatch_action(edit::MenuSelectAll);
    cx.dispatch_action(edit::MenuDelete);
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).ui.find.read(cx).value().is_empty()));
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes("cmd-+");
    assert_eq!(State::load(data.path()).unwrap().zoom.factor(), 1.1);
    cx.simulate_keystrokes("cmd-0");
    for (width, height) in [(850., 540.), (1600., 900.)] {
        cx.simulate_resize(gpui::size(px(width), px(height)));
        for (key, factor) in [("cmd--", 0.75), ("cmd-=", 2.)] {
            for _ in 0..10 {
                cx.simulate_keystrokes(key);
            }
            assert_eq!(State::load(data.path()).unwrap().zoom.factor(), factor);
            cx.update(|w, cx| {
                let v = view.read(cx);
                assert_eq!(w.rem_size(), px(16. * factor));
                assert_eq!(
                    v.tree.row_sizes[0].height,
                    v.state.zoom.px(crate::navigation::TREE_ROW_HEIGHT)
                );
            });
            let header = cx.debug_bounds("card-title-0").unwrap();
            assert_eq!(header.size.height, px(40. * factor));
            cx.dispatch_action(edit::ShowShortcuts);
            cx.run_until_parked();
            advance_animation(cx, 150);
            let row = cx.debug_bounds("Bind Toggle Review Notes").unwrap();
            let shortcuts = cx.debug_bounds("Shortcut panel").unwrap();
            assert_eq!(shortcuts.right() - row.right(), px(8. * factor));
            let keycap = cx
                .debug_bounds("Shortcut keys Toggle Review Notes")
                .unwrap();
            assert_eq!(keycap.size.height, px(20. * factor));
            assert!((keycap.center().y - row.center().y).abs() <= px(1.));
            cx.simulate_keystrokes("escape");
            let settings = cx.debug_bounds("Settings").unwrap();
            assert!(
                settings.right() <= px(width),
                "settings clipped at {width} x {factor}"
            );
            for split in [false, true] {
                cx.update(|_, cx| view.update(cx, |v, cx| v.switch_layout(split, cx)));
                cx.simulate_keystrokes("cmd-r");
                finish_transition(cx, crate::motion::PANEL_DURATION);
                let dock = cx.update(|w, cx| view.read(cx).dock_panel(w));
                let panel = cx
                    .debug_bounds(if dock {
                        "Docked panel"
                    } else {
                        "Overlay panel"
                    })
                    .unwrap();
                assert!(panel.right() <= px(width) && panel.left() >= px(0.));
                cx.simulate_keystrokes("cmd-r");
                finish_transition(cx, crate::motion::PANEL_DURATION);
            }
            click(cx, "Source");
            advance_animation(cx, 150);
            let bounds = cx.debug_bounds("Branch picker").unwrap();
            assert_eq!(
                bounds.size.width,
                px((512. * factor).min(width - 16. * factor))
            );
            assert!(bounds.left() >= px(8. * factor) && bounds.right() <= px(width - 8. * factor));
            cx.simulate_input("origin");
            assert_eq!(
                cx.debug_bounds("Branch picker").unwrap().size.width,
                bounds.size.width
            );
            cx.simulate_keystrokes("escape");
            cx.simulate_keystrokes("cmd-p");
            assert!(cx.debug_bounds("Quick Open").unwrap().right() <= px(width));
            cx.simulate_keystrokes("escape");
        }
        cx.simulate_keystrokes("cmd-0");
    }
    cx.simulate_resize(gpui::size(px(1220.), px(800.)));
    // Local branches with an upstream keep the branch icon, even when their names contain slashes.
    click(cx, "Source");
    assert!(
        cx.debug_bounds(Box::leak(
            format!("local ref {unicode_branch}").into_boxed_str()
        ))
        .is_some()
    );
    assert!(cx.debug_bounds("local ref feature").is_some());
    assert!(cx.debug_bounds("current ref feature").is_some());
    let cloud = cx
        .debug_bounds(Box::leak(
            format!("remote ref {remote_branch}").into_boxed_str(),
        ))
        .unwrap();
    cx.simulate_mouse_move(cloud.center(), None, Default::default());
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(550));
    cx.run_until_parked();
    let hint = cx
        .debug_bounds(Box::leak(
            format!("Full branch name {remote_branch}").into_boxed_str(),
        ))
        .unwrap();
    assert!(hint.left() >= px(0.) && hint.right() <= px(1220.) && hint.size.height > px(25.));
    cx.simulate_keystrokes("escape");
    click(cx, "Target");
    cx.simulate_input("origin");
    cx.simulate_keystrokes("enter");
    click(cx, "Target");
    assert!(
        cx.debug_bounds(Box::leak(
            format!("current ref {remote_branch}").into_boxed_str()
        ))
        .is_some()
    );
    cx.simulate_input("main");
    cx.simulate_keystrokes("enter");
    cx.simulate_keystrokes("cmd-,");
    assert!(cx.update(|_, cx| view.read(cx).page == crate::viewer::Page::Settings));
    cx.simulate_keystrokes("cmd-,");
    finish_transition(cx, crate::motion::PANEL_DURATION);
    assert!(cx.update(|_, cx| view.read(cx).page == crate::viewer::Page::Review));
    cx.simulate_keystrokes("cmd-f");
    cx.dispatch_action(edit::ShowShortcuts);
    cx.simulate_click(point(px(5.), px(72.)), Default::default());
    cx.run_until_parked();
    assert!(cx.update(|w, cx| {
        let v = view.read(cx);
        v.shortcut_panel.is_none() && v.ui.find.read(cx).focus_handle(cx).is_focused(w)
    }));
    cx.simulate_keystrokes("escape");
    let windows = cx.update(|_, cx| cx.windows().len());
    cx.simulate_keystrokes("cmd-p");
    cx.dispatch_action(edit::ShowShortcuts);
    cx.dispatch_action(edit::ShowShortcuts);
    cx.run_until_parked();
    assert!(
        cx.update(|_, cx| view.read(cx).picker.is_none() && view.read(cx).shortcut_panel.is_some())
    );
    assert_eq!(cx.update(|_, cx| cx.windows().len()), windows);
    cx.simulate_keystrokes("down enter");
    cx.simulate_keystrokes("cmd-b");
    assert!(cx.update(|_, cx| {
        view.read(cx)
            .shortcut_panel
            .as_ref()
            .unwrap()
            .error
            .contains("Toggle File Sidebar")
    }));
    assert_eq!(
        cx.update(|_, cx| view.read(cx).state.shortcuts.hint(Shortcut::Notes)),
        "⌘R"
    );
    cx.simulate_keystrokes("escape");
    click(cx, "Bind Toggle Review Notes");
    cx.simulate_keystrokes("cmd-shift-j");
    assert_eq!(
        State::load(data.path())
            .unwrap()
            .shortcuts
            .hint(Shortcut::Notes),
        "⇧⌘J"
    );
    cx.simulate_keystrokes("escape");
    assert!(cx.update(|_, cx| view.read(cx).shortcut_panel.is_none()));
    cx.simulate_keystrokes("cmd-shift-j");
    assert!(cx.update(|_, cx| view.read(cx).page == crate::viewer::Page::Notes));
    cx.simulate_keystrokes("cmd-shift-j");
    cx.dispatch_action(edit::ShowShortcuts);
    cx.run_until_parked();
    click(cx, "Clear Toggle Review Notes");
    assert_eq!(
        State::load(data.path())
            .unwrap()
            .shortcuts
            .hint(Shortcut::Notes),
        ""
    );
    click(cx, "Bind Toggle Diff / File View");
    cx.simulate_keystrokes("cmd-b");
    assert!(cx.update(|_, cx| {
        view.read(cx)
            .shortcut_panel
            .as_ref()
            .unwrap()
            .error
            .contains("Toggle File Sidebar")
    }));
    cx.simulate_keystrokes("cmd-shift-d");
    assert_eq!(
        State::load(data.path())
            .unwrap()
            .shortcuts
            .hint(Shortcut::WorkspaceView),
        "⇧⌘D"
    );
    cx.simulate_keystrokes("escape cmd-d");
    assert!(!cx.update(|_, cx| view.read(cx).files.enabled));
    cx.simulate_keystrokes("cmd-shift-d");
    assert!(cx.update(|_, cx| view.read(cx).files.enabled));
    cx.simulate_keystrokes("cmd-shift-d");
    cx.dispatch_action(edit::ShowShortcuts);
    cx.run_until_parked();
    click(cx, "Clear Toggle Diff / File View");
    assert!(
        State::load(data.path())
            .unwrap()
            .shortcuts
            .hint(Shortcut::WorkspaceView)
            .is_empty()
    );
    click(cx, "Restore defaults");
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes("cmd-r cmd-r");
    cx.run_until_parked();
    for (width, branch) in [
        (850., "i"),
        (850., unicode_branch),
        (1220., unicode_branch),
        (1220., "main"),
    ] {
        cx.simulate_resize(gpui::size(px(width), px(800.)));
        cx.run_until_parked();
        click(cx, "Target");
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                let id = v.review.refs.iter().position(|r| r.name == branch).unwrap();
                v.choose_result(id, w, cx);
                assert_eq!(v.revision_labels(RefSide::Target).0, branch);
            })
        });
        cx.update(|w, cx| {
            w.refresh();
            w.draw(cx).clear();
        });
        let pending = cx.debug_bounds("Target").unwrap();
        let spin = cx.debug_bounds("loading-segment-2").unwrap();
        assert_eq!(cx.debug_bounds("Spinner"), Some(spin));
        assert!(spin.left() >= pending.left() && spin.right() <= pending.right());
        assert!((spin.center().y - pending.center().y).abs() <= px(1.));
        cx.update(|w, cx| {
            let mut run = w.text_style().to_run(branch.len());
            run.font.family = view.read(cx).state.interface_font.family().into();
            let line = w.text_system().shape_line(
                branch.into(),
                px(12.),
                std::slice::from_ref(&run),
                None,
            );
            let inset = w.rem_size() * 0.75 + px(1.);
            let idle_width = (line.width.ceil() + inset * 2.).min(px(175.));
            assert!(
                (pending.size.width - idle_width).abs() <= px(1.),
                "{branch} {pending:?} {idle_width}"
            );
            let available = (spin.left() - px(4.) - pending.left() - inset).max(px(0.));
            let visible = Viewer::fit_filename(&line, run, available, w);
            assert!(visible.width <= available);
            if branch == "i" {
                assert!(visible.text.is_empty());
            } else {
                assert!(visible.text.ends_with('…'));
            }
        });
        cx.run_until_parked();
        cx.update(|w, cx| {
            let v = view.read(cx);
            assert_eq!(v.review.target, branch);
            assert!(v.pending.is_none());
            w.refresh();
            w.draw(cx).clear();
        });
        assert_eq!(cx.debug_bounds("Target").unwrap(), pending, "{branch}");
    }
    // Git may lose a ref between opening the picker and choosing an item.
    let pane = cx.debug_bounds("Diff pane").unwrap();
    click(cx, "Source commit");
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            let pinned = v.picker.as_ref().unwrap().commits[1].sha.clone();
            v.choose_result(1, w, cx);
            assert_eq!(
                v.revision_labels(RefSide::Source),
                ("feature", Some(pinned.as_str()))
            );
            assert!(v.review.pins.source.is_none());
            assert!(v.is_loading(LoadTrigger::Picker(PickerKind::Commit(RefSide::Source))));
        })
    });
    cx.update(|w, cx| {
        w.refresh();
        w.draw(cx).clear();
    });
    let spin = cx.debug_bounds("loading-segment-1").unwrap();
    assert_eq!(cx.debug_bounds("Spinner"), Some(spin));
    assert_eq!(cx.debug_bounds("Diff pane").unwrap(), pane);
    cx.run_until_parked();
    click(cx, "Source");
    run(root, &["branch", "-d", transient]);
    let (pinned, offset) = cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            let id = v
                .review
                .refs
                .iter()
                .position(|r| r.name == transient)
                .unwrap();
            let pin = v.review.pins.source.clone().unwrap();
            let offset = v.scroll.logical_scroll_top();
            v.choose_result(id, w, cx);
            assert_eq!(v.revision_labels(RefSide::Source), (transient, None));
            assert_eq!(v.review.source, "feature");
            assert!(v.is_loading(LoadTrigger::Picker(PickerKind::Branch(RefSide::Source))));
            (pin, offset)
        })
    });
    cx.update(|w, cx| {
        w.refresh();
        w.draw(cx).clear();
    });
    let spin = cx.debug_bounds("loading-segment-0").unwrap();
    assert_eq!(cx.debug_bounds("Spinner"), Some(spin));
    assert_eq!(cx.debug_bounds("Diff pane").unwrap(), pane);
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("Diff pane").unwrap(), pane);
    assert!(cx.debug_bounds("Error toast 1").is_some());
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(
            v.revision_labels(RefSide::Source),
            ("feature", Some(pinned.as_str()))
        );
        assert!(v.pending.is_none() && !v.error.is_empty());
        assert_eq!(v.scroll.logical_scroll_top().item_ix, offset.item_ix);
        assert_eq!(
            v.scroll.logical_scroll_top().offset_in_item,
            offset.offset_in_item
        );
    });
    click(cx, "Source commit");
    cx.simulate_input("Latest");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).review.pins.source.is_none()));
    let linked_dir = tempfile::tempdir().unwrap();
    let linked = linked_dir.path().join("Merged changes");
    run(
        root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "review-merged",
            linked.to_str().unwrap(),
            "main",
        ],
    );
    click(cx, "Refresh");
    assert!(cx.debug_bounds("Source worktree").is_none());
    click(cx, "Source");
    cx.simulate_input("review-merged");
    cx.simulate_keystrokes("enter");
    for (width, height) in [(850., 540.), (1220., 800.)] {
        cx.simulate_resize(gpui::size(px(width), px(height)));
        cx.run_until_parked();
        let badge = cx.debug_bounds("Source worktree").unwrap();
        let pane = cx.debug_bounds("Diff pane").unwrap();
        let pill = cx.debug_bounds("Diff attribution").unwrap();
        assert!(badge.size.width >= px(80.) && badge.right() <= pill.right());
        assert!((pane.right() - pill.right()).abs() < px(24.));
        assert!((pane.bottom() - pill.bottom()).abs() < px(24.));
    }
    click(cx, "Source commit");
    cx.update(|_, cx| {
        let picker = view.read(cx).picker.as_ref().unwrap();
        assert_eq!(&*picker.results, &[1, 2, 0]);
        assert_eq!(picker.worktree_row(), Some(1));
        assert!(picker.history_message.is_some());
        assert_eq!(picker.actions.latest, Some(2));
    });
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    click(cx, "Source");
    cx.simulate_input("feature");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.review.source, "feature", "{}", v.error);
        assert!(v.review.source_worktree.is_none());
    });
    // The branch popup is anchored to the clicked trigger and leaves the diff mounted.
    click(cx, "Target");
    let trigger = cx.debug_bounds("Target").unwrap();
    advance_animation(cx, 150);
    let popup = cx.debug_bounds("Branch picker").unwrap();
    assert_eq!(popup.left(), trigger.left());
    assert_eq!(popup.top(), trigger.bottom() + px(4.));
    assert!(cx.debug_bounds("Diff pane").is_some());
    cx.simulate_input("ftr");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| {
            let v = view.read(cx);
            v.review.refs[v.picker.as_ref().unwrap().results[0]]
                .name
                .clone()
        }),
        "feature"
    );
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).shown.is_empty()));
    click(cx, "Target");
    cx.simulate_input("mn");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| view.read(cx).review.target.clone()),
        "main"
    );
    click(cx, "Source");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-f");
    cx.simulate_input("retired_62");
    cx.run_until_parked();
    let anchor = cx.update(|_, cx| view.read(cx).scroll.logical_scroll_top());
    cx.simulate_keystrokes("cmd-p escape");
    assert!(cx.update(|w, cx| {
        let v = view.read(cx);
        v.picker.is_none()
            && v.ui.find.read(cx).focus_handle(cx).is_focused(w)
            && !v.hits.is_empty()
    }));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|w, cx| {
        let v = view.read(cx);
        assert!(v.ui.find.read(cx).value().is_empty() && v.hits.is_empty());
        assert!(v.focus.is_focused(w));
        let after = v.scroll.logical_scroll_top();
        assert_eq!(after.item_ix, anchor.item_ix);
        assert_eq!(after.offset_in_item, anchor.offset_in_item);
    });
    for (panel, open_before_find) in [("Notes", true), ("Settings", false)] {
        if open_before_find {
            click(cx, panel);
        }
        cx.simulate_keystrokes("cmd-f");
        cx.simulate_input("retired_62");
        if !open_before_find {
            click(cx, panel);
        }
        finish_transition(cx, crate::motion::PANEL_DURATION);
        cx.simulate_keystrokes("cmd-p escape");
        cx.run_until_parked();
        assert!(cx.update(|_, cx| !view.read(cx).hits.is_empty()));
        let anchor = cx.update(|_, cx| view.read(cx).scroll.logical_scroll_top());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        cx.update(|w, cx| {
            let v = view.read(cx);
            assert!(
                v.ui.find.read(cx).value().is_empty() && v.hits.is_empty() && v.focus.is_focused(w)
            );
            assert!(v.page != crate::viewer::Page::Review);
            assert_eq!(v.scroll.logical_scroll_top().item_ix, anchor.item_ix);
            assert_eq!(
                v.scroll.logical_scroll_top().offset_in_item,
                anchor.offset_in_item
            );
        });
        cx.simulate_keystrokes("escape");
        finish_transition(cx, crate::motion::PANEL_DURATION);
        assert!(cx.update(|w, cx| {
            view.read(cx).page == crate::viewer::Page::Review
                && !view
                    .read(cx)
                    .ui
                    .find
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(w)
        }));
    }
    assert!(cx.update(|_, cx| view.read(cx).state.split));
    let find = cx.debug_bounds("Open Find").unwrap();
    let collapse = cx.debug_bounds("Collapse all").unwrap();
    let heading = cx.debug_bounds("Files changed heading").unwrap();
    assert_eq!(find.center().y, collapse.center().y);
    assert!(find.right() <= collapse.left() && collapse.bottom() <= heading.top());
    assert_eq!(
        cx.debug_bounds("Resize sidebar").unwrap().top(),
        heading.top()
    );
    assert!(!cx.update(|_, cx| view.read(cx).find_open));
    click(cx, "Collapse all");
    let first = cx.debug_bounds("card-title-0").unwrap();
    let second = cx.debug_bounds("card-title-1").unwrap();
    let third = cx.debug_bounds("card-title-2").unwrap();
    let viewport = cx.debug_bounds("Diff pane").unwrap();
    let equal_insets = |outer: gpui::Bounds<gpui::Pixels>, inner: gpui::Bounds<gpui::Pixels>| {
        let trailing = outer.right() - inner.right();
        assert!(trailing > px(0.));
        assert_eq!(inner.top() - outer.top(), trailing);
        assert_eq!(outer.bottom() - inner.bottom(), trailing);
    };
    equal_insets(first, cx.debug_bounds("open-file-0").unwrap());
    let frames = cx.update(|_, cx| view.read(cx).visible_cards(viewport));
    assert_eq!(
        frames.iter().map(|f| f.bounds).collect::<Vec<_>>(),
        [first, second, third]
    );
    for (name, badge) in [
        ("sidebar-name-0", "sidebar-status-0"),
        ("file-name-0", "file-status-0"),
        ("sidebar-name-1", "sidebar-status-1"),
        ("file-name-1", "file-status-1"),
    ] {
        let expected = if name.starts_with("sidebar") {
            px(12.)
        } else {
            px(16.)
        };
        let name = cx.debug_bounds(name).unwrap();
        let badge = cx.debug_bounds(badge).unwrap();
        assert_eq!(badge.left() - name.right(), px(8.));
        assert_eq!(badge.size, gpui::size(expected, expected));
    }
    assert_eq!(second.top() - first.bottom(), px(8.));
    assert_eq!(third.top() - second.bottom(), px(8.));
    click(cx, "Expand all");
    let end = cx.update(|_, cx| {
        let v = view.read(cx);
        v.rows
            .iter()
            .position(|r| *r == crate::viewer::Row::End(1))
            .unwrap()
    });
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.scroll.scroll_to(gpui::ListOffset {
                item_ix: end,
                offset_in_item: px(0.),
            });
            cx.notify()
        })
    });
    cx.run_until_parked();
    let end_bounds = cx.update(|_, cx| view.read(cx).scroll.bounds_for_item(end).unwrap());
    let outgoing = cx.debug_bounds("sticky-1").unwrap();
    assert_eq!(cx.update(|_, cx| view.read(cx).active_file), Some(1));
    let mut frames = cx.update(|_, cx| view.read(cx).visible_cards(viewport));
    assert_eq!(frames[0].file, 1);
    assert_eq!(
        frames[0].pin_header(viewport.top(), outgoing.size.height),
        outgoing.top()
    );
    assert_eq!(frames[0].bounds, outgoing);
    assert_eq!(frames[1].bounds.top() - outgoing.bottom(), px(8.));
    assert_eq!(end_bounds.size.height, px(20.));
    assert_eq!(
        outgoing.bottom(),
        cx.debug_bounds("card-title-2").unwrap().top() - px(8.)
    );
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.scroll.scroll_to(gpui::ListOffset {
                item_ix: v.rows.len(),
                offset_in_item: px(0.),
            });
            cx.notify()
        })
    });
    cx.run_until_parked();
    let pane = cx.debug_bounds("Diff pane").unwrap();
    let last_line = cx.debug_bounds("code-2-79-source").unwrap();
    assert!(last_line.bottom() <= pane.bottom() - px(crate::cards::CARD_BOTTOM));
    cx.update(|_, cx| {
        let v = view.read(cx);
        let end = v.scroll.bounds_for_item(v.rows.len() - 1).unwrap();
        assert_eq!(end.size.height, px(crate::cards::CARD_BOTTOM));
        assert_eq!(
            v.visible_cards(pane).last().unwrap().bounds.bottom(),
            pane.bottom()
        );
        assert_eq!(crate::cards::CARD_RADIUS, 20.);
    });
    assert_eq!(
        cx.update(|_, cx| {
            let v = view.read(cx);
            v.scroll.bounds_for_item(v.rows.len() - 1).unwrap().bottom()
        }),
        pane.bottom()
    );
    cx.dispatch_action(crate::viewer::FindChanges);
    cx.run_until_parked();
    finish_transition(cx, std::time::Duration::from_millis(150));
    let empty_search = cx.debug_bounds("Find box").unwrap();
    cx.simulate_input("retired_62");
    cx.run_until_parked();
    let field = cx.debug_bounds("Find query field").unwrap();
    for id in ["Match Case", "Whole Word", "Regex", "Close search"] {
        assert_eq!(
            cx.debug_bounds(id).unwrap().size,
            gpui::size(px(28.), px(28.))
        );
    }
    let count = cx.debug_bounds("Find match count").unwrap();
    let prev = cx.debug_bounds("Previous match").unwrap();
    let next = cx.debug_bounds("Next match").unwrap();
    assert_eq!(field.size.height, px(28.));
    assert_eq!(prev.left() - count.right(), px(4.));
    assert_eq!(
        cx.debug_bounds("Close search").unwrap().left() - field.right(),
        px(4.)
    );
    for button in [prev, next] {
        assert_eq!(button.size, gpui::size(px(22.), px(22.)));
        assert_eq!(button.top() - field.top(), px(3.));
        assert_eq!(field.bottom() - button.bottom(), px(3.));
    }
    assert_eq!(field.right() - next.right(), px(3.));
    let pinned = cx.debug_bounds("sticky-1").unwrap();
    assert!(cx.debug_bounds("open-file-1").is_none());
    equal_insets(pinned, cx.debug_bounds("add-file-note-1").unwrap());
    let hit = cx.debug_bounds("code-1-62-base").unwrap();
    assert!(
        hit.top() >= pinned.bottom(),
        "search jump covers source line: {pinned:?} {hit:?}"
    );
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("second");
    assert_eq!(cx.debug_bounds("Find box"), Some(empty_search));
    assert_eq!(cx.update(|_, cx| view.read(cx).hits.len()), 1);
    click(cx, "Notes");
    finish_transition(cx, crate::motion::PANEL_DURATION);
    let illustration = cx.debug_bounds("Notes state illustration").unwrap();
    let instruction = cx
        .debug_bounds("Select text in a diff and choose Add note.")
        .unwrap();
    assert_eq!(illustration.size, gpui::size(px(130.), px(96.)));
    assert!((instruction.center().x - illustration.center().x).abs() <= px(1.));
    assert_eq!(instruction.top() - illustration.bottom(), px(4.));
    assert!(cx.debug_bounds("Copy open notes").is_none());
    assert!(cx.debug_bounds("Open notes badge").is_none());
    click(cx, "Close");
    finish_transition(cx, crate::motion::PANEL_DURATION);
    cx.update(|_, cx| view.update(cx, |v, cx| v.jump(0, None, cx)));
    cx.run_until_parked();
    let initial_layout = cx.update(|_, cx| view.read(cx).state.split);
    for (split, zoom) in [(false, 1), (true, 0)] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.switch_layout(split, cx);
                v.change_zoom(zoom, w, cx);
            })
        });
        cx.run_until_parked();
        let code_point = |cx: &mut VisualTestContext, li: usize, byte: usize| {
            let bounds = cx
                .debug_bounds(if li == 0 {
                    "code-0-0-source"
                } else {
                    "code-0-1-source"
                })
                .unwrap();
            cx.update(|w, cx| {
                let v = view.read(cx);
                let line = &v.review.files[0].lines[li].text;
                let mut run = w.text_style().to_run(line.len());
                run.font.family = v.state.code_font.clone().into();
                let shape = w.text_system().shape_line(
                    line.clone().into(),
                    v.state.zoom.px(12.),
                    &[run],
                    None,
                );
                point(
                    bounds.left() + shape.x_for_index(byte) + px(1.),
                    bounds.center().y,
                )
            })
        };
        let first = code_point(cx, 0, 8);
        let before = code_point(cx, 0, 2);
        let second = code_point(cx, 1, 9);
        let excerpt = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                let v = view.read(cx);
                let (a, b) = v.selection.unwrap();
                Note::from_range(&v.review, a, b).unwrap().excerpt
            })
        };
        let line_len = cx.update(|_, cx| view.read(cx).review.files[0].lines[0].text.len());
        let last_char = code_point(cx, 0, line_len - 1);
        let line_end = code_point(cx, 0, line_len);
        cx.simulate_mouse_down(last_char, MouseButton::Left, Default::default());
        cx.simulate_mouse_move(line_end, MouseButton::Left, Default::default());
        cx.simulate_mouse_up(line_end, MouseButton::Left, Default::default());
        assert_eq!(excerpt(cx), ";");
        cx.simulate_event(gpui::MouseDownEvent {
            position: first,
            click_count: 2,
            button: MouseButton::Left,
            ..Default::default()
        });
        assert_eq!(excerpt(cx), "first");
        cx.simulate_mouse_move(second, MouseButton::Left, Default::default());
        assert_eq!(excerpt(cx), "first = 1;\nconst second");
        cx.simulate_mouse_move(before, MouseButton::Left, Default::default());
        assert_eq!(excerpt(cx), "const first");
        cx.simulate_mouse_move(first, MouseButton::Left, Default::default());
        cx.simulate_mouse_up(first, MouseButton::Left, Default::default());
        cx.simulate_keystrokes("cmd-c");
        assert_eq!(
            cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap()),
            "first"
        );
        click(cx, "Add note");
        assert_eq!(
            cx.update(|_, cx| view.read(cx).draft.as_ref().unwrap().1.excerpt.clone()),
            "first"
        );
        if split {
            cx.simulate_keystrokes("escape");
        } else {
            cx.simulate_keystrokes("enter");
            assert!(cx.update(|_, cx| view.read(cx).draft.is_some()));
            cx.executor()
                .advance_clock(std::time::Duration::from_secs(4));
            cx.run_until_parked();
            cx.update(|w, cx| {
                let field = view.read(cx).ui.note.clone();
                field.update(cx, |input, cx| {
                    gpui::EntityInputHandler::replace_and_mark_text_in_range(
                        input,
                        None,
                        "確認",
                        Some(2..2),
                        w,
                        cx,
                    );
                });
            });
            cx.dispatch_action(crate::viewer::SaveNote);
            assert!(cx.update(|w, cx| {
                let v = view.read(cx);
                v.draft.is_some()
                    && v.ui.note.clone().update(cx, |input, cx| {
                        gpui::EntityInputHandler::marked_text_range(input, w, cx).is_none()
                    })
            }));
            cx.simulate_keystrokes("enter");
            assert_eq!(State::load(data.path()).unwrap().notes[0].excerpt, "first");
            click(cx, "Delete");
            assert!(cx.update(|_, cx| view.read(cx).note_exits.is_empty()));
        }
    }
    cx.update(|_, cx| view.update(cx, |v, cx| v.switch_layout(initial_layout, cx)));
    cx.run_until_parked();
    let a = cx.debug_bounds("code-0-0-source").unwrap();
    let b = cx.debug_bounds("code-0-1-source").unwrap();
    let start = point(a.left() + px(1.), a.center().y);
    let end = point(b.left() + px(72.), b.center().y);
    cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
    cx.simulate_mouse_move(end, MouseButton::Left, Default::default());
    cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
    let note = cx.debug_bounds("Add note").expect("selection action");
    let pane = cx.debug_bounds("Diff pane").unwrap();
    assert!(pane.contains(&note.origin) && (note.left() - end.x).abs() < px(24.));
    click(cx, "Add note");
    let editor = cx.debug_bounds("Diff note editor").unwrap();
    let location = cx.debug_bounds("Note location").unwrap();
    let fields = cx.debug_bounds("Note editor fields").unwrap();
    let actions = cx.debug_bounds("Note editor actions").unwrap();
    assert_eq!(location.size.height, px(18.));
    assert_eq!(location.top() - editor.top(), px(12.));
    assert_eq!(fields.top() - location.bottom(), px(12.));
    let one = actions.top() - fields.top();
    assert!(one > px(20.) && one < px(74.), "single-line editor {one:?}");
    assert_eq!(editor.bottom() - actions.bottom(), px(12.));
    cx.simulate_input("first");
    cx.simulate_keystrokes("shift-enter");
    cx.simulate_input("second");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).ui.note.read(cx).value().to_string()),
        "first\nsecond"
    );
    cx.run_until_parked();
    let editor_height =
        |cx: &mut VisualTestContext| cx.debug_bounds("Diff note editor").unwrap().size.height;
    assert!(editor_height(cx) > editor.size.height);
    for _ in 0..4 {
        cx.simulate_keystrokes("shift-enter");
    }
    cx.run_until_parked();
    let six = editor_height(cx);
    cx.simulate_keystrokes("shift-enter shift-enter");
    cx.run_until_parked();
    assert_eq!(editor_height(cx), six);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.scroll.scroll_to(gpui::ListOffset {
                item_ix: v.rows.len() - 2,
                offset_in_item: px(0.),
            });
            cx.notify();
        })
    });
    cx.run_until_parked();
    let sticky = cx.debug_bounds("Diff note editor").unwrap();
    let below_find = cx.debug_bounds("Find box").unwrap().bottom() + px(4.);
    assert_eq!(sticky.top(), below_find);
    assert!(sticky.bottom() <= pane.bottom() - px(4.));
    let diff_offset = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let top = view.read(cx).scroll.logical_scroll_top();
            (top.item_ix, top.offset_in_item)
        })
    };
    let wheel = |cx: &mut VisualTestContext, position, delta| {
        cx.simulate_event(gpui::ScrollWheelEvent {
            position,
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(delta))),
            ..Default::default()
        });
        cx.run_until_parked();
    };
    let field = cx.debug_bounds("Note editor fields").unwrap();
    let field_point = point(field.center().x, field.top() + px(10.));
    let at_bottom = diff_offset(cx);
    wheel(cx, field_point, 180.);
    assert_eq!(
        diff_offset(cx),
        at_bottom,
        "the overflowing draft scrolls first"
    );
    wheel(cx, field_point, 180.);
    assert_ne!(
        diff_offset(cx),
        at_bottom,
        "the diff scrolls at the draft boundary"
    );
    let before_wheel = diff_offset(cx);
    let save = cx.debug_bounds("Save note").unwrap();
    wheel(cx, save.center(), 80.);
    assert_ne!(
        diff_offset(cx),
        before_wheel,
        "wheel over a button scrolls the diff"
    );
    let before_wheel = diff_offset(cx);
    let draft = cx.debug_bounds("Diff note editor").unwrap();
    wheel(cx, point(draft.left() + px(3.), draft.center().y), 80.);
    assert_ne!(
        diff_offset(cx),
        before_wheel,
        "wheel over padding scrolls the diff"
    );
    // Move the outgoing card header through its push-off and into the next card.
    let transition = cx.update(|_, cx| {
        view.read(cx)
            .rows
            .iter()
            .position(|r| *r == crate::viewer::Row::Header(2))
            .unwrap()
    });
    for offset in [0., 4., 10., 18.] {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.scroll.scroll_to(gpui::ListOffset {
                    item_ix: transition - 2,
                    offset_in_item: px(offset),
                });
                cx.notify();
            })
        });
        cx.run_until_parked();
        assert_eq!(
            cx.debug_bounds("Diff note editor").unwrap().top(),
            below_find
        );
    }
    assert!(cx.update(|w, cx| {
        view.read(cx)
            .ui
            .note
            .read(cx)
            .focus_handle(cx)
            .is_focused(w)
    }));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.scroll.scroll_to(gpui::ListOffset::default());
            cx.notify();
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("Rename these constants.");
    cx.simulate_keystrokes("cmd-z cmd-shift-z cmd-a cmd-c");
    assert_eq!(
        cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap()),
        "Rename these constants."
    );
    finish_transition(cx, crate::motion::PANEL_DURATION);
    let before_save = cx.update(|_, cx| view.read(cx).toasts.ids());
    click(cx, "Save note");

    assert_eq!(cx.debug_bounds("Diff pane").unwrap(), pane);
    assert_eq!(cx.update(|_, cx| view.read(cx).toasts.ids()), before_save);
    let single_badge = cx.debug_bounds("Open notes badge").unwrap();
    assert_eq!(single_badge.size, gpui::size(px(16.), px(16.)));
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.state.notes.resize(12, v.state.notes[0].clone());
            v.anchors();
            v.rebuild();
            w.focus(&v.notes_button_focus);
            cx.notify();
        })
    });
    cx.run_until_parked();
    let badge = cx.debug_bounds("Open notes badge").unwrap();
    let disc = cx.debug_bounds("Notes icon surface").unwrap();
    let target = cx.debug_bounds("Notes").unwrap();
    assert!(badge.size.width > single_badge.size.width);
    assert_eq!(badge.size.height, single_badge.size.height);
    assert_eq!(badge.left() - disc.center().x, px(4.));
    assert_eq!(badge.top() - target.top(), px(2.));
    assert_eq!(target.right() - badge.right(), px(2.));
    assert!(badge.top() < disc.top() && badge.left() < disc.right());
    assert!(
        badge.right() > disc.right() && badge.right() <= target.right(),
        "badge {badge:?}, disc {disc:?}, button {target:?}"
    );
    assert!(target.right() <= cx.debug_bounds("Settings").unwrap().left());
    let badge_click = point(badge.right() - px(4.), badge.center().y);
    for position in [disc.center(), badge_click] {
        cx.simulate_mouse_move(position, None, Default::default());
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("Notes icon surface"), Some(disc));
        assert_eq!(cx.debug_bounds("Open notes badge"), Some(badge));
        assert!(cx.update(|w, cx| view.read(cx).notes_button_focus.is_focused(w)));
    }
    cx.simulate_click(badge_click, Default::default());
    assert!(cx.update(|_, cx| view.read(cx).page == crate::viewer::Page::Notes));
    cx.simulate_click(badge_click, Default::default());
    assert!(cx.update(|_, cx| view.read(cx).page == crate::viewer::Page::Review));
    finish_transition(cx, crate::motion::PANEL_DURATION);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.state.notes.truncate(1);
            v.anchors();
            v.rebuild();
            w.focus(&v.focus);
            cx.notify();
        })
    });
    cx.run_until_parked();
    let card = cx.debug_bounds("inline-note-card-0").unwrap();
    let comment = cx.debug_bounds("inline-note-0").unwrap();
    let actions = cx.debug_bounds("inline-note-actions-0").unwrap();
    assert_eq!(comment.top() - card.top(), px(12.));
    assert_eq!(comment.left() - card.left(), px(12.));
    assert_eq!(card.right() - comment.right(), px(12.));
    assert_eq!(card.bottom() - actions.bottom(), px(12.));
    assert_eq!(actions.top() - comment.bottom(), px(12.));
    click(cx, "Edit");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("Rename both constants.");
    click(cx, "Save note");
    click(cx, "Copy");
    assert!(cx.update(|_, cx| {
        cx.read_from_clipboard()
            .unwrap()
            .text()
            .unwrap()
            .ends_with("Reviewer note: Rename both constants.")
    }));
    click(cx, "Resolve");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.state.notes[0].resolved);
        assert!(!v.rows.contains(&crate::viewer::Row::Note(0, 0)));
        assert!(
            v.note_index
                .ranges(0, 0, Some(crate::store::Side::Source))
                .is_empty()
        );
    });
    click(cx, "Notes");
    finish_transition(cx, crate::motion::PANEL_DURATION);
    assert!(!cx.update(|_, cx| view.read(cx).notes_edge.scrolled()));
    assert_eq!(cx.update(|_, cx| view.read(cx).resolved_slide.value()), 0.);
    click(cx, "Resolved notes");
    finish_transition(cx, crate::motion::FILTER_DURATION);
    assert!(cx.debug_bounds("review-note-0").is_some());
    let prior_toasts = cx.update(|_, cx| view.read(cx).toasts.ids());
    let disabled = cx.debug_bounds("Copy open notes").unwrap();
    cx.simulate_mouse_move(disabled.center(), None, Default::default());
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("Copy open notes"), Some(disabled));
    cx.simulate_click(disabled.center(), Default::default());
    cx.run_until_parked();
    assert!(!cx.update(|_, cx| view.read(cx).copied.contains_key(&None)));
    assert_eq!(cx.update(|_, cx| view.read(cx).toasts.ids()), prior_toasts);
    let card_width = cx.debug_bounds("review-note-0").unwrap().size.width;
    assert_eq!(
        card_width,
        cx.debug_bounds("Copy open notes").unwrap().size.width
    );
    let full_height = cx.debug_bounds("resolved-slot-0").unwrap().size.height;
    click(cx, "Reopen");
    advance_animation(cx, 16);
    assert!(cx.update(|_, cx| view.read(cx).rows.contains(&crate::viewer::Row::Note(0, 0))));
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    assert!(cx.debug_bounds("resolved-slot-0").unwrap().size.height <= full_height);
    assert!(cx.debug_bounds("open-slot-0").unwrap().size.height < full_height);
    for _ in 0..3 {
        cx.update(|w, cx| {
            w.refresh();
            w.draw(cx).clear();
        });
        let open = cx.debug_bounds("open-slot-0").unwrap();
        let resolved = cx.debug_bounds("resolved-slot-0");
        assert_eq!(open.size.width, card_width);
        if let Some(resolved) = resolved {
            let (before, after) = cx.update(|_, cx| {
                let sizes = &view.read(cx).note_sizes;
                (sizes[&(0, true)].height, sizes[&(0, false)].height)
            });
            assert_eq!(resolved.size.width, card_width);
            assert!(
                (f32::from(resolved.size.height) / f32::from(before)
                    + f32::from(open.size.height) / f32::from(after)
                    - 1.)
                    .abs()
                    < 0.025
            );
        }
    }
    advance_animation(cx, crate::motion::NOTE_TRANSFER_DURATION.as_millis() as u64);
    assert!(cx.update(|_, cx| {
        let v = view.read(cx);
        v.note_transfers.is_empty() && v.notes_scroll.bounds_for_item(2).is_none()
    }));
    assert!(cx.debug_bounds("open-slot-0").unwrap().size.height > px(0.));
    let content_before_copy = cx.debug_bounds("Diff pane").unwrap();
    click(cx, "Copy open notes");
    assert_eq!(cx.debug_bounds("Diff pane").unwrap(), content_before_copy);
    assert!(cx.update(|_, cx| view.read(cx).copied.contains_key(&None)));
    assert!(cx.debug_bounds("Copied").is_some());
    assert!(cx.update(|_, cx| view.read(cx).note_file.is_none()));
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    cx.run_until_parked();
    assert!(!cx.update(|_, cx| view.read(cx).copied.contains_key(&None)));
    let clipboard = cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap());
    let sha = cx.update(|_, cx| view.read(cx).review.head.clone());
    assert_eq!(
        clipboard,
        format!(
            "Code review for branch feature @ {sha}\n\nFile: review.ts:1-2\nReviewer note: Rename both constants."
        )
    );
    click(cx, "Settings");
    finish_transition(cx, crate::motion::PANEL_DURATION);
    equal_insets(
        cx.debug_bounds("Repository row").unwrap(),
        cx.debug_bounds("Change").unwrap(),
    );
    let servers = cx.debug_bounds("Language server group-kotlin-lsp").unwrap();
    assert!(servers.bottom() < cx.debug_bounds("Interface font").unwrap().top());
    for name in [
        "macOS System",
        "JetBrains Mono",
        "Monokai",
        "Accent color Follow code theme",
        "Background color Follow code theme",
        "Show line signs",
        "Show folder line counts",
        "Always open definitions in file view",
        "Cycle tabs in recently viewed order",
        "Accent color Choose a swatch",
    ] {
        let trigger = match name {
            "macOS System" => "Interface font",
            "JetBrains Mono" => "Code font",
            "Monokai" => "Code theme",
            _ => name,
        };
        let target = cx.debug_bounds(trigger).unwrap();
        let options = cx.debug_bounds("Settings options").unwrap();
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                let handle = &v.settings_scroll;
                let offset = handle.offset();
                handle.set_offset(point(
                    offset.x,
                    offset.y + options.center().y - target.center().y,
                ));
                cx.notify();
            })
        });
        cx.run_until_parked();
        if name == "Accent color Choose a swatch" {
            cx.update(|w, cx| {
                view.update(cx, |v, cx| {
                    v.select_color(ColorSetting::Accent, ColorChoice::Custom(0x773abc), w, cx)
                })
            });
            cx.run_until_parked();
        }
        if name == "Background color Follow code theme" {
            cx.update(|w, cx| {
                view.update(cx, |v, cx| {
                    v.select_color(ColorSetting::Background, ColorChoice::Teal, w, cx);
                    assert_eq!((v.colors.bg, v.colors.panel), (0x26312a, 0x1e2824));
                    assert_eq!(v.colors.theme_sidebar, 0x1e1f1c);
                    assert_eq!(
                        v.file_header(0, w, cx).style().background,
                        Some(gpui::rgb(v.colors.header).into())
                    );
                })
            });
            cx.run_until_parked();
        }
        if trigger != name {
            click(cx, trigger);
            let menu = cx.debug_bounds("Settings dropdown").unwrap();
            let row = cx.debug_bounds(trigger).unwrap();
            assert!((menu.size.width - row.size.width * 0.97).abs() <= px(1.));
            assert!((menu.center().x - row.center().x).abs() <= px(1.));
            advance_animation(cx, 150);
            let menu = cx.debug_bounds("Settings dropdown").unwrap();
            assert_eq!((menu.left(), menu.right()), (row.left(), row.right()));
            if trigger != "Code theme" {
                let options = cx.debug_bounds("Settings choices").unwrap();
                assert_eq!(
                    cx.debug_bounds("Font preview").unwrap().bottom() + px(2.),
                    options.top()
                );
            }
        }
        if name == "JetBrains Mono" {
            let sample = cx.debug_bounds("Font preview").unwrap();
            assert!(sample.size.height >= px(18. * crate::syntax::FONT_SAMPLE.len() as f32 + 16.));
            let bounds = cx.debug_bounds(name).unwrap();
            cx.simulate_mouse_move(bounds.center(), None, Default::default());
            cx.run_until_parked();
            assert!(cx.debug_bounds("Preview JetBrains Mono").is_some());
            assert_eq!(cx.debug_bounds("Font preview").unwrap(), sample);
            assert_ne!(
                cx.update(|_, cx| view.read(cx).state.code_font.clone()),
                name
            );
        }
        click(cx, name);
    }
    let monokai = cx.update(|_, cx| view.read(cx).colors);
    assert_eq!((monokai.bg, monokai.panel), (0x272822, 0x1e1f1c));
    assert_eq!(
        cx.update(|_, cx| view.read(cx).state.interface_colors.accent),
        ColorChoice::Custom(0x773abc)
    );
    assert_eq!(
        State::load(data.path()).unwrap().interface_colors.accent,
        ColorChoice::Custom(0x773abc)
    );
    assert!(cx.update(|_, cx| view.read(cx).settings_edge.scrolled()));
    let assert_grid_position = |cx: &mut VisualTestContext, name| {
        let grid = cx.debug_bounds("Color picker").unwrap();
        let trigger = cx.debug_bounds(name).unwrap();
        let height = cx.update(|w, _| w.viewport_size().height);
        assert_eq!(grid.left(), trigger.left());
        assert_eq!(grid.right(), trigger.right());
        if trigger.bottom() + px(4.) + grid.size.height <= height - px(8.) {
            assert_eq!(grid.top(), trigger.bottom() + px(4.));
        } else {
            assert_eq!(grid.bottom(), trigger.top() - px(4.));
        }
        assert!(grid.top() >= px(8.) && grid.bottom() <= height - px(8.));
    };
    let open_swatch_row = |cx: &mut VisualTestContext, setting| {
        let name = match setting {
            ColorSetting::Accent => "Accent color Choose a swatch",
            ColorSetting::Background => "Background color Choose a swatch",
        };
        let trigger = cx.debug_bounds(name).unwrap();
        let options = cx.debug_bounds("Settings options").unwrap();
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                let offset = v.settings_scroll.offset();
                v.settings_scroll
                    .set_offset(offset + point(px(0.), options.center().y - trigger.center().y));
                cx.notify();
            })
        });
        cx.run_until_parked();
        if cx.update(|_, cx| view.read(cx).open_swatches.map(|e| e.setting)) != Some(setting) {
            click(cx, name);
        }
        advance_animation(cx, 150);
        assert_grid_position(cx, name);
    };
    for (width, height) in [(1600., 800.), (850., 540.), (1600., 4000.), (1220., 800.)] {
        cx.simulate_resize(gpui::size(px(width), px(height)));
        cx.run_until_parked();
        open_swatch_row(cx, ColorSetting::Accent);
    }
    let before_scroll = cx.debug_bounds("Color picker").unwrap();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            let handle = &v.settings_scroll;
            handle.set_offset(handle.offset() + point(px(0.), px(20.)));
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert_grid_position(cx, "Accent color Choose a swatch");
    assert_eq!(
        cx.debug_bounds("Color picker").unwrap().top(),
        before_scroll.top() + px(20.)
    );
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.settings_scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).open_swatches.is_none()));
    open_swatch_row(cx, ColorSetting::Accent);
    click(cx, "Hue 216°");
    click(cx, "Lightness slider");
    click(cx, "Saturation slider");
    click(cx, "Accent color Choose a swatch");
    open_swatch_row(cx, ColorSetting::Background);
    click(cx, "Hue 288°");
    click(cx, "Lightness slider");
    click(cx, "Saturation slider");
    click(cx, "Background color Choose a swatch");
    let saved = State::load(data.path()).unwrap();
    assert!(saved.show_line_signs);
    assert!(!saved.show_folder_line_counts);
    assert!(saved.always_open_definitions_in_file_view);
    assert!(saved.cycle_recent_tabs);
    assert_eq!(
        saved.interface_colors.accent,
        ColorChoice::Hsl(crate::theme::Swatch {
            hue: 6,
            lightness: 5,
            saturation: 5
        })
    );
    assert_eq!(
        saved.interface_colors.background,
        ColorChoice::Hsl(crate::theme::Swatch {
            hue: 8,
            lightness: 5,
            saturation: 5
        })
    );
    assert_eq!(saved.theme, "Monokai");
    assert_eq!(saved.code_font, "JetBrains Mono");
    assert_eq!(saved.interface_font, crate::fonts::InterfaceFont::System);
    assert_eq!(saved.notes.len(), 1);
    click(cx, "Settings");
    assert!(cx.update(|_, cx| view.read(cx).panel_slide.value()) > 0.);
    click(cx, "Settings");
    assert!(cx.update(|_, cx| view.read(cx).page == crate::viewer::Page::Settings));
    click(cx, "Settings");
    finish_transition(cx, crate::motion::PANEL_DURATION);
    assert_eq!(cx.update(|_, cx| view.read(cx).panel_slide.value()), 0.);
    // The change mark and the annotation slot keep the same widths in either layout.
    for split in [false, true] {
        for (file, sign_id, code_id) in [
            (0, "sign-0-0-source", "code-0-0-source"),
            (1, "sign-1-0-base", "code-1-0-base"),
        ] {
            cx.update(|_, cx| {
                view.update(cx, |v, cx| {
                    v.switch_layout(split, cx);
                    v.jump(file, Some(0), cx);
                })
            });
            cx.run_until_parked();
            let sign = cx.debug_bounds(sign_id).unwrap();
            let code = cx.debug_bounds(code_id).unwrap();
            assert_eq!(sign.size.width, px(12.));
            assert_eq!(code.left() - sign.right(), px(14.));
        }
    }
    click(cx, "Filters");
    cx.update(|w, cx| {
        view.read(cx)
            .ui
            .exclude
            .clone()
            .update(cx, |s, cx| s.set_value("*.ts", w, cx))
    });
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).shown.is_empty()));
    advance_animation(cx, 251);
    assert_eq!(State::load(data.path()).unwrap().exclude, "*.ts");
    cx.simulate_keystrokes("cmd-p");
    assert!(cx.update(|_, cx| view.read(cx).picker.as_ref().unwrap().results.is_empty()));
    cx.simulate_keystrokes("enter");
    assert!(cx.update(|_, cx| view.read(cx).picker.is_some()));
    cx.simulate_keystrokes("escape");
    cx.update(|w, cx| {
        let reopened = cx.new(|cx| Viewer::new(data.path().into(), w, cx));
        assert!(!reopened.read(cx).state.show_folder_line_counts);
        assert!(reopened.read(cx).state.always_open_definitions_in_file_view);
        assert!(reopened.read(cx).state.cycle_recent_tabs);
        assert_eq!(
            reopened.read(cx).state.interface_colors,
            saved.interface_colors
        );
    });
}

fn finish_transition(cx: &mut gpui::VisualTestContext, duration: std::time::Duration) {
    // GPUI 0.2 uses the wall clock for transitions even on its test platform.
    std::thread::sleep(duration + std::time::Duration::from_millis(16));
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

const WORKSPACE_MS: u64 = crate::motion::PANEL_DURATION.as_millis() as u64;

fn advance_animation(cx: &mut gpui::VisualTestContext, ms: u64) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(ms));
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
}

fn toast_flashes(
    view: &gpui::Entity<crate::viewer::Viewer>,
    cx: &mut gpui::VisualTestContext,
) -> Vec<(usize, f32)> {
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.review_toasts(cx)
                .into_iter()
                .filter_map(|toast| Some((toast.id, toast.flash?)))
                .collect()
        })
    })
}

#[gpui::test]
fn wrapped_rows_and_adaptive_workspace(cx: &mut gpui::TestAppContext) {
    use crate::viewer::{Page, Viewer};
    use gpui::{
        ListOffset, Modifiers, MouseButton, VisualTestContext, point, prelude::*, px, size,
    };
    use gpui_component::Root;

    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    run(root, &["init", "-q", "-b", "main"]);
    run(root, &["config", "user.name", "Reviewer"]);
    run(root, &["config", "user.email", "review@example.invalid"]);
    run(root, &["config", "commit.gpgsign", "false"]);
    let deep = "deeply/nested/repository/directory/with/a/long/path/that/should/truncate";
    fs::create_dir_all(root.join(deep)).unwrap();
    let edited = root.join(deep).join("changed.ts");
    let tail = (0..80)
        .map(|n| format!("export const line{n} = {n};\n"))
        .collect::<String>();
    fs::write(&edited, format!("old();\n{tail}")).unwrap();
    fs::create_dir(root.join("old-zone")).unwrap();
    fs::write(root.join("old-zone/index.ts"), "// unchanged identity\n").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    let identifier = "AbcDéλ".repeat(115);
    fs::write(
        &edited,
        format!("{identifier}\nextra();\n{}", tail.replace(" = ", "  =  ")),
    )
    .unwrap();
    // Keep a context line between the first change and subsequent changes.
    let text = fs::read_to_string(&edited)
        .unwrap()
        .replace("line0  =  0", "line0 = 0");
    fs::write(&edited, text).unwrap();
    fs::rename(root.join("old-zone"), root.join("z-new-zone")).unwrap();
    commit(root, "modify and move");
    let data = tempfile::tempdir().unwrap();
    State::for_repo(root).save(data.path()).unwrap();
    cx.update(|cx| {
        crate::fonts::register(cx).unwrap();
        gpui_component::init(cx);
        crate::bind_review_keys(cx);
    });
    let mut view = None;
    let (_root, cx) = cx.add_window_view(|w, cx| {
        let v = cx.new(|cx| Viewer::new(data.path().into(), w, cx));
        view = Some(v.clone());
        Root::new(v, w, cx)
    });
    let view = view.unwrap();
    let click = |cx: &mut VisualTestContext, name: &'static str| {
        let b = cx.debug_bounds(name).expect(name);
        cx.simulate_click(b.center(), Modifiers::default());
        cx.run_until_parked();
    };
    cx.simulate_resize(size(px(1220.), px(800.)));
    cx.run_until_parked();
    let tree_top = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| view.read(cx).sidebar_scroll.base_handle().bounds().top())
    };
    assert_eq!(
        tree_top(cx),
        cx.debug_bounds("Files changed heading").unwrap().bottom()
    );
    let filter = cx.debug_bounds("Filters").unwrap();
    cx.simulate_mouse_down(filter.center(), MouseButton::Left, Default::default());
    assert_eq!(cx.debug_bounds("Filters"), Some(filter));
    cx.simulate_mouse_up(filter.center(), MouseButton::Left, Default::default());
    click(cx, "Filters");
    click(cx, "Filters");
    finish_transition(cx, crate::motion::FILTER_DURATION);
    assert!(cx.update(|_, cx| view.read(cx).filters_open));
    // At a tall viewport the filter surface ends just below its last control.
    cx.simulate_resize(size(px(1220.), px(1050.)));
    cx.run_until_parked();
    let panel = cx.debug_bounds("Filter options").unwrap();
    assert_eq!(tree_top(cx) - panel.bottom(), px(8.));
    let last = cx.debug_bounds("Project scaffolding").unwrap();
    assert_eq!(panel.bottom() - last.bottom(), px(8.));
    let heading = cx.debug_bounds("Files changed heading").unwrap();
    assert_eq!(
        (panel.left(), panel.right()),
        (heading.left(), heading.right())
    );
    assert_eq!(last.left() - panel.left(), px(12.));
    let filter_track = cx.debug_bounds("filters-bar").unwrap();
    let tree_track = cx.debug_bounds("tree-bar").unwrap();
    assert_eq!(filter_track.left(), tree_track.left());
    assert_eq!(filter_track.right(), tree_track.right());
    assert_eq!(filter_track.size.width, px(8.));
    assert_eq!(panel.right() - last.right(), px(12.));
    assert_eq!(filter_track.left(), panel.right());
    assert_eq!(
        filter_track.right(),
        cx.debug_bounds("Resize sidebar").unwrap().left()
    );
    cx.simulate_resize(size(px(850.), px(540.)));
    cx.run_until_parked();
    let position = cx.debug_bounds("Filter options").unwrap().center();
    for (delta, scrolled) in [(-800., true), (800., false)] {
        cx.simulate_event(gpui::ScrollWheelEvent {
            position,
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(delta))),
            ..Default::default()
        });
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, cx| view.read(cx).filter_scroll.offset().y < px(0.)),
            scrolled
        );
    }
    let track = cx.debug_bounds("filters-bar").unwrap();
    // Grab the part of the hitbox inside the filter panel's empty padding.
    let grab = point(track.left() - px(3.), track.top() + px(12.));
    cx.simulate_mouse_move(grab, None, Default::default());
    cx.run_until_parked();
    cx.simulate_mouse_down(grab, MouseButton::Left, Default::default());
    let end = point(grab.x, track.bottom() - px(2.));
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.resize_start.is_none());
        assert!(v.filter_scroll.max_offset().height > px(0.));
        assert_eq!(
            -v.filter_scroll.offset().y,
            v.filter_scroll.max_offset().height
        );
    });
    cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
    cx.simulate_resize(size(px(1220.), px(800.)));
    cx.run_until_parked();
    click(cx, "Filters");
    finish_transition(cx, crate::motion::FILTER_DURATION);
    let row = cx.debug_bounds("sidebar-0").unwrap();
    let counts = cx.debug_bounds("counts-0").unwrap();
    assert!(counts.right() <= row.right() && counts.size.width > px(30.));
    let header = cx.debug_bounds("row-0").unwrap();
    cx.update(|_, cx| view.update(cx, |v, cx| v.switch_layout(false, cx)));
    cx.run_until_parked();
    let inline = cx.debug_bounds("row-3").unwrap();
    assert_eq!(header.size.width, inline.size.width);
    assert!(
        inline.size.height > px(40.),
        "unbroken identifier must wrap {inline:?}"
    );
    cx.update(|_, cx| view.update(cx, |v, cx| v.switch_layout(true, cx)));
    cx.run_until_parked();
    let left = cx.debug_bounds("left-2").unwrap();
    let right = cx.debug_bounds("right-2").unwrap();
    let blank = cx.debug_bounds("left-3").unwrap();
    let next = cx.debug_bounds("right-3").unwrap();
    assert_eq!(left.right(), right.left());
    assert_eq!(left.size.width, right.size.width);
    assert_eq!(left.size.height, right.size.height);
    assert!(right.size.height > inline.size.height);
    assert_eq!(blank.right(), right.left());
    assert_eq!(next.top(), right.bottom());
    let code = cx.debug_bounds("code-0-2-source").unwrap();
    let wrapped_word = point(code.left() + px(10.), code.top() + px(28.));
    cx.simulate_event(gpui::MouseDownEvent {
        position: wrapped_word,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    cx.simulate_mouse_up(wrapped_word, MouseButton::Left, Default::default());
    cx.simulate_keystrokes("cmd-c");
    assert_eq!(
        cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap()),
        identifier
    );
    let a = point(code.left() + px(3.), code.top() + px(27.));
    let b = point(code.left() + px(45.), code.top() + px(45.));
    cx.simulate_mouse_down(a, MouseButton::Left, Default::default());
    cx.simulate_mouse_move(b, MouseButton::Left, Default::default());
    cx.simulate_mouse_up(b, MouseButton::Left, Default::default());
    cx.update(|_, cx| {
        let v = view.read(cx);
        let (a, b) = v.selection.unwrap();
        assert!(a.byte > 0 && b.byte > a.byte);
        assert_eq!(a.line, b.line);
        let n = Note::from_range(&v.review, a, b).unwrap();
        assert_eq!(n.excerpt, &identifier[a.byte..b.byte]);
        assert_eq!(n.first, 1);
        assert_eq!(n.last, 1);
    });
    let excerpt = cx.update(|_, cx| {
        let v = view.read(cx);
        let (a, b) = v.selection.unwrap();
        Note::from_range(&v.review, a, b).unwrap().excerpt
    });
    cx.update(|_, cx| view.update(cx, |v, cx| v.select_font("Roboto Mono", cx)));
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| {
            let v = view.read(cx);
            let (a, b) = v.selection.unwrap();
            Note::from_range(&v.review, a, b).unwrap().excerpt
        }),
        excerpt
    );
    let code = cx.debug_bounds("code-0-2-source").unwrap();
    let first = point(code.left() + px(5.), code.top() + px(28.));
    let last = point(code.left() + px(72.), code.top() + px(65.));
    cx.simulate_mouse_down(last, MouseButton::Left, Default::default());
    cx.simulate_mouse_move(first, MouseButton::Left, Default::default());
    cx.simulate_mouse_up(first, MouseButton::Left, Default::default());
    assert!(cx.debug_bounds("Add note").is_some());
    cx.update(|_, cx| {
        let v = view.read(cx);
        let (a, b) = v.selection.unwrap();
        assert!(a.byte > b.byte);
        assert_eq!(
            Note::from_range(&v.review, a, b).unwrap().excerpt,
            identifier[b.byte..a.byte]
        );
    });
    let handle = cx.debug_bounds("Resize sidebar").unwrap();
    let indicator = cx.debug_bounds("Resize indicator").unwrap();
    assert_eq!(indicator.origin, handle.origin);
    assert_eq!(indicator.size, size(px(2.), handle.size.height));
    let resize = handle.center();
    let target = point(resize.x + px(48.), resize.y);
    cx.simulate_mouse_down(resize, MouseButton::Left, Default::default());
    cx.simulate_mouse_move(target, MouseButton::Left, Default::default());
    assert!(cx.update(|_, cx| view.read(cx).resize_start.is_some()));
    cx.simulate_mouse_up(target, MouseButton::Left, Default::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).resize_start.is_none()));
    assert_eq!(State::load(data.path()).unwrap().sidebar_width, 348.);
    cx.simulate_resize(size(px(1060.), px(720.)));
    cx.run_until_parked();
    assert!(!cx.update(|w, cx| view.read(cx).dock_panel(w)));
    cx.simulate_keystrokes("cmd-b");
    finish_transition(cx, crate::motion::PANEL_DURATION);
    assert!(cx.update(|w, cx| view.read(cx).dock_panel(w)));
    cx.simulate_keystrokes("cmd-b");
    finish_transition(cx, crate::motion::PANEL_DURATION);
    cx.simulate_resize(size(px(1220.), px(800.)));
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| view.read(cx).state.sidebar_width), 348.);

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.scroll.scroll_to(ListOffset {
                item_ix: 23,
                offset_in_item: px(0.),
            });
            cx.notify()
        })
    });
    cx.run_until_parked();
    let top = cx.update(|_, cx| view.read(cx).scroll.logical_scroll_top().item_ix);
    assert!(top > 0);
    assert!(cx.debug_bounds("sticky-0").is_some());
    // GPUI's debug bounds persist across frames. Hit-test the previous floating
    // action to verify it is no longer interactive after its source scrolls away.
    let prior = cx.debug_bounds("Add note").unwrap();
    cx.simulate_click(prior.center(), Default::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).draft.is_none()));
    for (width, name) in [(850., "Overlay panel"), (1600., "Docked panel")] {
        cx.simulate_resize(size(px(width), px(if width == 850. { 540. } else { 800. })));
        cx.run_until_parked();
        click(cx, "Settings");
        finish_transition(cx, crate::motion::PANEL_DURATION);
        let panel = cx.debug_bounds(name).unwrap();
        assert!(panel.right() <= px(width) && panel.size.width == px(360.));
        let toolbar = cx.debug_bounds("Collapse all").unwrap();
        let document = cx.debug_bounds("Diff pane").unwrap();
        assert_eq!(toolbar.right(), px(width) - px(crate::viewer::PANE_GAP));
        assert!(toolbar.bottom() <= document.top());
        assert_eq!(panel.top(), document.top());
        assert_eq!(px(width) - panel.right(), px(12.));
        assert_eq!(panel.bottom(), document.bottom());
        let gutter = cx.debug_bounds("Diff gutter").unwrap();
        assert_eq!(gutter.size.width, px(12.));
        assert_eq!(gutter.left(), document.right());
        assert_eq!(gutter.bottom(), document.bottom());
        if name == "Docked panel" {
            assert_eq!(gutter.right(), panel.left());
            assert_eq!(panel.left() - document.right(), px(12.));
        }
        assert_eq!(
            toolbar.center().y,
            cx.debug_bounds("Open Find").unwrap().center().y
        );

        assert_eq!(
            cx.update(|_, cx| view.read(cx).scroll.logical_scroll_top().item_ix),
            top
        );
        let trigger = cx.debug_bounds("Open files in").unwrap();
        let options = cx.debug_bounds("Settings options").unwrap();
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                let scroll = &v.settings_scroll;
                let delta = options.center().y - trigger.center().y;
                scroll.set_offset(scroll.offset() + point(px(0.), delta));
                cx.notify();
            })
        });
        cx.run_until_parked();
        click(cx, "Open files in");
        advance_animation(cx, 150);
        click(cx, "Antigravity");
        assert_eq!(State::load(data.path()).unwrap().editor, "Antigravity");
        cx.dispatch_action(crate::viewer::DismissPanel);
        finish_transition(cx, crate::motion::PANEL_DURATION);
        assert!(cx.update(|_, cx| view.read(cx).page == Page::Review));
        let document = cx.debug_bounds("Diff pane").unwrap();
        let gutter = cx.debug_bounds("Diff gutter").unwrap();
        assert_eq!(gutter.left(), document.right());
        assert_eq!(gutter.right(), px(width));
    }
    cx.update(|w, cx| w.focus(&view.read(cx).focus));
    cx.simulate_keystrokes("cmd-p");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).picker.as_ref().unwrap().results.len() == 2));
    cx.simulate_keystrokes("down");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).picker.as_ref().unwrap().selected),
        1
    );
    cx.simulate_keystrokes("up");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).picker.as_ref().unwrap().selected),
        0
    );
    cx.simulate_input("odzn");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| view.read(cx).picker.as_ref().unwrap().results.to_vec()),
        vec![1]
    );
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.update(|w, cx| { view.read(cx).focus.is_focused(w) }));
    cx.simulate_keystrokes("cmd-p");
    cx.simulate_input("chgts");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.picker.is_none());
        assert_eq!(v.active_file, Some(0));
        assert!(v.tree.matches().contains(&0));
    });
    let original = cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            let file = &mut v.review.files[0];
            let original = (v.state.sidebar_width, file.added, file.removed);
            (v.state.sidebar_width, file.added, file.removed) = (220., 1_234_567, 654_321);
            v.refilter(cx);
            original
        })
    });
    cx.run_until_parked();
    let name = cx.debug_bounds("folder-name-0").unwrap();
    let counts = cx.debug_bounds("folder-counts-0").unwrap();
    let narrow_row = cx
        .debug_bounds(
            "folder-deeply/nested/repository/directory/with/a/long/path/that/should/truncate",
        )
        .unwrap();
    assert_eq!(name.left() - narrow_row.left(), px(10. + 16. + 8.));
    assert!(name.right() <= counts.left());
    assert_eq!(narrow_row.right() - counts.right(), px(10.));
    let indent = cx.debug_bounds("sidebar-name-0").unwrap().left()
        - cx.debug_bounds("sidebar-0").unwrap().left();
    // The compacted folder contributes one level between the row inset and the file icon.
    assert_eq!(indent, px(10. + 8. + 12. + 8.));
    cx.update(|w, cx| {
        let v = view.read(cx);
        let mut run = w.text_style().to_run(deep.len());
        run.font.family = v.state.interface_font.family().into();
        run.font.weight = gpui::FontWeight::MEDIUM;
        let text =
            w.text_system()
                .shape_line(deep.into(), px(12.), std::slice::from_ref(&run), None);
        let fitted = Viewer::fit_filename(&text, run, name.size.width, w);
        assert!(fitted.text.ends_with('…') && fitted.width <= name.size.width);
    });
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            let file = &mut v.review.files[0];
            (v.state.sidebar_width, file.added, file.removed) = original;
            v.refilter(cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(
        cx.debug_bounds("sidebar-name-0").unwrap().left()
            - cx.debug_bounds("sidebar-0").unwrap().left(),
        indent
    );
    let folder = cx
        .debug_bounds(
            "folder-deeply/nested/repository/directory/with/a/long/path/that/should/truncate",
        )
        .expect("compacted folder");
    cx.simulate_click(folder.center(), Default::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| {
        view.read(cx)
            .tree
            .rows()
            .iter()
            .all(|r| !matches!(r.entry, crate::navigation::Entry::File(0)))
    }));
    cx.simulate_keystrokes("cmd-p");
    cx.simulate_input("changed.ts");
    cx.run_until_parked();
    advance_animation(cx, 150);
    let result = cx.debug_bounds("quick-file-0").unwrap();
    let quick = cx.debug_bounds("Quick Open").unwrap();
    assert_eq!(result.left(), quick.left() + px(8.));
    assert_eq!(result.right(), quick.right() - px(8.));
    cx.simulate_click(
        point(result.right() - px(2.), result.center().y),
        Default::default(),
    );
    cx.run_until_parked();
    cx.run_until_parked();
    assert!(cx.update(|_, cx| {
        view.read(cx)
            .tree
            .rows()
            .iter()
            .any(|r| matches!(r.entry, crate::navigation::Entry::File(0)))
    }));
    for (side, number, tag) in [
        (Side::Base, 54, "inline-note-0"),
        (Side::Source, 55, "inline-note-1"),
    ] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                let line = v.review.files[0]
                    .lines
                    .iter()
                    .position(|line| side.number(line) == Some(number))
                    .unwrap();
                v.jump(0, Some(line), cx);
                let start = Pos {
                    file: 0,
                    line,
                    side,
                    byte: 1,
                };
                v.selection = Some((start, Pos { byte: 5, ..start }));
                v.begin_note(w, cx);
            })
        });
        cx.run_until_parked();
        let save = cx.debug_bounds("Save note").unwrap();
        let pane = cx.debug_bounds("Diff pane").unwrap();
        assert!(
            pane.contains(&save.center()),
            "composer bounds {save:?} viewport {pane:?}"
        );
        // Pin at the bottom when scrolling above the anchor. The live field
        // still wraps, edits and undoes in its original revision column.
        let old_scroll = cx.update(|_, cx| view.read(cx).scroll.logical_scroll_top());
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.scroll.scroll_to(ListOffset::default());
                cx.notify();
            })
        });
        cx.run_until_parked();
        let bottom = cx.debug_bounds("Diff note editor").unwrap();
        assert_eq!(pane.bottom() - bottom.bottom(), px(4.));
        if side == Side::Base {
            assert_eq!(bottom.left() - pane.left(), px(4.));
        } else {
            assert_eq!(pane.right() - bottom.right(), px(4.));
        }
        cx.simulate_input(&"soft wrap ".repeat(80));
        cx.run_until_parked();
        let wrapped = cx.debug_bounds("Diff note editor").unwrap();
        assert!(wrapped.size.height > bottom.size.height);
        assert_eq!(pane.bottom() - wrapped.bottom(), px(4.));
        cx.simulate_keystrokes("cmd-z");
        assert!(cx.update(|_, cx| view.read(cx).ui.note.read(cx).value().is_empty()));
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.scroll.scroll_to(old_scroll);
                cx.notify();
            })
        });
        cx.run_until_parked();
        cx.simulate_input(if side == Side::Base {
            "First comment"
        } else {
            "Second comment"
        });
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let card = cx.debug_bounds(tag).expect("anchored comment");
        if side == Side::Base {
            assert!(card.right() <= pane.center().x);
        } else {
            assert!(card.left() >= pane.center().x);
        }
    }
    click(cx, "Notes");
    finish_transition(cx, crate::motion::PANEL_DURATION);
    click(cx, "Copy open notes");
    let export = cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap());
    assert_eq!(export.matches("Code review for branch").count(), 1);
    assert_eq!(export.matches("Reviewer note:").count(), 2);
    assert!(export.contains("First comment\n\nFile: "));
    let expected_base = cx.update(|_, cx| {
        format!(
            "Base: {} (merge base {})",
            view.read(cx).review.target,
            view.read(cx).review.base
        )
    });
    assert_eq!(export.matches(&expected_base).count(), 1);
    assert!(export.contains(&format!("{expected_base}\nReviewer note: First comment")));
    click(cx, "Delete");
    assert_eq!(State::load(data.path()).unwrap().notes.len(), 1);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| v.toggle_sidebar(w, cx));
        let relaunched = cx.new(|cx| Viewer::new(data.path().into(), w, cx));
        let new = relaunched.read(cx);
        assert_eq!(new.sidebar_slide.value(), 1.);
        assert_eq!(new.sidebar_size(w.viewport_size().width), px(348.));
    });
}

#[test]
fn annotation_ranges_and_fuzzy_paths() {
    use crate::{
        annotations::NoteIndex,
        git::{File, Kind, Line, Review},
        navigation::ranked_files,
        viewer::Row,
    };
    let file = |p: &str| File {
        versions: String::new(),
        path: p.into(),
        before: p.into(),
        status: 'M',
        added: 0,
        removed: 0,
        binary: false,
        lines: vec![],
        max_line_number: 0,
        gaps: vec![],
        compact: None,
        paired: vec![],
    };
    let mut review = Review {
        files: vec![
            file("a/parse.ts"),
            file("b/parse.ts"),
            file("parse.ts/tool.ts"),
        ],
        ..Review::default()
    };
    let f = &mut review.files[1];
    f.status = 'R';
    f.before = "legacy/parser.ts".into();
    assert_eq!(
        ranked_files(&review.files, &[0, 1, 2], "parse.ts")[..2],
        [0, 1]
    );
    assert_eq!(ranked_files(&review.files, &[0, 1, 2], "lgcprsr"), vec![1]);
    assert!(ranked_files(&review.files, &[0, 2], "lgcprsr").is_empty());
    review.files[0].lines = [
        (Kind::Delete, Some(10), None, "old λvalue"),
        (Kind::Add, None, Some(10), "new λvalue"),
        (Kind::Context, Some(11), Some(11), "next é"),
    ]
    .into_iter()
    .map(|(kind, old, new, text)| Line {
        kind,
        old,
        new,
        text: text.into(),
        has_newline: false,
        tokens: vec![],
        base_tokens: None,
    })
    .collect();
    let from = Pos {
        file: 0,
        side: Side::Base,
        line: 0,
        byte: 4,
    };
    let to = Pos {
        line: 2,
        byte: 4,
        ..from
    };
    let base = Note::from_range(&review, from, to).unwrap();
    let source = Note::from_range(
        &review,
        Pos {
            side: Side::Source,
            line: 1,
            ..from
        },
        Pos {
            side: Side::Source,
            ..to
        },
    )
    .unwrap();
    let short =
        Note::from_range(&review, Pos { byte: 6, ..from }, Pos { byte: 8, ..from }).unwrap();
    let notes = vec![base, source, short];
    let anchors = notes.iter().map(|n| n.locate(&review)).collect::<Vec<_>>();
    let index = NoteIndex::build(&review, &notes, &anchors);
    assert_eq!(index.ranges(0, 0, Some(Side::Base)), vec![4..11, 6..8]);
    assert!(index.ranges(0, 1, Some(Side::Base)).is_empty());
    assert_eq!(index.ranges(0, 1, Some(Side::Source)), vec![4..11]);
    assert_eq!(index.ranges(0, 2, None), vec![0..4, 0..4]);
    let mut paired = vec![
        Row::Code(0, Some(0), Some(1)),
        Row::Code(0, Some(2), Some(2)),
    ];
    index.add_rows(&mut paired, None);
    assert_eq!(
        paired,
        vec![
            Row::Code(0, Some(0), Some(1)),
            Row::Note(0, 2),
            Row::Code(0, Some(2), Some(2)),
            Row::Note(0, 0),
            Row::Note(0, 1)
        ]
    );
}

#[gpui::test]
fn first_comparison_uses_the_saved_layout_while_loading(cx: &mut gpui::TestAppContext) {
    use crate::fonts::InterfaceFont;
    use crate::viewer::Viewer;
    use gpui::{prelude::*, px};
    const ILLUSTRATION: &str = "Review state illustration";
    const MESSAGES: [&str; 3] = [
        "No changes to review",
        "All files are filtered",
        "Couldn’t load comparison",
    ];
    let check_layout = |window: &mut gpui::VisualTestContext, message, zoom: f32| {
        let illustration = window.debug_bounds(ILLUSTRATION).unwrap();
        let label = window.debug_bounds(message).unwrap();
        assert!((illustration.size.width - px(130. * zoom)).abs() <= px(1.));
        assert!((illustration.size.height - px(96. * zoom)).abs() <= px(1.));
        assert!((label.top() - illustration.bottom() - px(4. * zoom)).abs() <= px(1.));
        assert!(
            (label.size.height - px(20. * zoom)).abs() <= px(1.),
            "{message} {label:?} at {zoom}"
        );
        assert!((label.center().x - illustration.center().x).abs() <= px(1.));
    };
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    run(root, &["init", "-q", "-b", "main"]);
    run(root, &["config", "user.name", "Reviewer"]);
    run(root, &["config", "user.email", "test@example.invalid"]);
    run(root, &["config", "commit.gpgsign", "false"]);
    fs::write(root.join("base.ts"), "export {};\n").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    fs::write(root.join("change.ts"), "export const count = 1;\n").unwrap();
    commit(root, "change");
    cx.update(|cx| {
        crate::fonts::register(cx).unwrap();
        gpui_component::init(cx);
    });
    run(root, &["branch", "unchanged", "main"]);
    for (theme, split, branch, exclude, expected) in [
        ("GitHub Light", true, "feature", "", "sidebar-0"),
        (
            "GitHub Dark",
            false,
            "unchanged",
            "",
            "No changes to review",
        ),
        (
            "GitHub Light",
            false,
            "feature",
            "*.ts",
            "All files are filtered",
        ),
        (
            "GitHub Dark",
            true,
            "feature",
            "",
            "Couldn’t load comparison",
        ),
    ] {
        run(root, &["switch", "-q", branch]);
        let data = tempfile::tempdir().unwrap();
        let missing = expected == "Couldn’t load comparison";
        State {
            preferences: crate::store::Preferences {
                repo: if missing {
                    root.join("missing")
                } else {
                    root.into()
                },
                theme: theme.into(),
                split,
                exclude: exclude.into(),
                ..Default::default()
            },
            ..Default::default()
        }
        .save(data.path())
        .unwrap();
        let window = cx.add_empty_window();
        let view = window.update(|w, cx| {
            let view = cx.new(|cx| Viewer::new(data.path().into(), w, cx));
            w.replace_root(cx, |w, cx| gpui_component::Root::new(view.clone(), w, cx));
            w.draw(cx).clear();
            assert!(view.read(cx).startup_elapsed().is_some());
            assert_eq!(view.read(cx).colors.dark, theme == "GitHub Dark");
            view
        });
        let find = window.debug_bounds("Open Find").unwrap();
        let heading = window.debug_bounds("Files changed heading").unwrap();
        assert!(window.debug_bounds("Startup tree").unwrap().top() >= heading.bottom());
        let pane = window.debug_bounds("Diff pane").unwrap();
        let header = window.debug_bounds("Startup header").unwrap();
        let first = window.debug_bounds("Startup hidden lines 0").unwrap();
        let second = window.debug_bounds("Startup hidden lines 1").unwrap();
        let third = window.debug_bounds("Startup hidden lines 2").unwrap();
        assert_eq!(header.top(), pane.top());
        assert_eq!(first.top(), header.bottom());
        for band in [header, first, second, third] {
            assert_eq!(band.size.height, px(40.));
        }
        assert_eq!(second.top() - first.bottom(), px(100.));
        assert_eq!(third.top() - second.bottom(), px(300.));
        assert!(window.debug_bounds("Startup code 2").unwrap().bottom() > pane.bottom());
        assert_eq!(
            window.debug_bounds("Startup right column 0").is_some(),
            split
        );
        assert!(window.debug_bounds(ILLUSTRATION).is_none());
        window.run_until_parked();
        assert!(window.debug_bounds(expected).is_some(), "{expected}");
        assert_eq!(window.debug_bounds("Open Find"), Some(find));
        assert_eq!(window.debug_bounds("Files changed heading"), Some(heading));
        if MESSAGES.contains(&expected) {
            check_layout(window, expected, 1.);
        } else {
            assert!(window.debug_bounds(ILLUSTRATION).is_none());
            for message in MESSAGES {
                assert!(window.debug_bounds(message).is_none());
            }
        }
        window.update(|_, cx| {
            view.update(cx, |v, cx| {
                assert!(v.startup_elapsed().is_none());
                let rows = v.rows.clone();
                v.refresh(cx);
                assert!(v.pending.is_some() && v.startup_elapsed().is_none());
                assert_eq!(v.rows, rows);
            })
        });
        window.run_until_parked();
        if MESSAGES.contains(&expected) {
            window.update(|w, cx| {
                view.update(cx, |v, cx| {
                    v.select_interface_font(InterfaceFont::Manrope, cx);
                    v.change_zoom(1, w, cx);
                    assert_eq!(v.state.interface_font, InterfaceFont::Manrope);
                })
            });
            window.run_until_parked();
            check_layout(window, expected, 1.1);
        }
    }
}

fn review_state_tree(path: &str) -> resvg::usvg::Tree {
    use crate::icons::TablerAssets;
    use gpui::AssetSource;
    use resvg::usvg;

    let bytes = TablerAssets.load(path).unwrap().unwrap();
    usvg::Tree::from_data(&bytes, &usvg::Options::default()).unwrap()
}

#[test]
fn review_state_images_follow_theme_and_swatch_changes() {
    use crate::review_state::ReviewState;
    use resvg::tiny_skia;

    let folder = |palette| {
        let path = ReviewState::NoFiles.asset_path(palette);
        let tree = review_state_tree(&path);
        let mut pixels = tiny_skia::Pixmap::new(130, 96).unwrap();
        resvg::render(
            &tree,
            tiny_skia::Transform::identity(),
            &mut pixels.as_mut(),
        );
        (path, pixels)
    };
    let custom = |accent, background| {
        Palette::with_colors(THEMES[0], false, InterfaceColors { accent, background })
    };
    let light = Palette::new(THEMES[0], false);
    let dark = Palette::new(THEMES[0], true);
    let (path, pixels) = folder(light);
    let rose = custom(ColorChoice::Rose, ColorChoice::Theme);
    // The folder's left cheek should take on some of the accent at normal size.
    assert_ne!(pixels.pixel(47, 58), folder(rose).1.pixel(47, 58));
    for palette in [
        rose,
        custom(ColorChoice::Theme, ColorChoice::Teal),
        Palette::new("Solarized Light", false),
        dark,
    ] {
        let (changed_path, changed_pixels) = folder(palette);
        assert_ne!(path, changed_path);
        assert_ne!(pixels, changed_pixels);
    }
    assert_ne!(folder(dark), folder(Palette::new("Dracula", true)));
    assert_eq!(folder(Palette::new("GitHub Light", false)), (path, pixels));
    assert_eq!(
        ReviewState::EmptyGroup.asset_path(light),
        ReviewState::NoChanges.asset_path(light)
    );
}

#[test]
fn review_state_assets_render_with_the_active_palette() {
    use crate::{review_state::ReviewState, theme::contrast};
    use resvg::{tiny_skia, usvg};

    fn check_shadow_on_backgrounds(tree: &usvg::Tree, palette: Palette) {
        let mut pixels = tiny_skia::Pixmap::new(130, 96).unwrap();
        for surface in [
            palette.bg,
            palette.panel,
            palette.surface(crate::theme::Surface::SidePanel),
        ] {
            let [_, r, g, b] = surface.to_be_bytes();
            pixels.fill(tiny_skia::Color::from_rgba8(r, g, b, 255));
            resvg::render(tree, tiny_skia::Transform::identity(), &mut pixels.as_mut());
            let pixel = pixels.pixel(65, 86).unwrap();
            let [_, r, g, b] = crate::theme::mix(surface, palette.dim, 15).to_be_bytes();
            // The renderer rounds channels to bytes, while mix truncates.
            assert!(
                pixel.red().abs_diff(r) <= 1
                    && pixel.green().abs_diff(g) <= 1
                    && pixel.blue().abs_diff(b) <= 1,
                "shadow on {surface:06x}: {pixel:?}"
            );
        }
    }

    fn check_decorative_stroke(pixels: &tiny_skia::Pixmap, state: ReviewState, p: Palette) {
        // Sample a folder ray or a line on the front sheet at 2× scale.
        let (x, y) = match state {
            ReviewState::NoRepository | ReviewState::NoFiles => (22, 83),
            ReviewState::NoChanges => (96, 126),
            _ => return,
        };
        let pixel = pixels.pixel(x, y).unwrap();
        assert_eq!(pixel.alpha(), 255);
        let stroke = u32::from_be_bytes([0, pixel.red(), pixel.green(), pixel.blue()]);
        for surface in [p.bg, p.panel, p.tint, p.layer] {
            let ratio = contrast(stroke, surface);
            assert!(
                ratio >= 2.0 && ratio < contrast(p.accent, surface),
                "{}: {stroke:06x} on {surface:06x} ({ratio:.2})",
                state.title()
            );
        }
    }

    // Include a swatch matching the original SVG outline.
    let outline = ColorChoice::Custom(0x526172);
    for (name, dark, accent, background) in [
        (THEMES[0], false, ColorChoice::Rose, ColorChoice::Theme),
        (THEMES[0], false, outline, ColorChoice::Theme),
        (THEMES[0], true, ColorChoice::Teal, ColorChoice::Rose),
        (
            "Solarized Light",
            false,
            ColorChoice::Theme,
            ColorChoice::Custom(0),
        ),
        ("Monokai", true, ColorChoice::Theme, ColorChoice::Theme),
        ("Dracula", true, ColorChoice::Blue, ColorChoice::Lilac),
        (THEMES[0], false, ColorChoice::Custom(0), ColorChoice::Theme),
        (
            THEMES[0],
            true,
            ColorChoice::Custom(0xffffff),
            ColorChoice::Theme,
        ),
    ] {
        let p = Palette::with_colors(name, dark, InterfaceColors { accent, background });
        if accent == outline {
            assert_eq!(p.accent, 0x526172);
        }
        let gold = if dark { 0x4b3827 } else { 0xf7e8ca };
        let orange = if dark { 0xd3a677 } else { 0xad7139 };
        let pencil = if dark { 0xa8b5c8 } else { 0x526172 };
        for (state, colors, cheeks) in [
            (
                ReviewState::NoRepository,
                &[p.layer, p.tint][..],
                Some((p.tint, (96, 118), (158, 117))),
            ),
            (
                ReviewState::NoFiles,
                &[p.layer, p.tint],
                Some((p.tint, (94, 116), (156, 115))),
            ),
            (
                ReviewState::NoChanges,
                &[p.bg, p.tint],
                Some((p.bg, (66, 104), (121, 101))),
            ),
            (ReviewState::Filtered, &[p.bg, p.tint], None),
            (ReviewState::LoadError, &[p.bg, p.del_bg, p.minus], None),
            (
                ReviewState::NoNotes,
                &[p.bg, gold, orange, pencil],
                Some((p.bg, (69, 98), (135, 95))),
            ),
        ] {
            let path = state.asset_path(p);
            let tree = review_state_tree(&path);
            let size = tree.size().to_int_size();
            assert_eq!((size.width(), size.height()), (130, 96), "{path}");
            let mut pixels = tiny_skia::Pixmap::new(260, 192).unwrap();
            resvg::render(
                &tree,
                tiny_skia::Transform::from_scale(2., 2.),
                &mut pixels.as_mut(),
            );
            assert_eq!(pixels.pixels()[0].alpha(), 0, "{path}");
            // (65, 86) is inside every ground shadow, clear of the characters.
            let [_, r, g, b] = p.dim.to_be_bytes();
            let alpha = (0.15_f32 * 255.).round() as u8;
            let shadow = tiny_skia::ColorU8::from_rgba(r, g, b, alpha).premultiply();
            assert_eq!(pixels.pixel(130, 172), Some(shadow), "{path}");
            check_shadow_on_backgrounds(&tree, p);
            check_decorative_stroke(&pixels, state, p);
            if let Some((face, (x, y), (rx, ry))) = cheeks {
                let blush = pixels.pixel(x, y).unwrap();
                assert_eq!(Some(blush), pixels.pixel(rx, ry), "{path} cheeks");
                assert_eq!(blush.alpha(), 255);
                let (r, g, b) = (blush.red(), blush.green(), blush.blue());
                assert!(r > b && b > g, "{path} blush {blush:?}");
                assert!(
                    contrast(u32::from_be_bytes([0, r, g, b]), face) >= 1.2,
                    "{path}"
                );
            }
            if matches!(
                state,
                ReviewState::Filtered | ReviewState::NoFiles | ReviewState::NoRepository
            ) {
                // Leave clear space above the shadow and below its lowest edge.
                assert_eq!(pixels.pixel(130, 166).unwrap().alpha(), 0, "{path}");
                let bottom = pixels.pixels().last_chunk::<260>().unwrap();
                assert!(bottom.iter().all(|pixel| pixel.alpha() == 0), "{path}");
            }
            for &color in [p.dim].iter().chain(colors) {
                assert!(
                    pixels.pixels().iter().any(|pixel| {
                        [pixel.alpha(), pixel.red(), pixel.green(), pixel.blue()]
                            == (0xff00_0000 | color).to_be_bytes()
                    }),
                    "{path} is missing {color:06x}"
                );
            }
        }
    }
}

fn check_tree_bottom_edge(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<crate::viewer::Viewer>,
) {
    use crate::navigation::{Entry, TREE_ROW_HEIGHT};
    use gpui::{ScrollDelta, ScrollWheelEvent, point, px};
    let bounds = cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            let bounds = v.sidebar_scroll.bounds();
            assert!((bounds.bottom() - w.viewport_size().height).abs() <= px(0.5));
            let index = v
                .tree
                .rows()
                .iter()
                .position(|r| matches!(r.entry, Entry::File(28)))
                .unwrap();
            // Leave just six points of this file inside the window.
            v.sidebar_scroll.set_offset(point(
                px(0.),
                bounds.size.height - px(TREE_ROW_HEIGHT) * index - px(6.),
            ));
            cx.notify();
            bounds
        })
    });
    cx.run_until_parked();
    let file = cx.debug_bounds("sidebar-28").unwrap();
    assert_eq!(file.top(), bounds.bottom() - px(6.));
    cx.simulate_click(
        point(file.center().x, bounds.bottom() - px(3.)),
        Default::default(),
    );
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| view.read(cx).active_file), Some(28));

    let check_last = |cx: &mut gpui::VisualTestContext, selector| {
        cx.simulate_event(ScrollWheelEvent {
            position: bounds.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-5000.))),
            ..Default::default()
        });
        cx.run_until_parked();
        let last = cx.debug_bounds(selector).unwrap();
        assert_eq!(last.size.height, px(TREE_ROW_HEIGHT));
        let pane = cx.debug_bounds("Diff pane").unwrap();
        assert_eq!(last.bottom(), pane.bottom());
        assert_eq!(cx.debug_bounds("tree-bar").unwrap().bottom(), pane.bottom());
        let before =
            cx.update(|_, cx| (view.read(cx).active_file, view.read(cx).tree.rows().len()));
        cx.simulate_click(
            point(last.center().x, last.bottom() + px(4.)),
            Default::default(),
        );
        cx.run_until_parked();
        assert_eq!(
            before,
            cx.update(|_, cx| (view.read(cx).active_file, view.read(cx).tree.rows().len()))
        );
    };
    check_last(cx, "sidebar-39");
    let exclude = cx.update(|_, cx| view.read(cx).ui.exclude.clone());
    let original = cx.update(|_, cx| exclude.read(cx).value().to_string());
    cx.update(|w, cx| exclude.update(cx, |s, cx| s.set_value("**/module39/**", w, cx)));
    cx.run_until_parked();
    check_last(cx, "sidebar-38");
    // Clear the TypeScript server notice to reach the folder underneath.
    if cx.update(|_, cx| view.read(cx).server_notices.current().is_some()) {
        let close = cx.debug_bounds("Dismiss server toast").unwrap();
        cx.simulate_click(close.center(), Default::default());
        cx.run_until_parked();
        advance_animation(cx, 300);
        assert!(cx.update(|_, cx| view.read(cx).server_notices.current().is_none()));
    }
    let folder = cx.debug_bounds("folder-src/module38").unwrap();
    cx.simulate_click(folder.center(), Default::default());
    cx.run_until_parked();
    check_last(cx, "folder-src/module38");
    assert_eq!(cx.update(|_, cx| view.read(cx).tree.matching_count), 39);
    let folder = cx.debug_bounds("folder-src/module38").unwrap();
    cx.simulate_click(folder.center(), Default::default());
    cx.update(|w, cx| exclude.update(cx, |s, cx| s.set_value(original, w, cx)));
    cx.run_until_parked();
}

#[test]
fn an_existing_shortcut_keeps_command_d_after_upgrade() {
    use crate::shortcuts::Command::{Notes, WorkspaceView};
    let data = tempfile::tempdir().unwrap();
    fs::write(
        data.path().join("review.json"),
        r#"{"shortcuts":{"Notes":"cmd-d"}}"#,
    )
    .unwrap();
    let state = State::load(data.path()).unwrap();
    assert_eq!(state.shortcuts.hint(Notes), "⌘D");
    assert!(state.shortcuts.hint(WorkspaceView).is_empty());
    state.save(data.path()).unwrap();
    assert!(
        State::load(data.path())
            .unwrap()
            .shortcuts
            .hint(WorkspaceView)
            .is_empty()
    );
    assert_eq!(State::default().shortcuts.hint(WorkspaceView), "⌘D");
}

#[gpui::test]
fn narrow_file_trees_scroll_only_vertically(cx: &mut gpui::TestAppContext) {
    use crate::viewer::Viewer;
    use gpui::{MouseButton, ScrollDelta, ScrollWheelEvent, point, prelude::*, px, size};
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    run(root, &["init", "-qb", "main"]);
    run(root, &["config", "user.name", "Reviewer"]);
    run(root, &["config", "user.email", "review@example.invalid"]);
    run(
        root,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "Base",
        ],
    );
    run(root, &["switch", "-qc", "topic"]);
    let directory = Path::new("a-deeply-nested/repository/directory/with/a/long/name/to-truncate");
    let dir = root.join(directory);
    fs::create_dir_all(&dir).unwrap();
    for i in 0..40 {
        fs::write(
            dir.join(format!("{i:02}-long-file-name-for-a-narrow-tree.rs")),
            "fn f() {}\n",
        )
        .unwrap();
    }
    run(root, &["config", "commit.gpgsign", "false"]);
    commit(root, "Add files");
    let data = tempfile::tempdir().unwrap();
    State {
        preferences: crate::store::Preferences {
            repo: root.into(),
            sidebar_width: 220.,
            zoom: crate::zoom::Zoom::default().stepped(1).stepped(1),
            ..Default::default()
        },
        ..Default::default()
    }
    .save(data.path())
    .unwrap();
    cx.update(|cx| {
        crate::fonts::register(cx).unwrap();
        gpui_component::init(cx);
        crate::bind_review_keys(cx);
    });
    let mut view = None;
    let (_, cx) = cx.add_window_view(|w, cx| {
        let v = cx.new(|cx| Viewer::new(data.path().into(), w, cx));
        view = Some(v.clone());
        gpui_component::Root::new(v, w, cx)
    });
    let view = view.unwrap();
    cx.simulate_resize(size(px(850.), px(540.)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.review.files[0].added = 123456;
            v.review.files[0].removed = 98765;
            v.refilter(cx);
        })
    });
    cx.run_until_parked();
    for files in [false, true] {
        if files {
            cx.simulate_keystrokes("cmd-d");
            cx.run_until_parked();
            let folder = cx.debug_bounds("folder-name-0").unwrap();
            cx.simulate_click(folder.center(), Default::default());
            cx.run_until_parked();
        }
        let row = if files { "tracked-0" } else { "sidebar-0" };
        let bounds = cx.update(|_, cx| view.read(cx).tree_scroll().bounds());
        let before = cx.debug_bounds(row).unwrap();
        assert_eq!(before.size.width, bounds.size.width);
        let track = cx.debug_bounds("tree-bar").unwrap();
        let content = if files { "tracked-name-0" } else { "counts-0" };
        let label = cx.debug_bounds(content).unwrap();
        assert!(label.right() < track.left());
        for (dx, dy) in [(-120., 0.), (-120., -12.)] {
            let old = cx.update(|_, cx| view.read(cx).tree_scroll().offset());
            cx.simulate_event(ScrollWheelEvent {
                position: bounds.center(),
                delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
                ..Default::default()
            });
            cx.run_until_parked();
            let new = cx.update(|_, cx| view.read(cx).tree_scroll().offset());
            assert_eq!(new, point(px(0.), old.y + px(dy)));
            assert_eq!(cx.debug_bounds(row).unwrap().left(), before.left());
            assert_eq!(cx.debug_bounds(content).unwrap().right(), label.right());
        }
    }
    // Check the shared scrollbar alignment at every zoom and both sidebar width limits.
    cx.simulate_resize(size(px(2200.), px(950.)));
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            while v.state.zoom.stepped(-1) != v.state.zoom {
                v.change_zoom(-1, w, cx);
            }
            v.switch_view(false, w, cx);
        })
    });
    cx.run_until_parked();
    let scale = cx.update(|w, _| w.scale_factor());
    let filters = cx.debug_bounds("Filters").unwrap();
    cx.simulate_click(filters.center(), Default::default());
    finish_transition(cx, crate::motion::FILTER_DURATION);
    loop {
        for width in [220., 540.] {
            for files in [true, false] {
                let zoom = cx.update(|w, cx| {
                    view.update(cx, |v, cx| {
                        v.state.sidebar_width = width;
                        v.switch_view(files, w, cx);
                        v.tree_scroll()
                            .base_handle()
                            .set_offset(point(px(0.), px(0.)));
                        cx.notify();
                        v.state.zoom
                    })
                });
                advance_animation(cx, WORKSPACE_MS);
                let track = cx.debug_bounds("tree-bar").unwrap();
                let tree = cx.update(|_, cx| view.read(cx).tree_scroll().bounds());
                assert_eq!(track.top(), tree.top());
                assert_eq!(tree.bottom(), px(950.));
                let divider = cx.debug_bounds("Resize sidebar").unwrap();
                let indicator = cx.debug_bounds("Resize indicator").unwrap();
                let document = if files { "File pane" } else { "Diff pane" };
                let pane = cx.debug_bounds(document).unwrap();
                assert_eq!(track.bottom(), pane.bottom());
                let row = cx
                    .debug_bounds(if files { "tracked-0" } else { "sidebar-0" })
                    .unwrap();
                let label = cx
                    .debug_bounds(if files { "tracked-name-0" } else { "counts-0" })
                    .unwrap();
                // GPUI snaps each edge independently at fractional zoom.
                let snapped = |points| (zoom.px(points) * scale).round() / scale;
                let divider_x = width + 2.;
                let track_x = divider_x - 8.;
                assert!(label.right() <= track.right() - zoom.px(12.));
                assert_eq!(track.left(), snapped(track_x));
                assert_eq!(track.right(), divider.left());
                assert_eq!(divider.left(), snapped(divider_x));
                assert_eq!(indicator.origin, divider.origin);
                assert_eq!(indicator.right(), snapped(divider_x + 2.));
                assert_eq!(indicator.size.height, divider.size.height);
                assert_eq!(row.right(), track.left());
                if !files {
                    assert_eq!(label.right(), snapped(track_x - 10.));
                    let filter = cx.debug_bounds("Filter options").unwrap();
                    let filter_track = cx.debug_bounds("filters-bar").unwrap();
                    assert_eq!(filter.right(), row.right());
                    assert_eq!(filter_track.top(), filter.top());
                    assert_eq!(filter_track.bottom(), filter.bottom());
                    assert_eq!(filter_track.left(), track.left());
                    assert_eq!(filter_track.right(), track.right());
                }
                assert_eq!(divider.right(), pane.left());
                assert_eq!(pane.left(), snapped(width + 12.));
                if width == 220. {
                    // Hover outside the painted line and reverse before it finishes growing.
                    let edge = point(divider.right() - px(1.), divider.center().y);
                    for position in [edge, pane.center(), edge] {
                        cx.simulate_mouse_move(position, None, Default::default());
                        advance_animation(cx, 25);
                        assert_eq!(cx.debug_bounds("Resize sidebar"), Some(divider));
                        assert_eq!(cx.debug_bounds("Resize indicator"), Some(indicator));
                        assert_eq!(
                            cx.update(|_, cx| view.read(cx).tree_scroll().bounds()),
                            tree
                        );
                        assert_eq!(cx.debug_bounds(document), Some(pane));
                    }
                    let drag = |cx: &mut gpui::VisualTestContext, from, to| {
                        cx.simulate_mouse_move(from, None, Default::default());
                        cx.simulate_mouse_down(from, MouseButton::Left, Default::default());
                        cx.simulate_mouse_move(to, Some(MouseButton::Left), Default::default());
                        cx.simulate_mouse_up(to, MouseButton::Left, Default::default());
                        cx.run_until_parked();
                    };
                    cx.simulate_event(ScrollWheelEvent {
                        position: row.center(),
                        delta: ScrollDelta::Pixels(point(px(0.), -zoom.px(4.))),
                        ..Default::default()
                    });
                    cx.run_until_parked();
                    let thumb = point(track.center().x, track.top() + zoom.px(12.));
                    drag(cx, thumb, point(thumb.x, track.bottom() - px(2.)));
                    let offset = cx.update(|_, cx| view.read(cx).tree_scroll().offset());
                    assert!(offset.y < -zoom.px(4.));
                    let last = cx
                        .debug_bounds(if files { "tracked-39" } else { "sidebar-39" })
                        .unwrap();
                    assert!((last.bottom() - pane.bottom()).abs() <= px(1.));
                    let grip = point(indicator.center().x, thumb.y);
                    drag(cx, grip, point(grip.x + zoom.px(20.), grip.y));
                    cx.update(|_, cx| {
                        let v = view.read(cx);
                        assert!((v.state.sidebar_width - 240.).abs() < 0.001);
                        assert_eq!(v.tree_scroll().offset(), offset);
                    });
                }
            }
        }
        let changed = cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                let before = v.state.zoom;
                v.change_zoom(1, w, cx);
                v.state.zoom != before
            })
        });
        if !changed {
            break;
        }
    }
}

#[gpui::test]
fn tree_and_pickers_reach_the_last_result(cx: &mut gpui::TestAppContext) {
    use crate::{
        navigation::Entry,
        viewer::{Row, Viewer},
    };
    use gpui::{ListOffset, prelude::*, px, size};
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    run(root, &["init", "-q", "-b", "main"]);
    run(root, &["config", "user.name", "Reviewer"]);
    run(root, &["config", "user.email", "test@example.invalid"]);
    run(root, &["config", "commit.gpgsign", "false"]);
    fs::write(root.join("base.txt"), "base").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    for i in 0..40 {
        let dir = root.join(format!("src/module{i:02}"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("index.ts"), "export const item = 1;\n".repeat(42)).unwrap();
    }
    commit(root, "modules");
    for n in 0..10 {
        run(
            root,
            &["commit", "--allow-empty", "-qm", &format!("Checkpoint {n}")],
        );
    }
    for i in 0..16 {
        run(root, &["branch", &format!("review-{i:02}")]);
    }
    let data = tempfile::tempdir().unwrap();
    State::for_repo(root).save(data.path()).unwrap();
    cx.update(|cx| {
        crate::fonts::register(cx).unwrap();
        gpui_component::init(cx);
        crate::bind_review_keys(cx);
    });
    let mut view = None;
    let (_, cx) = cx.add_window_view(|w, cx| {
        let v = cx.new(|cx| Viewer::new(data.path().into(), w, cx));
        view = Some(v.clone());
        gpui_component::Root::new(v, w, cx)
    });
    let view = view.unwrap();
    cx.simulate_resize(size(px(850.), px(540.)));
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(199));
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| view.read(cx).prepared_histories()), 0);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| view.read(cx).prepared_histories()), 2);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.tree.toggle(Path::new("src/module39"));
            let item_ix = v
                .rows
                .iter()
                .position(|r| *r == Row::Code(39, Some(5), None))
                .unwrap();
            v.scroll.scroll_to(ListOffset {
                item_ix,
                offset_in_item: px(2.),
            });
            cx.notify();
        })
    });
    cx.run_until_parked();
    let last = cx.debug_bounds("sidebar-39").unwrap();
    cx.update(|w, cx| {
        let v = view.read(cx);
        assert_eq!(v.active_file, Some(39));
        assert!(
            v.tree
                .rows()
                .iter()
                .any(|r| matches!(r.entry, Entry::File(39)))
        );
        let tree = v.sidebar_scroll.bounds();
        assert!((tree.bottom() - w.viewport_size().height).abs() <= px(1.));
        assert!(last.bottom() <= tree.bottom() && last.top() >= tree.top());
    });
    let old = cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            let file = &mut v.review.files[39];
            let original = (file.path.clone(), file.added, file.removed);
            file.path.set_file_name(
                "長いレビューファイル名-VeryLongFilenameForTheFileTreeAndLargeCounters.tsx",
            );
            file.added = 123456;
            file.removed = 87654;
            cx.notify();
            original
        })
    });
    cx.run_until_parked();
    let name = cx.debug_bounds("sidebar-name-39").unwrap();
    let counts = cx.debug_bounds("counts-39").unwrap();
    let status = cx.debug_bounds("sidebar-status-39").unwrap();
    assert!(
        name.right() <= status.left()
            && status.right() <= counts.left()
            && counts.right() <= last.right()
    );
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            let f = &mut v.review.files[39];
            let text: gpui::SharedString = f.name().to_owned().into();
            let mut run = w.text_style().to_run(text.len());
            run.font.family = v.state.interface_font.family().into();
            let full = w
                .text_system()
                .shape_line(text, px(12.), std::slice::from_ref(&run), None);
            let display = Viewer::fit_filename(&full, run, name.size.width, w);
            assert!(display.text.ends_with('…') && display.width <= name.size.width);
            (f.path, f.added, f.removed) = old;
            cx.notify();
        })
    });
    cx.run_until_parked();
    let offset = cx.update(|_, cx| view.read(cx).sidebar_scroll.offset());
    assert!(cx.update(|_, cx| view.read(cx).tree_edge.scrolled()));
    let initial = cx.debug_bounds("Diff pane").unwrap();
    cx.simulate_keystrokes("cmd-b");
    finish_transition(cx, crate::motion::PANEL_DURATION);
    let wide = cx.debug_bounds("Diff pane").unwrap();
    assert_eq!(wide.left(), px(crate::viewer::PANE_GAP));
    assert_eq!(initial.left() - wide.left(), px(300.));
    let show = cx.debug_bounds("Show file sidebar (⌘B)").unwrap();
    cx.simulate_click(show.center(), Default::default());
    finish_transition(cx, crate::motion::PANEL_DURATION);
    assert_eq!(initial, cx.debug_bounds("Diff pane").unwrap());
    assert_eq!(
        offset,
        cx.update(|_, cx| view.read(cx).sidebar_scroll.offset())
    );
    // A manual sidebar scroll stays put while the same diff header is pinned.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.sidebar_scroll
                .scroll_to_item(0, gpui::ScrollStrategy::Top);
            cx.notify()
        })
    });
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| view.read(cx).sidebar_scroll.offset().y),
        px(0.)
    );
    assert!(!cx.update(|_, cx| view.read(cx).tree_edge.scrolled()));
    let tree = cx.update(|_, cx| view.read(cx).sidebar_scroll.bounds());
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: tree.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-12.))),
        ..Default::default()
    });
    cx.run_until_parked();
    let track = cx.debug_bounds("tree-bar").unwrap();
    let start = gpui::point(track.left() - px(3.), tree.top() + px(12.));
    let end = gpui::point(start.x, track.bottom() - px(2.));
    cx.simulate_mouse_move(start, None, Default::default());
    cx.run_until_parked();
    cx.simulate_mouse_down(start, gpui::MouseButton::Left, Default::default());
    cx.simulate_mouse_move(end, Some(gpui::MouseButton::Left), Default::default());
    cx.simulate_mouse_up(end, gpui::MouseButton::Left, Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(tree, v.sidebar_scroll.bounds());
        assert_eq!(
            -v.sidebar_scroll.offset().y,
            v.sidebar_scroll.max_offset().height
        );
        assert_eq!(v.active_file, Some(39));
    });
    for (width, height) in [(850., 540.), (1440., 900.)] {
        cx.simulate_resize(size(px(width), px(height)));
        cx.run_until_parked();
        check_tree_bottom_edge(cx, &view);
        for branch in [false, true] {
            for keyboard in [false, true] {
                let open = |cx: &mut gpui::VisualTestContext| {
                    if branch {
                        let trigger = cx.debug_bounds("Source").unwrap();
                        cx.simulate_click(trigger.center(), Default::default());
                    } else {
                        cx.simulate_keystrokes("cmd-p");
                    }
                    cx.run_until_parked();
                    advance_animation(cx, 150);
                };
                open(cx);
                let popup_name = if branch {
                    "Branch picker"
                } else {
                    "Quick Open"
                };
                let queries = if branch {
                    [("not-in-results", 0), ("review-15", 1), ("review-", 16)]
                } else {
                    [
                        ("not-in-results", 0),
                        ("module39/index.ts", 1),
                        ("index.ts", 40),
                    ]
                };
                let top = cx.debug_bounds(popup_name).unwrap().top();
                for (query, expected) in queries {
                    cx.update(|w, cx| {
                        let ui = &view.read(cx).ui;
                        let field = if branch { &ui.branches } else { &ui.quick }.clone();
                        field.update(cx, |s, cx| s.set_value(query, w, cx));
                    });
                    cx.run_until_parked();
                    assert_eq!(
                        cx.update(|_, cx| view.read(cx).picker.as_ref().unwrap().results.len()),
                        expected
                    );
                    let popup = cx.debug_bounds(popup_name).unwrap();
                    let search = cx.debug_bounds("Picker search").unwrap();
                    assert_eq!(
                        (search.top(), search.left(), search.right()),
                        (popup.top(), popup.left(), popup.right())
                    );
                    assert!(
                        !cx.update(|_, cx| view.read(cx).picker.as_ref().unwrap().edge.scrolled())
                    );
                    assert_eq!(popup.top(), top);
                    assert!(popup.bottom() <= px(height));
                    if expected == 0 {
                        cx.simulate_keystrokes("enter");
                        assert!(cx.update(|_, cx| view.read(cx).picker.is_some()));
                    }
                    if expected == 1 {
                        let handle = cx
                            .update(|_, cx| view.read(cx).picker.as_ref().unwrap().scroll.clone());
                        let results = handle.bounds();
                        assert_eq!(results.left(), popup.left());
                        assert_eq!(results.right(), popup.right());
                        let viewport = cx.debug_bounds("Picker viewport").unwrap();
                        assert_eq!(viewport.top(), search.bottom());
                        assert_eq!(viewport.bottom(), popup.bottom());
                        assert_eq!(results, viewport);
                        assert_eq!(handle.max_offset().height, px(0.));
                        if keyboard {
                            cx.simulate_keystrokes("enter");
                        } else {
                            let last_row = handle.bounds();
                            cx.simulate_click(last_row.center(), Default::default());
                        }
                        cx.run_until_parked();
                        assert!(cx.update(|_, cx| view.read(cx).picker.is_none()));
                        open(cx);
                    }
                }
                let popup = cx.debug_bounds(popup_name).unwrap();
                let (last, count) = cx.update(|_, cx| {
                    let results = &view.read(cx).picker.as_ref().unwrap().results;
                    (*results.last().unwrap(), results.len())
                });
                if keyboard {
                    for _ in 1..count {
                        cx.simulate_keystrokes("down");
                    }
                } else {
                    cx.simulate_event(gpui::ScrollWheelEvent {
                        position: popup.center(),
                        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-3000.))),
                        ..Default::default()
                    });
                }
                cx.run_until_parked();
                assert!(cx.update(|_, cx| view.read(cx).picker.as_ref().unwrap().edge.scrolled()));
                let id = if branch {
                    format!("ref-{last}")
                } else {
                    format!("quick-file-{last}")
                };
                let bounds = cx
                    .debug_bounds(Box::leak(id.clone().into_boxed_str()))
                    .expect("last result is painted");
                assert_eq!(popup.right() - bounds.right(), px(8.));
                assert!(
                    (bounds.bottom() + px(8.) - popup.bottom()).abs() <= px(1.),
                    "{id} {bounds:?} {popup:?}"
                );
                assert_eq!(bounds.size.height, px(crate::navigation::PICKER_ROW_HEIGHT));
                if keyboard {
                    cx.simulate_keystrokes("enter");
                } else {
                    cx.simulate_click(bounds.center(), Default::default());
                }
                cx.run_until_parked();
                cx.update(|_, cx| {
                    let v = view.read(cx);
                    assert!(v.picker.is_none());
                    if branch {
                        assert_eq!(v.review.source, v.review.refs[last].name);
                    } else {
                        assert_eq!(v.active_file, Some(last));
                    }
                });
            }
        }
    }
    let click = |cx: &mut gpui::VisualTestContext, id| {
        let button = cx.debug_bounds(id).unwrap();
        cx.simulate_click(button.center(), Default::default());
        cx.run_until_parked();
    };
    for (width, height) in [(850., 540.), (1440., 900.)] {
        cx.simulate_resize(size(px(width), px(height)));
        for keyboard in [true, false] {
            click(cx, "Source");
            click(cx, "Source commit");
            let cached_history =
                cx.update(|_, cx| view.read(cx).picker.as_ref().unwrap().commits.clone());
            // Hold the initial history state for a frame independently of Git's speed.
            cx.update(|_, cx| {
                view.update(cx, |v, cx| {
                    v.picker.as_mut().unwrap().loading_history = true;
                    cx.notify();
                })
            });
            cx.run_until_parked();
            advance_animation(cx, 150);
            let loading = cx.debug_bounds("Commit picker").unwrap();
            let field = cx.debug_bounds("Picker search").unwrap();
            let spinner = cx.debug_bounds("Commit history spinner").unwrap();
            assert_eq!(
                loading.size.height,
                px(360.).min(px(height - 12.) - loading.top())
            );
            assert_eq!(spinner.center().x, loading.center().x);
            assert!(
                (spinner.center().y - (field.bottom() + loading.bottom()) / 2.).abs() <= px(1.)
            );
            cx.update(|_, cx| {
                view.update(cx, |v, cx| {
                    v.picker.as_mut().unwrap().loading_history = false;
                    cx.notify();
                })
            });
            cx.run_until_parked();
            let popup = cx.debug_bounds("Commit picker").unwrap();
            assert_eq!(popup.size.width, px(512.));
            let trigger = cx.debug_bounds("Source commit").unwrap();
            assert_eq!(popup.top(), trigger.bottom() + px(4.));
            assert!(popup.left() <= trigger.left() && popup.bottom() <= px(height));
            let field = cx.update(|_, cx| view.read(cx).ui.commits.clone());
            let query = |cx: &mut gpui::VisualTestContext, value: &str| {
                cx.update(|w, cx| field.update(cx, |s, cx| s.set_value(value.to_owned(), w, cx)));
                cx.run_until_parked();
            };
            query(cx, "zzzzzzzz");
            assert!(cx.update(|_, cx| view.read(cx).picker.as_ref().unwrap().results.is_empty()));
            query(cx, "Checkpoint 7");
            assert_eq!(
                cx.update(|_, cx| view.read(cx).picker.as_ref().unwrap().results.len()),
                1
            );
            let sha = cx.update(|_, cx| {
                view.read(cx)
                    .picker
                    .as_ref()
                    .unwrap()
                    .commits
                    .last()
                    .unwrap()
                    .sha
                    .clone()
            });
            query(cx, &sha);
            assert_eq!(
                cx.update(|_, cx| view.read(cx).picker.as_ref().unwrap().results.len()),
                1
            );
            query(cx, "Reviewer");
            let count = cx.update(|_, cx| view.read(cx).picker.as_ref().unwrap().results.len());
            assert_eq!(count, 11);
            if keyboard {
                for _ in 1..count {
                    cx.simulate_keystrokes("down");
                }
            } else {
                cx.simulate_event(gpui::ScrollWheelEvent {
                    position: popup.center(),
                    delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-3000.))),
                    ..Default::default()
                });
            }
            cx.run_until_parked();
            let last = cx.debug_bounds("commit-10").unwrap();
            assert_eq!(popup.right() - last.right(), px(8.));
            assert!((last.bottom() + px(8.) - popup.bottom()).abs() <= px(1.));
            let search = cx.debug_bounds("Picker search").unwrap();
            cx.update(|_, cx| {
                let p = view.read(cx).picker.as_ref().unwrap();
                assert_eq!(p.scroll.bounds().top(), search.bottom());
                assert_eq!(p.scroll.bounds().bottom(), popup.bottom());
                assert_eq!(p.counts.get(&10), Some(&Some((40 * 42, 0))));
            });
            if keyboard {
                cx.simulate_keystrokes("enter");
            } else {
                click(cx, "commit-10");
            }
            cx.run_until_parked();
            click(cx, "Refresh");
            cx.update(|_, cx| {
                let review = &view.read(cx).review;
                assert_eq!(review.pins.source.as_ref(), Some(&sha));
                assert_eq!(review.head, sha);
            });
            cx.update(|w, cx| {
                view.update(cx, |v, cx| {
                    let kind =
                        crate::navigation::PickerKind::Commit(crate::navigation::RefSide::Source);
                    v.pick_revision(kind, w, cx);
                    let p = v.picker.as_ref().unwrap();
                    assert!(!p.loading_history);
                    assert!(std::sync::Arc::ptr_eq(&p.commits, &cached_history));
                    assert_eq!(p.results[p.selected], 10);
                    assert_eq!(p.counts.get(&10), Some(&Some((40 * 42, 0))));
                    v.pick_revision(kind, w, cx);
                })
            });
            click(cx, "Source");
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
            assert!(cx.update(|_, cx| !view.read(cx).review.pins.exact()));
        }
    }
    click(cx, "Source commit");
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let review = &view.read(cx).review;
        assert_eq!(review.pins.source.as_ref(), Some(&review.head));
    });
    click(cx, "Source commit");
    cx.simulate_input("Latest");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).review.pins.source.is_none()));
    click(cx, "Target");
    cx.simulate_input("feature");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    click(cx, "Target commit");
    cx.simulate_input("Checkpoint 7");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let pinned = cx.update(|_, cx| view.read(cx).review.base.clone());
    let branch = cx.update(|_, cx| view.read(cx).review.source.clone());
    run(root, &["switch", "-q", &branch]);
    run(root, &["commit", "--allow-empty", "-qm", "new tip"]);
    let previous = cx.update(|_, cx| view.read(cx).review.head.clone());
    click(cx, "Refresh");
    cx.update(|_, cx| {
        let review = &view.read(cx).review;
        assert_ne!(review.head, previous);
        assert_eq!(review.pins.target.as_ref(), Some(&pinned));
        assert_eq!(review.base, pinned);
    });
    click(cx, "Source commit");
    cx.update(|_, cx| {
        let v = view.read(cx);
        let p = v.picker.as_ref().unwrap();
        assert_eq!(p.commits[0].sha, v.review.head);
        assert_eq!(p.commits[0].subject, "new tip");
    });
}

#[test]
fn icon_strokes_and_note_button_contrast() {
    use crate::icons::TablerAssets;
    use gpui::AssetSource;
    for (path, stroke) in [
        ("tree/12/file-plus", "2.5"),
        ("tree/12/file-export", "2.5"),
        ("tree/12/file-minus", "2.5"),
        ("12/file-plus", "3"),
        ("12/file-export", "3"),
        ("12/file-minus", "3"),
        ("16/file-plus", "2.25"),
        ("16/file-export", "2.25"),
        ("16/file-minus", "2.25"),
        ("16/letter-spacing", "2.25"),
        ("16/message", "2.25"),
        ("16/file-import", "2.25"),
        ("12/alert-triangle", "3"),
        ("12/git-compare", "2.5"),
        ("12/file", "2.5"),
        ("12/letter-case", "2.5"),
        ("12/letter-spacing", "2.5"),
        ("12/regex", "2.5"),
        ("12/info-circle", "2.5"),
        ("12/history", "2.5"),
        ("12/user", "2.5"),
    ] {
        let path = format!("tabler/{path}.svg");
        let loaded = TablerAssets.load(&path).unwrap().unwrap();
        assert!(
            std::str::from_utf8(&loaded)
                .unwrap()
                .contains(&format!("stroke-width=\"{stroke}\"")),
            "Unexpected stroke for {path}"
        );
    }
    assert!(
        TablerAssets
            .list("tabler")
            .unwrap()
            .iter()
            .any(|entry| entry.as_ref() == "tabler/12/alert-triangle.svg")
    );
    let busy_icon = TablerAssets
        .load("tabler/24/loader-2.svg")
        .unwrap()
        .unwrap();
    assert!(
        std::str::from_utf8(&busy_icon)
            .unwrap()
            .contains("stroke-width=\"1.5\"")
    );
    let tree = resvg::usvg::Tree::from_data(&busy_icon, &resvg::usvg::Options::default()).unwrap();
    let mut pixels = resvg::tiny_skia::Pixmap::new(24, 24).unwrap();
    resvg::render(&tree, Default::default(), &mut pixels.as_mut());
    assert!(pixels.pixels().iter().any(|pixel| pixel.alpha() > 0));

    for name in ["layout-rows", "layout-columns", "cloud", "eraser"] {
        let loaded = TablerAssets
            .load(&format!("tabler/16/{name}.svg"))
            .unwrap()
            .unwrap();
        assert!(
            std::str::from_utf8(&loaded)
                .unwrap()
                .contains("stroke-width=\"2.25\"")
        );
    }
    fn luminance(color: u32) -> f64 {
        let channel = |shift| {
            let v = f64::from((color >> shift) & 255u32) / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }
    let contrast = |a, b| {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    };
    for &name in THEMES {
        for dark_system in [false, true] {
            let base = Palette::new(name, dark_system);
            for choice in ColorChoice::PRESETS
                .into_iter()
                .chain([0, 0xffffff, 0xff00ff, 0x777777].map(ColorChoice::Custom))
            {
                let p = Palette::with_colors(
                    name,
                    dark_system,
                    InterfaceColors {
                        accent: choice,
                        ..Default::default()
                    },
                );
                let (hover_surface, hover_ink) = (p.tint_hover, p.tint_hover_ink);
                assert_ne!(hover_surface, p.layer);
                assert_ne!(hover_surface, p.tint);
                assert!(
                    contrast(hover_ink, hover_surface) >= 4.5,
                    "copy hover: {name} {choice:?}"
                );
                assert!(contrast(p.accent, p.tint) >= 4.5, "{name} {choice:?}");
                for (bg, ink) in [
                    (p.accent_fill, p.on_accent),
                    p.action_colors(false),
                    p.action_colors(true),
                ] {
                    assert!(contrast(bg, ink) >= 4.5, "{name} {choice:?}");
                    assert!(contrast(bg, p.on_accent) >= 3., "{name} {choice:?} icon");
                }
                assert_eq!(
                    (p.plus, p.minus, p.add_bg, p.del_bg, p.note_bg(), p.find),
                    (
                        base.plus,
                        base.minus,
                        base.add_bg,
                        base.del_bg,
                        base.note_bg(),
                        base.find
                    )
                );
                assert!((0..12).all(|i| p.token(i) == base.token(i)));
                assert_ne!(p.tree_guide(), p.panel);
                assert_ne!(p.gap_surface(), p.layer);
            }
        }
    }
}

#[gpui::test]
fn folded_context_and_persisted_annotation(cx: &mut gpui::TestAppContext) {
    use crate::{
        git::RevealFrom,
        viewer::{Row, Viewer},
    };
    use gpui::{prelude::*, px, size};
    use gpui_component::Root;

    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    run(root, &["init", "-q", "-b", "main"]);
    run(root, &["config", "user.name", "Reviewer"]);
    run(root, &["config", "user.email", "review@example.invalid"]);
    run(root, &["config", "commit.gpgsign", "false"]);
    let base = (1..=104)
        .map(|i| format!("const λ{i} = {i};"))
        .collect::<Vec<_>>();
    fs::write(root.join("before.ts"), base.join("\n")).unwrap();
    fs::write(root.join("zzz-retired.tsx"), "<aside />").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    fs::remove_file(root.join("zzz-retired.tsx")).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::rename(root.join("before.ts"), root.join("src/after.ts")).unwrap();
    let mut changed = base.clone();
    changed[23] = "firstEdit();".into();
    changed[88] = "secondEdit();".into();
    fs::write(root.join("src/after.ts"), changed.join("\n")).unwrap();
    fs::write(root.join("zz-extra.ts"), "const extra = 1;\n").unwrap();
    commit(root, "move and modify");
    fs::write(root.join("src/after.ts"), "uncommitted").unwrap();
    let data = tempfile::tempdir().unwrap();
    State {
        preferences: crate::store::Preferences {
            split: false,
            repo: root.into(),
            ..Default::default()
        },
        ..Default::default()
    }
    .save(data.path())
    .unwrap();
    cx.update(|cx| {
        crate::fonts::register(cx).unwrap();
        gpui_component::init(cx);
        crate::bind_review_keys(cx);
    });
    let mut view = None;
    let (_, cx) = cx.add_window_view(|w, cx| {
        let v = cx.new(|cx| Viewer::new(data.path().into(), w, cx));
        view = Some(v.clone());
        Root::new(v, w, cx)
    });
    let view = view.unwrap();
    cx.simulate_resize(size(px(1220.), px(800.)));
    cx.run_until_parked();
    let (first, last) = cx.update(|_, cx| {
        let v = view.read(cx);
        let f = &v.review.files[0];
        assert_eq!(f.status, 'R');
        assert_eq!(
            f.gaps.iter().map(|g| g.hidden.len()).collect::<Vec<_>>(),
            [20, 58, 12]
        );
        assert_eq!(
            f.gaps.iter().map(|g| g.direction).collect::<Vec<_>>(),
            [RevealFrom::Below, RevealFrom::Above, RevealFrom::Above]
        );
        let at = |n| f.lines.iter().position(|line| line.new == Some(n)).unwrap();
        (at(26), at(87))
    });
    assert_eq!(
        cx.debug_bounds("sidebar-status-0").unwrap().size.width,
        px(12.)
    );
    assert_eq!(
        cx.debug_bounds("file-status-0").unwrap().size.width,
        px(16.)
    );
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            let a = Pos {
                file: 0,
                side: Side::Source,
                line: first,
                byte: "const λ".len(),
            };
            let b = Pos {
                line: last,
                byte: 5,
                ..a
            };
            v.selection = Some((b, a));
            v.begin_note(w, cx);
            let note = &v.draft.as_ref().unwrap().1;
            assert_eq!((note.first, note.last), (26, 87));
            assert_eq!(note.full_lines, changed[25..87]);
            assert!(note.excerpt.starts_with("26"));
            assert!(v.rows.contains(&Row::Draft(0)));
            assert_eq!(v.review.files[0].gaps[1].hidden.len(), 58);
            v.ui.note
                .update(cx, |input, cx| input.set_value("Review this range", w, cx));
            v.save_note(w, cx);
            v.expand_gap(0, 1, RevealFrom::Above, cx);
            assert_eq!(v.review.files[0].gaps[1].hidden.len(), 38);
            let newly_visible = first + 4;
            assert!(v.rows.contains(&Row::Code(0, Some(newly_visible), None)));
            assert!(
                !v.note_index
                    .ranges(0, newly_visible, Some(Side::Source))
                    .is_empty()
            );
            v.switch_layout(true, cx);
            assert!(
                v.rows
                    .contains(&Row::Code(0, Some(newly_visible), Some(newly_visible)))
            );
            v.expand_gap(0, 1, RevealFrom::Below, cx);
            assert_eq!(v.review.files[0].gaps[1].hidden.len(), 18);
            assert_eq!(v.review.files[0].gaps[1].direction, RevealFrom::Below);
            for id in [0, 1, 2] {
                v.expand_gap(0, id, RevealFrom::Above, cx);
            }
            assert!(!v.rows.iter().any(|r| matches!(r, Row::Gap(..))));
            assert_eq!(v.review.files[0].added, 2);
            assert_eq!(v.review.files[0].removed, 2);
        })
    });
    let fresh = git::compare(root, "feature", "main").unwrap();
    let note = State::load(data.path()).unwrap().notes.remove(0);
    assert_eq!(
        note.locate(&fresh),
        Some(crate::annotations::Anchor::Lines(0, first, last))
    );
    assert_eq!(fresh.files[0].gaps[1].hidden.len(), 58);
    use crate::viewer::Page;
    let snippet: String = crate::syntax::FONT_SAMPLE
        .iter()
        .map(|l| l.text.as_str())
        .collect();
    assert_eq!(crate::syntax::FONT_SAMPLE.len(), 8);
    assert!(
        crate::syntax::FONT_SAMPLE
            .iter()
            .all(|line| line.text.len() <= 28)
    );
    assert!(snippet.contains("O0Il1") && snippet.contains(r#"@{login} | {pct >= 100"#));
    assert!(snippet.contains(r#"? "Done!" : `${pct}%`}"#));

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            let mut outdated = note.clone();
            outdated.row_id = None;
            outdated.path = "retired.ts".into();
            outdated.excerpt = "old code".into();
            let a = Pos {
                file: 1,
                side: Side::Source,
                line: 0,
                byte: 0,
            };
            let mut other = Note::from_range(&v.review, a, Pos { byte: 5, ..a }).unwrap();
            other.comment = "Another change".into();
            let fi = v.review.files.iter().position(|f| f.status == 'D').unwrap();
            let line = v.review.files[fi]
                .lines
                .iter()
                .position(|l| l.old == Some(1))
                .unwrap();
            let pos = Pos {
                file: fi,
                side: Side::Base,
                line,
                byte: 0,
            };
            let mut removed = Note::from_range(&v.review, pos, Pos { byte: 5, ..pos }).unwrap();
            removed.comment = "Confirm that the sidebar is retired.".into();
            removed.resolved = true;
            v.state.notes.extend([other, outdated, removed]);
            v.anchors();
            v.save_review(crate::store::Change::Notes);
            cx.notify();
        })
    });
    for width in [1600., 850.] {
        cx.simulate_resize(size(px(width), px(540.)));
        cx.update(|_, cx| view.update(cx, |v, cx| v.reload("feature".into(), "main".into(), cx)));
        cx.run_until_parked();
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.ui.exclude
                    .update(cx, |i, cx| i.set_value("*.ts,*.tsx", w, cx));
                v.collapsed.insert(0);
                v.open_panel(Page::Notes, w, cx);
            })
        });
        finish_transition(cx, crate::motion::PANEL_DURATION);
        assert!(cx.update(|_, cx| view.read(cx).shown.is_empty()));
        if !cx.update(|_, cx| view.read(cx).resolved_slide.is_open()) {
            cx.update(|_, cx| {
                view.read(cx).notes_scroll.scroll_to_bottom();
                cx.refresh_windows()
            });
            cx.run_until_parked();
            let toggle = cx.debug_bounds("Resolved notes").unwrap().center();
            cx.simulate_click(toggle, Default::default());
            finish_transition(cx, crate::motion::FILTER_DURATION);
        }
        for name in ["after.ts", "zz-extra.ts", "retired.ts", "zzz-retired.tsx"] {
            assert!(
                cx.debug_bounds(name).is_some(),
                "missing Notes title for {name}"
            );
        }
        for id in ["note-status-0", "note-status-1", "note-status-3"] {
            assert_eq!(cx.debug_bounds(id).unwrap().size.width, px(12.));
        }
        assert!(cx.debug_bounds("note-status-2").is_none());
        let position = cx.update(|_, cx| view.read(cx).notes_scroll.bounds().center());
        for (delta, scrolled) in [(-900., true), (900., false)] {
            cx.simulate_event(gpui::ScrollWheelEvent {
                position,
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(delta))),
                ..Default::default()
            });
            cx.run_until_parked();
            assert_eq!(
                cx.update(|_, cx| view.read(cx).notes_edge.scrolled()),
                scrolled
            );
        }
        for (i, actions_id, card_id, finish) in [
            (0, "panel-note-actions-0", "review-note-0", "Cancel"),
            (2, "panel-note-actions-2", "review-note-2", "Escape"),
            (3, "panel-note-actions-3", "review-note-3", "Save note"),
        ] {
            let original = cx.update(|_, cx| {
                view.update(cx, |v, cx| {
                    if v.state.notes[i].resolved {
                        v.notes_scroll.scroll_to_bottom();
                    } else {
                        v.notes_scroll.scroll_to_item(i + 1);
                    }
                    cx.notify();
                    v.state.notes[i].comment.clone()
                })
            });
            cx.run_until_parked();
            let actions = cx.debug_bounds(actions_id).unwrap();
            cx.simulate_click(
                gpui::point(actions.left() + px(16.), actions.center().y),
                Default::default(),
            );
            cx.run_until_parked();
            cx.update(|w, cx| {
                let v = view.read(cx);
                assert!(v.draft.as_ref().is_some_and(|(index, _)| *index == Some(i)));
                assert!(v.inline_draft.is_none() && v.note_file.is_none());
                assert!(v.ui.note.read(cx).focus_handle(cx).is_focused(w));
            });
            let card = cx.debug_bounds(card_id).unwrap();
            let fields = cx.debug_bounds("Note editor fields").unwrap();
            assert!(card.contains(&fields.center()));
            let viewport = cx.debug_bounds("Notes viewport").unwrap();
            assert!(fields.top() >= viewport.top() && fields.bottom() <= viewport.bottom());
            let replacement = format!("Edited at {width}");
            cx.simulate_keystrokes("cmd-a");
            cx.simulate_input(&replacement);
            if finish == "Escape" {
                cx.simulate_keystrokes("escape");
            } else if finish == "Save note" {
                cx.simulate_keystrokes("enter");
            } else {
                let control = cx.debug_bounds(finish).unwrap();
                cx.simulate_click(control.center(), Default::default());
            }
            cx.run_until_parked();
            cx.update(|_, cx| {
                let v = view.read(cx);
                assert!(v.draft.is_none() && v.page == Page::Notes && v.note_file.is_none());
                let expected = if finish == "Save note" {
                    &replacement
                } else {
                    &original
                };
                assert_eq!(&v.state.notes[i].comment, expected);
                assert_eq!(
                    &State::load(data.path()).unwrap().notes[i].comment,
                    expected
                );
            });
        }
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.notes_scroll.scroll_to_top_of_item(0);
                cx.notify();
            })
        });
        cx.run_until_parked();
        let card = cx.debug_bounds("review-note-0").unwrap();
        let hit = gpui::point(card.left() + px(18.), card.top() + px(15.));
        cx.simulate_click(hit, Default::default());
        cx.run_until_parked();
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.note_file, Some(0));
            assert_eq!(v.tree.matches(), [0]);
            assert_eq!(v.tree.matching_count, 0);
            assert_eq!(v.active_file, Some(0));
            assert_eq!(v.header_counts().unwrap().current(), Totals::default());
            assert!(!v.shown.contains(&0));
            assert!(v.review.files[0].gaps[1].hidden.is_empty());
            assert!(v.rows.contains(&Row::Note(0, 0)));
            assert!(
                v.page
                    == if width == 850. {
                        Page::Review
                    } else {
                        Page::Notes
                    }
            );
            assert!(v.shown.is_empty());
        });
        advance_animation(cx, 251);
        assert_eq!(State::load(data.path()).unwrap().exclude, "*.ts,*.tsx");
        if width == 1600. {
            let position = |cx: &mut gpui::VisualTestContext| {
                cx.update(|_, cx| {
                    let offset = view.read(cx).scroll.logical_scroll_top();
                    (offset.item_ix, offset.offset_in_item)
                })
            };
            let at_note = position(cx);
            // Exercise both the click handler and subsequent frames, including sticky-header layout.
            cx.update(|w, cx| {
                view.update(cx, |v, cx| {
                    v.go_to_note(0, w, cx);
                    let offset = v.scroll.logical_scroll_top();
                    assert_eq!((offset.item_ix, offset.offset_in_item), at_note);
                })
            });
            cx.simulate_click(hit, Default::default());
            cx.run_until_parked();
            assert_eq!(position(cx), at_note);
            cx.update(|_, cx| {
                view.update(cx, |v, cx| {
                    v.scroll.scroll_to(gpui::ListOffset {
                        item_ix: v.rows.len() - 1,
                        offset_in_item: px(0.),
                    });
                    cx.notify();
                })
            });
            cx.run_until_parked();
            let away = position(cx);
            assert_ne!(away, at_note);
            cx.simulate_click(hit, Default::default());
            cx.run_until_parked();
            assert_ne!(position(cx), away);
            // Changing a filter keeps focus on the card, so Enter should reveal it again.
            cx.update(|w, cx| {
                let q = view.read(cx).ui.exclude.clone();
                q.update(cx, |s, cx| s.set_value("*.tsx,*.ts", w, cx));
            });
            cx.run_until_parked();
            assert!(cx.update(|_, cx| view.read(cx).note_file.is_none()));
            cx.simulate_event(gpui::KeyUpEvent {
                keystroke: gpui::Keystroke::parse("enter").unwrap(),
            });
            cx.run_until_parked();
            assert_eq!(cx.update(|_, cx| view.read(cx).note_file), Some(0));
        }
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.go_to_note(1, w, cx);
                assert_eq!(v.tree.matches(), [1]);
                assert!(!v.rows.contains(&Row::Header(0)));
                assert!(v.anchors[2].is_none());
                let loc = v.state.notes[2].location(&v.review, v.anchors[2]);
                assert_eq!(
                    (loc.path, loc.first, loc.last),
                    (Path::new("retired.ts"), 26, 87)
                );
                v.go_to_note(2, w, cx);
                assert_eq!(v.note_file, Some(1));
                v.reload("feature".into(), "main".into(), cx);
                assert_eq!(v.note_file, Some(1));
            })
        });
        cx.run_until_parked();
        assert!(cx.update(|_, cx| view.read(cx).note_file.is_none()));
    }
    assert!(
        crate::syntax::FONT_SAMPLE
            .iter()
            .flat_map(|l| &l.tokens)
            .count()
            > 5
    );
}

#[test]
fn ziff_prefers_diffuse_to_wallet_and_keeps_its_own_changes() {
    let temp = tempfile::tempdir().unwrap();
    let diffuse = temp.path().join("Diffuse");
    let ziff = temp.path().join("Ziff");
    let wallet = temp.path().join("Wallet Diff Viewer");
    State::default().save(&wallet).unwrap();
    let previous = State {
        preferences: crate::store::Preferences {
            theme: "Dracula".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    previous.save(&diffuse).unwrap();
    let (dir, loaded) = load_profile(&ziff, None);
    assert_eq!(loaded.unwrap().theme, previous.theme);
    let mut profile = Profile::open(&dir, Some(&ziff), None);
    profile
        .storage
        .save_preferences(&Preferences::default())
        .unwrap();
    assert_eq!(
        load_profile(&ziff, None).1.unwrap().theme,
        State::default().theme
    );
    assert_eq!(State::load(&diffuse).unwrap().theme, previous.theme);
}

#[test]
fn migrate_legacy_review_once() {
    let temp = tempfile::tempdir().unwrap();
    let old = temp.path().join("Wallet Diff Viewer");
    let new = temp.path().join("Ziff");
    fs::create_dir(&old).unwrap();
    let json = serde_json::json!({"theme": "Monokai", "notes":[{"repo":"/repo","source":"feature","target":"main","rev":"abc","path":"a.rs","side":"Source","first":1,"last":1,"start_col":0,"end_col":1,"excerpt":"x","full_lines":["x"],"preceding":null,"following":null,"comment":"Keep this note","resolved":false}]});
    fs::write(old.join("review.json"), json.to_string()).unwrap();
    let dir = profile_directory(&new, None);
    let Profile {
        mut state,
        mut storage,
        ..
    } = Profile::open(&dir, Some(&new), None);
    let review = git::Review {
        root: "/repo".into(),
        source: "feature".into(),
        target: "main".into(),
        ..Default::default()
    };
    storage.activate(&mut state, &review, None).unwrap();
    assert_eq!(state.notes[0].comment, "Keep this note");
    assert_eq!(state.theme, "Monokai");
    state.notes.clear();
    state.zoom = state.zoom.stepped(1);
    storage.write(&mut state, Change::Notes).unwrap();
    storage.save_preferences(&state.preferences).unwrap();
    let saved = load_profile(&new, None).1.unwrap();
    assert!(saved.notes.is_empty());
    assert_eq!(saved.zoom.factor(), 1.1);
    assert_eq!(State::load(&old).unwrap().notes.len(), 1);
}

#[test]
fn reviewed_versions_and_blame_follow_git_snapshots() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let prefs = tempfile::tempdir().unwrap();
    let root = tmp.path();
    run(root, &["init", "-qb", "main"]);
    run(root, &["config", "user.name", "Base author"]);
    run(root, &["config", "user.email", "test@example.invalid"]);
    run(root, &["config", "commit.gpgsign", "false"]);
    fs::write(root.join("old.py"), "def stable():\n    return 1\n").unwrap();
    fs::write(root.join("removed.sh"), "echo gone\n").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    run(root, &["config", "user.name", "Source author"]);
    run(root, &["mv", "old.py", "moved.py"]);
    fs::remove_file(root.join("removed.sh")).unwrap();
    fs::write(root.join("script"), "#!/bin/bash\necho yes\n").unwrap();
    commit(root, "edit");
    let review = git::compare(root, "feature", "main").unwrap();
    let mut state = State::default();
    for i in 0..review.files.len() {
        state.reviewed.set(&review, i, true);
    }
    state.show_reviewed = false;
    state.save(prefs.path()).unwrap();
    let saved = State::load(prefs.path()).unwrap();
    assert!(!saved.show_reviewed);
    assert_eq!(saved.reviewed.matching(&review).len(), 3);
    let metadata = |rev: &str, path: &str| {
        let b = crate::blame::lookup(root, rev, Path::new(path), 1).unwrap();
        let expected = String::from_utf8(
            git::git(root, &["show", "-s", "--format=%an%x09%as%x09%s", &b.sha]).unwrap(),
        )
        .unwrap();
        assert_eq!(
            format!("{}\t{}\t{}", b.author, b.authored.date_naive(), b.subject),
            expected.trim_end()
        );
        b
    };
    assert_eq!(metadata(&review.base, "removed.sh").author, "Base author");
    assert_eq!(metadata(&review.head, "moved.py").sha, review.base);
    assert_eq!(metadata(&review.head, "script").sha, review.head);
    fs::set_permissions(root.join("script"), fs::Permissions::from_mode(0o755)).unwrap();
    commit(root, "executable");
    let changed = git::compare(root, "feature", "main").unwrap();
    let checked = saved.reviewed.matching(&changed);
    assert_eq!(checked.len(), 2);
    assert!(
        !checked.contains(
            &changed
                .files
                .iter()
                .position(|f| f.name() == "script")
                .unwrap()
        )
    );
    fs::write(root.join("moved.py"), "def stable():\n    return 2\n").unwrap();
    commit(root, "edit moved file");
    let changed = git::compare(root, "feature", "main").unwrap();
    assert_eq!(saved.reviewed.matching(&changed).len(), 1);
    let pinned = git::compare_revisions(
        root,
        "feature",
        "main",
        git::RevisionPins {
            source: Some(review.head.clone()),
            target: None,
        },
    )
    .unwrap();
    assert_eq!(saved.reviewed.matching(&pinned).len(), 3);
    assert_eq!(metadata(&pinned.head, "script").sha, review.head);
    run(root, &["branch", "another"]);
    assert!(
        saved
            .reviewed
            .matching(&git::compare(root, "another", "main").unwrap())
            .is_empty()
    );
}

#[gpui::test]
fn whitespace_changes_in_both_layouts(cx: &mut gpui::TestAppContext) {
    use crate::viewer::{Row, Viewer};
    use gpui::{prelude::*, px, size};
    use gpui_component::Root;
    use std::os::unix::fs::PermissionsExt as _;

    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    run(root, &["init", "-qb", "main"]);
    run(root, &["config", "user.name", "Reviewer"]);
    run(root, &["config", "user.email", "review@example.invalid"]);
    run(root, &["config", "commit.gpgsign", "false"]);
    for (path, text) in [
        ("mixed.ts", "same();\n\nlog('one two');\n"),
        ("only.ts", "first();\nsecond();\n"),
        ("mode", "steady\n"),
        ("gone", "\t\n"),
        ("old", "unchanged\n"),
    ] {
        fs::write(root.join(path), text).unwrap();
    }
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    fs::write(
        root.join("mixed.ts"),
        "   same();\t\n\nlog('one  two');\n\n",
    )
    .unwrap();
    fs::write(root.join("only.ts"), "\tfirst();\n\n  second();  \n").unwrap();
    fs::write(root.join("new-file"), "  \n").unwrap();
    fs::set_permissions(root.join("mode"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::remove_file(root.join("gone")).unwrap();
    fs::rename(root.join("old"), root.join("moved")).unwrap();
    commit(root, "head");

    let data = tempfile::tempdir().unwrap();
    State::for_repo(root).save(data.path()).unwrap();
    cx.update(|cx| {
        crate::fonts::register(cx).unwrap();
        gpui_component::init(cx);
        crate::bind_review_keys(cx);
    });
    let mut view = None;
    let (_, cx) = cx.add_window_view(|w, cx| {
        let v = cx.new(|cx| Viewer::new(data.path().into(), w, cx));
        view = Some(v.clone());
        Root::new(v, w, cx)
    });
    let view = view.unwrap();
    cx.run_until_parked();
    let (mixed, only) = cx.update(|_, cx| {
        let v = view.read(cx);
        let index = |name| {
            v.review
                .files
                .iter()
                .position(|f| f.name() == name)
                .unwrap()
        };
        for name in ["gone", "new-file", "mode", "moved", "mixed.ts"] {
            assert!(v.shown.contains(&index(name)), "{name}");
        }
        let only = index("only.ts");
        assert!(!v.shown.contains(&only) && !v.tree.matches().contains(&only));
        let mixed = index("mixed.ts");
        let f = &v.review.files[mixed];
        let d = f.compact.as_ref().unwrap();
        assert_eq!(f.counts(false), (1, 1));
        assert_eq!(f.counts(true), (3, 2));
        let counts = v.header_counts().unwrap().filtered;
        assert_eq!((counts.files, counts.added, counts.removed), (5, 1, 1));
        let aligned = d.unified[0];
        assert_eq!(f.lines[aligned.0.unwrap()].old, Some(1));
        assert_eq!(f.lines[aligned.0.unwrap()].text, "same();");
        assert_eq!(f.lines[aligned.1.unwrap()].new, Some(1));
        assert_eq!(f.lines[aligned.1.unwrap()].text, "   same();\t");
        assert!(
            d.unified
                .iter()
                .any(|&(a, b)| a.is_some_and(|i| f.lines[i].text.is_empty()) && a == b)
        );
        (mixed, only)
    });
    cx.simulate_keystrokes("cmd-p");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| {
        !view
            .read(cx)
            .picker
            .as_ref()
            .unwrap()
            .results
            .contains(&only)
    }));
    cx.simulate_keystrokes("escape");
    for (width, split) in [(850., false), (1220., true)] {
        cx.simulate_resize(size(px(width), px(720.)));
        cx.update(|_, cx| view.update(cx, |v, cx| v.switch_layout(split, cx)));
        cx.run_until_parked();
        cx.simulate_keystrokes("cmd-,");
        finish_transition(cx, crate::motion::PANEL_DURATION);
        let toggle = cx.debug_bounds("Show whitespace changes").unwrap();
        let layout = cx
            .debug_bounds(if split { "Inline" } else { "Side by side" })
            .unwrap();
        cx.simulate_click(layout.center(), Default::default());
        cx.run_until_parked();
        assert_eq!(State::load(data.path()).unwrap().split, !split);
        let restore = cx
            .debug_bounds(if split { "Side by side" } else { "Inline" })
            .unwrap();
        cx.simulate_click(restore.center(), Default::default());
        cx.run_until_parked();
        cx.simulate_click(toggle.center(), Default::default());
        cx.run_until_parked();
        assert!(State::load(data.path()).unwrap().show_whitespace);
        assert!(cx.update(|_, cx| view.read(cx).tree.matches().contains(&only)));
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("space").unwrap(),
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("Show whitespace changes").is_some());
        assert!(!State::load(data.path()).unwrap().show_whitespace);
        cx.simulate_keystrokes("cmd-,");
        finish_transition(cx, crate::motion::PANEL_DURATION);
        cx.update(|w,cx|view.update(cx,|v,cx|{
            v.collapsed.insert(only);
            let first = v.review.files[only].lines.iter().position(|l|l.new==Some(1)).unwrap();
            let start = Pos{file:only,side:Side::Source,line:first,byte:0};
            let note= Note::from_range(&v.review,start,Pos{byte:6,..start}).unwrap();
            v.state.notes.push(note);
            v.anchors();
            v.go_to_note(v.state.notes.len()-1,w,cx);
            assert!(v.rows.iter().any(|r|matches!(r, Row::Code(f,a,b) if *f==only && (a==&Some(first)||b==&Some(first)))));
            assert!(v.tree.matches().contains(&only) && !v.shown.contains(&only));
            let other = v.review.files[only].lines.iter().position(|l|l.new==Some(3)).unwrap();
            assert!(!v.projection(only).unwrap().material(Side::Source,other));
            v.refilter(cx);
            assert!(!v.tree.matches().contains(&only));
            assert!(v.rows.iter().any(|r|matches!(r,Row::Code(f,_,_) if *f==mixed)));
        }));
    }
    cx.update(|_, cx| view.update(cx, |v, cx| v.jump(mixed, None, cx)));
    cx.run_until_parked();
    let toolbar = cx.debug_bounds("Open Find");
    cx.update(|_, cx| view.update(cx, |v, cx| v.blame_line(mixed, Side::Base, 1, cx)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert_eq!(v.blame.as_ref().unwrap().details.subject, "base");
            v.blame_line(mixed, Side::Source, 3, cx);
            // Until the cold source-side lookup completes, keep the base attribution.
            assert_eq!(v.blame.as_ref().unwrap().details.subject, "base");
        })
    });
    cx.run_until_parked();
    assert_eq!(toolbar, cx.debug_bounds("Open Find"));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert_eq!(v.blame.as_ref().unwrap().details.subject, "head");
            // Both revision maps are now warm. The next click updates in this event.
            v.blame_line(mixed, Side::Base, 3, cx);
            assert_eq!(v.blame.as_ref().unwrap().details.subject, "base");
            v.blame_line(mixed, Side::Source, 1, cx);
            assert_eq!(v.blame.as_ref().unwrap().details.subject, "head");
        })
    });
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.toggle_whitespace(cx);
            v.jump(only, None, cx);
        })
    });
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(120));
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            // This file has never been clicked. Its first click hits the viewport prefetch.
            v.blame_line(only, Side::Base, 2, cx);
            let blame = v.blame.as_ref().unwrap();
            assert_eq!(blame.file, only);
            assert_eq!(blame.details.subject, "base");
        })
    });
}

#[gpui::test]
fn diff_context_menu_and_floating_find(cx: &mut gpui::TestAppContext) {
    use crate::viewer::{Page, Viewer};
    use gpui::{Modifiers, MouseButton, VisualTestContext, point, prelude::*, px, size};
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    run(root, &["init", "-qb", "main"]);
    run(root, &["config", "user.name", "Reviewer"]);
    run(root, &["config", "user.email", "review@example.invalid"]);
    run(root, &["config", "commit.gpgsign", "false"]);
    fs::create_dir(root.join("before")).unwrap();
    fs::create_dir(root.join("after")).unwrap();
    let original = (1..=50)
        .map(|n| format!("line{n}();\n"))
        .collect::<String>();
    fs::write(root.join("before/name.ts"), &original).unwrap();
    fs::write(root.join("gone.ts"), "retired();\n").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    fs::rename(root.join("before/name.ts"), root.join("after/name.ts")).unwrap();
    fs::write(
        root.join("after/name.ts"),
        original
            .replace("line2();", "changed();")
            .replace("line49();", "again();"),
    )
    .unwrap();
    fs::remove_file(root.join("gone.ts")).unwrap();
    commit(root, "rename and edit");
    let data = tempfile::tempdir().unwrap();
    State::for_repo(root).save(data.path()).unwrap();
    cx.update(|cx| {
        crate::fonts::register(cx).unwrap();
        gpui_component::init(cx);
        crate::bind_review_keys(cx);
    });
    let mut view = None;
    let (_, cx) = cx.add_window_view(|w, cx| {
        let v = cx.new(|cx| Viewer::new(data.path().into(), w, cx));
        view = Some(v.clone());
        gpui_component::Root::new(v, w, cx)
    });
    let view = view.unwrap();
    cx.simulate_resize(size(px(1140.), px(650.)));
    cx.run_until_parked();
    let src = cx.update(|_, cx| {
        let file = &view.read(cx).review.files[0];
        assert_eq!(file.status, 'R');
        file.lines.iter().position(|l| l.new == Some(2)).unwrap()
    });
    let menu_at = |cx: &mut VisualTestContext, pos, control| {
        let btn = if control {
            MouseButton::Left
        } else {
            MouseButton::Right
        };
        let mods = Modifiers {
            control,
            ..Default::default()
        };
        cx.simulate_mouse_down(pos, btn, mods);
        cx.simulate_mouse_up(pos, btn, mods);
        cx.run_until_parked();
        assert!(cx.update(|_, cx| view.read(cx).diff_menu.is_some()));
        let menu = cx.debug_bounds("Diff context menu").unwrap();
        assert!(
            menu.size.width >= px(180.)
                && menu.left() >= px(0.)
                && menu.right() <= px(1140.)
                && menu.bottom() <= px(650.),
            "{menu:?}"
        );
    };
    let body = |cx: &mut VisualTestContext, side| {
        cx.debug_bounds(if side == "source" {
            "code-0-3-source"
        } else {
            "code-0-2-base"
        })
        .unwrap()
    };
    let clipboard = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap())
    };
    for split in [true, false] {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.switch_layout(split, cx);
                v.jump(0, None, cx);
            })
        });
        cx.run_until_parked();
        for (side, path, control) in [
            ("base", "before/name.ts", true),
            ("source", "after/name.ts", false),
        ] {
            let bounds = body(cx, side);
            menu_at(
                cx,
                point(bounds.right() - px(2.), bounds.center().y),
                control,
            );
            cx.update(|_, cx| {
                let v = view.read(cx);
                let target = v
                    .diff_menu
                    .as_ref()
                    .unwrap()
                    .target
                    .as_ref()
                    .unwrap()
                    .editor
                    .as_ref()
                    .unwrap();
                assert_eq!(target.line, 2);
                let contents = fs::read_to_string(target.resolve().unwrap()).unwrap();
                assert_eq!(contents.lines().nth(1), Some("changed();"));
            });
            cx.simulate_keystrokes("down enter");
            cx.run_until_parked();
            assert_eq!(clipboard(cx), path);
        }
    }
    // A file-wide mixed selection can be copied or searched; there is no single note revision.
    cx.simulate_keystrokes("cmd-a");
    let hit = body(cx, "source").center();
    menu_at(cx, hit, false);
    let disabled = cx.debug_bounds("Context Add Note").unwrap();
    cx.simulate_click(disabled.center(), Default::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| {
        let v = view.read(cx);
        v.diff_menu.is_some() && v.draft.is_none()
    }));
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.selected_diff = None;
            v.apply_shortcuts(
                serde_json::from_str(r#"{"Find":"cmd-shift-f"}"#).unwrap(),
                cx,
            );
        })
    });
    let bounds = body(cx, "source");
    let pos = point(bounds.left() + px(1.), bounds.center().y);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            let a = Pos {
                file: 0,
                side: Side::Source,
                line: src,
                byte: 0,
            };
            v.selection = Some((a, Pos { byte: 7, ..a }));
            cx.notify();
        })
    });
    cx.run_until_parked();
    menu_at(cx, pos, true);
    assert!(cx.debug_bounds("Shortcut ⇧⌘F").is_some());
    cx.simulate_keystrokes("up enter");
    assert_eq!(clipboard(cx), "changed");
    menu_at(cx, pos, false);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(cx.update(|w, cx| {
        let v = view.read(cx);
        v.find_open
            && v.ui.find.read(cx).focus_handle(cx).is_focused(w)
            && v.ui.find.read(cx).value() == "changed"
            && v.hits.len() == 1
    }));
    finish_transition(cx, std::time::Duration::from_millis(150));
    let pane = cx.debug_bounds("Diff pane").unwrap();
    let find = cx.debug_bounds("Find box").unwrap();
    assert_eq!(
        find.top(),
        pane.top() + px(crate::cards::HEADER_HEIGHT + 4.)
    );
    assert_eq!(find.right(), pane.right() - px(4.));
    cx.simulate_keystrokes("escape");
    finish_transition(cx, std::time::Duration::from_millis(150));
    let pos = body(cx, "source").center();
    menu_at(cx, pos, false);
    cx.simulate_keystrokes("down enter");
    assert!(cx.update(|_, cx| {
        view.read(cx)
            .draft
            .as_ref()
            .is_some_and(|(_, n)| n.excerpt == "changed")
    }));
    // Selecting other code while the draft is open must not steal the first Escape.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.selected_diff = Some(0);
            cx.notify();
        })
    });
    cx.simulate_keystrokes("escape");
    assert!(cx.update(|_, cx| {
        let v = view.read(cx);
        v.draft.is_none() && v.selected_diff == Some(0)
    }));
    cx.simulate_keystrokes("escape");
    assert!(cx.update(|_, cx| view.read(cx).selected_diff.is_none()));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.jump(1, None, cx);
        })
    });
    cx.run_until_parked();
    let header = cx.debug_bounds("card-title-1").unwrap();
    menu_at(cx, header.center(), true);
    cx.update(|_, cx| {
        let menu = view.read(cx).diff_menu.as_ref().unwrap();
        assert_eq!(menu.target.as_ref().unwrap().path, Path::new("gone.ts"));
        assert!(menu.target.as_ref().unwrap().editor.is_none());
    });
    cx.simulate_keystrokes("enter");
    assert_eq!(clipboard(cx), "gone.ts");
    menu_at(cx, header.center(), false);
    cx.simulate_click(point(px(8.), px(120.)), Default::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).diff_menu.is_none()));
    cx.simulate_keystrokes("cmd-r cmd-shift-f");
    cx.run_until_parked();
    cx.simulate_input("no such change");
    cx.simulate_keystrokes("escape");
    assert!(cx.update(|_, cx| {
        let v = view.read(cx);
        !v.find_open && v.hits.is_empty() && v.page == Page::Notes
    }));

    cx.simulate_keystrokes("cmd-r");
    finish_transition(cx, std::time::Duration::from_millis(450));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.jump(0, None, cx);
            let file = &v.review.files[0];
            assert!(file.gaps.iter().any(|gap| !gap.hidden.is_empty()));
            let at = |number, byte| Pos {
                file: 0,
                side: Side::Base,
                line: file
                    .lines
                    .iter()
                    .position(|l| l.old == Some(number))
                    .unwrap(),
                byte,
            };
            v.selection = Some((at(2, 0), at(49, "line49();".len())));
            cx.notify();
        })
    });
    cx.run_until_parked();
    let multiline = original
        .lines()
        .skip(1)
        .take(48)
        .collect::<Vec<_>>()
        .join("\n");
    let pos = body(cx, "base").center();
    menu_at(cx, pos, false);
    let copy = cx.debug_bounds("Context Copy").unwrap();
    cx.simulate_click(copy.center(), Default::default());
    cx.run_until_parked();
    assert_eq!(clipboard(cx), multiline);
    menu_at(cx, pos, false);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.ui.find.read(cx).value().as_ref(), multiline);
        assert_eq!(v.hits.len(), 1);
        assert_eq!(v.hits[0].side, Side::Base);
    });
    finish_transition(cx, std::time::Duration::from_millis(150));
    let before_jump = cx.debug_bounds("Find box").unwrap();
    cx.update(|_, cx| view.update(cx, |v, cx| v.jump(1, None, cx)));
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("Find box").unwrap(), before_jump);

    // Reopen from a caret on the renamed file, then refocus with a typed query.
    cx.simulate_keystrokes("escape");
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.jump(0, None, cx);
            let caret = Pos {
                file: 0,
                side: Side::Source,
                line: src,
                byte: 3,
            };
            v.selection = Some((caret, caret));
            w.focus(&v.focus);
        });
    });
    cx.simulate_keystrokes("cmd-shift-f");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).ui.find.read(cx).value().to_string()),
        ""
    );
    cx.simulate_input("my query");
    cx.simulate_keystrokes("cmd-shift-f");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).ui.find.read(cx).value().to_string()),
        "my query"
    );
    // A focus-only invocation keeps the insertion point. Explicit seeds use their
    // final escaped bytes, including the final line of a multi-line UTF-8 string.
    cx.simulate_keystrokes("left");
    let caret = cx.update(|_, cx| view.read(cx).ui.find.read(cx).cursor());
    cx.simulate_keystrokes("cmd-shift-f");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).ui.find.read(cx).cursor()),
        caret
    );
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.search_options.regex = true;
            v.show_find(Some("x.y\n🦊[é]".into()), w, cx);
            let field = v.ui.find.read(cx);
            assert_eq!(field.value().as_str(), regex::escape("x.y\n🦊[é]"));
            assert_eq!(field.cursor(), field.value().len());
            v.search_options.regex = false;
        })
    });
    // Even a selection consisting of a single line break is an explicit query.
    cx.update(|w, cx| {
        view.update(cx, |v, _| {
            let lines = &v.review.files[0].lines;
            let first = lines.iter().position(|l| l.new == Some(1)).unwrap();
            let end_of_first = Pos {
                file: 0,
                side: Side::Source,
                line: first,
                byte: lines[first].text.len(),
            };
            let start_of_second = Pos {
                line: src,
                byte: 0,
                ..end_of_first
            };
            v.selection = Some((start_of_second, end_of_first));
            w.focus(&v.focus);
        });
    });
    cx.simulate_keystrokes("cmd-shift-f");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).ui.find.read(cx).value().to_string()),
        "\n"
    );
    cx.simulate_keystrokes("escape");
    cx.update(|w, cx| view.update(cx, |v, cx| v.open_panel(Page::Notes, w, cx)));
    cx.simulate_keystrokes("escape");
    assert!(cx.update(|_, cx| {
        let v = view.read(cx);
        v.page == Page::Notes && v.selection.is_none() && v.selection_point.get().is_none()
    }));
    cx.simulate_keystrokes("escape");
    assert!(cx.update(|_, cx| view.read(cx).page == Page::Review));
}

#[gpui::test]
fn find_centers_wrapped_words_and_reveals_context(cx: &mut gpui::TestAppContext) {
    use crate::viewer::Viewer;
    use gpui::{VisualTestContext, point, prelude::*, px, size};
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    run(root, &["init", "-qb", "main"]);
    run(root, &["config", "user.name", "Reviewer"]);
    run(root, &["config", "user.email", "review@example.invalid"]);
    run(root, &["config", "commit.gpgsign", "false"]);
    let base: Vec<_> = (0..120).map(|i| format!("base_{i}();")).collect();
    fs::write(root.join("code.ts"), base.join("\n")).unwrap();
    fs::write(root.join("old.ts"), "metadata_only();\n").unwrap();
    commit(root, "before");
    run(root, &["switch", "-qc", "feature"]);
    let mut after: Vec<_> = base
        .iter()
        .enumerate()
        .map(|(i, line)| {
            if (39..55).contains(&i) {
                line.clone()
            } else {
                format!("source_{i}();")
            }
        })
        .collect();
    after[45] = "    base_45();".into();
    after[60] = format!(
        "{}needle {}needle {}",
        "word ".repeat(80),
        "word ".repeat(360),
        "word ".repeat(25)
    );
    fs::write(root.join("code.ts"), after.join("\n")).unwrap();
    fs::rename(root.join("old.ts"), root.join("renamed.ts")).unwrap();
    commit(root, "after");
    let data = tempfile::tempdir().unwrap();
    State::for_repo(root).save(data.path()).unwrap();
    cx.update(|cx| {
        crate::fonts::register(cx).unwrap();
        gpui_component::init(cx);
        crate::bind_review_keys(cx);
    });
    let mut view = None;
    let (_, cx) = cx.add_window_view(|w, cx| {
        let viewer = cx.new(|cx| Viewer::new(data.path().into(), w, cx));
        view = Some(viewer.clone());
        gpui_component::Root::new(viewer, w, cx)
    });
    let view = view.unwrap();
    cx.simulate_resize(size(px(1280.), px(700.)));
    cx.run_until_parked();
    let click = |cx: &mut VisualTestContext, id| {
        let b = cx.debug_bounds(id).unwrap();
        cx.simulate_click(b.center(), Default::default());
        cx.run_until_parked();
    };
    let query = |cx: &mut VisualTestContext, text: &str| {
        cx.simulate_keystrokes("cmd-f cmd-a");
        cx.simulate_input(text);
        cx.run_until_parked();
        finish_transition(cx, std::time::Duration::from_millis(150));
    };
    for (split, width, zoom_steps) in [
        (true, 1280., 0),
        (false, 1280., 0),
        (true, 850., 2),
        (false, 850., 2),
    ] {
        cx.simulate_resize(size(px(width), px(700.)));
        let scale = cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.change_zoom(0, w, cx);
                for _ in 0..zoom_steps {
                    v.change_zoom(1, w, cx);
                }
                v.switch_layout(split, cx);
                v.jump(0, None, cx);
                v.state.zoom.factor()
            })
        });
        query(cx, "needle");
        assert_eq!(cx.update(|_, cx| view.read(cx).hits.len()), 2);
        for next in [true, false] {
            if next {
                click(cx, "Next match");
            } else {
                cx.simulate_keystrokes("cmd-shift-g");
                cx.run_until_parked();
            }
            let find = cx.debug_bounds("Find box").unwrap();
            let pane = cx.debug_bounds("Diff pane").unwrap();
            let center = (find.bottom() + px(4. * scale) + pane.bottom()) / 2.;
            // Hit-testing the first glyph of the centered *visual* line should land
            // within one wrapped segment of the active word, even in a very tall row.
            let x = if split {
                pane.center().x + px(66. * scale)
            } else {
                pane.left() + px(84. * scale)
            };
            cx.simulate_click(point(x, center), Default::default());
            cx.run_until_parked();
            cx.update(|_, cx| {
                let v = view.read(cx);
                let hit = &v.hits[v.hit];
                let (at, _) = v.selection.unwrap();
                assert_eq!(at.line, hit.first, "split={split} next={next}");
                assert!(
                    at.byte.abs_diff(hit.start) < 150,
                    "split={split} click={} match={}",
                    at.byte,
                    hit.start
                );
            });
        }
        cx.simulate_keystrokes("cmd-f escape");
        cx.run_until_parked();
    }
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.toggle_file(0);
            cx.notify();
        })
    });
    query(cx, "BASE_48");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.hits.len(), 1);
        assert!(v.hits[0].shared && !v.collapsed.contains(&0));
        assert!(
            v.review.files[0]
                .gaps
                .iter()
                .all(|gap| !gap.hidden.contains(&v.hits[0].first))
        );
    });
    let toggle_option = |cx: &mut VisualTestContext, name| {
        let button = cx.debug_bounds(name).unwrap();
        cx.simulate_mouse_move(button.center(), None, Default::default());
        click(cx, name);
        assert_eq!(cx.debug_bounds(name), Some(button));
        cx.update(|w, cx| {
            let v = view.read(cx);
            assert!(v.ui.find.read(cx).focus_handle(cx).is_focused(w));
        });
    };
    toggle_option(cx, "Match Case");
    assert!(cx.update(|_, cx| view.read(cx).hits.is_empty()));
    toggle_option(cx, "Match Case");
    query(cx, "ase_48");
    toggle_option(cx, "Whole Word");
    assert!(cx.update(|_, cx| view.read(cx).hits.is_empty()));
    toggle_option(cx, "Whole Word");
    toggle_option(cx, "Regex");
    query(cx, "metadata_.*\\(\\)");
    assert_eq!(cx.update(|_, cx| view.read(cx).hits.len()), 1);
    query(cx, "[");
    assert!(cx.update(|_, cx| view.read(cx).search_error.is_some()));

    // A draft and Find can stay open while navigating to matches on either
    // side of the draft in the document. Center each in the unobscured area.
    cx.simulate_resize(size(px(1280.), px(700.)));
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.change_zoom(0, w, cx);
            let line = v.review.files[0]
                .lines
                .iter()
                .position(|l| l.new == Some(58))
                .unwrap();
            let a = Pos {
                file: 0,
                side: Side::Source,
                line,
                byte: 0,
            };
            v.begin_range_note((a, Pos { byte: 4, ..a }), w, cx);
        })
    });
    for (text, below) in [("source_80", true), ("source_20", false)] {
        query(cx, text);
        let find = cx.debug_bounds("Find box").unwrap();
        let pane = cx.debug_bounds("Diff pane").unwrap();
        let draft = cx.debug_bounds("Diff note editor").unwrap();
        let (top, bottom) = if below {
            assert_eq!(draft.top() - find.bottom(), px(4.));
            (draft.bottom() + px(4.), pane.bottom())
        } else {
            assert_eq!(pane.bottom() - draft.bottom(), px(4.));
            (find.bottom() + px(4.), draft.top() - px(4.))
        };
        let row = cx.update(|_, cx| {
            let v = view.read(cx);
            let index = v
                .rows
                .iter()
                .position(|r| {
                    matches!(r, crate::viewer::Row::Code(_, a, b)
                if *a == Some(v.hits[0].first) || *b == Some(v.hits[0].first))
                })
                .unwrap();
            v.scroll.bounds_for_item(index).unwrap()
        });
        assert!(
            (row.center().y - (top + bottom) / 2.).abs() <= px(3.),
            "{row:?} {top:?} {bottom:?}"
        );
    }
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.cancel_note(w, cx);
            v.search_options.regex = false;
        })
    });
    for (file_mode, split) in [(false, true), (false, false), (true, false)] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.switch_layout(split, cx);
                v.switch_view(file_mode, w, cx);
            })
        });
        cx.run_until_parked();
        if file_mode {
            cx.update(|_, cx| {
                view.update(cx, |v, cx| {
                    v.open_snapshot_file(Path::new("code.ts"), OpenMode::Preview, cx)
                })
            });
            cx.run_until_parked();
        }
        query(cx, "    base_45");
        check_find_frames(cx, &view, "    base_45", "    base_45();");
        query(cx, "source_80();");
        check_find_frames(cx, &view, "source_80();", "source_80();\nsource_81();");
    }
}

// Draw and record all intermediate frames, including frames while a superseded
// query is held in the background executor.
fn check_find_frames(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<crate::viewer::Viewer>,
    short: &str,
    long: &str,
) {
    let (release, gate) = async_channel::bounded(1);
    let original = cx.update(|_, cx| {
        view.update(cx, |v, _| {
            v.scroll_frames = Some(Vec::new());
            v.find_gate = Some(gate);
            v.document_scroll().logical_scroll_top()
        })
    });
    let set = |cx: &mut gpui::VisualTestContext, text: &str| {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.ui.find
                    .update(cx, |s, cx| s.set_value(text.to_owned(), w, cx))
            })
        });
        cx.run_until_parked();
        cx.update(|w, cx| w.draw(cx).clear());
    };
    set(cx, "source_118");
    set(cx, long);
    release.try_send(()).unwrap();
    cx.run_until_parked();
    set(cx, short);
    set(cx, "no-such-symbol");
    cx.update(|_, cx| view.update(cx, |v, _| v.search_options.regex = true));
    set(cx, "[");
    assert!(cx.update(|_, cx| view.read(cx).search_error.is_some()));
    cx.update(|_, cx| view.update(cx, |v, _| v.search_options.regex = false));
    set(cx, "");
    cx.update(|_, cx| {
        view.update(cx, |v, _| {
            let frames = v.scroll_frames.take().unwrap();
            assert!(frames.len() >= 5);
            for frame in frames {
                assert_eq!(frame.item_ix, original.item_ix, "{short}");
                assert!(
                    (frame.offset_in_item - original.offset_in_item).abs() <= gpui::px(1.),
                    "{short}: {frame:?} vs {original:?}"
                );
            }
        })
    });
    cx.update(|_, cx| view.update(cx, |v, _| v.scroll_frames = Some(vec![original])));
    set(cx, "source_118");
    cx.update(|_, cx| {
        view.update(cx, |v, _| {
            let final_pos = v.document_scroll().logical_scroll_top();
            assert_ne!(final_pos.item_ix, original.item_ix);
            let same = |a: gpui::ListOffset, b: gpui::ListOffset| {
                a.item_ix == b.item_ix
                    && (a.offset_in_item - b.offset_in_item).abs() <= gpui::px(1.)
            };
            let mut moved = false;
            for frame in v.scroll_frames.take().unwrap() {
                moved |= same(frame, final_pos);
                assert!(
                    same(frame, if moved { final_pos } else { original }),
                    "Intermediate Find position: {frame:?}, from {original:?} to {final_pos:?}"
                );
            }
            assert!(moved);
        })
    });
}

#[gpui::test]
fn tree_follows_only_the_final_find_viewport(cx: &mut gpui::TestAppContext) {
    use crate::viewer::Viewer;
    use gpui::{prelude::*, px, size};
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    run(root, &["init", "-qb", "main"]);
    run(root, &["config", "user.name", "Reviewer"]);
    run(root, &["config", "user.email", "review@example.invalid"]);
    run(root, &["config", "commit.gpgsign", "false"]);
    for id in 0..36 {
        let mut text = (0..64)
            .map(|line| format!("line {line}\n"))
            .collect::<String>();
        if matches!(id, 27 | 28) {
            text = format!("shared needle\n{text}");
        }
        fs::write(root.join(format!("file{id:02}.txt")), text).unwrap();
    }
    commit(root, "base");
    run(root, &["switch", "-qc", "topic"]);
    for id in 0..36 {
        let path = root.join(format!("file{id:02}.txt"));
        let text = fs::read_to_string(&path)
            .unwrap()
            .replace("line 62", "modified 62");
        fs::write(path, text).unwrap();
    }
    commit(root, "changes");
    let data = tempfile::tempdir().unwrap();
    State::for_repo(root).save(data.path()).unwrap();
    cx.update(|cx| {
        crate::fonts::register(cx).unwrap();
        gpui_component::init(cx);
        crate::bind_review_keys(cx);
    });
    let mut view = None;
    let (_, cx) = cx.add_window_view(|w, cx| {
        let v = cx.new(|cx| Viewer::new(data.path().into(), w, cx));
        view = Some(v.clone());
        gpui_component::Root::new(v, w, cx)
    });
    let view = view.unwrap();
    cx.simulate_resize(size(px(1150.), px(650.)));
    cx.run_until_parked();
    for split in [true, false] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.close_find(w, cx);
                v.switch_layout(split, cx);
                v.jump(0, None, cx);
                v.show_find(None, w, cx);
            })
        });
        cx.run_until_parked();
        let set = |cx: &mut gpui::VisualTestContext, text: &str| {
            cx.update(|w, cx| {
                view.update(cx, |v, cx| {
                    v.ui.find
                        .update(cx, |s, cx| s.set_value(text.to_owned(), w, cx))
                })
            });
            cx.run_until_parked();
            cx.update(|w, cx| w.draw(cx).clear());
        };
        let record = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| {
                view.update(cx, |v, _| {
                    v.tree_frames = Some(vec![(v.active_file, v.sidebar_scroll.offset().y)]);
                })
            })
        };
        let check = |cx: &mut gpui::VisualTestContext, max_moves: usize| {
            cx.run_until_parked();
            cx.update(|w, cx| w.draw(cx).clear());
            cx.update(|_, cx| {
                view.update(cx, |v, _| {
                    let frames = v.tree_frames.take().unwrap();
                    assert!(frames.len() > 1);
                    let mut ids: Vec<_> = frames.iter().map(|f| f.0).collect();
                    let mut offsets: Vec<_> = frames.iter().map(|f| f.1).collect();
                    ids.dedup();
                    offsets.dedup();
                    assert!(
                        ids.len() <= max_moves + 1,
                        "transient selected file: {ids:?}"
                    );
                    assert!(
                        offsets.len() <= max_moves + 1,
                        "tree scrolled through {offsets:?}"
                    );
                    assert_eq!(
                        v.active_file,
                        Some(v.rows[v.scroll.logical_scroll_top().item_ix].file())
                    );
                })
            });
        };
        record(cx);
        set(cx, "shared");
        check(cx, 1);
        assert!(cx.update(|_, cx| view.read(cx).active_file.unwrap() > 0));
        record(cx);
        let (release, gate) = async_channel::bounded(1);
        cx.update(|_, cx| view.update(cx, |v, _| v.find_gate = Some(gate)));
        set(cx, "modified");
        set(cx, "shared needle");
        set(cx, "shared need");
        release.try_send(()).unwrap();
        check(cx, 0);
        for step in [1, -1] {
            record(cx);
            cx.update(|_, cx| view.update(cx, |v, cx| v.step(step, cx)));
            check(cx, 1);
        }
    }
}

#[test]
#[ignore = "requires DIFFUSE_TEST_TSGO_ARCHIVE pointing at the pinned macOS package"]
fn real_typescript_hovers_use_the_reviewed_imports() {
    use crate::{
        hover::Block,
        lsp::{DocumentKey, HoverService, Position, Revision, ServerRegistry, Symbol},
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    run(root, &["init", "-qb", "main"]);
    run(root, &["config", "user.name", "Reviewer"]);
    run(root, &["config", "user.email", "review@example.invalid"]);
    run(root, &["config", "commit.gpgsign", "false"]);
    let source = "import { value } from './type';\nconst emoji = '😀'; const inspected = value;\n";
    fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true}}"#,
    )
    .unwrap();
    fs::write(root.join("before.ts"), source).unwrap();
    fs::write(root.join("type.ts"), "export const value = 12 as const;").unwrap();
    commit(root, "numeric import");
    let sha = || {
        String::from_utf8(git::git(root, &["rev-parse", "HEAD"]).unwrap())
            .unwrap()
            .trim()
            .to_owned()
    };
    let base = sha();
    fs::rename(root.join("before.ts"), root.join("after.ts")).unwrap();
    fs::write(
        root.join("type.ts"),
        "export const value = 'changed' as const;",
    )
    .unwrap();
    commit(root, "renamed with a string import");
    let head = sha();
    let data = tempfile::tempdir().unwrap();
    let tools = crate::lsp::install::test_install(data.path());
    let mut sessions = ServerRegistry::default();
    let mut inspect =
        |commit: &str, name: &str, column: usize| {
            let line = source.lines().nth(1).unwrap();
            let position = Position {
                line: 1,
                utf16: line[..line.find("inspected").unwrap() + column]
                    .encode_utf16()
                    .count(),
            };
            let symbol = Symbol {
                document: DocumentKey {
                    revision: Revision {
                        repo: root.into(),
                        commit: commit.into(),
                    },
                    path: name.into(),
                },
                position,
                range: position..position,
            };
            let start = std::time::Instant::now();
            let contents = sessions
                .hover(&tools, symbol)
                .recv_blocking()
                .unwrap()
                .unwrap();
            eprintln!("Hover {name}: {:?}", start.elapsed());
            assert!(contents.iter().any(
                |b| matches!(b,Block::Code(lines) if lines.iter().any(|l|!l.tokens.is_empty()))
            ));
            contents
                .iter()
                .filter_map(|b| {
                    if let Block::Code(lines) = b {
                        Some(lines.iter().map(|l| l.text.as_str()).collect::<String>())
                    } else {
                        None
                    }
                })
                .collect::<String>()
        };
    let base_tip = inspect(&base, "before.ts", 1);
    assert!(base_tip.contains("12"), "{base_tip}");
    assert_eq!(inspect(&base, "before.ts", 5), base_tip);
    assert_eq!(
        tools
            .hover_requests
            .load(std::sync::atomic::Ordering::Relaxed),
        1
    );
    assert!(inspect(&head, "after.ts", 1).contains("changed"));
    fs::write(root.join("type.ts"), "export const value = false;").unwrap();
    assert!(inspect(&head, "after.ts", 1).contains("changed"));
}

#[gpui::test]
#[ignore = "requires DIFFUSE_TEST_TSGO_ARCHIVE pointing at the pinned macOS package"]
fn symbol_hover_follows_the_pointer_and_revision(cx: &mut gpui::TestAppContext) {
    use crate::hover::Block;
    use crate::viewer::Viewer;
    use gpui::{VisualTestContext, point, prelude::*, px, size};
    use std::time::{Duration, Instant};
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    run(root, &["init", "-qb", "main"]);
    run(root, &["config", "user.name", "Reviewer"]);
    run(root, &["config", "user.email", "review@example.invalid"]);
    run(root, &["config", "commit.gpgsign", "false"]);
    for (value, message) in [("12", "base"), ("'current'", "source")] {
        if message == "source" {
            run(root, &["switch", "-qc", "topic"]);
        }
        let tail = (0..80)
            .map(|i| format!("// {message} {i}\n"))
            .collect::<String>();
        fs::write(
            root.join("code.ts"),
            format!("signal;\n/** The reviewed `signal` value. Use this for **typed** results from [the API](https://example.com/api). Additional documentation wraps naturally in the hover card. */\nconst signal = {value};\n{tail}"),
        )
        .unwrap();
        commit(root, message);
    }
    let data = tempfile::tempdir().unwrap();
    cx.update(|cx| crate::lsp::install::use_test_archive(data.path(), cx));
    State::for_repo(root).save(data.path()).unwrap();
    cx.update(|cx| {
        crate::fonts::register(cx).unwrap();
        gpui_component::init(cx);
        crate::bind_review_keys(cx);
    });
    let mut view = None;
    let (_, cx) = cx.add_window_view(|w, cx| {
        let v = cx.new(|cx| Viewer::new(data.path().into(), w, cx));
        view = Some(v.clone());
        gpui_component::Root::new(v, w, cx)
    });
    let view = view.unwrap();
    cx.simulate_resize(size(px(1200.), px(680.)));
    cx.run_until_parked();
    // Viewing the diff alone should install the server from the pinned test archive.
    cx.executor().advance_clock(Duration::from_millis(301));
    cx.run_until_parked();
    assert!(cx.debug_bounds("Installed language server").is_some());
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            assert!(matches!(
                v.language_servers[&crate::lsp::LanguageAdapter::TypeScript]
                    .read(cx)
                    .status,
                crate::lsp::install::Status::Ready(_)
            ));
            v.state.theme = "GitHub Dark".into();
            v.set_theme(w, cx);
        })
    });
    let move_to = |cx: &mut VisualTestContext, side: Side| {
        let file_mode = cx.update(|_, cx| view.read(cx).files.enabled);
        let bounds = cx
            .debug_bounds(if file_mode {
                "code-0-0-source"
            } else if side == Side::Base {
                "code-0-1-base"
            } else {
                "code-0-1-source"
            })
            .unwrap();
        cx.simulate_mouse_move(
            point(bounds.left() + px(2.), bounds.center().y),
            None,
            Default::default(),
        );
        cx.run_until_parked();
    };
    let expect_card = |cx: &mut VisualTestContext, expected: &str| {
        cx.executor().advance_clock(Duration::from_millis(150));
        let start = Instant::now();
        loop {
            cx.run_until_parked();
            let has_signature = cx.update(|_, cx| {
                view.read(cx).hover.content.iter().any(|block| {
                    if let Block::Code(lines) = block {
                        lines.iter().any(|line| line.text.contains(expected))
                    } else {
                        false
                    }
                })
            });
            if has_signature {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(12),
                "Missing hover for {expected}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        // The server response starts the entrance after the hover delay.
        advance_animation(cx, 150);
        let tip = cx.debug_bounds("Symbol information").unwrap();
        for part in ["Hover signature", "Hover documentation"] {
            let section = cx
                .debug_bounds(part)
                .unwrap_or_else(|| panic!("missing {part}"));
            assert!(tip.contains(&section.center()));
        }
        let first = cx.debug_bounds("Hover fragment 0").unwrap();
        let code = cx.debug_bounds("Hover fragment 13").unwrap();
        let following = cx.debug_bounds("Hover fragment 19").unwrap();
        assert_eq!(first.size.height, px(18.));
        assert!(code.size.height >= first.size.height + px(2.));
        assert!(following.left() >= code.right());
        let start = point(first.left() + px(0.1), first.center().y);
        let end = point(code.right() - px(1.), code.center().y);
        cx.simulate_mouse_down(start, gpui::MouseButton::Left, Default::default());
        cx.simulate_mouse_move(end, Some(gpui::MouseButton::Left), Default::default());
        cx.simulate_mouse_up(end, gpui::MouseButton::Left, Default::default());
        cx.simulate_keystrokes("cmd-c");
        assert_eq!(
            cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text())),
            Some("The reviewed signal".into())
        );
        let link = cx.debug_bounds("Hover fragment 59").unwrap();
        cx.simulate_click(link.center(), Default::default());
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/api"));
        cx.simulate_mouse_move(tip.center(), None, Default::default());
        cx.executor().advance_clock(Duration::from_millis(350));
        cx.run_until_parked();
        assert!(cx.update(|_, cx| !view.read(cx).hover.content.is_empty()));
    };
    cx.update(|_, cx| {
        view.read(cx).language_servers[&crate::lsp::LanguageAdapter::TypeScript]
            .clone()
            .update(cx, |s, cx| s.remove(cx))
    });
    move_to(cx, Side::Base);
    cx.executor().advance_clock(Duration::from_millis(350));
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).hover.content.is_empty()));
    cx.update(|_, cx| {
        view.read(cx).language_servers[&crate::lsp::LanguageAdapter::TypeScript]
            .clone()
            .update(cx, |s, cx| s.install(cx))
    });
    cx.run_until_parked();
    move_to(cx, Side::Base);
    cx.executor().advance_clock(Duration::from_millis(80));
    assert!(cx.update(|_, cx| view.read(cx).hover.content.is_empty()));
    move_to(cx, Side::Source);
    expect_card(cx, "current");
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.state.theme = "GitHub Light".into();
            v.set_theme(w, cx);
        })
    });
    cx.simulate_keystrokes("escape");
    assert!(cx.update(|_, cx| view.read(cx).hover.content.is_empty()));
    move_to(cx, Side::Base);
    expect_card(cx, "12");
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.scroll.scroll_by(px(220.));
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).hover.content.is_empty()));
    cx.update(|w, cx| view.update(cx, |v, cx| v.switch_view(true, w, cx)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.open_snapshot_file(Path::new("code.ts"), OpenMode::Preview, cx)
        })
    });
    cx.run_until_parked();
    move_to(cx, Side::Source);
    expect_card(cx, "current");
}

#[gpui::test]
fn launcher_offer_is_once_with_retry_from_settings(cx: &mut gpui::TestAppContext) {
    use crate::launcher::{Check, State};

    let data = tempfile::tempdir().unwrap();
    let (view, w) = open_profile(data.path(), None, cx);
    let check = |w: &mut gpui::VisualTestContext, legacy| {
        w.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.launcher.needs_update = if legacy { || true } else { || false };
                v.launcher.migrate = || panic!("unexpected launcher migration");
                v.check_launcher(
                    window.window_handle(),
                    Check::Startup(data.path().to_owned()),
                    cx,
                );
            });
        });
        w.run_until_parked();
    };
    check(w, false);
    assert!(!w.has_pending_prompt());
    assert_eq!(
        w.update(|_, cx| view.read(cx).launcher.state),
        State::Hidden
    );
    check(w, true);
    assert!(
        w.pending_prompt()
            .unwrap()
            .1
            .contains("/usr/local/bin/ziff")
    );
    w.simulate_prompt_answer("Not Now");
    w.run_until_parked();
    check(w, true);
    assert!(!w.has_pending_prompt());
    w.simulate_keystrokes("cmd-,");
    finish_transition(w, crate::motion::PANEL_DURATION);
    for success in [false, true] {
        let button = w.debug_bounds("Update CLI").unwrap();
        assert!(button.bottom() < w.debug_bounds("Repository row").unwrap().top());
        w.update(|_, cx| {
            view.update(cx, |u, _| {
                u.launcher.migrate = if success { || true } else { || false };
            })
        });
        w.simulate_click(button.center(), Default::default());
        w.run_until_parked();
        assert!(
            w.has_pending_prompt(),
            "Update CLI click before success={success}"
        );
        w.simulate_prompt_answer("Update CLI");
        w.run_until_parked();
        w.update(|_, cx| {
            view.update(cx, |v, cx| {
                assert_eq!(v.launcher_row(v.colors, cx).is_none(), success);
                assert_eq!(
                    v.launcher.state,
                    if success {
                        State::Hidden
                    } else {
                        State::Available
                    }
                );
            });
        });
    }
    check(w, false);
    assert!(!w.has_pending_prompt());
    assert_eq!(
        w.update(|_, cx| view.read(cx).launcher.state),
        State::Hidden
    );
}

#[gpui::test]
fn settings_rechecks_a_launcher_updated_outside_ziff(cx: &mut gpui::TestAppContext) {
    use crate::launcher::State;
    use crate::viewer::Page;

    let data = tempfile::tempdir().unwrap();
    let (view, w) = open_profile(data.path(), None, cx);
    w.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.launcher.state = State::Available;
            v.launcher.needs_update = || false;
            v.launcher.migrate = || panic!("current CLI must not be replaced");
            v.open_panel(Page::Settings, window, cx);
        });
    });
    w.run_until_parked();
    assert_eq!(
        w.update(|_, cx| view.read(cx).launcher.state),
        State::Hidden
    );
    assert!(!w.has_pending_prompt());

    // If the launcher changed while Settings was open, a stale click must also be harmless.
    w.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.launcher.state = State::Available;
            cx.notify();
        })
    });
    finish_transition(w, crate::motion::PANEL_DURATION);
    let button = w.debug_bounds("Update CLI").unwrap();
    w.simulate_click(button.center(), Default::default());
    w.run_until_parked();
    assert!(!w.has_pending_prompt());
    assert_eq!(
        w.update(|_, cx| view.read(cx).launcher.state),
        State::Hidden
    );
}

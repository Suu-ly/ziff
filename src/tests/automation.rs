use super::*;
use crate::{
    agent::{Intent, Request},
    integration::Position,
    viewer::Viewer,
};
use gpui::{Entity, VisualTestContext};
use serde_json::Value;

pub(super) fn request(
    cx: &mut VisualTestContext,
    view: &Entity<Viewer>,
    directory: &Path,
    intent: Intent,
) -> Value {
    let (reply, result) = std::sync::mpsc::channel();
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.agent_request(
                Request {
                    directory: directory.into(),
                    intent,
                    reply,
                },
                w,
                cx,
            )
        })
    });
    cx.run_until_parked();
    result.try_recv().unwrap()
}

#[gpui::test]
fn local_actions_follow_the_mounted_snapshot_and_save_exact_notes(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let root = repo.path();
    fs::write(root.join("new.txt"), "a😀b\nnext\n").unwrap();
    let (data, view, cx) = open_view(&repo, cx);
    let send = |cx: &mut VisualTestContext, intent| request(cx, &view, root, intent);
    let open = || Intent::Compare {
        direct: false,
        source: "topic".into(),
        target: "main".into(),
        source_rev: Some(git::WORKTREE.into()),
        target_rev: None,
    };
    let before = send(cx, Intent::Status);
    let ready = send(cx, open());
    assert_eq!(ready["status"], "ready", "{ready}");
    assert_eq!(ready["source"]["revision"], "worktree");
    assert_eq!(ready["target"]["branch"], "main");
    assert_eq!(ready, send(cx, Intent::Status));
    assert_ne!(ready["review"], before["review"]);
    let note = |start| Intent::AddNote {
        review: ready["review"].as_str().unwrap().into(),
        position: Position {
            path: Some("new.txt".into()),
            side: Some(Side::Source),
            start_line: Some(1),
            end_line: Some(1),
            start_column: Some(start),
            end_column: Some(4),
            ..Default::default()
        },
        message: "Check this".into(),
    };
    assert_eq!(send(cx, note(3))["error"]["code"], "invalid_range");
    assert_eq!(send(cx, note(2))["status"], "saved");
    let base = Intent::AddNote {
        review: ready["review"].as_str().unwrap().into(),
        position: Position {
            path: Some("file00.txt".into()),
            side: Some(Side::Base),
            start_line: Some(1),
            end_line: Some(1),
            ..Default::default()
        },
        message: "Deletion".into(),
    };
    assert_eq!(send(cx, base)["status"], "saved");
    let saved = State::load(data.path()).unwrap();
    assert_eq!(saved.notes.len(), 2);
    assert_eq!(saved.notes[0].excerpt, "😀");
    assert_eq!(saved.notes[0].comment, "Check this");
    assert_eq!(saved.notes[1].excerpt, "base");
    assert!(saved.notes.iter().all(|n| n.origin.is_none()));
    fs::write(root.join("new.txt"), "updated\n").unwrap();
    let button = cx.debug_bounds("Refresh").unwrap().center();
    cx.simulate_click(button, Default::default());
    cx.run_until_parked();
    assert_ne!(send(cx, Intent::Status)["review"], ready["review"]);
    assert_eq!(send(cx, note(2))["error"]["code"], "stale_review");
    assert_eq!(State::load(data.path()).unwrap().notes.len(), 2);
}

#[gpui::test]
fn failed_opens_and_drafts_preserve_the_active_review(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    let send = |cx: &mut VisualTestContext, intent| request(cx, &view, repo.path(), intent);
    let initial = send(cx, Intent::Status);
    let open = |source: &str| Intent::Compare {
        direct: false,
        source: source.into(),
        target: "main".into(),
        source_rev: None,
        target_rev: None,
    };
    assert_eq!(send(cx, open("missing"))["error"]["code"], "load_failed");
    assert_eq!(initial, send(cx, Intent::Status));
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            let start = Pos {
                file: 0,
                side: Side::Source,
                line: v.review.files[0]
                    .lines
                    .iter()
                    .position(|l| l.new == Some(1))
                    .unwrap(),
                byte: 0,
            };
            v.begin_range_note((start, Pos { byte: 1, ..start }), w, cx);
        })
    });
    assert_eq!(send(cx, open("main"))["error"]["code"], "draft_open");
    let after = send(cx, Intent::Status);
    assert_eq!(after["review"], initial["review"]);
    assert_eq!(after["draft_open"], true);
}

#[gpui::test]
fn explicitly_pinned_commits_stay_visible_in_the_branch_history(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    let ready = request(
        cx,
        &view,
        repo.path(),
        Intent::Compare {
            direct: false,
            source: "topic".into(),
            target: "main".into(),
            source_rev: Some("HEAD~1".into()),
            target_rev: Some("main".into()),
        },
    );
    assert_eq!(ready["status"], "ready", "{ready}");
    assert_eq!(ready["source"]["branch"], "topic");
    assert_eq!(ready["source"]["commit"], ready["target"]["commit"]);
    assert_eq!(ready["base_kind"], "target");
    let open = |cx: &mut VisualTestContext, name: &'static str| {
        let point = cx.debug_bounds(name).unwrap().center();
        cx.simulate_click(point, Default::default());
        cx.run_until_parked();
    };
    open(cx, "Source commit");
    cx.update(|_, cx| {
        let v = view.read(cx);
        let picker = v.picker.as_ref().unwrap();
        assert_eq!(picker.current_revision, Some(1));
        assert_eq!(picker.selected, 2);
        assert_eq!(picker.commits[1].sha, v.review.head);
    });
    cx.simulate_keystrokes("escape");
    open(cx, "Target commit");
    cx.update(|_, cx| {
        let v = view.read(cx);
        let picker = v.picker.as_ref().unwrap();
        assert_eq!(picker.current_revision, Some(0));
        assert_eq!(picker.selected, 0);
    });
}

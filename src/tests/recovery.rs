use super::*;
use crate::{agent::Intent, integration::Position, viewer::Page};
use gpui::VisualTestContext;
use serde_json::json;

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("Missing {selector}"));
    cx.simulate_click(bounds.center(), Default::default());
    cx.run_until_parked();
}

fn backups(dir: &Path) -> Vec<Vec<u8>> {
    fs::read_dir(dir)
        .unwrap()
        .map(|file| file.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "bak"))
        .map(|path| fs::read(path).unwrap())
        .collect()
}

fn damaged_profile(repo: &Path) -> String {
    let review = git::compare(repo, "topic", "main").unwrap();
    let line = review.files[0]
        .lines
        .iter()
        .position(|l| l.new == Some(1))
        .unwrap();
    let start = Pos {
        file: 0,
        side: Side::Source,
        line,
        byte: 0,
    };
    let mut note = Note::from_range(&review, start, Pos { byte: 3, ..start }).unwrap();
    note.comment = "Keep this note".into();
    let scope = crate::groups::Scope::for_review(&review, None);
    let mut reviewed = ReviewedFiles::default();
    reviewed.set(&review, 1, true);
    json!({
        "repo": repo, "split": "side", "show_line_signs": true,
        "notes": [note, {"comment":false}], "reviewed":reviewed,
        "groups":[[scope, {"last_id":1,"named":[{"id":1,"name":"Main"}],"assignments":{"file00.txt":1}}]]
    }).to_string()
}

#[gpui::test]
fn repair_requires_consent_preserves_records_and_unlocks_the_open_review(
    cx: &mut gpui::TestAppContext,
) {
    let repo = panels::comparison(2);
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join("review.json");
    let original = damaged_profile(repo.path());
    fs::write(&path, &original).unwrap();
    let (view, cx) = open_profile(data.path(), None, cx);
    advance_animation(cx, 300);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            assert!(!v.can_save() && v.can_navigate_notes() && !v.can_edit_notes());
            assert!(!v.can_edit_groups() && v.groups_ready());
            assert!(v.state.show_line_signs && v.state.split);
            assert!(v.anchors[0].is_some());
            assert_eq!(v.state.notes.len(), 1);
            assert!(v.reviewed.contains(&1));
            v.edit_note(0, false, w, cx);
            assert!(v.draft.is_none());
            v.delete_note(0, cx);
            v.resolve_note(0, cx);
            v.toggle_reviewed(1, cx);
            assert_eq!(v.state.notes.len(), 1);
            assert!(!v.state.notes[0].resolved);
            assert!(v.reviewed.contains(&1));
            assert!(!v.prepare_restart(cx));
        })
    });
    advance_animation(cx, 300);
    assert!(cx.debug_bounds("close-Main").is_none());
    click(cx, "tab-Main");
    assert_eq!(cx.update(|_, cx| view.read(cx).shown.clone()), [0]);
    click(cx, "review-file-0");
    assert!(!cx.update(|_, cx| view.read(cx).reviewed.contains(&0)));
    click(cx, "Repair");
    let preview = cx.pending_prompt().unwrap().1;
    assert!(
        preview.contains("Reset split") && preview.contains("notes at positions 2"),
        "{preview}"
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert!(backups(data.path()).is_empty());
    assert!(!cx.update(|_, cx| view.read(cx).can_save()));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.report_error("An unrelated error".into());
            cx.notify();
        })
    });
    advance_animation(cx, 300);
    click(cx, "Repair");
    cx.simulate_prompt_answer("Repair");
    cx.run_until_parked();
    advance_animation(cx, 300);
    assert_eq!(backups(data.path()), [original.into_bytes()]);
    assert!(!cx.update(|_, cx| view.read(cx).toasts.ids().contains(&1)));
    assert!(cx.debug_bounds("close-Main").is_some());
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert!(v.can_edit_notes() && v.can_edit_groups());
            assert_eq!(v.error, "An unrelated error");
            assert!(
                v.review_toasts(cx)
                    .iter()
                    .any(|t| t.message.as_ref() == "An unrelated error")
            );
            v.resolve_note(0, cx);
            v.toggle_reviewed(0, cx);
        })
    });
    let saved = State::load(data.path()).unwrap();
    assert!(saved.split && saved.show_line_signs);
    assert_eq!(saved.notes.len(), 1);
    assert!(saved.notes[0].resolved);
    assert_eq!(saved.notes[0].comment, "Keep this note");
    assert!(!saved.groups.is_empty());
    assert_eq!(
        saved
            .reviewed
            .matching(&git::compare(repo.path(), "topic", "main").unwrap())
            .len(),
        2
    );
}

#[gpui::test]
fn dismissed_recovery_is_available_in_settings_and_cli_edits_stay_locked(
    cx: &mut gpui::TestAppContext,
) {
    let repo = panels::comparison(2);
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join("review.json");
    let original = damaged_profile(repo.path());
    fs::write(&path, &original).unwrap();
    let (view, cx) = open_profile(data.path(), None, cx);
    advance_animation(cx, 300);
    click(cx, "Dismiss toast 1");
    advance_animation(cx, 300);
    assert!(!cx.update(|_, cx| view.read(cx).toasts.ids().contains(&1)));
    let send =
        |cx: &mut VisualTestContext, intent| automation::request(cx, &view, repo.path(), intent);
    let status = send(cx, Intent::Status);
    let review = status["review"].as_str().unwrap().to_owned();
    let listing = send(
        cx,
        Intent::GroupList {
            review: review.clone(),
            cursor: None,
        },
    );
    let result = send(
        cx,
        Intent::GroupApply {
            review: review.clone(),
            version: listing["version"].as_u64().unwrap(),
            plan: serde_json::from_value(json!({"groups":[{"name":"New","files":[0]}]})).unwrap(),
        },
    );
    assert_eq!(result["error"]["code"], "save_failed");
    let result = send(
        cx,
        Intent::AddNote {
            review,
            message: "New".into(),
            position: Position {
                path: Some("file00.txt".into()),
                side: Some(Side::Source),
                start_line: Some(1),
                end_line: Some(1),
                ..Default::default()
            },
        },
    );
    assert_eq!(result["error"]["code"], "save_failed");
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            let old = v.state.zoom;
            v.change_zoom(1, w, cx);
            assert_ne!(v.state.zoom, old);
            v.state.animations.side = false;
            v.open_panel(Page::Settings, w, cx);
        })
    });
    advance_animation(cx, 300);
    click(cx, "Saving disabled");
    advance_animation(cx, 300);
    assert!(!cx.update(|_, cx| view.read(cx).toasts.ids().is_empty()));
    click(cx, "Repair");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    assert_eq!(fs::read_to_string(path).unwrap(), original);
}

#[gpui::test]
fn malformed_data_needs_explicit_fresh_start_and_keeps_exact_bytes(cx: &mut gpui::TestAppContext) {
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join("review.json");
    let original = b"{\"notes\":[\xff";
    fs::write(&path, original).unwrap();
    let (view, cx) = open_profile(data.path(), None, cx);
    advance_animation(cx, 300);
    assert!(cx.debug_bounds("Repair").is_none());
    click(cx, "Start fresh");
    assert!(cx.pending_prompt().unwrap().1.contains("default settings"));
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(backups(data.path()).is_empty());
    cx.simulate_prompt_answer("Start fresh");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).can_save()));
    assert_eq!(backups(data.path()), [original.to_vec()]);
    let saved = State::load(data.path()).unwrap();
    assert_eq!(
        serde_json::to_value(saved).unwrap(),
        serde_json::to_value(State::default()).unwrap()
    );
}

#[gpui::test]
fn external_change_during_confirmation_requires_retry(cx: &mut gpui::TestAppContext) {
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join("review.json");
    fs::write(&path, r#"{"split":"bad"}"#).unwrap();
    let (view, cx) = open_profile(data.path(), None, cx);
    advance_animation(cx, 300);
    click(cx, "Repair");
    let replacement = r#"{"split":false,"show_line_signs":true}"#;
    fs::write(&path, replacement).unwrap();
    cx.simulate_prompt_answer("Repair");
    cx.run_until_parked();
    advance_animation(cx, 300);
    assert!(!cx.update(|_, cx| view.read(cx).can_save()));
    assert_eq!(fs::read_to_string(&path).unwrap(), replacement);
    assert!(backups(data.path()).is_empty());
    click(cx, "Retry");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.can_save() && !v.state.split && v.state.show_line_signs);
    });
}

#[gpui::test]
fn unreadable_file_can_only_be_revealed_or_retried(cx: &mut gpui::TestAppContext) {
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join("review.json");
    fs::create_dir(&path).unwrap();
    let (view, cx) = open_profile(data.path(), None, cx);
    advance_animation(cx, 300);
    assert!(cx.debug_bounds("Show in Finder").is_some());
    assert!(cx.debug_bounds("Repair").is_none() && cx.debug_bounds("Start fresh").is_none());
    click(cx, "Retry");
    advance_animation(cx, 300);
    assert!(!cx.update(|_, cx| view.read(cx).can_save()));
    assert!(path.is_dir() && backups(data.path()).is_empty());
    fs::rename(&path, data.path().join("moved")).unwrap();
    fs::write(&path, r#"{"show_line_signs": true}"#).unwrap();
    click(cx, "Retry");
    assert!(cx.update(|_, cx| view.read(cx).can_save() && view.read(cx).state.show_line_signs));
}

#[test]
fn repair_keeps_every_valid_note_in_order_and_creates_unique_backups() {
    let repo = panels::comparison(2);
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join("review.json");
    let mut profile: serde_json::Value =
        serde_json::from_str(&damaged_profile(repo.path())).unwrap();
    let note = profile["notes"][0].clone();
    let notes = profile["notes"].as_array_mut().unwrap();
    notes.clear();
    for index in 0..100 {
        let mut entry = note.clone();
        entry["comment"] = json!(format!("Review {index}"));
        notes.push(entry);
    }
    notes.insert(45, json!({"comment": "damaged"}));
    let original = serde_json::to_vec(&profile).unwrap();
    for _ in 0..2 {
        fs::write(&path, &original).unwrap();
        let failure = State::load(data.path()).err().unwrap();
        let (state, recovery) = failure.prepare(data.path(), None);
        assert!(recovery.preview().contains("notes at positions 46"));
        let backup = recovery.publish(&state, data.path()).unwrap();
        assert_eq!(fs::read(backup).unwrap(), original);
        let saved = State::load(data.path()).unwrap();
        assert_eq!(saved.notes.len(), 100);
        for (index, entry) in saved.notes.iter().enumerate() {
            assert_eq!(entry.comment, format!("Review {index}"));
        }
    }
    assert_eq!(backups(data.path()).len(), 2);
}

use super::*;
use serde_json::json;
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
fn repair_keeps_valid_entries_and_allows_immediate_edits(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join("review.json");
    let original = damaged_profile(repo.path());
    fs::write(&path, &original).unwrap();
    let (view, cx) = open_profile(data.path(), None, cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert!(v.can_edit_notes() && v.can_edit_groups());
            assert!(v.state.show_line_signs && v.state.split);
            assert_eq!(v.state.notes.len(), 1);
            assert!(v.reviewed.contains(&1));
            assert!(v.groups.data.named.is_empty());
            assert!(
                v.review_toasts(cx)
                    .iter()
                    .any(|t| t.message.contains("repaired review.json"))
            );
            v.toggle_reviewed(1, cx);
            v.resolve_note(0, cx);
        })
    });
    let saved = State::load(data.path()).unwrap();
    assert!(saved.notes[0].resolved);
    assert!(
        saved
            .reviewed
            .matching(&git::compare(repo.path(), "topic", "main").unwrap())
            .is_empty()
    );
    assert_eq!(fs::read_to_string(path).unwrap(), original);
}

#[gpui::test]
fn malformed_data_starts_fresh_automatically_and_keeps_exact_bytes(cx: &mut gpui::TestAppContext) {
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join("review.json");
    let bytes = [b'{', 255, 0, 42];
    fs::write(&path, bytes).unwrap();
    let (view, cx) = open_profile(data.path(), None, cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert!(v.review_toasts(cx)[0].message.contains("started fresh"));
            v.state.split = false;
            v.save();
        })
    });
    assert_eq!(fs::read(path).unwrap(), bytes);
    assert!(!State::load(data.path()).unwrap().split);
    let profile = crate::store::Profile::open(data.path(), None, None);
    assert!(profile.warnings.is_empty(), "{:?}", profile.warnings);
}

#[gpui::test]
fn unavailable_profile_allows_interactive_edits_but_does_not_acknowledge_cli_saves(
    cx: &mut gpui::TestAppContext,
) {
    use crate::agent::Intent;
    let repo = panels::comparison(2);
    let data = tempfile::tempdir().unwrap();
    fs::create_dir(data.path().join("review.json")).unwrap();
    let (view, cx) = open_profile(data.path(), None, cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert!(v.review_toasts(cx)[0].message.contains("memory"));
            v.state.repo = repo.path().to_owned();
            v.reload("topic".into(), "main".into(), cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert!(v.can_edit_notes() && v.can_edit_groups());
            v.toggle_reviewed(0, cx);
            assert!(v.reviewed.contains(&0));
        })
    });
    let status = automation::request(cx, &view, repo.path(), Intent::Status);
    let result = automation::request(
        cx,
        &view,
        repo.path(),
        Intent::AddNote {
            review: status["review"].as_str().unwrap().to_owned(),
            position: crate::integration::Position::default(),
            message: "unsaved".into(),
        },
    );
    assert_eq!(result["error"]["code"], "save_failed");
    assert!(data.path().join("review.json").is_dir());
    assert!(!data.path().join("reviews.sqlite").exists());
}

#[test]
fn repair_keeps_every_valid_note_in_order_and_migrates_once() {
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
    fs::write(&path, &original).unwrap();
    for first in [true, false] {
        let profile = crate::store::Profile::open(data.path(), None, None);
        assert_eq!(
            !profile.warnings.is_empty(),
            first,
            "{:?}",
            profile.warnings
        );
        assert_eq!(fs::read(&path).unwrap(), original);
        let saved = State::load(data.path()).unwrap();
        assert_eq!(saved.notes.len(), 100);
        for (index, entry) in saved.notes.iter().enumerate() {
            assert_eq!(entry.comment, format!("Review {index}"));
        }
    }
}

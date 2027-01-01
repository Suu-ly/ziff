use super::*;
use crate::groups::Scope;
use database::{BACKUP, Database, FILE, LIFETIME};
use serde_json::json;
use tempfile::tempdir;

#[path = "branch_tests.rs"]
mod branches;

fn review() -> Review {
    Review {
        root: "/repo".into(),
        source: "topic".into(),
        target: "main".into(),
        ..Default::default()
    }
}

fn legacy(r: &Review) -> State {
    serde_json::from_value(json!({
        "repo":r.root, "theme":"Dracula", "split":false,
        "notes":[{"repo":r.root,"source":r.source,"target":r.target,"rev":"abc","path":"a.rs","side":"Source","first":1,"last":1,"start_col":0,"end_col":1,"excerpt":"x","full_lines":["x"],"comment":"Keep this note","resolved":false}],
        "reviewed":[{"repo":r.root,"source":r.source,"target":r.target,
            "files":{"a.rs":{"original_path":"a.rs","objects_and_modes":"123"}}}],
        "groups":[[Scope::for_review(r,None),{"last_id":3,"named":[{"id":3,"name":"Keep"}],"assignments":{"a.rs":3}}]],
        "deleted_imports":[{"provider":"fixture","checkout":r.root,"target":{"repo":"a/b","number":4},"thread":"1","comment":"2"}]
    })).unwrap()
}

fn open(dir: &Path) -> Profile {
    let profile = Profile::open(dir, None, None);
    assert!(profile.storage.durable(), "{:?}", profile.warnings);
    profile
}

fn edit(dir: &Path) {
    let mut p = open(dir);
    p.storage.activate(&mut p.state, &review(), None).unwrap();
    p.state.notes[0].comment = "Changed after import".into();
    p.storage.write(&mut p.state, Change::Notes).unwrap();
    p.storage.finish();
}

#[test]
fn interrupted_publication_reimports_exactly_once_at_each_boundary() {
    for published in 0..=3 {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        let mut source = legacy(&review());
        source.save(dir).unwrap();
        source.groups = Default::default();
        let original = fs::read(dir.join("review.json")).unwrap();
        drop(open(dir));
        fs::rename(dir.join("storage.version"), dir.join("storage.pending")).unwrap();
        for file in ["preferences.json", FILE, BACKUP]
            .into_iter()
            .skip(published)
        {
            fs::remove_file(dir.join(file)).unwrap();
        }
        for _ in 0..2 {
            let mut p = open(dir);
            assert!(p.warnings.is_empty(), "{:?}", p.warnings);
            p.storage.finish();
            let loaded = State::load(dir).unwrap();
            assert_eq!(
                serde_json::to_value(loaded).unwrap(),
                serde_json::to_value(&source).unwrap()
            );
        }
        assert_eq!(fs::read(dir.join("review.json")).unwrap(), original);
    }
}

#[test]
fn partial_migration_with_a_changed_source_never_discards_the_staged_data() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    legacy(&review()).save(dir).unwrap();
    drop(open(dir));
    fs::rename(dir.join("storage.version"), dir.join("storage.pending")).unwrap();
    fs::write(dir.join("review.json"), b"{").unwrap();
    let p = Profile::open(dir, None, None);
    assert!(!p.storage.durable());
    assert_eq!(State::load(dir).unwrap().notes.len(), 1);
    assert!(!dir.join("storage.version").exists());
}

#[test]
fn malformed_or_missing_preferences_recover_independently_and_only_once() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    legacy(&review()).save(dir).unwrap();
    edit(dir);
    let before = fs::read(dir.join(FILE)).unwrap();
    let path = dir.join("preferences.json");
    for input in [
        Some(br#"{"split":false,"animations":{"side":2}}"#.as_slice()),
        Some(b"{"),
        None,
    ] {
        if let Some(bytes) = input {
            fs::write(&path, bytes).unwrap();
        } else {
            fs::remove_file(&path).unwrap();
        }
        let p = open(dir);
        assert_eq!(p.warnings.len(), 1);
        assert_eq!(p.state.split, input.is_none_or(|b| b.len() == 1));
        assert!(p.state.animations.side);
        if let Some(bytes) = input {
            assert_eq!(fs::read(dir.join("preferences.json.bak")).unwrap(), bytes);
        }
        assert!(open(dir).warnings.is_empty());
        assert_eq!(fs::read(dir.join(FILE)).unwrap(), before);
        assert_eq!(
            State::load(dir).unwrap().notes[0].comment,
            "Changed after import"
        );
    }
}

#[test]
fn restore_uses_the_latest_verified_snapshot_and_keeps_the_damaged_database() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    legacy(&review()).save(dir).unwrap();
    edit(dir);
    let path = dir.join(FILE);
    let backup = fs::read(dir.join(BACKUP)).unwrap();
    fs::write(&path, b"broken").unwrap();
    fs::write(dir.join("reviews.sqlite-shm"), b"sidecar").unwrap();
    let id = fs::read_to_string(dir.join("storage.version")).unwrap();
    assert!(storage::backup(dir, &id).is_err());
    assert_eq!(fs::read(dir.join(BACKUP)).unwrap(), backup);
    let p = open(dir);
    assert_eq!(p.warnings.len(), 1);
    assert!(p.warnings[0].contains("UTC"));
    assert_eq!(p.state.theme, "Dracula");
    assert_eq!(
        State::load(dir).unwrap().notes[0].comment,
        "Changed after import"
    );
    let damaged = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .find(|d| d.file_name().to_string_lossy().starts_with("damaged-"))
        .unwrap()
        .path();
    assert_eq!(fs::read(damaged.join(FILE)).unwrap(), b"broken");
    assert_eq!(
        fs::read(damaged.join("reviews.sqlite-shm")).unwrap(),
        b"sidecar"
    );
    assert!(open(dir).warnings.is_empty());
}

#[test]
fn absent_or_corrupt_backup_does_not_resurrect_the_legacy_profile() {
    for missing in [false, true] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        legacy(&review()).save(dir).unwrap();
        edit(dir);
        if missing {
            fs::remove_file(dir.join(FILE)).unwrap();
            fs::remove_file(dir.join(BACKUP)).unwrap();
        } else {
            fs::write(dir.join(FILE), []).unwrap();
            fs::write(dir.join(BACKUP), b"broken").unwrap();
        }
        let p = open(dir);
        assert!(p.warnings[0].contains("started fresh"));
        assert_eq!(p.state.theme, "Dracula");
        assert!(State::load(dir).unwrap().notes.is_empty());
        assert!(open(dir).warnings.is_empty());
    }
}

#[test]
fn locked_newer_and_inaccessible_stores_are_never_reset() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    legacy(&review()).save(dir).unwrap();
    edit(dir);
    let bytes = fs::read(dir.join(BACKUP)).unwrap();
    let path = dir.join(FILE);
    let conn = database::connect(&path, false).unwrap();
    conn.execute_batch("BEGIN EXCLUSIVE").unwrap();
    assert!(!Profile::open(dir, None, None).storage.durable());
    conn.execute_batch("ROLLBACK; PRAGMA user_version=20")
        .unwrap();
    drop(conn);
    let before = fs::read(&path).unwrap();
    assert!(!Profile::open(dir, None, None).storage.durable());
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(fs::read(dir.join(BACKUP)).unwrap(), bytes);
    fs::write(&path, b"broken").unwrap();
    fs::rename(dir.join(BACKUP), dir.join("unavailable")).unwrap();
    fs::create_dir(dir.join(BACKUP)).unwrap();
    assert!(!Profile::open(dir, None, None).storage.durable());
    assert_eq!(fs::read(&path).unwrap(), b"broken");
}

#[test]
fn review_writes_recheck_profile_and_version_after_open() {
    for change in ["PRAGMA user_version=3", "UPDATE profile SET id='other'"] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        let path = dir.join(FILE);
        legacy(&review()).save(dir).unwrap();
        let mut p = open(dir);
        p.storage.activate(&mut p.state, &review(), None).unwrap();
        let backup = fs::read(dir.join(BACKUP)).unwrap();
        database::connect(&path, false)
            .unwrap()
            .execute_batch(change)
            .unwrap();
        let before = fs::read(&path).unwrap();

        p.state.notes.clear();
        assert!(
            p.storage.write(&mut p.state, Change::Notes).is_err(),
            "{change}"
        );
        p.storage.finish();
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(fs::read(dir.join(BACKUP)).unwrap(), backup);
    }
}

#[test]
fn activation_and_maintenance_recheck_storage_before_expiring_checks() {
    for change in ["PRAGMA user_version=3", "UPDATE profile SET id='other'"] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        let path = dir.join(FILE);
        legacy(&review()).save(dir).unwrap();
        let mut p = open(dir);
        let conn = database::connect(&path, false).unwrap();
        conn.execute("UPDATE comparisons SET active=0", []).unwrap();
        conn.execute_batch(change).unwrap();
        drop(conn);
        let before = fs::read(&path).unwrap();

        assert!(p.storage.scan(None).is_err(), "{change}");
        assert!(
            p.storage.activate(&mut p.state, &review(), None).is_err(),
            "{change}"
        );
        p.storage.finish();
        assert_eq!(fs::read(&path).unwrap(), before);
    }
}

#[test]
fn maintenance_rejects_a_replacement_database_from_another_profile() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let path = dir.join(FILE);
    let mut p = open(dir);
    fs::rename(&path, dir.join("original.sqlite")).unwrap();
    database::create(&path, "other", &legacy(&review()), 0).unwrap();
    let before = fs::read(&path).unwrap();

    assert!(p.storage.scan(None).is_err());
    p.storage.finish();
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn concurrent_edits_cannot_overwrite_saved_changes() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    legacy(&review()).save(dir).unwrap();
    let mut a = open(dir);
    let mut b = open(dir);
    let before = fs::read(dir.join(FILE)).unwrap();
    a.state.split = true;
    a.storage.save_preferences(&a.state).unwrap();
    assert_eq!(fs::read(dir.join(FILE)).unwrap(), before);
    assert!(b.storage.save_preferences(&b.state).is_err());
    for p in [&mut a, &mut b] {
        p.storage.activate(&mut p.state, &review(), None).unwrap();
    }
    a.state.notes[0].resolved = true;
    a.storage.write(&mut a.state, Change::Notes).unwrap();
    b.state.notes.clear();
    assert!(b.storage.write(&mut b.state, Change::Notes).is_err());
    let state = State::load(dir).unwrap();
    assert!(state.split && state.notes[0].resolved);
}

#[test]
fn checkmarks_expire_before_reactivation_only_after_sixty_days() {
    for delta in [-1, 0, 1] {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join(FILE);
        let r = review();
        let imported_at = 100;
        database::create(&path, "test", &legacy(&r), imported_at).unwrap();
        let mut db = Database::new(database::connect(&path, false).unwrap(), "test");
        let now = imported_at + LIFETIME + delta;
        assert_eq!(
            db.preview(&r, now).unwrap().reviewed.0.is_empty(),
            delta >= 0
        );
        let mut state = State::default();
        db.activate(&mut state, &r, None, now).unwrap();
        assert_eq!(state.reviewed.0.is_empty(), delta >= 0);
        assert_eq!(state.notes.len(), 1);
        assert_eq!(state.groups.0.len(), 1);
        db.activate(&mut state, &r, None, now + LIFETIME + 1)
            .unwrap();
        assert_eq!(state.reviewed.0.is_empty(), delta >= 0);
        let count: i64 = db
            .conn
            .query_row("SELECT count(*) FROM deleted_imports", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 1);
        let active: i64 = db
            .conn
            .query_row("SELECT active FROM comparisons", [], |row| row.get(0))
            .unwrap();
        assert_eq!(active, now);
        db.write(&mut state, Change::ImportedNotes, now + 5000)
            .unwrap();
        let after_refresh: i64 = db
            .conn
            .query_row("SELECT active FROM comparisons", [], |row| row.get(0))
            .unwrap();
        assert_eq!(after_refresh, now);
        db.write(&mut state, Change::Notes, now + 5001).unwrap();
        let after_edit: i64 = db
            .conn
            .query_row("SELECT active FROM comparisons", [], |row| row.get(0))
            .unwrap();
        assert_eq!(after_edit, now + 5001);
    }
}

#[test]
#[ignore = "manual profile timing with a large review history"]
fn measure_review_history() {
    use std::time::Instant;
    for size in [1, 5000] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        let mut state = State::default();
        for i in 0..size {
            let mut r = review();
            r.source = format!("topic{i}");
            let pair = legacy(&r);
            state.notes.extend(pair.notes);
            state.reviewed.0.extend(pair.reviewed.0);
            state.groups.0.extend(pair.groups.0);
        }
        state.save(dir).unwrap();
        let start = Instant::now();
        drop(open(dir));
        let migration = start.elapsed();
        let start = Instant::now();
        let mut p = open(dir);
        let startup = start.elapsed();
        let mut r = review();
        r.source = format!("topic{}", size - 1);
        let start = Instant::now();
        p.storage.activate(&mut p.state, &r, None).unwrap();
        let switch = start.elapsed();
        assert_eq!(p.state.notes.len(), 1);
        assert!(p.state.groups.is_empty());
        assert_eq!(p.state.reviewed.0.len(), 1);
        let start = Instant::now();
        p.state.notes[0].resolved = true;
        p.storage.write(&mut p.state, Change::Notes).unwrap();
        let save = start.elapsed();
        let start = Instant::now();
        p.storage.finish();
        let backup = start.elapsed();
        let bytes = dir.join(FILE).metadata().unwrap().len();
        eprintln!(
            "{size} reviews, {bytes} bytes: import {migration:?} startup {startup:?} switch {switch:?} note {save:?} backup {backup:?}"
        );
    }
}

#[test]
fn duplicate_fields_preserve_valid_records_but_skip_legacy_groups() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let mut source = serde_json::to_value(legacy(&review())).unwrap();
    let note = source["notes"][0].clone();
    source["notes"][0]["comment"] = json!("second");
    let second = &source["notes"][0];
    let list = &source["reviewed"];
    let groups = &source["groups"];
    let other = groups
        .to_string()
        .replace("Keep", "Other")
        .replace("a.rs", "b.rs");
    let json = format!(
        r#"{{"notes":[{note}],"notes":[false,{second}],"reviewed":{list},"reviewed":{list},"groups":{groups},"groups":{other},"animations":{{"side":false,"side":3}}}}"#
    );
    fs::write(dir.join("review.json"), &json).unwrap();
    assert_eq!(open(dir).warnings.len(), 1);
    let saved = State::load(dir).unwrap();
    assert_eq!(saved.notes.len(), 2);
    assert_eq!(saved.notes[0].comment, "Keep this note");
    assert_eq!(saved.notes[1].comment, "second");
    assert!(!saved.animations.side);
    assert_eq!(saved.reviewed.0.len(), 1);
    assert!(saved.groups.is_empty());
    assert_eq!(fs::read_to_string(dir.join("review.json")).unwrap(), json);
    assert!(open(dir).warnings.is_empty());
}

#[test]
fn unsupported_json_format_is_not_repaired_or_replaced() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let future = br#"{"schema_version":42,"split":false}"#;
    fs::write(dir.join("review.json"), future).unwrap();
    let p = Profile::open(dir, None, None);
    assert!(!p.storage.durable());
    assert!(!dir.join(FILE).exists());
    assert_eq!(fs::read(dir.join("review.json")).unwrap(), future);
}

#[test]
fn unavailable_writes_leave_saved_reviews_and_the_snapshot_intact() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    legacy(&review()).save(dir).unwrap();
    let mut p = open(dir);
    p.storage.activate(&mut p.state, &review(), None).unwrap();
    let backup = fs::read(dir.join(BACKUP)).unwrap();
    let conn = database::connect(&dir.join(FILE), false).unwrap();
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    p.state.notes.clear();
    assert!(p.storage.write(&mut p.state, Change::Notes).is_err());
    p.storage.offline();
    conn.execute_batch("ROLLBACK").unwrap();
    assert!(p.storage.write(&mut p.state, Change::Notes).is_err());
    assert!(p.state.notes.is_empty());
    assert_eq!(State::load(dir).unwrap().notes.len(), 1);
    assert_eq!(fs::read(dir.join(BACKUP)).unwrap(), backup);
}

#[test]
fn editing_an_interleaved_import_preserves_note_order_and_stable_ids() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let mut state = legacy(&review());
    let mut other = review();
    other.source = "other".into();
    state.notes.insert(0, legacy(&other).notes.remove(0));
    state.notes.insert(1, legacy(&other).notes.remove(0));
    state.notes.insert(2, legacy(&other).notes.remove(0));
    state.notes.push(legacy(&review()).notes.remove(0));
    state.save(dir).unwrap();
    let mut p = open(dir);
    p.storage.activate(&mut p.state, &review(), None).unwrap();
    let first = p.state.notes[0].row_id.unwrap();
    p.state.notes[1].comment = "last".into();
    p.storage.write(&mut p.state, Change::Notes).unwrap();
    p.storage.activate(&mut p.state, &other, None).unwrap();
    assert_eq!(p.state.notes.len(), 3);
    p.storage.activate(&mut p.state, &review(), None).unwrap();
    assert_eq!(p.state.notes[0].row_id, Some(first));
    assert_eq!(p.state.notes[1].comment, "last");
}

#[test]
fn maintenance_expires_only_inactive_checklists_and_skips_concurrent_sessions() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let mut source = legacy(&review());
    let mut other = review();
    other.source = "elsewhere".into();
    source.reviewed.0.extend(legacy(&other).reviewed.0);
    source.save(dir).unwrap();
    let mut p = open(dir);
    p.storage.activate(&mut p.state, &review(), None).unwrap();
    p.state.groups = source.groups;
    p.storage.write(&mut p.state, Change::Groups).unwrap();
    p.storage.activate(&mut p.state, &other, None).unwrap();
    let conn = database::connect(&dir.join(FILE), false).unwrap();
    conn.execute("UPDATE comparisons SET active=0", []).unwrap();
    let mut concurrent = open(dir);
    p.storage.scan(None).unwrap();
    assert_eq!(State::load(dir).unwrap().reviewed.0.len(), 2);
    concurrent.storage.finish();
    drop(concurrent);
    p.storage.scan(None).unwrap();
    let saved = State::load(dir).unwrap();
    assert_eq!(saved.notes.len(), 1);
    assert_eq!(saved.groups.0.len(), 1);
    assert_eq!(saved.deleted_imports.len(), 1);
    assert_eq!(saved.reviewed.0.len(), 1);
    assert_eq!(saved.reviewed.0[0].source, other.source);
}

#[test]
fn unreadable_inactive_note_cannot_replace_the_good_backup_on_exit() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let mut source = legacy(&review());
    let other = Review {
        source: "other".into(),
        ..review()
    };
    source.notes.extend(legacy(&other).notes);
    source.save(dir).unwrap();
    edit(dir);
    let backup = fs::read(dir.join(BACKUP)).unwrap();
    let conn = database::connect(&dir.join(FILE), false).unwrap();
    // The body is still valid JSON, but it no longer describes a Note.
    assert_eq!(
        conn.execute(
            "UPDATE notes SET body=json_remove(body,'$.comment') WHERE comparison=?",
            [database::key(&other.root, &other.source, &other.target).unwrap()],
        )
        .unwrap(),
        1
    );
    drop(conn);
    let mut p = open(dir);
    p.storage.activate(&mut p.state, &review(), None).unwrap();
    p.state.notes[0].resolved = true;
    p.storage.write(&mut p.state, Change::Notes).unwrap();
    p.storage.finish();
    assert!(fs::read(dir.join(BACKUP)).unwrap() == backup);
}

#[test]
fn recovery_rejects_snapshots_with_unreadable_records() {
    for damage in [
        "UPDATE notes SET body='{}'",
        "UPDATE notes SET position=-1",
        "UPDATE notes SET imported='unexpected'",
        "UPDATE checks SET version='{}'",
        "UPDATE file_groups SET body='{}'",
        "UPDATE deleted_imports SET id='{}'",
        "UPDATE comparisons SET refs='{}'",
        "UPDATE comparisons SET shared='unknown'",
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        legacy(&review()).save(dir).unwrap();
        edit(dir);
        let mut p = open(dir);
        p.storage.activate(&mut p.state, &review(), None).unwrap();
        p.state.groups = legacy(&review()).groups;
        p.storage.write(&mut p.state, Change::Groups).unwrap();
        p.storage.finish();
        drop(p);
        let conn = database::connect(&dir.join(BACKUP), false).unwrap();
        assert_eq!(conn.execute(damage, []).unwrap(), 1);
        drop(conn);
        fs::write(dir.join(FILE), b"broken").unwrap();
        let p = open(dir);
        assert!(p.warnings[0].contains("started fresh"), "{damage}");
        assert!(State::load(dir).unwrap().notes.is_empty());
        assert_eq!(p.state.theme, "Dracula");
    }
}

#[test]
fn missing_profile_metadata_restores_the_matching_backup() {
    for damage in ["DROP TABLE profile", "DELETE FROM profile"] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        legacy(&review()).save(dir).unwrap();
        edit(dir);
        let conn = database::connect(&dir.join(FILE), false).unwrap();
        conn.execute_batch(damage).unwrap();
        drop(conn);
        let p = open(dir);
        assert!(p.warnings[0].contains("Restored reviews"));
        assert_eq!(
            State::load(dir).unwrap().notes[0].comment,
            "Changed after import"
        );
    }
}

#[test]
fn recovery_leaves_unknown_and_foreign_databases_alone() {
    for change in [
        "DROP TABLE profile; DROP TABLE notes; CREATE TABLE unrelated(data)",
        "UPDATE profile SET id='another profile'; DROP TABLE notes",
        "PRAGMA user_version=3; DROP TABLE profile",
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        legacy(&review()).save(dir).unwrap();
        edit(dir);
        let path = dir.join(FILE);
        let conn = database::connect(&path, false).unwrap();
        conn.execute_batch(change).unwrap();
        drop(conn);
        let before = fs::read(&path).unwrap();
        assert!(!Profile::open(dir, None, None).storage.durable());
        assert!(fs::read(&path).unwrap() == before);
    }
}

#[test]
fn missing_review_table_cannot_replace_the_good_backup() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    legacy(&review()).save(dir).unwrap();
    edit(dir);
    let conn = database::connect(&dir.join(FILE), false).unwrap();
    conn.execute_batch("DROP TABLE notes").unwrap();
    drop(conn);
    let id = fs::read_to_string(dir.join("storage.version")).unwrap();
    assert!(storage::backup(dir, &id).is_err());
    let p = open(dir);
    assert!(p.warnings[0].contains("Restored reviews"));
    assert_eq!(
        State::load(dir).unwrap().notes[0].comment,
        "Changed after import"
    );
}

#[test]
fn workspace_quit_drains_saves_before_backup_and_preserves_unknown_versions() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let root = review().root;
    let mut p = open(dir);
    assert_eq!(p.storage.workspace(&root).unwrap(), None);
    let mut value = workspace::Workspace {
        comparison: workspace::Comparison::Git {
            source: "topic".into(),
            target: "main".into(),
            pins: Default::default(),
            remote: Default::default(),
        },
        view: Default::default(),
    };
    for group in [0, 1, 2] {
        value.view.group = group;
        p.storage
            .save_workspace(root.clone(), value.clone())
            .unwrap();
        assert_eq!(p.storage.workspace(&root).unwrap().unwrap(), value);
    }
    p.storage.finish();
    drop(p);
    let backup = database::connect(&dir.join(BACKUP), true).unwrap();
    assert_eq!(
        workspace::Workspace::read(&backup, &root).unwrap().unwrap(),
        value
    );
    let db = database::connect(&dir.join(FILE), false).unwrap();
    db.execute("UPDATE workspaces SET version=2", []).unwrap();
    let mut p = open(dir);
    assert!(p.storage.workspace(&root).is_err());
    let result = p.storage.save_workspace(root, value).unwrap();
    p.storage.finish();
    assert!(result.recv_blocking().unwrap().is_err());
    assert_eq!(
        db.query_row("SELECT version FROM workspaces", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        2
    );
}

// Build an actual v1 file_groups table and a workspace without a scope.
fn old_profile(dir: &Path, filename: &str) {
    let r = review();
    let original = legacy(&r);
    original.save(dir).unwrap();
    let mut p = open(dir);
    p.storage.finish();
    drop(p);
    let conn = database::connect(&dir.join(filename), false).unwrap();
    conn.execute_batch(
        "PRAGMA user_version=1;
         DROP TABLE file_groups;
         CREATE TABLE file_groups(scope TEXT PRIMARY KEY CHECK(json_valid(scope)), body TEXT NOT NULL CHECK(json_valid(body)));
         CREATE TABLE workspaces(checkout TEXT PRIMARY KEY, version INTEGER NOT NULL, body TEXT NOT NULL);",
    ).unwrap();
    let body = serde_json::to_string(&original.groups.0[0].1).unwrap();
    for scope in [
        serde_json::to_string(&original.groups.0[0].0).unwrap(),
        json!({"MergeRequest":{"provider":"fixture","target":{"repo":"a/b","number":4}}})
            .to_string(),
    ] {
        conn.execute("INSERT INTO file_groups VALUES(?,?)", [&scope, &body])
            .unwrap();
    }
    let workspace = workspace::Workspace {
        comparison: workspace::Comparison::Git {
            source: r.source,
            target: r.target,
            pins: Default::default(),
            remote: Default::default(),
        },
        view: workspace::View {
            group: 3,
            files: true,
            tabs: vec!["a.rs".into()],
            active: Some(0),
            ..Default::default()
        },
    };
    let mut value = serde_json::to_value(workspace).unwrap();
    value["view"].as_object_mut().unwrap().remove("group_scope");
    conn.execute(
        "INSERT INTO workspaces VALUES(?,1,?)",
        [path_key(&r.root), value.to_string()],
    )
    .unwrap();
}

#[test]
fn upgrade_resets_old_groups_once_and_preserves_other_records_and_new_backups() {
    for filename in [FILE, BACKUP] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        old_profile(dir, filename);
        if filename == BACKUP {
            fs::write(dir.join(FILE), b"broken").unwrap();
        }
        let mut p = open(dir);
        let r = review();
        let restored = p.storage.workspace(&r.root).unwrap().unwrap();
        assert_eq!(restored.view.group, 0);
        assert_eq!(restored.view.group_scope, None);
        assert!(restored.view.files);
        assert_eq!(restored.view.active, Some(0));
        assert_eq!(restored.view.tabs, [std::ffi::OsString::from("a.rs")]);
        let state = State::load(dir).unwrap();
        assert!(state.groups.is_empty());
        assert_eq!(state.notes[0].comment, "Keep this note");
        assert_eq!(state.reviewed.0.len(), 1);
        assert_eq!(state.deleted_imports.len(), 1);
        assert_eq!(state.theme, "Dracula");

        p.storage.activate(&mut p.state, &r, None).unwrap();
        p.state.groups = legacy(&r).groups;
        p.storage.write(&mut p.state, Change::Groups).unwrap();
        p.storage.finish();
        drop(p);
        for restore in [false, false, true] {
            if restore {
                fs::write(dir.join(FILE), b"broken").unwrap();
            }
            let mut p = open(dir);
            p.storage.activate(&mut p.state, &r, None).unwrap();
            assert_eq!(p.state.groups.0.len(), 1);
            assert_eq!(p.state.groups.0[0].1.named[0].name, "Keep");
            p.storage.finish();
        }
    }
}

#[test]
fn failed_group_upgrade_rolls_back_before_retry() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    old_profile(dir, FILE);
    let db = database::connect(&dir.join(FILE), false).unwrap();
    db.execute_batch(
        "CREATE TRIGGER interrupt_upgrade BEFORE UPDATE ON workspaces
        BEGIN SELECT RAISE(ABORT, 'simulated interruption'); END;",
    )
    .unwrap();
    assert!(!Profile::open(dir, None, None).storage.durable());
    let read = |query| db.query_row(query, [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(read("PRAGMA user_version"), 1);
    assert_eq!(read("SELECT COUNT(*) FROM file_groups"), 2);
    assert_eq!(read("SELECT COUNT(*) FROM notes"), 1);
    db.execute_batch("DROP TRIGGER interrupt_upgrade").unwrap();
    let mut p = open(dir);
    assert_eq!(read("PRAGMA user_version"), 2);
    assert_eq!(read("SELECT COUNT(*) FROM file_groups"), 0);
    p.storage.finish();
}

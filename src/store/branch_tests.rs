use super::*;
use crate::integration::{ReviewSession, Target};

fn repo() -> (tempfile::TempDir, git2::Repository) {
    let temp = tempdir().unwrap();
    let repo = init_repo(temp.path());
    (temp, repo)
}

fn init_repo(root: &Path) -> git2::Repository {
    let repo = git2::Repository::init(root).unwrap();
    let sig = git2::Signature::now("Reviewer", "dev@example.org").unwrap();
    let id = {
        let tree = repo
            .find_tree(repo.treebuilder(None).unwrap().write().unwrap())
            .unwrap();
        repo.commit(Some("refs/heads/main"), &sig, &sig, "init", &tree, &[])
            .unwrap()
    };
    repo.set_head("refs/heads/main").unwrap();
    for name in ["topic", "other"] {
        repo.branch(name, &repo.find_commit(id).unwrap(), false)
            .unwrap();
    }
    repo
}

fn repo_without_topic() -> (tempfile::TempDir, git2::Repository) {
    let (root, repo) = repo();
    remove(&repo);
    (root, repo)
}

fn seed(p: &mut Profile, r: &Review) {
    p.storage.activate(&mut p.state, r, None).unwrap();
    let mut source = legacy(r);
    p.state.notes.push(source.notes.remove(0));
    p.state.groups = source.groups;
    p.state.reviewed = source.reviewed;
    for change in [Change::Notes, Change::Groups, Change::Check("a.rs".into())] {
        p.storage.write(&mut p.state, change).unwrap();
    }
}

fn remove(repo: &git2::Repository) {
    repo.find_branch("topic", git2::BranchType::Local)
        .unwrap()
        .delete()
        .unwrap();
}

fn scan(p: &Profile) {
    p.storage.scan(None).unwrap();
}

#[test]
fn cleanup_never_uses_parent_refs_for_a_damaged_nested_checkout() {
    let (parent, _) = repo_without_topic();
    let child = parent.path().join("child");
    init_repo(&child);
    let dir = tempdir().unwrap();
    let mut p = open(dir.path());
    seed(
        &mut p,
        &crate::git::compare(&child, "topic", "main").unwrap(),
    );
    p.storage.activate(&mut p.state, &review(), None).unwrap();

    // Git discovery can now walk up to the parent even though .git kept its inode.
    fs::rename(child.join(".git/HEAD"), child.join(".git/saved-head")).unwrap();
    scan(&p);
    scan(&p);
    assert!(child.join(".git/refs/heads/topic").exists());
    let saved = State::load(dir.path()).unwrap();
    assert_eq!(saved.notes.len(), 1);
    assert_eq!(saved.reviewed.0.len(), 1);
    assert_eq!(saved.groups.0.len(), 1);
}

#[test]
fn cleanup_follows_the_gitfile_of_a_linked_worktree() {
    let (parent, repo) = repo();
    crate::git::git(parent.path(), &["worktree", "add", "-q", "linked", "other"]).unwrap();
    let linked = parent.path().join("linked");
    assert!(linked.join(".git").is_file());
    let dir = tempdir().unwrap();
    let mut p = open(dir.path());
    seed(
        &mut p,
        &crate::git::compare(&linked, "topic", "main").unwrap(),
    );
    p.storage.activate(&mut p.state, &review(), None).unwrap();
    remove(&repo);
    scan(&p);
    assert_eq!(State::load(dir.path()).unwrap().notes.len(), 1);
    scan(&p);
    assert!(State::load(dir.path()).unwrap().notes.is_empty());
}

#[test]
fn branch_cleanup_rechecks_activity_and_recreation_then_removes_only_the_deleted_pair() {
    let (root, repo) = repo();
    let dir = tempdir().unwrap();
    let mut p = open(dir.path());
    let topic = crate::git::compare(root.path(), "topic", "main").unwrap();
    let other = crate::git::compare(root.path(), "other", "main").unwrap();
    seed(&mut p, &other);
    seed(&mut p, &topic);
    remove(&repo);
    scan(&p);
    scan(&p);
    assert_eq!(State::load(dir.path()).unwrap().notes.len(), 2);
    p.storage.activate(&mut p.state, &other, None).unwrap();
    scan(&p);
    repo.branch(
        "topic",
        &repo.head().unwrap().peel_to_commit().unwrap(),
        false,
    )
    .unwrap();
    scan(&p);
    remove(&repo);
    scan(&p);
    assert_eq!(State::load(dir.path()).unwrap().notes.len(), 2);
    let loading = p.storage.loading();
    scan(&p);
    drop(loading);
    p.storage.activate(&mut p.state, &topic, None).unwrap();
    assert_eq!(p.state.notes.len(), 1);
    p.storage.activate(&mut p.state, &other, None).unwrap();
    scan(&p);
    assert_eq!(State::load(dir.path()).unwrap().notes.len(), 2);
    scan(&p);
    let state = State::load(dir.path()).unwrap();
    assert_eq!(state.notes.len(), 1);
    assert_eq!(state.notes[0].source, "other");
    assert_eq!(state.reviewed.0.len(), 1);
    assert_eq!(state.reviewed.0[0].source, "other");
    assert_eq!(state.groups.0.len(), 1);
    assert_eq!(state.groups.0[0].0, Scope::for_review(&other, None));
    assert!(repo.find_branch("other", git2::BranchType::Local).is_ok());
}

#[test]
fn cleanup_preserves_merge_request_groups_shared_records_and_deletion_ids() {
    let (root, repo) = repo();
    let dir = tempdir().unwrap();
    let mut p = open(dir.path());
    let r = crate::git::compare(root.path(), "topic", "main").unwrap();
    seed(&mut p, &r);
    let session = ReviewSession {
        provider: "fixture",
        target: Target {
            repo: "a/b".into(),
            number: 4,
        },
        display_pins: Default::default(),
    };
    p.storage
        .activate(&mut p.state, &r, Some(&session))
        .unwrap();
    let scope = Scope::for_review(&r, Some(&session));
    p.state
        .groups
        .replace(&scope, legacy(&r).groups.0.remove(0).1);
    p.storage.write(&mut p.state, Change::Groups).unwrap();
    p.state.deleted_imports = legacy(&r).deleted_imports;
    p.storage.write(&mut p.state, Change::Notes).unwrap();
    p.storage.activate(&mut p.state, &review(), None).unwrap();
    remove(&repo);
    scan(&p);
    scan(&p);
    let state = State::load(dir.path()).unwrap();
    assert_eq!(state.notes.len(), 1);
    assert_eq!(state.reviewed.0.len(), 1);
    assert_eq!(state.groups.0.len(), 1);
    assert_eq!(state.groups.0[0].0, scope);
    assert_eq!(state.deleted_imports.len(), 1);
}

#[test]
fn cleanup_does_not_assume_legacy_notes_or_pinned_comparisons_are_exclusive() {
    for pinned in [false, true] {
        let (root, repo) = repo();
        let dir = tempdir().unwrap();
        let mut r = crate::git::compare(root.path(), "topic", "main").unwrap();
        legacy(&r).save(dir.path()).unwrap();
        let mut p = open(dir.path());
        p.storage.activate(&mut p.state, &r, None).unwrap();
        p.state.groups = legacy(&r).groups;
        p.storage.write(&mut p.state, Change::Groups).unwrap();
        if pinned {
            r.pins.source = Some(r.head.clone());
            p.storage.activate(&mut p.state, &r, None).unwrap();
        }
        p.storage.activate(&mut p.state, &review(), None).unwrap();
        remove(&repo);
        scan(&p);
        scan(&p);
        let state = State::load(dir.path()).unwrap();
        assert_eq!(state.notes.len(), 1);
        assert_eq!(state.reviewed.0.len(), 1);
        assert_eq!(state.groups.0.len(), usize::from(pinned));
    }
}

#[test]
fn remote_cleanup_requires_fresh_listings_for_that_remote() {
    let (root, repo) = repo();
    let dir = tempdir().unwrap();
    repo.remote("origin", root.path().to_str().unwrap())
        .unwrap();
    repo.reference(
        "refs/remotes/origin/topic",
        repo.head().unwrap().target().unwrap(),
        false,
        "track",
    )
    .unwrap();
    let r = crate::git::compare(root.path(), "origin/topic", "main").unwrap();
    let mut p = open(dir.path());
    seed(&mut p, &r);
    p.storage.activate(&mut p.state, &review(), None).unwrap();
    let discover = || {
        let listing = crate::git::discover_branches(&r.root, &[]).unwrap();
        assert!(listing.failed.is_empty());
        p.storage
            .scan(Some((r.root.clone(), listing.verified)))
            .unwrap();
    };
    discover();
    remove(&repo);
    discover();
    scan(&p);
    scan(&p);
    let (replacement, _) = repo_without_topic();
    repo.remote_set_url("origin", replacement.path().to_str().unwrap())
        .unwrap();
    discover();
    discover();
    repo.remote_set_url("origin", root.path().to_str().unwrap())
        .unwrap();
    p.storage
        .scan(Some((
            r.root.clone(),
            [("elsewhere".into(), HashSet::new())].into(),
        )))
        .unwrap();
    assert_eq!(State::load(dir.path()).unwrap().notes.len(), 1);
    discover();
    assert!(State::load(dir.path()).unwrap().notes.is_empty());
    assert!(repo.find_reference("refs/remotes/origin/topic").is_ok());
}

#[test]
fn branch_cleanup_removes_all_automatic_diffs_without_marking_notes_shared() {
    let (root, repo) = repo();
    let dir = tempdir().unwrap();
    let mut p = open(dir.path());
    let mut r = crate::git::compare(root.path(), "topic", "topic").unwrap();
    seed(&mut p, &r);
    r.base = r.head;
    r.head = "next".into();
    p.storage.activate(&mut p.state, &r, None).unwrap();
    assert!(p.state.groups.is_empty());
    p.state.groups = legacy(&r).groups;
    p.storage.write(&mut p.state, Change::Groups).unwrap();
    assert_eq!(State::load(dir.path()).unwrap().groups.0.len(), 2);
    p.storage.activate(&mut p.state, &review(), None).unwrap();
    remove(&repo);
    scan(&p);
    scan(&p);
    let saved = State::load(dir.path()).unwrap();
    assert!(saved.groups.is_empty());
    assert!(saved.notes.is_empty());
}

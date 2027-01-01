use crate::operation::Operation;
use anyhow::{Result, bail};
use std::{
    collections::HashSet,
    ffi::OsString,
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
};

#[derive(Default)]
struct Worktree {
    root: PathBuf,
    head: String,
    branch: Option<String>,
    unavailable: bool,
    linked: bool,
}

fn worktrees(listing: &[u8]) -> Vec<Worktree> {
    let mut result = Vec::new();
    let mut current = Worktree::default();
    let mut first = true;
    for field in listing.split(|&b| b == 0) {
        if field.is_empty() {
            if !current.head.is_empty() && !current.unavailable {
                result.push(std::mem::take(&mut current));
            } else {
                current = Worktree::default();
            }
        } else if let Some(path) = field.strip_prefix(b"worktree ") {
            current.linked = !first;
            first = false;
            current.root = OsString::from_vec(path.to_vec()).into();
        } else if let Some(head) = field.strip_prefix(b"HEAD ") {
            current.head = String::from_utf8_lossy(head).into_owned();
        } else if let Some(branch) = field.strip_prefix(b"branch ") {
            current.branch = Some(String::from_utf8_lossy(branch).into_owned());
        } else if field == b"bare" || field.starts_with(b"prunable") {
            current.unavailable = true;
        }
    }
    result
}

#[derive(Clone, Default)]
pub(crate) enum Checkout {
    #[default]
    Missing,
    Available(MatchedWorktree),
    Ambiguous,
}

impl Checkout {
    fn select(repository: &Path, matches: &[&Worktree]) -> Self {
        let tree = match matches {
            [] => return Self::Missing,
            [only] => only,
            many => match many.iter().find(|tree| tree.root == repository) {
                Some(current) => current,
                None => return Self::Ambiguous,
            },
        };
        Self::Available(MatchedWorktree {
            path: tree.root.clone(),
            linked: tree.linked,
        })
    }

    pub fn require(&self, side: &str) -> Result<&Path> {
        match self {
            Self::Available(tree) => Ok(&tree.path),
            Self::Missing => bail!("{side} branch is not checked out locally"),
            Self::Ambiguous => bail!(
                "{side} branch has multiple worktrees. Open the intended checkout in Ziff or use ziff -C <path>."
            ),
        }
    }
}

pub(crate) fn checkouts(
    op: &Operation,
    repository: &Path,
    branches: [Option<&str>; 2],
) -> Result<[Checkout; 2]> {
    let listing = op.git(repository, &["worktree", "list", "--porcelain", "-z"])?;
    let trees = worktrees(&listing);
    Ok(branches.map(|branch| {
        let Some(name) = branch else {
            return Checkout::Missing;
        };
        let matches: Vec<_> = trees
            .iter()
            .filter(|tree| match &tree.branch {
                Some(reference) => reference == name,
                None => name == "HEAD" && tree.root == repository,
            })
            .filter(|tree| tree.root.is_dir())
            .collect();
        Checkout::select(repository, &matches)
    }))
}

pub struct WorktreeQuery<'a> {
    pub repository: &'a Path,
    pub branch: &'a str,
    pub revision: &'a str,
    pub historical: bool,
}

#[derive(Clone)]
pub struct MatchedWorktree {
    pub path: PathBuf,
    pub linked: bool,
}
pub fn matching(query: &WorktreeQuery<'_>) -> Result<Vec<MatchedWorktree>> {
    matching_in(&Operation::default(), query)
}

pub fn matching_in(op: &Operation, query: &WorktreeQuery<'_>) -> Result<Vec<MatchedWorktree>> {
    let refs = op.git(
        query.repository,
        &[
            "for-each-ref",
            "--format=%(refname:short)%09%(refname)%09%(upstream)",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    let listing = op.git(query.repository, &["worktree", "list", "--porcelain", "-z"])?;
    let refs = String::from_utf8_lossy(&refs);
    let branches = matching_branches(&refs, query.branch);
    let mut candidates: Vec<_> = worktrees(&listing)
        .into_iter()
        .filter(|tree| tree.root.is_dir())
        .filter_map(|tree| {
            query
                .priority(&tree, &branches)
                .map(|priority| (priority, tree.root, tree.linked))
        })
        .collect();
    candidates.sort();
    Ok(candidates
        .into_iter()
        .map(|(_, path, linked)| MatchedWorktree { path, linked })
        .collect())
}

fn matching_branches<'a>(refs: &'a str, branch: &str) -> HashSet<&'a str> {
    let records: Vec<_> = refs
        .lines()
        .filter_map(|line| {
            let (short, rest) = line.split_once('\t')?;
            let (name, upstream) = rest.split_once('\t')?;
            Some((short, name, upstream))
        })
        .collect();
    let selected = records
        .iter()
        .find(|(short, _, _)| *short == branch)
        .map(|r| r.1);
    let remote = selected.filter(|name| name.starts_with("refs/remotes/"));
    records
        .iter()
        .filter(|(_, name, upstream)| {
            Some(*name) == selected || (!upstream.is_empty() && Some(*upstream) == remote)
        })
        .map(|r| r.1)
        .collect()
}

impl WorktreeQuery<'_> {
    fn priority(&self, tree: &Worktree, branches: &HashSet<&str>) -> Option<(bool, bool, bool)> {
        let named = tree
            .branch
            .as_deref()
            .is_some_and(|name| branches.contains(name));
        let exact = tree.head == self.revision;
        if !named && !(exact && (self.historical || tree.branch.is_none())) {
            return None;
        }
        let (first, second) = if self.historical {
            (exact, named)
        } else {
            (named, exact)
        };
        Some((!first, !second, tree.root != self.repository))
    }
}

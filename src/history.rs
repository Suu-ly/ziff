use crate::{
    git::{DefaultBranch, Snapshot, git},
    operation::Operation,
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, FixedOffset};
use std::path::Path;

#[derive(Clone, Debug)]
pub struct Commit {
    pub sha: String,
    first_parent: Option<String>,
    pub author: String,
    pub committed: DateTime<FixedOffset>,
    pub subject: String,
}

pub struct BranchHistory {
    pub commits: Vec<Commit>,
    pub tip: Commit,
    pub notice: Option<String>,
}

#[cfg(test)]
pub fn branch_history(
    root: &Path,
    branch: &str,
    default: Option<&DefaultBranch>,
) -> Result<BranchHistory> {
    history_at(root, branch, branch, default)
}

pub fn read_commit(root: &Path, revision: &str) -> Result<Commit> {
    read_log(root, &["-1"], &[revision])?
        .pop()
        .context("Branch has no commits")
}

pub fn history_at(
    root: &Path,
    branch: &str,
    revision: &str,
    default: Option<&DefaultBranch>,
) -> Result<BranchHistory> {
    let tip = read_commit(root, revision)?;
    let (commits, notice) = match default {
        Some(d) if d.includes(branch) => (read_log(root, &[], &[&tip.sha])?, None),
        Some(d) => {
            let exclude = format!("^{}", d.tip);
            let commits = read_log(root, &[], &[&tip.sha, &exclude])?;
            let notice = commits
                .is_empty()
                .then(|| format!("No commits unique to this branch compared with {}.", d.name));
            (commits, notice)
        }
        None => (
            vec![],
            Some(
                "Cannot scope commit history because the repository’s default branch is unknown."
                    .into(),
            ),
        ),
    };
    Ok(BranchHistory {
        commits,
        tip,
        notice,
    })
}

fn read_log(root: &Path, options: &[&str], revisions: &[&str]) -> Result<Vec<Commit>> {
    let mut args = vec![
        "log",
        "--topo-order",
        "--no-show-signature",
        "--no-notes",
        "-z",
        "--format=%H%x00%P%x00%an%x00%cI%x00%s",
    ];
    args.extend_from_slice(options);
    args.push("--end-of-options");
    args.extend_from_slice(revisions);
    args.push("--");
    let data = git(root, &args)?;
    if data.is_empty() {
        return Ok(Vec::new());
    }
    let mut fields = data.strip_suffix(&[0]).unwrap_or(&data).split(|&b| b == 0);
    let mut commits = Vec::new();
    while let Some(sha) = fields.next() {
        let mut field = || {
            fields
                .next()
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .context("Incomplete commit metadata")
        };
        commits.push(Commit {
            sha: std::str::from_utf8(sha)?.into(),
            first_parent: field()?.split_ascii_whitespace().next().map(str::to_owned),
            author: field()?,
            committed: DateTime::parse_from_rfc3339(&field()?).context("Invalid committer date")?,
            subject: field()?,
        });
    }
    Ok(commits)
}

pub fn line_counts(root: &Path, commit: &Commit) -> Result<(usize, usize)> {
    let op = Operation::default();
    let parent = match &commit.first_parent {
        Some(id) => Some(id.clone()),
        None => op.first_parent(root, &commit.sha)?,
    };
    diff_counts(&op, root, parent.as_deref(), &commit.sha)
}

pub fn worktree_line_counts(
    op: &Operation,
    checkout: &Path,
    branch: &str,
) -> Result<(usize, usize)> {
    let snapshot = Snapshot::new(op, checkout)?;
    let (head, tree) = snapshot.changes(op, checkout, branch)?;
    diff_counts(op, snapshot.root(), Some(&head), &tree)
}

fn diff_counts(
    op: &Operation,
    root: &Path,
    parent: Option<&str>,
    revision: &str,
) -> Result<(usize, usize)> {
    let mut args = vec![
        "diff-tree",
        "--root",
        "--no-commit-id",
        "--no-ext-diff",
        "--no-textconv",
        "--find-renames",
        "--numstat",
        "-r",
        "-z",
    ];
    if let Some(parent) = parent {
        args.push(parent);
    }
    args.extend([revision, "--"]);
    let data = op.git(root, &args)?;
    let mut records = data.split(|&b| b == 0);
    let (mut added, mut removed) = (0usize, 0usize);
    while let Some(record) = records.next().filter(|r| !r.is_empty()) {
        let mut fields = record.splitn(3, |&b| b == b'\t');
        let plus = fields.next().context("Missing added count")?;
        let minus = fields.next().context("Missing removed count")?;
        if fields.next().context("Missing changed path")?.is_empty() {
            ensure!(
                records.next().is_some() && records.next().is_some(),
                "Missing rename paths"
            );
        }
        if plus != b"-" {
            added += std::str::from_utf8(plus)?.parse::<usize>()?;
            removed += std::str::from_utf8(minus)?.parse::<usize>()?;
        }
    }
    Ok((added, removed))
}

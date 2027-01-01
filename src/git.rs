mod review_remote;
mod tracking;
mod working;
use crate::{operation::Operation, worktrees::Checkout};
use anyhow::{Context, Result, bail, ensure};
pub(crate) use review_remote::{ReviewHead, ReviewRemote};
use std::{
    ffi::OsString,
    ops::Range,
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
    process::Command,
};
pub(crate) use tracking::{TrackingRef, VerifiedTip, remote_tips};
pub(crate) use working::{Snapshot, WORKTREE, WORKTREE_LABEL};

/// Like WORKTREE, this is a saved selection, never a Git revision.
pub(crate) const AUTO: &str = ":auto";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Add,
    Delete,
    Context,
    Hunk,
}
pub type Token = (Range<usize>, usize);
pub type Tokens = Vec<Token>;

/// Lines borrow a byte range in the same immutable revision searched by Find.
#[derive(Clone)]
pub struct LineText {
    source: std::sync::Arc<str>,
    range: Range<usize>,
}

impl LineText {
    pub fn slice(source: std::sync::Arc<str>, range: Range<usize>) -> Self {
        Self { source, range }
    }
    pub fn as_str(&self) -> &str {
        &self.source[self.range.clone()]
    }
}
impl From<&str> for LineText {
    fn from(s: &str) -> Self {
        Self::slice(s.into(), 0..s.len())
    }
}
impl std::ops::Deref for LineText {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}
impl std::fmt::Debug for LineText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.as_str().fmt(f)
    }
}
impl<T: AsRef<str>> PartialEq<T> for LineText {
    fn eq(&self, other: &T) -> bool {
        self.as_str() == other.as_ref()
    }
}
impl From<LineText> for gpui::SharedString {
    fn from(t: LineText) -> Self {
        if t.range == (0..t.source.len()) {
            Self::new(t.source)
        } else {
            Self::new(t.as_str())
        }
    }
}

#[derive(Debug)]
pub struct Line {
    pub kind: Kind,
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub text: LineText,
    pub has_newline: bool,
    pub tokens: Tokens,
    #[cfg(test)]
    pub base_tokens: Option<Box<[Token]>>,
}
impl Line {
    /// Selection offsets count a terminating LF on its own row. Layout and
    /// annotation columns stop at the last byte of the displayed text.
    pub fn selection_end(&self) -> usize {
        self.text.len() + usize::from(self.has_newline)
    }
}

#[derive(Debug, Default)]
pub struct File {
    pub path: PathBuf,
    pub before: PathBuf,
    pub status: char,
    pub versions: String,
    pub added: usize,
    pub removed: usize,
    pub binary: bool,
    pub lines: Vec<Line>,
    /// Largest line number on either side, including folded context.
    pub max_line_number: usize,
    pub gaps: Vec<ContextGap>,
    pub compact: Option<crate::whitespace::WhitespaceDiff>,
    pub paired: Vec<(Option<usize>, Option<usize>)>,
}
impl File {
    pub fn is_deleted(&self) -> bool {
        self.status == 'D'
    }
    // The raw Git record contains both modes followed by both object IDs.
    fn unchanged_object(&self) -> Option<(&str, &str)> {
        let mut fields = self.versions.split_ascii_whitespace();
        let mode = fields.nth(1)?;
        let old = fields.next()?;
        let new = fields.next()?;
        (old == new).then_some((mode, new))
    }
    pub(crate) fn is_unchanged_rename(&self) -> bool {
        self.status == 'R' && self.unchanged_object().is_some()
    }
    pub fn whole(&self) -> bool {
        matches!(self.status, 'A' | 'D') || self.is_unchanged_rename()
    }
    pub fn counts(&self, show_whitespace: bool) -> (usize, usize) {
        if !show_whitespace && let Some(diff) = &self.compact {
            return diff.counts;
        }
        (self.added, self.removed)
    }
    pub fn visible_without_whitespace(&self) -> bool {
        let mut versions = self.versions.split_ascii_whitespace();
        self.status != 'M'
            || self.binary
            || versions.next() != versions.next()
            || self
                .compact
                .as_ref()
                .is_none_or(|diff| diff.counts != (0, 0))
    }
    pub fn name(&self) -> &str {
        self.path
            .file_name()
            .and_then(|x| x.to_str())
            .unwrap_or("File")
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RevisionPins {
    pub source: Option<String>,
    pub target: Option<String>,
}
impl RevisionPins {
    pub fn automatic(&self) -> bool {
        self.target.as_deref() == Some(AUTO)
    }

    pub fn follows_source(&self) -> bool {
        self.automatic() || (self.source.as_deref() == Some(WORKTREE) && self.target.is_none())
    }

    pub fn exact(&self) -> bool {
        self.target.is_some() || self.source.as_deref().is_some_and(|pin| pin != WORKTREE)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct DefaultBranch {
    pub tip: String,
    pub name: String,
    local: String,
}
impl DefaultBranch {
    pub fn includes(&self, branch: &str) -> bool {
        branch == self.name || branch == self.local
    }
}

#[derive(Clone)]
pub struct Branch {
    pub tip: String,
    pub name: String,
    pub remote: bool,
    pub(crate) full: String,
    pub fetch: Option<RemoteBranch>,
}

impl Branch {
    pub(crate) fn matches_name(&self, name: &str) -> bool {
        self.name == name || self.full == name
    }

    pub(crate) fn find<'a>(refs: &'a [Self], name: &str) -> Option<&'a Self> {
        refs.iter().find(|r| r.matches_name(name))
    }

    pub(crate) fn same_ref(refs: &[Self], source: &str, target: &str) -> bool {
        Self::find(refs, source).is_some_and(|r| r.matches_name(target))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RemoteBranch {
    remote: String,
    branch: String,
}

impl RemoteBranch {
    fn name(&self) -> String {
        format!("{}/{}", self.remote, self.branch)
    }

    fn head_ref(&self) -> String {
        format!("refs/heads/{}", self.branch)
    }

    pub(crate) fn tracking_ref(&self) -> String {
        format!("refs/remotes/{}/{}", self.remote, self.branch)
    }

    pub(crate) fn short_name(&self, op: &Operation, root: &Path) -> Result<String> {
        op.value(
            root,
            &[
                "rev-parse",
                "--verify",
                "--abbrev-ref",
                "--end-of-options",
                &self.tracking_ref(),
            ],
        )
    }
}

/// An origin can be repointed while retaining its remote name and tracking
/// refs. Keep credentials and raw URLs out of the persisted review identity.
pub(crate) fn remote_identity(root: &Path, name: &str) -> Option<String> {
    let repo = git2::Repository::open(root).ok()?;
    let remote = repo.find_remote(name).ok()?;
    let expected = format!("refs/heads/*:refs/remotes/{name}/*");
    let specs = remote.fetch_refspecs().ok()?;
    if specs.len() != 1
        || specs.get(0)?.trim_start_matches('+') != expected
        || repo
            .remotes()
            .ok()?
            .iter()
            .flatten()
            .any(|other| other.starts_with(&format!("{name}/")))
    {
        return None;
    }
    Some(remote_fingerprint(name, &remote))
}

fn remote_fingerprint(name: &str, remote: &git2::Remote<'_>) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(name.as_bytes());
    hash.update([0]);
    hash.update(remote.url_bytes());
    format!("{:x}", hash.finalize())
}

pub(crate) type VerifiedHeads =
    std::collections::HashMap<String, std::collections::HashSet<String>>;

pub struct Discovery {
    pub verified: VerifiedHeads,
    pub heads: std::sync::Arc<[Branch]>,
    pub failed: Vec<String>,
}

pub fn discover_branches(root: &Path, previous: &[Branch]) -> Result<Discovery> {
    use rayon::prelude::*;
    let remotes = value(root, &["remote"])?;
    let listings: Vec<_> = remotes
        .par_lines()
        .map(|remote| {
            let identity = remote_identity(root, remote);
            let result = value(root, &["ls-remote", "--heads", "--refs", "--", remote]);
            let unchanged =
                identity.filter(|id| remote_identity(root, remote).as_ref() == Some(id));
            (remote, unchanged, result)
        })
        .collect();
    let mut verified = std::collections::HashMap::new();
    let mut failed = vec![];
    let mut heads = Vec::new();
    for (remote, identity, listing) in listings {
        match listing {
            Ok(listing) => {
                let start = heads.len();
                heads.extend(listing.lines().filter_map(|line| remote_head(remote, line)));
                // Only a complete, fresh listing can establish a remote deletion.
                if let Some(identity) = identity
                    && heads.len() - start == listing.lines().count()
                    && heads[start..].iter().all(|b| {
                        matches!(b.tip.len(), 40 | 64)
                            && b.tip.bytes().all(|c| c.is_ascii_hexdigit())
                    })
                {
                    verified.insert(
                        identity,
                        heads[start..].iter().map(|b| b.full.clone()).collect(),
                    );
                }
            }
            Err(_) => {
                failed.push(remote.to_owned());
                heads.extend(
                    previous
                        .iter()
                        .filter(|branch| branch.fetch.as_ref().is_some_and(|r| r.remote == remote))
                        .cloned(),
                );
            }
        }
    }
    heads.sort_by(|a, b| a.name.cmp(&b.name));
    heads.dedup_by(|a, b| a.full == b.full);
    Ok(Discovery {
        verified,
        heads: heads.into(),
        failed,
    })
}

pub fn merge_branches(
    known: &std::sync::Arc<[Branch]>,
    heads: &[Branch],
) -> std::sync::Arc<[Branch]> {
    if heads.is_empty() {
        return known.clone();
    }
    let tracked: std::collections::HashSet<_> = known.iter().map(|b| b.full.as_str()).collect();
    let mut additional = heads
        .iter()
        .filter(|branch| !tracked.contains(branch.full.as_str()))
        .peekable();
    if additional.peek().is_none() {
        return known.clone();
    }
    known.iter().chain(additional).cloned().collect()
}

fn remote_head(remote: &str, line: &str) -> Option<Branch> {
    let (tip, head) = line.split_once('\t')?;
    let branch = head.strip_prefix("refs/heads/")?;
    // Never map a head onto the symbolic default-branch ref.
    if branch == "HEAD" || !git2::Reference::is_valid_name(head) {
        return None;
    }
    let fetch = RemoteBranch {
        remote: remote.to_owned(),
        branch: branch.to_owned(),
    };
    Some(Branch {
        name: fetch.name(),
        full: fetch.tracking_ref(),
        tip: tip.into(),
        remote: true,
        fetch: Some(fetch),
    })
}

struct BranchRef<'a> {
    tip: &'a str,
    full: &'a str,
    short: &'a str,
    target: &'a str,
}

fn default_branch(refs: &[BranchRef<'_>]) -> Option<DefaultBranch> {
    let find_ref = |name: &str| refs.iter().find(|r| r.full == name);
    let mut remote_heads = refs.iter().filter(|r| {
        r.full.starts_with("refs/remotes/") && r.full.ends_with("/HEAD") && !r.target.is_empty()
    });
    let advertised = find_ref("refs/remotes/origin/HEAD").or_else(|| {
        let first = remote_heads.next()?;
        remote_heads.next().is_none().then_some(first)
    });
    let default = advertised.and_then(|r| find_ref(r.target)).or_else(|| {
        [
            "refs/remotes/origin/main",
            "refs/remotes/origin/master",
            "refs/heads/main",
            "refs/heads/master",
        ]
        .into_iter()
        .find_map(find_ref)
    })?;
    let local = default.full.strip_prefix("refs/heads/").or_else(|| {
        default
            .full
            .strip_prefix("refs/remotes/")?
            .split_once('/')
            .map(|(_, name)| name)
    })?;
    let local = find_ref(&format!("refs/heads/{local}")).map_or(local, |r| r.short);
    Some(DefaultBranch {
        tip: default.tip.to_owned(),
        name: default.short.to_owned(),
        local: local.to_owned(),
    })
}

pub(crate) fn branches(
    op: &Operation,
    root: &Path,
) -> Result<(Vec<Branch>, Option<DefaultBranch>)> {
    let listing = op.git(
        root,
        &[
            "for-each-ref",
            // Git gives the last sort key highest priority.
            "--sort=refname:short",
            "--sort=-committerdate",
            "--format=%(objectname)%09%(refname)%09%(refname:short)%09%(symref)",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    let refs: Vec<_> = std::str::from_utf8(&listing)?
        .lines()
        .filter_map(|line| {
            let (tip, line) = line.split_once('\t')?;
            let (full, rest) = line.split_once('\t')?;
            let (short, target) = rest.split_once('\t')?;
            Some(BranchRef {
                tip,
                full,
                short,
                target,
            })
        })
        .collect();
    let mut names: Vec<_> = refs
        .iter()
        .filter(|r| r.target.is_empty())
        .map(|r| Branch {
            name: r.short.to_owned(),
            full: r.full.to_owned(),
            fetch: None,
            tip: r.tip.to_owned(),
            remote: r.full.starts_with("refs/remotes/"),
        })
        .collect();
    names.sort_by_key(|branch| branch.remote);
    Ok((names, default_branch(&refs)))
}

#[derive(Default)]
pub struct Review {
    pub root: PathBuf,
    pub source: String,
    pub target: String,
    pub pins: RevisionPins,
    // A saved branch name still owns the review when its ref is gone.
    pub source_detached: bool,
    pub target_detached: bool,
    pub remote: ReviewRemote,
    pub head: String,
    pub base: String,
    pub empty_base: bool,
    pub refs: std::sync::Arc<[Branch]>,
    pub default_branch: Option<DefaultBranch>,
    pub source_worktree: Option<PathBuf>,
    pub source_checkout: Checkout,
    pub target_checkout: Checkout,
    pub(crate) snapshot: Option<std::sync::Arc<working::Snapshot>>,
    pub source_commit: String,
    pub target_tip: String,
    pub files: Vec<File>,
}
impl Review {
    pub fn same_branch(&self) -> bool {
        self.remote.is_empty() && Branch::same_ref(&self.refs, &self.source, &self.target)
    }

    pub fn base_kind(&self) -> &'static str {
        if self.empty_base {
            "empty-tree"
        } else if self.pins.automatic() {
            "first-parent"
        } else if self.pins.exact() {
            "target"
        } else {
            "merge-base"
        }
    }

    pub fn historical_source(&self) -> bool {
        self.pins.source.is_some()
            || self
                .remote
                .source
                .as_ref()
                .is_some_and(|head| head.tip.as_ref() != Some(&self.head))
    }

    // The sidebar needs Git identities, modes and counts, never the patch buffers.
    pub fn tree_snapshot(&self, files: &[File]) -> Self {
        Self {
            root: self.root.clone(),
            source: self.source.clone(),
            target: self.target.clone(),
            pins: self.pins.clone(),
            source_detached: self.source_detached,
            target_detached: self.target_detached,
            remote: self.remote.clone(),
            head: self.head.clone(),
            base: self.base.clone(),
            empty_base: self.empty_base,
            snapshot: self.snapshot.clone(),
            source_checkout: self.source_checkout.clone(),
            target_checkout: self.target_checkout.clone(),
            source_commit: self.source_commit.clone(),
            target_tip: self.target_tip.clone(),
            files: files
                .iter()
                .map(|file| File {
                    path: file.path.clone(),
                    before: file.before.clone(),
                    versions: file.versions.clone(),
                    status: file.status,
                    added: file.added,
                    removed: file.removed,
                    binary: file.binary,
                    compact: file.compact.as_ref().map(|diff| diff.summary()),
                    ..File::default()
                })
                .collect(),
            ..Self::default()
        }
    }
}
pub(crate) fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    Operation::default().git(root, args)
}

impl Operation {
    pub(crate) fn checkout_root(&self, directory: &Path) -> Result<PathBuf> {
        let mut path = self.git(directory, &["rev-parse", "--show-toplevel"])?;
        if path.last() == Some(&b'\n') {
            path.pop();
        }
        Ok(PathBuf::from(OsString::from_vec(path)))
    }

    fn git_output(&self, root: &Path, args: &[&str]) -> Result<std::process::Output> {
        self.output(
            Command::new("git")
                .arg("-C")
                .arg(root)
                .args([
                    "-c",
                    "diff.suppressBlankEmpty=false",
                    "-c",
                    "color.ui=false",
                    "-c",
                    "core.quotePath=true",
                ])
                .args(args)
                .env("GIT_TERMINAL_PROMPT", "0"),
        )
        .context("Launch Git")
    }

    pub(crate) fn git(&self, root: &Path, args: &[&str]) -> Result<Vec<u8>> {
        let output = self.git_output(root, args)?;
        ensure!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(output.stdout)
    }
    fn value(&self, root: &Path, args: &[&str]) -> Result<String> {
        Ok(String::from_utf8(self.git(root, args)?)?
            .trim_end()
            .to_owned())
    }
}

fn value(root: &Path, args: &[&str]) -> Result<String> {
    Operation::default().value(root, args)
}
pub fn snapshot(root: &Path, rev: &str, path: &Path) -> Result<Vec<u8>> {
    let mut object = OsString::from(rev);
    object.push(":");
    object.push(path);
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["cat-file", "blob"])
        .arg(object)
        .output()?;
    ensure!(out.status.success(), "Could not read the reviewed file");
    Ok(out.stdout)
}
#[cfg(test)]
pub fn compare(root: &Path, source: &str, target: &str) -> Result<Review> {
    compare_revisions(root, source, target, RevisionPins::default())
}

#[cfg(test)]
pub fn compare_revisions(
    root: &Path,
    source: &str,
    target: &str,
    pins: RevisionPins,
) -> Result<Review> {
    let mut review = compare_with_progress(
        Comparison {
            mode: ComparisonMode::Auto,
            root,
            source,
            target,
            pins,
            remote: Default::default(),
            loaded: None,
        },
        || true,
        |_, _| {},
    )?;
    for file in &mut review.files {
        crate::syntax::highlight(file);
    }
    Ok(review)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ComparisonMode {
    /// A fresh comparison defaults to the first parent on the same branch.
    Auto,
    /// The caller selected the target, including an explicit Latest.
    Explicit,
    /// Pin the target and any non-branch source operand.
    Direct,
    /// Reuse resolved selections and the branch pair that owns the review.
    Reload,
}

pub struct Comparison<'a> {
    pub mode: ComparisonMode,
    pub root: &'a Path,
    pub source: &'a str,
    pub target: &'a str,
    pub pins: RevisionPins,
    pub remote: ReviewRemote,
    /// Skip loading files when the caller can reuse the mounted comparison.
    pub loaded: Option<&'a dyn Fn(&Review) -> bool>,
}
#[cfg(test)]
pub fn compare_with_progress(
    comparison: Comparison<'_>,
    current: impl Fn() -> bool,
    publish: impl FnOnce(&Review, &[File]),
) -> Result<Review> {
    compare_in(&Operation::default(), comparison, current, publish)
}

fn resolved_pin(pin: Option<String>, commit: &str, force: bool) -> Option<String> {
    match pin.as_deref() {
        Some(WORKTREE) => pin,
        None if !force => None,
        _ => Some(commit.to_owned()),
    }
}

fn is_commit_prefix(name: &str, commit: &str) -> bool {
    name.len() >= 4
        && commit
            .get(..name.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(name))
}

fn unique_branch_at_tip<'a>(refs: &'a [Branch], commit: &str) -> Option<&'a Branch> {
    for remote in [false, true] {
        let mut matches = refs
            .iter()
            .filter(|r| r.remote == remote && r.tip == commit);
        if let Some(branch) = matches.next() {
            return matches.next().is_none().then_some(branch);
        }
    }
    None
}

/// A review key can outlive its branch. Resolve its current checkout and
/// picker state separately from the commit used to load the diff.
struct ReviewRef<'a> {
    name: String,
    local: Option<&'a str>,
    detached: bool,
}

impl<'a> ReviewRef<'a> {
    fn from_branch(name: String, branch: &'a Branch) -> Self {
        Self {
            name,
            local: (!branch.remote).then_some(branch.full.as_str()),
            detached: false,
        }
    }

    fn resolve(refs: &'a [Branch], operand: ReviewOperand<'_>) -> Self {
        let ReviewOperand {
            name,
            pin,
            remote,
            mode,
        } = operand;
        if remote.is_some() {
            return Self {
                name,
                local: None,
                detached: false,
            };
        }
        if let Some(branch) = Branch::find(refs, &name) {
            let key = if mode == ComparisonMode::Reload {
                name
            } else {
                branch.name.clone()
            };
            return Self::from_branch(key, branch);
        }
        // Only a fresh command can adopt another branch's notes and groups.
        if mode != ComparisonMode::Reload
            && let Some(commit) = pin.filter(|id| is_commit_prefix(&name, id))
        {
            if let Some(branch) = unique_branch_at_tip(refs, commit) {
                return Self::from_branch(branch.name.clone(), branch);
            }
            return Self {
                name: commit.to_owned(),
                local: None,
                detached: true,
            };
        }
        let local = (name == "HEAD").then_some("HEAD");
        let detached = local.is_none() && pin.is_some_and(|id| !matches!(id, AUTO | WORKTREE));
        Self {
            name,
            local,
            detached,
        }
    }
}

struct ReviewOperand<'a> {
    name: String,
    pin: Option<&'a str>,
    remote: Option<&'a ReviewHead>,
    mode: ComparisonMode,
}

struct ComparisonBase {
    revision: String,
    empty_tree: bool,
}

impl Operation {
    // Git's log traversal hides parents at shallow boundaries. Inspect the
    // commit header so only a true root compares against the empty tree.
    pub(crate) fn first_parent(&self, root: &Path, head: &str) -> Result<Option<String>> {
        let object = self.git(root, &["cat-file", "commit", head])?;
        let parent = object
            .split(|b| *b == b'\n')
            .take_while(|line| !line.is_empty())
            .find_map(|line| line.strip_prefix(b"parent "));
        let Some(parent) = parent else {
            return Ok(None);
        };
        let id = std::str::from_utf8(parent)?;
        ensure!(
            self.has_commit(root, id),
            "The previous commit is missing. Fetch more history and retry."
        );
        Ok(Some(id.to_owned()))
    }

    fn comparison_base(
        &self,
        root: &Path,
        pins: &RevisionPins,
        head: &str,
        tip: &str,
    ) -> Result<ComparisonBase> {
        let revision = if pins.automatic() {
            self.first_parent(root, head)?
        } else if pins.exact() {
            Some(tip.to_owned())
        } else {
            Some(
                self.value(root, &["merge-base", tip, head])
                    .context("The selected branches need a common ancestor")?,
            )
        };
        Ok(ComparisonBase {
            empty_tree: revision.is_none(),
            revision: match revision {
                Some(id) => id,
                // Git recognizes the empty tree without writing it to the checkout.
                None => self.value(root, &["hash-object", "-t", "tree", "--stdin"])?,
            },
        })
    }
}

pub fn compare_in(
    op: &Operation,
    Comparison {
        mode,
        root,
        source,
        target,
        pins,
        remote,
        loaded,
    }: Comparison<'_>,
    current: impl Fn() -> bool,
    publish: impl FnOnce(&Review, &[File]),
) -> Result<Review> {
    let check = || -> Result<()> {
        ensure!(current(), "Comparison cancelled");
        Ok(())
    };
    check()?;
    let root = op.checkout_root(root)?;
    check()?;
    let (refs, default_branch) = branches(op, &root)?;
    let current_branch = || {
        op.value(&root, &["symbolic-ref", "--short", "HEAD"])
            .unwrap_or_else(|_| "HEAD".into())
    };
    let source = if let Some(branch) = remote.source.as_ref().and_then(|h| h.branch.as_ref()) {
        branch.name()
    } else if matches!(source, "" | "HEAD" | "@") && remote.source.is_none() {
        current_branch()
    } else {
        source.into()
    };
    let target = if let Some(branch) = remote.target.as_ref().and_then(|h| h.branch.as_ref()) {
        branch.name()
    } else if target.is_empty() {
        default_branch
            .as_ref()
            .map(|d| d.name.clone())
            .unwrap_or_else(|| source.clone())
    } else if matches!(target, "HEAD" | "@") && remote.target.is_none() {
        current_branch()
    } else {
        target.into()
    };
    let resolve = |name: &str| {
        ensure!(!name.starts_with('^'), "Invalid revision {name}");
        if let Some(branch) = Branch::find(&refs, name) {
            return Ok(branch.tip.clone());
        }
        let sha = op.value(
            &root,
            &[
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{name}^{{commit}}"),
            ],
        )?;
        ensure!(
            !sha.is_empty() && sha.bytes().all(|c| c.is_ascii_hexdigit()),
            "Invalid revision {name}"
        );
        Ok(sha)
    };
    let revision = |name: &str, pin: Option<&str>, remote: Option<&ReviewHead>| {
        if let Some(sha) = pin.filter(|s| *s != WORKTREE) {
            // On reload the name identifies the saved review. A deleted
            // branch must not prevent us from reading its pinned commit.
            if mode != ComparisonMode::Reload && remote.is_none() && name != sha {
                resolve(name).with_context(|| format!("Unknown branch or revision {name}"))?;
            }
            return resolve(sha);
        }
        match remote {
            Some(head) => head.tip.clone().with_context(|| {
                format!("Could not verify {name} on the remote. Check Git access and retry.")
            }),
            None => resolve(name),
        }
    };
    let direct = mode == ComparisonMode::Direct;
    let pin_source = direct && Branch::find(&refs, &source).is_none();
    let automatic = (pins.automatic() || (mode == ComparisonMode::Auto && pins.target.is_none()))
        && pins.source.as_deref() != Some(WORKTREE)
        && remote.is_empty()
        && Branch::same_ref(&refs, &source, &target);
    let target_pin = pins.target.filter(|pin| pin != AUTO);
    let head = revision(&source, pins.source.as_deref(), remote.source.as_ref())?;
    let tip = revision(&target, target_pin.as_deref(), remote.target.as_ref())?;
    let pins = RevisionPins {
        source: resolved_pin(pins.source, &head, pin_source),
        target: if automatic {
            Some(AUTO.into())
        } else {
            resolved_pin(target_pin, &tip, direct)
        },
    };
    let source = ReviewRef::resolve(
        &refs,
        ReviewOperand {
            name: source,
            pin: pins.source.as_deref(),
            remote: remote.source.as_ref(),
            mode,
        },
    );
    let target = ReviewRef::resolve(
        &refs,
        ReviewOperand {
            name: target,
            pin: pins.target.as_deref(),
            remote: remote.target.as_ref(),
            mode,
        },
    );
    let base = op.comparison_base(&root, &pins, &head, &tip)?;
    check()?;
    let [source_checkout, target_checkout] =
        crate::worktrees::checkouts(op, &root, [source.local, target.local]).unwrap_or_default();
    let mut review = Review {
        default_branch,
        source_commit: head.clone(),
        target_tip: tip,
        source_checkout,
        target_checkout,
        source_detached: source.detached,
        target_detached: target.detached,
        root,
        source: source.name,
        target: target.name,
        pins,
        remote,
        head,
        base: base.revision,
        empty_base: base.empty_tree,
        refs: refs.into(),
        ..Review::default()
    };
    review.capture_checkouts(op)?;
    let unchanged = loaded.is_some_and(|is_loaded| is_loaded(&review));
    let (files, source_worktree) = std::thread::scope(|scope| -> Result<_> {
        let worktrees = scope.spawn(|| {
            match &review.source_checkout {
                Checkout::Ambiguous => return None,
                Checkout::Available(tree) if review.pins.source.as_deref() == Some(WORKTREE) => {
                    return tree.linked.then(|| tree.path.clone());
                }
                _ => {}
            }
            crate::worktrees::matching_in(
                op,
                &crate::worktrees::WorktreeQuery {
                    repository: &review.root,
                    branch: &review.source,
                    revision: &review.head,
                    historical: review.historical_source(),
                },
            )
            .ok()
            .and_then(|trees| trees.into_iter().next())
            .filter(|tree| tree.linked)
            .map(|t| t.path)
        });
        let files = if unchanged {
            Vec::new()
        } else {
            comparison_files(op, &review, check, publish)?
        };
        Ok((
            files,
            worktrees.join().expect("Git worktree lookup panicked"),
        ))
    })?;
    check()?;
    review.files = files;
    review.source_worktree = source_worktree;
    Ok(review)
}

fn comparison_files(
    op: &Operation,
    review: &Review,
    check: impl Fn() -> Result<()>,
    publish: impl FnOnce(&Review, &[File]),
) -> Result<Vec<File>> {
    let root = review.object_root();
    let diff = |format: &[&str]| {
        check()?;
        let mut args = vec![
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--find-renames",
            "--no-relative",
            "--submodule=short",
            "--ignore-submodules=none",
            "--line-prefix=",
        ];
        args.extend_from_slice(format);
        args.extend([review.base.as_str(), review.head.as_str(), "--"]);
        op.git(root, &args)
    };
    let metadata = diff(&["--raw", "--no-abbrev", "-z"])?;
    let mut fields = metadata.split(|b| *b == 0);
    let mut files = Vec::new();
    while let Some(s) = fields.next().filter(|x| !x.is_empty()) {
        // The raw record carries both modes and object IDs, including for binary files.
        let raw = std::str::from_utf8(s)?
            .strip_prefix(':')
            .context("Missing raw diff record")?;
        let (versions, status) = raw.rsplit_once(' ').context("Missing change status")?;
        let status = status.chars().next().context("Empty change status")?;
        let mut next = || {
            fields
                .next()
                .map(|p| PathBuf::from(OsString::from_vec(p.to_vec())))
                .context("Missing path in Git output")
        };
        let before = next()?;
        let path = if matches!(status, 'R' | 'C') {
            next()?
        } else {
            before.clone()
        };
        files.push(File {
            path,
            before,
            status,
            versions: versions.into(),
            added: 0,
            removed: 0,
            binary: false,
            lines: vec![],
            max_line_number: 0,
            gaps: vec![],
            compact: None,
            paired: vec![],
        });
    }
    if !files.is_empty() {
        let stats = diff(&["--numstat", "-z"])?;
        let mut records = stats.split(|b| *b == 0);
        for f in &mut files {
            let mut fields = records
                .next()
                .context("Missing numstat")?
                .splitn(3, |b| *b == b'\t');
            let adds = fields.next().context("Missing additions")?;
            let dels = fields.next().context("Missing deletions")?;
            if fields.next() == Some(&[][..]) {
                records.next();
                records.next();
            }
            f.binary = adds == b"-";
            if !f.binary {
                f.added = std::str::from_utf8(adds)?.parse()?;
                f.removed = std::str::from_utf8(dels)?.parse()?;
            }
        }
        check()?;
        publish(review, &files);
        let patch = diff(&[
            "--patch",
            // Keep immutable line IDs for annotations, including initially folded context.
            "--unified=1000000000",
            "--no-indent-heuristic",
            "--output-indicator-new=+",
            "--output-indicator-old=-",
            "--output-indicator-context= ",
        ])?;
        let text = String::from_utf8_lossy(&patch);
        let mut chunks = text.split("\ndiff --git ");
        let objects = std::cell::OnceCell::new();
        for file in &mut files {
            check()?;
            let patch = chunks.next().context("Missing Git patch")?;
            parse_patch(file, patch)?;
            if file.status == 'T'
                && patch
                    .lines()
                    .nth(1)
                    .is_some_and(|s| s.starts_with("deleted file mode "))
            {
                parse_patch(file, chunks.next().context("Missing type-change addition")?)?;
            }
            if file.lines.is_empty() && !file.binary && matches!(file.status, 'R' | 'C' | 'M') {
                load_unchanged_blob(op, file, root, &objects)?;
            }
            if file.is_unchanged_rename() {
                // All lines are shared. Folding context would hide the entire file.
                continue;
            }
            file.compact = crate::whitespace::WhitespaceDiff::build(file)?;
            file.gaps = context_gaps(&file.lines, |l| l.kind);
            file.paired = paired_rows(&file.lines, |l| l.kind);
        }
        ensure!(chunks.next().is_none(), "Unexpected number of file patches");
    }
    check()?;
    Ok(files)
}

// Git omits the hunk for a pure rename or mode change. Its text is still part of Find.
fn load_unchanged_blob(
    op: &Operation,
    file: &mut File,
    root: &Path,
    objects: &std::cell::OnceCell<Option<git2::Repository>>,
) -> Result<()> {
    let Some((mode, new)) = file.unchanged_object() else {
        return Ok(());
    };
    if mode == "160000" {
        return Ok(());
    }
    let repository = objects.get_or_init(|| git2::Repository::open(root).ok());
    let blob = repository
        .as_ref()
        .and_then(|repo| repo.find_blob(git2::Oid::from_str(new).ok()?).ok());
    let fallback;
    let bytes = match blob.as_ref() {
        Some(blob) => blob.content(),
        None => {
            fallback = op.git(root, &["cat-file", "blob", new])?;
            &fallback
        }
    };
    if bytes.iter().take(8000).any(|b| *b == 0) {
        file.binary = true;
        return Ok(());
    }
    file.lines = String::from_utf8_lossy(bytes)
        .split_inclusive('\n')
        .enumerate()
        .map(|(i, text)| Line {
            kind: Kind::Context,
            old: Some(i + 1),
            new: Some(i + 1),
            text: text.lines().next().unwrap_or_default().into(),
            has_newline: text.ends_with('\n'),
            tokens: vec![],
            #[cfg(test)]
            base_tokens: None,
        })
        .collect();
    file.max_line_number = file.lines.len();
    Ok(())
}

fn hunk_range(field: Option<&str>, sign: char) -> Result<Range<usize>> {
    let field = field
        .and_then(|s| s.strip_prefix(sign))
        .context("Invalid Git hunk")?;
    let (start, len) = field.split_once(',').unwrap_or((field, "1"));
    let start = start.parse::<usize>()?;
    let end = start
        .checked_add(len.parse()?)
        .context("Git hunk range overflow")?;
    Ok(start..end)
}

fn parse_patch(file: &mut File, patch: &str) -> Result<()> {
    let mut old_lines = 0..0;
    let mut new_lines = 0..0;
    let mut active = false;
    for line in patch.lines() {
        if line.starts_with("@@ ") {
            let mut fields = line.split_whitespace().skip(1);
            ensure!(
                old_lines.is_empty() && new_lines.is_empty(),
                "Incomplete Git hunk in {}",
                file.path.display()
            );
            old_lines = hunk_range(fields.next(), '-')?;
            new_lines = hunk_range(fields.next(), '+')?;
            ensure!(fields.next() == Some("@@"), "Invalid Git hunk");
            // An empty range names an insertion point, not a displayed line.
            for range in [&old_lines, &new_lines] {
                if !range.is_empty() {
                    file.max_line_number = file.max_line_number.max(range.end - 1);
                }
            }
            active = true;
            if !file.whole() {
                file.lines.push(Line {
                    kind: Kind::Hunk,
                    old: None,
                    new: None,
                    text: line.into(),
                    has_newline: false,
                    tokens: vec![],
                    #[cfg(test)]
                    base_tokens: None,
                });
            }
            continue;
        }
        if !active {
            continue;
        }
        let mut base = || old_lines.next().context("Extra base line in Git hunk");
        let mut source = || new_lines.next().context("Extra source line in Git hunk");
        let (kind, old, new) = match line.as_bytes().first() {
            Some(b'+') => (Kind::Add, None, Some(source()?)),
            Some(b'-') => (Kind::Delete, Some(base()?), None),
            Some(b' ') => (Kind::Context, Some(base()?), Some(source()?)),
            Some(b'\\') => {
                // Git marks the preceding row when that revision lacks a final LF.
                if let Some(previous) = file.lines.last_mut() {
                    previous.has_newline = false;
                }
                continue;
            }
            None => continue,
            _ => bail!("Unexpected Git hunk line"),
        };
        file.lines.push(Line {
            kind,
            old,
            new,
            text: line[1..].into(),
            has_newline: true,
            tokens: vec![],
            #[cfg(test)]
            base_tokens: None,
        });
    }
    ensure!(
        old_lines.is_empty() && new_lines.is_empty(),
        "Incomplete Git hunk in {}",
        file.path.display()
    );
    Ok(())
}
#[derive(Clone, Debug)]
pub struct ContextGap {
    initial: Range<usize>,
    pub hidden: Range<usize>,
    pub has_previous: bool,
    pub has_next: bool,
    pub direction: RevealFrom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevealFrom {
    Above,
    Below,
}

impl ContextGap {
    const AUTO_REVEAL: usize = 5;
    const STEP: usize = 20;

    fn reveal_count(&self, requested: usize) -> usize {
        let hidden = self.hidden.len();
        if hidden.saturating_sub(requested) <= Self::AUTO_REVEAL {
            hidden
        } else {
            requested
        }
    }

    pub(crate) fn expansion_count(&self) -> usize {
        self.reveal_count(Self::STEP)
    }

    pub fn expand(&mut self, from: RevealFrom) {
        self.reveal(from, Self::STEP);
    }

    fn reveal(&mut self, from: RevealFrom, requested: usize) {
        self.direction = from;
        let count = self.reveal_count(requested);
        match from {
            RevealFrom::Above => self.hidden.start += count,
            RevealFrom::Below => self.hidden.end -= count,
        }
    }

    pub fn reveal_range(&mut self, range: Range<usize>) -> bool {
        let start = self.hidden.start.max(range.start);
        let end = self.hidden.end.min(range.end);
        if start >= end {
            return false;
        }
        let above = end - self.hidden.start;
        let below = self.hidden.end - start;
        if !self.has_next || (self.has_previous && above <= below) {
            self.reveal(RevealFrom::Above, above);
        } else {
            self.reveal(RevealFrom::Below, below);
        }
        true
    }

    // Unlike expanding from an edge, a jump can leave a fold on both sides.
    // Keep the initial range on each piece to identify it during refresh.
    fn reveal_window(&mut self, window: &Range<usize>) -> Option<Self> {
        let start = self.hidden.start.max(window.start);
        let end = self.hidden.end.min(window.end);
        if start >= end {
            return None;
        }
        if start - self.hidden.start <= Self::AUTO_REVEAL {
            self.reveal(RevealFrom::Above, end - self.hidden.start);
            self.has_previous = true;
            return None;
        }
        let rest = (self.hidden.end - end > Self::AUTO_REVEAL).then(|| Self {
            hidden: end..self.hidden.end,
            has_previous: true,
            direction: RevealFrom::Above,
            ..self.clone()
        });
        self.hidden.end = start;
        self.has_next = true;
        self.direction = RevealFrom::Below;
        rest
    }
}

pub(crate) fn reveal_window(gaps: &mut Vec<ContextGap>, window: Range<usize>) {
    let first = gaps.partition_point(|g| g.hidden.end <= window.start);
    let end = gaps.partition_point(|g| g.hidden.start < window.end);
    for i in (first..end).rev() {
        if let Some(rest) = gaps[i].reveal_window(&window) {
            gaps.insert(i + 1, rest);
        }
    }
}

// Preserve expansion from each hunk edge when the surrounding hunk structure
// survives. The visible reading position is restored separately if hunks split.
fn restore_expansions(old: &[ContextGap], new: &mut [ContextGap]) {
    let groups = old.chunk_by(|a, b| a.initial == b.initial);
    if groups.clone().count() != new.len() {
        return;
    }
    for (parts, b) in groups.zip(new) {
        let a = &parts[0];
        let last = &parts[parts.len() - 1];
        if a.has_previous != b.has_previous
            || last.has_next != b.has_next
            || a.initial == a.hidden
            || a.initial.len() <= ContextGap::AUTO_REVEAL
        {
            continue;
        }
        if parts.iter().all(|part| part.hidden.is_empty()) {
            b.reveal(a.direction, b.hidden.len());
        } else {
            b.reveal(RevealFrom::Above, a.hidden.start - a.initial.start);
            b.reveal(RevealFrom::Below, last.initial.end - last.hidden.end);
            b.direction = a.direction;
        }
    }
}

impl File {
    pub(crate) fn restore_expansions(&mut self, previous: &File) {
        let unchanged = self.versions == previous.versions;
        let restore = |old: &Vec<ContextGap>, new: &mut Vec<ContextGap>| {
            if unchanged {
                new.clone_from(old);
            } else {
                restore_expansions(old, new);
            }
        };
        restore(&previous.gaps, &mut self.gaps);
        if let (Some(old), Some(new)) = (&previous.compact, &mut self.compact) {
            restore(&old.gaps, &mut new.gaps);
        }
    }
}

pub(crate) fn context_gaps<T>(lines: &[T], kind: impl Fn(&T) -> Kind) -> Vec<ContextGap> {
    const CONTEXT: usize = 3;
    let mut gaps = Vec::new();
    let mut start = 0;
    while start < lines.len() {
        if kind(&lines[start]) != Kind::Context {
            start += 1;
            continue;
        }
        let end = start
            + lines[start..]
                .iter()
                .take_while(|line| kind(line) == Kind::Context)
                .count();
        let has_previous = start > 0 && kind(&lines[start - 1]) != Kind::Hunk;
        let has_next = end < lines.len() && kind(&lines[end]) != Kind::Hunk;
        let hidden = (start + if has_previous { CONTEXT } else { 0 })
            ..end.saturating_sub(if has_next { CONTEXT } else { 0 });
        if !hidden.is_empty() {
            let mut gap = ContextGap {
                initial: hidden.clone(),
                hidden,
                has_previous,
                has_next,
                direction: if has_previous {
                    RevealFrom::Above
                } else {
                    RevealFrom::Below
                },
            };
            // Keep the same gap IDs and hunk headers as a manual reveal. Dropping
            // the last gap would insert a header when Find switches projections.
            if gap.hidden.len() <= ContextGap::AUTO_REVEAL {
                gap.expand(gap.direction);
            }
            gaps.push(gap);
        }
        start = end;
    }
    gaps
}

pub(crate) fn paired_rows<T>(
    lines: &[T],
    kind: impl Fn(&T) -> Kind,
) -> Vec<(Option<usize>, Option<usize>)> {
    let mut result = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if matches!(kind(&lines[i]), Kind::Context | Kind::Hunk) {
            result.push((Some(i), Some(i)));
            i += 1;
            continue;
        }
        let start = i;
        while i < lines.len() && kind(&lines[i]) == Kind::Delete {
            i += 1
        }
        let middle = i;
        while i < lines.len() && kind(&lines[i]) == Kind::Add {
            i += 1
        }
        for j in 0..(middle - start).max(i - middle) {
            result.push((
                (start + j < middle).then_some(start + j),
                (middle + j < i).then_some(middle + j),
            ));
        }
    }
    result
}

#[cfg(test)]
#[test]
fn largest_line_number_includes_deletions_before_a_shorter_replacement() {
    let mut file = File::default();
    parse_patch(&mut file, "@@ -99999,2 +42 @@\n-first\n-last\n+new\n").unwrap();
    assert_eq!(file.max_line_number, 100_000);
}

#[cfg(test)]
#[test]
fn hunk_ranges_skip_empty_sides_and_preserve_the_largest_line_across_patches() {
    let mut file = File::default();
    let patch = "@@ -1 +1 @@\n same\n@@ -999999,0 +99999,2 @@\n+a\n+b\n";
    parse_patch(&mut file, patch).unwrap();
    assert_eq!(file.max_line_number, 100_000);
    assert_eq!(file.lines.last().unwrap().new, Some(100_000));

    // Git can emit two patches for a single file when its type changes.
    parse_patch(&mut file, "@@ -42 +0,0 @@\n-old\n").unwrap();
    assert_eq!(file.max_line_number, 100_000);
    assert_eq!(file.lines.last().unwrap().old, Some(42));
}

#[cfg(test)]
#[test]
fn hunk_range_rejects_overflow() {
    let field = format!("+{},2", usize::MAX);
    assert!(hunk_range(Some(&field), '+').is_err());
}

#[cfg(test)]
#[test]
fn incomplete_or_overlong_hunks_are_rejected() {
    for patch in [
        "@@ -1,2 +1,2 @@\n one\n",
        "@@ -1 +1 @@\n one\n two\n",
        "@@ -1,2 +1,2 @@\n one\n@@ -5 +5 @@\n five\n",
    ] {
        let mut file = File {
            path: "changes.txt".into(),
            before: "changes.txt".into(),
            status: 'M',
            versions: String::new(),
            added: 0,
            removed: 0,
            binary: false,
            lines: vec![],
            max_line_number: 0,
            gaps: vec![],
            compact: None,
            paired: vec![],
        };
        assert!(parse_patch(&mut file, patch).is_err());
    }
}

#[cfg(test)]
mod context_gap_tests {
    use super::*;

    #[test]
    fn definition_windows_keep_manual_expansions_and_clip_at_file_edges() {
        let mut lines = vec![Kind::Context; 100];
        lines[50] = Kind::Add;
        let mut gaps = context_gaps(&lines, |kind| *kind);
        gaps[0].expand(RevealFrom::Below);
        reveal_window(&mut gaps, 0..11);
        reveal_window(&mut gaps, 89..100);
        assert_eq!(gaps[0].hidden, 11..27);
        assert_eq!(gaps[1].hidden, 54..89);
        assert!(gaps.iter().all(|g| g.has_next && g.has_previous));
    }

    #[test]
    fn definition_windows_reveal_small_remainders_on_both_sides() {
        for before in 0..=6 {
            for after in 0..=6 {
                let window = before..before + 21;
                let lines = vec![Kind::Context; window.end + after];
                let mut gaps = context_gaps(&lines, |kind| *kind);
                reveal_window(&mut gaps, window.clone());

                let hidden: Vec<_> = gaps.iter().flat_map(|g| g.hidden.clone()).collect();
                let expected: Vec<_> = (0..lines.len())
                    .filter(|&i| (i < window.start && before > 5) || (i >= window.end && after > 5))
                    .collect();
                assert_eq!(hidden, expected, "before {before}, after {after}");
            }
        }
    }

    #[test]
    fn splitting_a_fold_keeps_other_expansions_on_a_changed_revision() {
        let mut lines = vec![Kind::Context; 200];
        lines[100] = Kind::Add;
        let mut gaps = context_gaps(&lines, |kind| *kind);
        gaps[1].expand(RevealFrom::Above);
        reveal_window(&mut gaps, 20..41);
        assert_eq!(gaps.len(), 3);
        lines.push(Kind::Context);
        let mut refreshed = context_gaps(&lines, |kind| *kind);
        restore_expansions(&gaps, &mut refreshed);
        assert_eq!(refreshed[1].hidden, 124..201);
    }

    #[test]
    fn threshold_counts_only_lines_outside_the_visible_context() {
        for hidden in 0..=6 {
            let mut lines = vec![Kind::Hunk];
            lines.extend(std::iter::repeat_n(Kind::Context, hidden + 3));
            lines.push(Kind::Delete);
            lines.extend(std::iter::repeat_n(Kind::Context, hidden + 6));
            lines.push(Kind::Add);
            lines.extend(std::iter::repeat_n(Kind::Context, hidden + 3));
            let gaps = context_gaps(&lines, |kind| *kind);
            if hidden <= 5 {
                assert!(gaps.iter().all(|gap| gap.hidden.is_empty()));
            } else {
                assert_eq!(gaps.len(), 3);
                assert!(gaps.iter().all(|gap| gap.hidden.len() == 6));
            }
        }
    }

    #[test]
    fn expanding_from_either_end_includes_small_remainders() {
        for from in [RevealFrom::Above, RevealFrom::Below] {
            for hidden in [6, 20, 21, 25, 26] {
                let mut lines = vec![Kind::Context; hidden + 6];
                lines.insert(0, Kind::Add);
                lines.push(Kind::Delete);
                let mut gap = context_gaps(&lines, |kind| *kind).pop().unwrap();
                assert_eq!(
                    gap.expansion_count(),
                    if hidden == 26 { 20 } else { hidden }
                );
                gap.expand(from);
                if hidden == 26 {
                    assert_eq!(
                        gap.hidden,
                        match from {
                            RevealFrom::Above => 24..30,
                            RevealFrom::Below => 4..10,
                        }
                    );
                } else {
                    assert!(gap.hidden.is_empty());
                }
                assert_eq!(gap.direction, from);
            }
        }
    }
}

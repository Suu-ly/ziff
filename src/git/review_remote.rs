use super::{DefaultBranch, Operation, RemoteBranch, RevisionPins};
use std::{path::Path, time::Duration};

/// The remote backing a review stays attached to each side until the user
/// explicitly picks another branch, even after leaving the review session.
#[derive(Clone, Default)]
pub(crate) struct ReviewRemote {
    pub source: Option<ReviewHead>,
    pub target: Option<ReviewHead>,
    pub default: Option<DefaultBranch>,
}

#[derive(Clone)]
pub(crate) struct ReviewHead {
    // A fork's source is a snapshot only. Never resolve it in the destination repo.
    pub branch: Option<RemoteBranch>,
    pub tip: Option<String>,
}

impl ReviewRemote {
    pub fn new(remote: &str, source: Option<&str>, target: &str) -> Self {
        let head = |name: Option<&str>| ReviewHead {
            branch: name.map(|branch| RemoteBranch {
                remote: remote.into(),
                branch: branch.into(),
            }),
            tip: None,
        };
        Self {
            source: Some(head(source)),
            target: Some(head(Some(target))),
            default: None,
        }
    }

    pub fn unpin_latest(&self, pins: &mut RevisionPins) {
        for (head, pin) in [
            (&self.source, &mut pins.source),
            (&self.target, &mut pins.target),
        ] {
            if let Some(tip) = head.as_ref().and_then(|h| h.tip.as_ref())
                && pin.as_ref() == Some(tip)
            {
                *pin = None;
            }
        }
    }

    pub fn refresh(&mut self, op: &Operation, root: &Path) {
        let op = op.limited(Duration::from_secs(5).min(op.remaining() / 2));
        let Some(listing) = self.list_heads(&op, root) else {
            return;
        };
        for head in [&mut self.source, &mut self.target].into_iter().flatten() {
            head.tip = head
                .branch
                .as_ref()
                .and_then(|b| listing.load_tip(&op, root, b));
        }
        // Never exclude a divergent local main from a remote branch's history.
        self.default = listing
            .default_branch()
            .filter(|default| op.has_commit(root, &default.tip));
    }

    fn list_heads(&self, op: &Operation, root: &Path) -> Option<RemoteListing> {
        let branches = [&self.source, &self.target]
            .into_iter()
            .filter_map(|head| head.as_ref()?.branch.as_ref());
        let remote = branches.clone().next()?.remote.clone();
        let names: Vec<_> = branches.map(RemoteBranch::head_ref).collect();
        let mut args = vec!["ls-remote", "--symref", "--", &remote, "HEAD"];
        args.extend(names.iter().map(String::as_str));
        let refs = op.value(root, &args).unwrap_or_default();
        Some(RemoteListing { remote, refs })
    }
}

struct RemoteListing {
    remote: String,
    refs: String,
}

impl RemoteListing {
    fn load_tip(&self, op: &Operation, root: &Path, branch: &RemoteBranch) -> Option<String> {
        let reference = branch.head_ref();
        let sha = self.commit(&reference)?;
        if !op.has_commit(root, sha) {
            op.fetch_object(root, &self.remote, &reference).ok()?;
            // A force-push can make the advertised object unavailable during fetch.
            if !op.has_commit(root, sha) {
                return None;
            }
        }
        Some(sha.to_owned())
    }

    fn commit(&self, name: &str) -> Option<&str> {
        self.refs
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .find_map(|(sha, reference)| {
                (reference == name
                    && matches!(sha.len(), 40 | 64)
                    && sha.bytes().all(|b| b.is_ascii_hexdigit()))
                .then_some(sha)
            })
    }

    fn default_branch(&self) -> Option<DefaultBranch> {
        let branch = self.refs.lines().find_map(|line| {
            line.strip_prefix("ref: refs/heads/")?
                .strip_suffix("\tHEAD")
        })?;
        Some(DefaultBranch {
            name: format!("{}/{branch}", self.remote),
            local: branch.into(),
            tip: self.commit("HEAD")?.into(),
        })
    }
}

impl Operation {
    pub(crate) fn has_commit(&self, root: &Path, sha: &str) -> bool {
        self.git(root, &["cat-file", "-e", &format!("{sha}^{{commit}}")])
            .is_ok()
    }

    /// Download objects without changing checkout refs, even in a single-branch clone.
    pub(crate) fn fetch_object(&self, root: &Path, remote: &str, name: &str) -> anyhow::Result<()> {
        self.git(
            root,
            &[
                "fetch",
                "--no-tags",
                "--no-prune",
                "--no-write-fetch-head",
                "--no-recurse-submodules",
                "--refmap=",
                "--",
                remote,
                name,
            ],
        )?;
        Ok(())
    }
}

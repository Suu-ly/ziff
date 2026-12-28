use super::{DefaultBranch, Operation, RemoteBranch, RevisionPins};
use anyhow::{Result, ensure};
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
        if self.source.is_none() && self.target.is_none() {
            return;
        }
        op.report("Checking remote branches…");
        let lookup = op.limited(Duration::from_secs(5).min(op.remaining() / 2));
        let Some(listing) = self.list_heads(&lookup, root) else {
            return;
        };
        let mut missing = Vec::new();
        for head in [&mut self.source, &mut self.target].into_iter().flatten() {
            head.tip = head.branch.as_ref().and_then(|branch| {
                let name = branch.head_ref();
                let sha = listing.commit(&name)?;
                if !op.has_commit(root, sha) && !missing.contains(&name) {
                    missing.push(name);
                }
                Some(sha.to_owned())
            });
        }
        if !missing.is_empty() {
            op.report("Fetching remote branches…");
            // Tip verification is optional for exact MR snapshots. An ordinary
            // Latest comparison will reject any unverified side in compare_in.
            let _ = op.fetch_refs(root, &listing.remote, &missing);
            for head in [&mut self.source, &mut self.target].into_iter().flatten() {
                head.tip = head.tip.take().filter(|sha| op.has_commit(root, sha));
            }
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

    /// Only explicit destinations may update refs, even for single-branch clones.
    pub(crate) fn fetch_refs(&self, root: &Path, remote: &str, specs: &[String]) -> Result<()> {
        ensure!(!specs.is_empty(), "No revisions to fetch");
        self.begin_fetch()?;
        self.git(root, &fetch_args(remote, specs, &[]))?;
        Ok(())
    }
}

pub(super) fn fetch_args<'a>(
    remote: &'a str,
    specs: &'a [String],
    flags: &[&'a str],
) -> Vec<&'a str> {
    let mut args = vec![
        "fetch",
        "--atomic",
        "--no-tags",
        "--no-prune",
        "--no-write-fetch-head",
        "--no-recurse-submodules",
        "--refmap=",
    ];
    args.extend_from_slice(flags);
    args.extend(["--", remote]);
    args.extend(specs.iter().map(String::as_str));
    args
}

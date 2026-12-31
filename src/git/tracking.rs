//! Resolve remote-tracking destinations before fetching any of them. A local
//! tracking name need not match the remote or branch that populates it.
use super::{Branch, Operation, RemoteBranch, review_remote::fetch_args};
use anyhow::{Context, Result, bail, ensure};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Copy)]
pub(crate) enum TrackingRef<'a> {
    Existing(&'a str),
    Discovered(&'a RemoteBranch),
    Cached(&'a VerifiedTip),
}

#[derive(Clone, Debug)]
pub(crate) struct VerifiedTip {
    pub destination: String,
    source: String,
    remote_id: String,
    tip: String,
}

fn remote_id(repo: &git2::Repository, name: &str) -> Option<String> {
    let remote = repo.find_remote(name).ok()?;
    Some(super::remote_fingerprint(name, &remote))
}

impl VerifiedTip {
    fn matches(&self, root: &Path, remote: &str, source: &str) -> bool {
        let Ok(repo) = git2::Repository::open(root) else {
            return false;
        };
        self.source == source
            && remote_id(&repo, remote).as_ref() == Some(&self.remote_id)
            && repo
                .refname_to_id(&self.destination)
                .is_ok_and(|id| id.to_string() == self.tip && repo.find_commit(id).is_ok())
    }
}

impl Branch {
    pub(crate) fn tracking_ref<'a>(branches: &'a [Self], name: &str) -> Option<TrackingRef<'a>> {
        branches
            .iter()
            .find(|branch| branch.remote && (branch.name == name || branch.full == name))
            .map(|branch| TrackingRef::Existing(&branch.full))
    }
}

// Git refspecs have either an exact name or one '*' on each side. The
// captured part may span slashes and the wildcard can have a suffix.
fn capture<'a>(pattern: &str, name: &'a str) -> Option<&'a str> {
    match pattern.split_once('*') {
        Some((prefix, suffix)) => name.strip_prefix(prefix)?.strip_suffix(suffix),
        None => (pattern == name).then_some(""),
    }
}

#[derive(Default)]
struct FetchMappings<'a> {
    remotes: BTreeMap<&'a str, Vec<&'a str>>,
}

impl<'a> FetchMappings<'a> {
    fn parse(names: &'a str, config: &'a str) -> Result<Self> {
        let mut mappings = Self::default();
        for remote in names.lines() {
            mappings.remotes.entry(remote).or_default();
        }
        for entry in config.split_terminator('\0') {
            let (key, spec) = entry
                .split_once('\n')
                .context("Invalid Git fetch setting")?;
            let remote = key
                .strip_prefix("remote.")
                .and_then(|k| k.strip_suffix(".fetch"))
                .context("Invalid remote name")?;
            mappings.remotes.entry(remote).or_default().push(spec);
        }
        Ok(mappings)
    }

    fn mapped_source(&self, destination: &str) -> Result<Option<(&'a str, String)>> {
        let mut mapped = None;
        for (&remote, specs) in &self.remotes {
            for spec in specs {
                let Some((source, pattern)) = spec.trim_start_matches('+').split_once(':') else {
                    continue;
                };
                let Some(value) = capture(pattern, destination) else {
                    continue;
                };
                let candidate = (remote, source.replace('*', value));
                ensure!(
                    mapped.as_ref().is_none_or(|old| old == &candidate),
                    "Conflicting fetch mappings for {destination}"
                );
                mapped = Some(candidate);
            }
        }
        Ok(mapped)
    }

    fn same_name(&self, name: &str) -> Result<(&'a str, String)> {
        let mut matches = self.remotes.keys().filter_map(|&remote| {
            let branch = name.strip_prefix(remote)?.strip_prefix('/')?;
            Some((remote, format!("refs/heads/{branch}")))
        });
        let source = matches.next().with_context(|| {
            format!("Could not verify {name}. Check the configured remote and retry.")
        })?;
        ensure!(matches.next().is_none(), "Ambiguous remote branch {name}");
        Ok(source)
    }

    fn resolve(&self, request: TrackingRef<'_>) -> Result<(&'a str, Update)> {
        let destination = match request {
            TrackingRef::Existing(full) => full.to_owned(),
            TrackingRef::Discovered(branch) => branch.tracking_ref(),
            TrackingRef::Cached(tip) => tip.destination.clone(),
        };
        let name = destination
            .strip_prefix("refs/remotes/")
            .context("Invalid tracking ref")?;
        if let Some(remote) = name.strip_suffix("/HEAD") {
            ensure!(!self.remotes.contains_key(remote), "Cannot update {name}");
        }
        let (remote, source) = match self.mapped_source(&destination)? {
            Some(mapped) => mapped,
            None => self.same_name(name)?,
        };
        if let TrackingRef::Discovered(branch) = request {
            ensure!(
                branch.remote == remote && branch.head_ref() == source,
                "The tracking ref for {name} is mapped to another branch"
            );
        }
        ensure!(
            source.starts_with("refs/") && git2::Reference::is_valid_name(&source),
            "Unsupported fetch mapping for {name}"
        );
        let excluded = self.remotes[remote]
            .iter()
            .filter_map(|spec| spec.strip_prefix('^'))
            .any(|pattern| capture(pattern, &source).is_some());
        ensure!(!excluded, "Git excludes {name} from fetches");
        Ok((
            remote,
            Update {
                source,
                destination,
            },
        ))
    }

    fn groups<'b>(
        &self,
        requests: impl Iterator<Item = TrackingRef<'b>>,
        root: &Path,
    ) -> Result<BTreeMap<&'a str, Vec<Update>>> {
        let mut groups = BTreeMap::<_, Vec<Update>>::new();
        for request in requests {
            let (remote, update) = self.resolve(request)?;
            // Validate mappings even on a cache hit. An explicit request for
            // the same destination still goes through the normal fetch path.
            if let TrackingRef::Cached(tip) = request
                && tip.matches(root, remote, &update.source)
            {
                continue;
            }
            let group = groups.entry(remote).or_default();
            if !group.iter().any(|u| u.destination == update.destination) {
                group.push(update);
            }
        }
        Ok(groups)
    }
}

struct Update {
    source: String,
    destination: String,
}

impl Update {
    fn name(&self) -> &str {
        self.destination.trim_start_matches("refs/remotes/")
    }

    fn spec(&self) -> String {
        format!("+{}:{}", self.source, self.destination)
    }
}

enum FetchReport {
    Updates(String),
    Advertised(String),
}

fn advertised_tip<'a>(listing: &'a str, source: &str) -> Option<&'a str> {
    listing.lines().find_map(|line| {
        let (tip, name) = line.split_once('\t')?;
        (name == source).then_some(tip)
    })
}

impl FetchReport {
    fn tip(&self, update: &Update) -> Option<&str> {
        match self {
            Self::Updates(output) => output.lines().find_map(|line| {
                // --porcelain emits "<flag> <old> <new> <destination>". A space
                // means fast forward. --verbose includes unchanged refs ('=').
                let (flag, fields) = line.split_at_checked(1)?;
                if !matches!(flag, " " | "+" | "*" | "=") {
                    return None;
                }
                let (_, rest) = fields.strip_prefix(' ')?.split_once(' ')?;
                let (tip, destination) = rest.split_once(' ')?;
                (destination == update.destination).then_some(tip)
            }),
            Self::Advertised(listing) => advertised_tip(listing, &update.source),
        }
    }
}

impl Operation {
    pub(crate) fn fetch_latest<'a>(
        &self,
        root: &Path,
        refs: impl IntoIterator<Item = TrackingRef<'a>>,
    ) -> Result<Vec<VerifiedTip>> {
        let mut refs = refs.into_iter().peekable();
        if refs.peek().is_none() {
            return Ok(Vec::new());
        }
        let names = self.value(root, &["remote"])?;
        let config = self.fetch_config(root)?;
        let mappings = FetchMappings::parse(&names, &config)?;
        let groups = mappings.groups(refs, root)?;
        if !groups.is_empty() {
            self.report("Fetching remote branches…");
        }
        let mut fetched = Vec::new();
        for (remote, updates) in groups {
            fetched.extend(self.fetch_tracking(root, remote, updates)?);
        }
        Ok(fetched)
    }

    fn fetch_config(&self, root: &Path) -> Result<String> {
        let config = self.git_output(
            root,
            &["config", "--null", "--get-regexp", r"^remote\..*\.fetch$"],
        )?;
        // git config exits with 1 when no remote has a fetch setting.
        ensure!(
            config.status.success() || config.status.code() == Some(1),
            "Could not read Git fetch mappings"
        );
        Ok(String::from_utf8(config.stdout)?)
    }

    fn fetch_tracking(
        &self,
        root: &Path,
        remote: &str,
        updates: Vec<Update>,
    ) -> Result<Vec<VerifiedTip>> {
        self.begin_fetch()?;
        let identity = git2::Repository::open(root)
            .ok()
            .and_then(|repo| remote_id(&repo, remote));
        let report = self.fetch_report(root, remote, &updates).map_err(|err| {
            // Remote errors can contain credentials. Only display known branch names.
            let names = failed_names(&updates, &err.to_string());
            if self.remaining().is_zero() {
                anyhow::anyhow!("{names} — {}", self.timeout_message())
            } else {
                anyhow::anyhow!(
                    "Could not fetch {names}. Check branch names and Git access, then retry."
                )
            }
        })?;
        // Git can skip a shallow update with exit status zero and no record
        // for that destination. Never accept the cached ref in that case.
        let mut tips = Vec::new();
        for update in updates {
            let args = [
                "rev-parse",
                "--verify",
                "--end-of-options",
                &update.destination,
            ];
            let tip = self
                .value(root, &args)
                .ok()
                .filter(|id| report.tip(&update) == Some(id.as_str()))
                .with_context(|| {
                    format!(
                        "Could not verify the update to {}. Check Git access and retry.",
                        update.name()
                    )
                })?;
            if let Some(remote_id) = &identity {
                tips.push(VerifiedTip {
                    destination: update.destination,
                    source: update.source,
                    remote_id: remote_id.clone(),
                    tip,
                });
            }
        }
        Ok(tips)
    }

    fn fetch_report(&self, root: &Path, remote: &str, updates: &[Update]) -> Result<FetchReport> {
        let specs: Vec<_> = updates.iter().map(Update::spec).collect();
        let args = fetch_args(remote, &specs, &["--verbose", "--porcelain"]);
        let output = self.git_output(root, &args)?;
        if output.status.code() == Some(129) {
            // Older Git rejects --porcelain before starting the transfer.
            self.fetch_refs(root, remote, &specs)?;
            let mut args = vec!["ls-remote", "--refs", "--", remote];
            args.extend(updates.iter().map(|u| u.source.as_str()));
            return self.value(root, &args).map(FetchReport::Advertised);
        }
        if !output.status.success() {
            bail!("{}", String::from_utf8_lossy(&output.stderr));
        }
        Ok(FetchReport::Updates(String::from_utf8(output.stdout)?))
    }
}

fn failed_names(updates: &[Update], error: &str) -> String {
    for word in error.split_whitespace() {
        if let Some(update) = updates.iter().find(|u| u.source == word) {
            return update.name().to_owned();
        }
    }
    updates
        .iter()
        .map(Update::name)
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) enum RemoteTip {
    Tracking { destination: String, tip: String },
    Review { branch: RemoteBranch, tip: String },
}

// A target tip can move without changing the merge base. Compare both actual
// branch tips, not the displayed patch endpoints or temporary worktree IDs.
pub(crate) fn remote_tips(review: &super::Review) -> Vec<RemoteTip> {
    [
        (
            &review.source,
            &review.pins.source,
            &review.source_commit,
            &review.remote.source,
        ),
        (
            &review.target,
            &review.pins.target,
            &review.target_tip,
            &review.remote.target,
        ),
    ]
    .into_iter()
    .filter_map(|(name, pin, tip, head)| {
        if pin.is_some() {
            return None;
        }
        if let Some(head) = head {
            return Some(RemoteTip::Review {
                branch: head.branch.clone()?,
                tip: tip.clone(),
            });
        }
        let TrackingRef::Existing(full) = Branch::tracking_ref(&review.refs, name)? else {
            return None;
        };
        Some(RemoteTip::Tracking {
            destination: full.to_owned(),
            tip: tip.clone(),
        })
    })
    .collect()
}

type ExpectedHeads<'a> = BTreeMap<&'a str, Vec<(String, &'a str)>>;

impl<'a> FetchMappings<'a> {
    fn expected_heads(&self, tips: &'a [RemoteTip]) -> Result<ExpectedHeads<'a>> {
        let mut groups = ExpectedHeads::new();
        for tip in tips {
            let (remote, source, tip) = match tip {
                RemoteTip::Tracking { destination, tip } => {
                    let (remote, update) = self.resolve(TrackingRef::Existing(destination))?;
                    (remote, update.source, tip)
                }
                // Review heads are fetched directly, independent of local refspecs.
                RemoteTip::Review { branch, tip } => {
                    if !self.remotes.contains_key(branch.remote.as_str()) {
                        continue;
                    }
                    (branch.remote.as_str(), branch.head_ref(), tip)
                }
            };
            groups.entry(remote).or_default().push((source, tip));
        }
        Ok(groups)
    }
}

impl Operation {
    pub(crate) fn remote_changed(&self, root: &Path, tips: &[RemoteTip]) -> Result<bool> {
        let names = self.value(root, &["remote"])?;
        let config = self.fetch_config(root)?;
        let mappings = FetchMappings::parse(&names, &config)?;
        for (remote, expected) in mappings.expected_heads(tips)? {
            let mut args = vec!["ls-remote", "--refs", "--", remote];
            args.extend(expected.iter().map(|(source, _)| source.as_str()));
            // An unavailable remote cannot invalidate an already usable local diff.
            let Ok(listing) = self.value(root, &args) else {
                continue;
            };
            if expected.iter().any(|(source, tip)| {
                advertised_tip(&listing, source).is_some_and(|sha| sha != *tip)
            }) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

use crate::{cards::CardFrame, store::Side, viewer::Viewer};
use anyhow::{Context as _, Result, ensure};
use chrono::{DateTime, FixedOffset};
use gpui::{AppContext, Context, Task};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ops::Range,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, OnceLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Debug, PartialEq)]
pub struct Attribution {
    pub author: String,
    pub authored: DateTime<FixedOffset>,
    pub sha: String,
    pub subject: String,
    body: OnceLock<Option<String>>,
}

impl Attribution {
    pub fn author_time(&self) -> String {
        self.authored.format("%-d %b %Y at %-I:%M %p").to_string()
    }

    pub fn body(&self) -> Option<&str> {
        self.body.get().and_then(Option::as_deref)
    }

    pub fn needs_body(&self) -> bool {
        self.body.get().is_none()
    }

    // Incremental blame only supplies the subject. Fetch just the hovered
    // commit and share its body across all ranges attributed to it.
    pub fn load_body(&self, root: &Path) {
        self.body.get_or_init(|| {
            let bytes = crate::git::git(
                root,
                &[
                    "show",
                    "-s",
                    "--no-show-signature",
                    "--no-notes",
                    "--format=%B",
                    "--end-of-options",
                    &self.sha,
                    "--",
                ],
            )
            .ok()?;
            commit_body(&String::from_utf8_lossy(&bytes))
        });
    }

    pub fn relative_date(&self) -> String {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        relative_time(self.authored.timestamp(), now)
    }
}

// Blame reports only the first line. Git's %b would skip the whole first paragraph.
fn commit_body(message: &str) -> Option<String> {
    let (_, body) = message.trim_start_matches(['\r', '\n']).split_once('\n')?;
    let body = body.trim_matches(['\r', '\n']);
    (!body.trim().is_empty()).then(|| body.replace("\r\n", "\n"))
}

fn relative_time(timestamp: i64, now: i64) -> String {
    let seconds = now.abs_diff(timestamp);
    let units = [
        (31_536_000, "year"),
        (2_592_000, "month"),
        (604_800, "week"),
        (86_400, "day"),
        (3600, "hour"),
        (60, "minute"),
    ];
    let Some((unit, name)) = units.into_iter().find(|(unit, _)| seconds >= *unit) else {
        return "just now".into();
    };
    let n = seconds / unit;
    let span = format!("{n} {name}{}", if n == 1 { "" } else { "s" });
    if timestamp <= now {
        format!("{span} ago")
    } else {
        format!("in {span}")
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct FileKey {
    root: PathBuf,
    revision: String,
    path: PathBuf,
}

struct FileBlame(Vec<(Range<usize>, Arc<Attribution>)>);

impl FileBlame {
    fn load(key: &FileKey) -> Result<Self> {
        let output = Command::new("git")
            .arg("-C")
            .arg(&key.root)
            .args(["blame", "--incremental", &key.revision, "--"])
            .arg(&key.path)
            .output()?;
        ensure!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        Self::parse(&String::from_utf8_lossy(&output.stdout))
    }

    fn parse(output: &str) -> Result<Self> {
        let mut lines = output.lines();
        let mut commits: HashMap<&str, Arc<Attribution>> = HashMap::new();
        let mut ranges = Vec::new();
        while let Some(header) = lines.next() {
            let mut fields = header.split_ascii_whitespace();
            let sha = fields.next().context("Missing blame commit")?;
            let start: usize = fields.nth(1).context("Missing blame line")?.parse()?;
            let count: usize = fields.next().context("Missing blame range")?.parse()?;
            let mut metadata = HashMap::new();
            loop {
                let field = lines.next().context("Incomplete blame record")?;
                if field.starts_with("filename ") {
                    break;
                }
                if let Some((tag, text)) = field.split_once(' ') {
                    metadata.insert(tag, text);
                }
            }
            let commit = match commits.entry(sha) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.get().clone(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let field = |key| {
                        metadata
                            .get(key)
                            .copied()
                            .context("Incomplete blame attribution")
                    };
                    let timestamp = field("author-time")?.parse()?;
                    let time =
                        DateTime::from_timestamp(timestamp, 0).context("Invalid author time")?;
                    let offset: FixedOffset = field("author-tz")?.parse()?;
                    entry
                        .insert(Arc::new(Attribution {
                            sha: sha.into(),
                            author: field("author")?.into(),
                            subject: field("summary")?.into(),
                            authored: time.with_timezone(&offset),
                            body: OnceLock::new(),
                        }))
                        .clone()
                }
            };
            ranges.push((
                start..start.checked_add(count).context("Invalid blame range")?,
                commit,
            ));
        }
        ranges.sort_unstable_by_key(|(range, _)| range.start);
        Ok(Self(ranges))
    }
    fn at(&self, line: usize) -> Option<Arc<Attribution>> {
        let i = self
            .0
            .partition_point(|(r, _)| r.start <= line)
            .checked_sub(1)?;
        let (range, info) = &self.0[i];
        range.contains(&line).then(|| info.clone())
    }
}

#[cfg(test)]
pub fn lookup(
    root: &std::path::Path,
    revision: &str,
    path: &std::path::Path,
    line: usize,
) -> Result<Arc<Attribution>> {
    FileBlame::load(&FileKey {
        root: root.into(),
        revision: revision.into(),
        path: path.into(),
    })?
    .at(line)
    .context("Missing line attribution")
}

pub struct SelectedLine {
    pub file: usize,
    pub details: Arc<Attribution>,
}

#[derive(PartialEq, Eq)]
struct Request {
    file: usize,
    key: FileKey,
    line: usize,
}

#[derive(Default)]
pub struct BlameCache {
    ready: HashMap<FileKey, FileBlame>,
    order: VecDeque<FileKey>,
    running: HashSet<FileKey>,
    queue: VecDeque<FileKey>,
    wanted: Option<Request>,
    visible: Vec<usize>,
    settle: Option<Task<()>>,
}

impl BlameCache {
    pub fn reset_view(&mut self) {
        self.wanted = None;
        self.visible.clear();
        self.queue.clear();
        self.settle = None;
    }

    fn enqueue(&mut self, key: FileKey, urgent: bool) {
        if self.ready.contains_key(&key) || self.running.contains(&key) {
            return;
        }
        if urgent {
            self.queue.retain(|k| *k != key);
            self.queue.push_front(key);
        } else if !self.queue.contains(&key) {
            self.queue.push_back(key);
        }
    }

    fn next(&mut self) -> Option<FileKey> {
        if self.running.len() >= 2 {
            return None;
        }
        let key = self.queue.pop_front()?;
        self.running.insert(key.clone());
        Some(key)
    }

    fn store(&mut self, key: FileKey, value: FileBlame) {
        if self.order.len() >= 64
            && let Some(old) = self.order.pop_front()
        {
            self.ready.remove(&old);
        }
        self.order.push_back(key.clone());
        self.ready.insert(key, value);
    }
}

impl Viewer {
    fn blame_key(&self, file: usize, side: Side) -> Option<FileKey> {
        let f = self.code_file(file)?;
        let (rev, path) = match side {
            Side::Base => (&self.review.base, &f.before),
            Side::Source => (&self.review.head, &f.path),
        };
        Some(FileKey {
            root: self.review.revision_root(rev).to_path_buf(),
            revision: rev.clone(),
            path: path.clone(),
        })
    }

    pub(crate) fn observe_blame_files(&mut self, cards: &[CardFrame], cx: &mut Context<Self>) {
        let visible = cards
            .iter()
            .filter(|c| {
                !self.collapsed.contains(&c.file)
                    && !self.previews.showing(c.file)
                    && !self.review.files[c.file].lines.is_empty()
            })
            .map(|c| c.file)
            .collect::<Vec<_>>();
        if self
            .blame
            .as_ref()
            .is_some_and(|b| !visible.contains(&b.file))
        {
            self.blame = None;
            cx.notify();
        }
        if self
            .blame_cache
            .wanted
            .as_ref()
            .is_some_and(|r| !visible.contains(&r.file))
        {
            self.blame_cache.wanted = None;
        }
        if self.blame_cache.visible == visible {
            return;
        }
        self.blame_cache.visible = visible;
        self.blame_cache.queue.retain(|key| {
            self.blame_cache
                .wanted
                .as_ref()
                .is_some_and(|r| r.key == *key)
        });
        // Let scrolling settle before starting speculative subprocesses.
        self.blame_cache.settle = Some(cx.spawn(async move |viewer, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let _ = viewer.update(cx, |v, cx| {
                for file in v.blame_cache.visible.clone() {
                    let Some(f) = v.review.files.get(file) else {
                        continue;
                    };
                    for side in [Side::Source, Side::Base] {
                        if ((side == Side::Source && f.status != 'D')
                            || (side == Side::Base && f.status != 'A'))
                            && let Some(key) = v.blame_key(file, side)
                        {
                            v.blame_cache.enqueue(key, false);
                        }
                    }
                }
                v.run_blame_queue(cx);
            });
        }));
    }

    pub fn blame_line(&mut self, file: usize, side: Side, line: usize, cx: &mut Context<Self>) {
        let Some(key) = self.blame_key(file, side) else {
            return;
        };
        self.blame_cache.wanted = Some(Request {
            file,
            key: key.clone(),
            line,
        });
        if let Some(cached) = self.blame_cache.ready.get(&key) {
            self.blame = cached
                .at(line)
                .map(|details| SelectedLine { file, details });
            cx.notify();
        } else {
            self.blame_cache.enqueue(key, true);
            self.run_blame_queue(cx);
        }
    }

    fn run_blame_queue(&mut self, cx: &mut Context<Self>) {
        while let Some(key) = self.blame_cache.next() {
            let work = cx.background_spawn(async move {
                let result = FileBlame::load(&key);
                (key, result)
            });
            cx.spawn(async move |viewer, cx| {
                let (key, result) = work.await;
                let _ = viewer.update(cx, |v, cx| {
                    v.blame_cache.running.remove(&key);
                    if let Some(req) = &v.blame_cache.wanted
                        && req.key == key
                    {
                        v.blame =
                            result
                                .as_ref()
                                .ok()
                                .and_then(|b| b.at(req.line))
                                .map(|details| SelectedLine {
                                    file: req.file,
                                    details,
                                });
                        cx.notify();
                    }
                    if let Ok(blame) = result {
                        v.blame_cache.store(key, blame);
                    }
                    v.run_blame_queue(cx);
                });
            })
            .detach();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_body_preserves_indentation_and_paragraphs_without_repeating_the_subject() {
        assert_eq!(commit_body("Subject\n\n"), None);
        assert_eq!(
            commit_body("Subject\nNext line\n"),
            Some("Next line".into())
        );
        assert_eq!(
            commit_body("Subject\r\n\r\n    code\r\n\r\nDetails\r\n"),
            Some("    code\n\nDetails".into())
        );
    }

    #[test]
    fn incremental_ranges_share_commits_and_report_relative_time() {
        let blame = FileBlame::parse("abc 2 4 2\nauthor John Smith\nauthor-time 150000\nauthor-tz -0330\nsummary Change spaces\nfilename old file\nabc 1 1 1\nfilename new file\ndef 1 2 2\nauthor Sam\nauthor-time 100\nauthor-tz +0800\nsummary Initial\nfilename new file\n").unwrap();
        assert!(Arc::ptr_eq(&blame.at(1).unwrap(), &blame.at(5).unwrap()));
        assert_eq!(blame.at(3).unwrap().author, "Sam");
        assert_eq!(blame.at(3).unwrap().author_time(), "1 Jan 1970 at 8:01 AM");
        assert_eq!(blame.at(1).unwrap().author_time(), "2 Jan 1970 at 2:10 PM");
        assert!(blame.at(0).is_none() && blame.at(6).is_none());
        assert_eq!(relative_time(150000, 150000 + 21 * 86400), "3 weeks ago");
        assert_eq!(relative_time(150000, 150061), "1 minute ago");
        assert_eq!(relative_time(61, 0), "in 1 minute");
    }

    #[test]
    fn clicked_revisions_lead_queue_and_share_cached_or_running_work() {
        let key = |rev: &str| FileKey {
            root: "repo".into(),
            revision: rev.into(),
            path: "file".into(),
        };
        let mut cache = BlameCache::default();
        for rev in ["head", "base", "other head", "other base"] {
            cache.enqueue(key(rev), false);
        }
        cache.enqueue(key("base"), true);
        assert_eq!(cache.next(), Some(key("base")));
        cache.enqueue(key("base"), true);
        assert_eq!(cache.next(), Some(key("head")));
        assert!(cache.next().is_none());
        cache.running.remove(&key("base"));
        cache.store(key("base"), FileBlame(Vec::new()));
        cache.enqueue(key("base"), true);
        cache.enqueue(key("other base"), true);
        assert_eq!(cache.next(), Some(key("other base")));
        cache.reset_view();
        assert_eq!(cache.running.len(), 2);
        cache.enqueue(key("base"), true);
        assert!(cache.queue.is_empty());
    }
}

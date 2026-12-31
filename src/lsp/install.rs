//! The application owns one installation per adapter for all of its review windows.
use super::{
    LanguageAdapter as Adapter, Tools,
    packages::{self, Prepared},
};
#[cfg(not(test))]
use anyhow::ensure;
use anyhow::{Context as _, Result};
use gpui::{App, AppContext, Context, Entity, Global};

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

#[cfg(not(test))]
use std::process::Command;

pub enum Status {
    Available,
    Missing,
    Checking,
    Installing(&'static str),
    Ready(Tools),
    Removed,
    Failed(String),
}

impl Status {
    pub(crate) fn needs_attention(&self) -> bool {
        matches!(self, Self::Missing | Self::Failed(_))
    }
}

#[derive(Default)]
struct Installations(HashMap<(PathBuf, Adapter), Entity<Installation>>);
impl Global for Installations {}

pub struct Installation {
    root: PathBuf,
    pub adapter: Adapter,
    pub status: Status,
    pub cleanup_error: Option<String>,
    pub(crate) installed_before: bool,
    fetch: fn(&str, &Path) -> Result<()>,
    discover: fn(Adapter) -> Option<Tools>,
    generation: u64,
    missing_announced: bool,
    waiting: Vec<async_channel::Sender<Tools>>,
}

impl Installation {
    pub fn shared(data: &Path, adapter: Adapter, cx: &mut App) -> Entity<Self> {
        if let Some(existing) = cx
            .default_global::<Installations>()
            .0
            .get(&(data.to_owned(), adapter))
        {
            return existing.clone();
        }
        let root = data.join("language-servers");
        let legacy = crate::store::diffuse_support(data).map(|dir| dir.join("language-servers"));
        let status = installed_status(&root, legacy.as_deref(), adapter);
        // If history is unreadable, err on the side of a manual install.
        let history = install_history(&root, legacy.as_deref(), adapter);
        let new = cx.new(|_| Self {
            root,
            adapter,
            status,
            fetch: download,
            discover: if cfg!(test) {
                |_| None
            } else {
                packages::discover
            },
            installed_before: history.as_ref().copied().unwrap_or(true),
            cleanup_error: history
                .err()
                .map(|e| format!("Could not check install history: {e}")),
            generation: 0,
            missing_announced: false,
            waiting: Vec::new(),
        });
        cx.default_global::<Installations>()
            .0
            .insert((data.to_owned(), adapter), new.clone());
        new
    }

    // Shared by all windows for this application session. Never persist notices.
    pub(crate) fn claim_missing_notice(&mut self) -> bool {
        self.status.needs_attention() && !std::mem::replace(&mut self.missing_announced, true)
    }

    pub fn on_first_use(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.status, Status::Available) {
            return;
        }
        // The installer checks for a working system server before fetching anything.
        if self.can_auto_install(packages::go_tool) {
            self.install(cx);
            return;
        }
        self.check_system(cx);
    }

    pub(crate) fn on_settings_open(&mut self, cx: &mut Context<Self>) {
        if self.adapter == Adapter::Swift
            && matches!(self.status, Status::Available | Status::Missing)
        {
            self.check_system(cx);
        }
    }

    fn check_system(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let adapter = self.adapter;
        self.status = Status::Checking;
        let discover = self.discover;
        let check = cx.background_spawn(async move { discover(adapter) });
        cx.spawn(async move |entity, cx| {
            let tools = check.await;
            let _ = entity.update(cx, |s, cx| {
                if generation == s.generation {
                    s.status = tools.map_or(Status::Missing, Status::Ready);
                    s.notify_waiters(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn can_auto_install(&self, go_tool: impl FnOnce() -> Option<PathBuf>) -> bool {
        !self.installed_before
            && match self.adapter {
                Adapter::Swift => false,
                Adapter::Go => go_tool().is_some(),
                _ => true,
            }
    }

    fn notify_waiters(&mut self, cx: &mut Context<Self>) {
        for waiter in self.waiting.drain(..) {
            if let Status::Ready(tools) = &self.status {
                let _ = waiter.try_send(tools.clone());
            }
        }
        cx.notify();
    }

    pub fn ready(&mut self, cx: &mut Context<Self>) -> Option<async_channel::Receiver<Tools>> {
        self.on_first_use(cx);
        let (send, receive) = async_channel::bounded(1);
        match &self.status {
            Status::Ready(tools) => {
                let _ = send.try_send(tools.clone());
            }
            Status::Checking | Status::Installing(_) => {
                self.waiting.retain(|waiter| !waiter.is_closed());
                self.waiting.push(send);
            }
            _ => return None,
        }
        Some(receive)
    }

    pub fn install(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.status,
            Status::Ready(_) | Status::Checking | Status::Installing(_)
        ) {
            return;
        }
        if self.adapter == Adapter::Swift {
            self.cleanup_error = clear_disabled(&self.root, self.adapter)
                .err()
                .map(|e| e.to_string());
            if self.cleanup_error.is_some() {
                cx.notify();
            } else {
                self.check_system(cx);
            }
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        self.status = Status::Checking;
        let adapter = self.adapter;
        self.cleanup_error = None;
        let root = self.root.clone();
        let fetch = self.fetch;
        let (tx, rx) = async_channel::unbounded();
        let work = cx.background_spawn(async move {
            packages::prepare(adapter, &root, fetch, |stage| {
                let _ = tx.try_send(stage);
            })
        });
        cx.spawn(async move |entity, cx| {
            while let Ok(stage) = rx.recv().await {
                let _ = entity.update(cx, |s, cx| {
                    if s.generation == generation {
                        s.status = Status::Installing(stage);
                        cx.notify();
                    }
                });
            }
            let result = work.await;
            let _ = entity.update(cx, |s, cx| {
                if s.generation != generation {
                    // An abandoned staging directory can contain an entire JVM.
                    cx.background_spawn(async move { drop(result) }).detach();
                    return;
                }
                s.status = match result.and_then(|stage| s.finish_install(stage, cx)) {
                    Ok(tools) => Status::Ready(tools),
                    Err(error) => Status::Failed(format!("{error:#}")),
                };
                s.notify_waiters(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_install(&mut self, stage: Prepared, cx: &mut Context<Self>) -> Result<Tools> {
        // An executable can disappear while the rest of the package is still there.
        // Only retire a previously installed package once its replacement is ready.
        if self.installed_before
            && matches!(stage, Prepared::Managed(_))
            && !self.adapter.executable(&self.root).is_file()
        {
            retire(&self.root, &self.adapter.destination(&self.root), cx)?;
        }
        let tools = publish(stage, &self.root, self.adapter)?;
        self.installed_before |= tools.managed;
        if self.adapter == Adapter::TypeScript {
            self.cleanup_error = retire_legacy(&self.root, cx).err().map(|e| e.to_string());
        }
        Ok(tools)
    }

    pub fn remove(&mut self, cx: &mut Context<Self>) {
        let mut remove = || -> Result<()> {
            fs::create_dir_all(&self.root)?;
            fs::write(marker(&self.root, self.adapter), [])?;
            self.generation += 1;
            if let Status::Ready(tools) = &self.status {
                tools.stop();
            }
            self.status = Status::Removed;
            self.waiting.clear();
            retire(&self.root, &self.adapter.destination(&self.root), cx)?;
            if self.adapter == Adapter::TypeScript {
                retire_legacy(&self.root, cx)?;
            }
            Ok(())
        };
        self.cleanup_error = remove().err().map(|e| e.to_string());
        cx.notify();
    }
}

fn installed_status(root: &Path, legacy: Option<&Path>, adapter: Adapter) -> Status {
    for dir in std::iter::once(root).chain(legacy) {
        if marker(dir, adapter).exists() {
            return Status::Removed;
        }
        let server = adapter.executable(dir);
        if server.is_file() {
            // Disabling an external server must leave the previous app's files intact.
            let managed = dir == root;
            return Status::Ready(Tools::at(
                adapter,
                server,
                adapter.version().into(),
                managed,
            ));
        }
    }
    Status::Available
}

fn marker(root: &Path, adapter: Adapter) -> PathBuf {
    root.join(format!("{}.disabled", adapter.id()))
}

// This record outlives both the versioned package and the reversible disabled flag.
fn install_record(root: &Path, adapter: Adapter) -> PathBuf {
    root.join(format!("{}.installed", adapter.id()))
}

fn install_history(root: &Path, legacy: Option<&Path>, adapter: Adapter) -> Result<bool> {
    let record = install_record(root, adapter);
    if record.try_exists()? {
        return Ok(true);
    }
    for dir in std::iter::once(root).chain(legacy) {
        if contains_install(dir, adapter)? {
            fs::create_dir_all(root)?;
            fs::write(record, [])?;
            return Ok(true);
        }
    }
    Ok(false)
}

fn contains_install(dir: &Path, adapter: Adapter) -> Result<bool> {
    if !dir.try_exists()? {
        return Ok(false);
    }
    if adapter == Adapter::TypeScript && legacy_typescript(dir).is_file() {
        return Ok(true);
    }
    let prefix = format!("{}-", adapter.id());
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry
            .file_name()
            .as_encoded_bytes()
            .starts_with(prefix.as_bytes())
            && entry.path().join(adapter.executable_path()).is_file()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn legacy_typescript(root: &Path) -> PathBuf {
    root.join("typescript/node_modules/@vtsls/language-server/package.json")
}

fn retire_legacy(root: &Path, cx: &mut Context<Installation>) -> Result<()> {
    if legacy_typescript(root).is_file() {
        retire(root, &root.join("typescript"), cx)?;
    }
    Ok(())
}

fn retire(root: &Path, path: &Path, cx: &mut Context<Installation>) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let trash = tempfile::tempdir_in(root)?;
    fs::rename(path, trash.path().join("removed"))?;
    cx.background_spawn(async move {
        drop(trash);
    })
    .detach();
    Ok(())
}

fn publish(stage: Prepared, root: &Path, adapter: Adapter) -> Result<Tools> {
    let tools = match stage {
        Prepared::System(tools) => tools,
        Prepared::Managed(stage) => {
            let binary = adapter.executable(root);
            if !binary.is_file() {
                fs::rename(adapter.destination(stage.path()), adapter.destination(root))?;
            }
            fs::write(install_record(root, adapter), [])?;
            Tools::at(adapter, binary, adapter.version().into(), true)
        }
    };
    clear_disabled(root, adapter)?;
    Ok(tools)
}

fn clear_disabled(root: &Path, adapter: Adapter) -> Result<()> {
    match fs::remove_file(marker(root, adapter)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    Ok(())
}
#[cfg(not(test))]
fn download(url: &str, archive: &Path) -> Result<()> {
    let result = Command::new("/usr/bin/curl")
        .args([
            "-q",
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-time",
            "300",
            "--output",
        ])
        .arg(archive)
        .arg(url)
        .output()
        .context("Start language server download")?;
    ensure!(
        result.status.success(),
        "Download failed: {}",
        String::from_utf8_lossy(&result.stderr).trim()
    );
    Ok(())
}

#[cfg(test)]
fn download(_: &str, _: &Path) -> Result<()> {
    anyhow::bail!("Offline test installer")
}

#[cfg(test)]
fn test_archive(_: &str, archive: &Path) -> Result<()> {
    let local = std::env::var_os("DIFFUSE_TEST_TSGO_ARCHIVE").context("No offline test package")?;
    fs::copy(local, archive)?;
    Ok(())
}

#[cfg(test)]
pub fn use_test_archive(data: &Path, cx: &mut App) -> Entity<Installation> {
    let server = Installation::shared(data, Adapter::TypeScript, cx);
    server.update(cx, |s, _| s.fetch = test_archive);
    server
}

#[cfg(test)]
pub fn test_install(data: &Path) -> Tools {
    let stage = packages::prepare(Adapter::TypeScript, data, test_archive, |_| {}).unwrap();
    publish(stage, data, Adapter::TypeScript).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn automatic_installs_are_shared_and_failed_attempts_are_not_recorded(
        cx: &mut gpui::TestAppContext,
    ) {
        let data = tempfile::tempdir().unwrap();
        let adapter = Adapter::Python;
        let waiters = cx.update(|cx| {
            [0, 1].map(|_| {
                Installation::shared(data.path(), adapter, cx)
                    .update(cx, |s, cx| s.ready(cx).unwrap())
            })
        });
        cx.run_until_parked();
        assert!(waiters.iter().all(|w| w.is_closed()));
        cx.update(|cx| {
            Installation::shared(data.path(), adapter, cx).update(cx, |s, cx| {
                assert!(matches!(s.status, Status::Failed(_)));
                assert!(s.claim_missing_notice());
                assert!(!s.claim_missing_notice());
                assert!(s.ready(cx).is_none());
                assert_eq!(s.generation, 1);
                assert!(!install_record(&s.root, adapter).exists());
            });
        });
    }

    #[gpui::test]
    fn successful_install_requires_manual_reinstall_after_package_loss(
        cx: &mut gpui::TestAppContext,
    ) {
        let data = tempfile::tempdir().unwrap();
        let root = data.path().join("language-servers");
        let adapter = Adapter::Python;
        fs::create_dir(&root).unwrap();
        let stage = tempfile::tempdir_in(&root).unwrap();
        fs::create_dir(adapter.destination(stage.path())).unwrap();
        fs::write(adapter.executable(stage.path()), "server").unwrap();
        let tools = publish(Prepared::Managed(stage), &root, adapter).unwrap();
        fs::remove_file(tools.server).unwrap();

        let server = cx.update(|cx| Installation::shared(data.path(), adapter, cx));
        cx.update(|cx| server.update(cx, |s, cx| s.on_first_use(cx)));
        cx.run_until_parked();
        cx.update(|cx| {
            server.update(cx, |s, cx| {
                assert!(s.installed_before);
                assert!(matches!(s.status, Status::Missing));
                s.fetch = |_, _| anyhow::bail!("manual retry");
                s.install(cx);
            });
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(
                matches!(&server.read(cx).status, Status::Failed(e) if e.contains("manual retry"))
            );
        });
    }

    #[test]
    fn earlier_versions_and_diffuse_installs_count_once_per_server() {
        let data = tempfile::tempdir().unwrap();
        let root = data.path().join("Ziff/language-servers");
        let legacy = data.path().join("Diffuse/language-servers");
        let old = root.join("kotlin-lsp-older/bin/intellij-server");
        let previous = Adapter::Rust.executable(&legacy);
        let ts = legacy_typescript(&legacy);
        for file in [&old, &previous, &ts] {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "previous server").unwrap();
        }
        for adapter in [Adapter::Kotlin, Adapter::Rust, Adapter::TypeScript] {
            assert!(install_history(&root, Some(&legacy), adapter).unwrap());
        }
        fs::remove_file(old).unwrap();
        assert!(install_history(&root, None, Adapter::Kotlin).unwrap());
        assert!(install_history(&root, None, Adapter::Rust).unwrap());
        assert!(!install_history(&root, Some(&legacy), Adapter::Go).unwrap());
        assert!(!install_record(&legacy, Adapter::Rust).exists());
    }

    #[gpui::test]
    fn first_go_build_requires_a_local_toolchain(cx: &mut gpui::TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        let server = cx.update(|cx| Installation::shared(data.path(), Adapter::Go, cx));
        cx.update(|cx| {
            server.update(cx, |s, cx| {
                assert!(s.can_auto_install(|| Some("go".into())));
                assert!(!s.can_auto_install(|| None));
                s.on_first_use(cx);
            });
        });
        cx.run_until_parked();
        cx.update(|cx| assert!(matches!(server.read(cx).status, Status::Missing)));
    }

    #[gpui::test]
    fn ziff_can_disable_a_diffuse_server_without_removing_it(cx: &mut gpui::TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("Ziff");
        let adapter = Adapter::TypeScript;
        let previous = temp.path().join("Diffuse/language-servers");
        let server = adapter.executable(&previous);
        fs::create_dir_all(server.parent().unwrap()).unwrap();
        fs::write(&server, b"previous server").unwrap();
        cx.update(|cx| {
            let install = Installation::shared(&data, adapter, cx);
            assert!(matches!(&install.read(cx).status, Status::Ready(t) if !t.managed));
            install.update(cx, |s, cx| s.remove(cx));
            cx.default_global::<Installations>().0.clear();
            let reloaded = Installation::shared(&data, adapter, cx);
            assert!(matches!(reloaded.read(cx).status, Status::Removed));
        });
        assert!(server.is_file());
        assert!(install_record(&data.join("language-servers"), adapter).exists());
        assert!(!marker(&previous, adapter).exists());
    }

    #[gpui::test]
    fn disabling_a_system_tool_is_local_to_its_language(cx: &mut gpui::TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        let server = data.path().join("ty");
        fs::write(&server, b"system tool").unwrap();
        cx.update(|cx| {
            Installation::shared(data.path(), Adapter::Python, cx).update(cx, |s, cx| {
                s.status = Status::Ready(Tools::at(
                    Adapter::Python,
                    server.clone(),
                    "system".into(),
                    false,
                ));
                s.remove(cx);
            });
            cx.default_global::<Installations>().0.clear();
            let python = Installation::shared(data.path(), Adapter::Python, cx);
            let rust = Installation::shared(data.path(), Adapter::Rust, cx);
            assert!(matches!(python.read(cx).status, Status::Removed));
            assert!(matches!(rust.read(cx).status, Status::Available));
        });
        assert_eq!(fs::read(server).unwrap(), b"system tool");
    }

    #[gpui::test]
    fn settings_retries_missing_swift_and_respects_disable(cx: &mut gpui::TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        let server = cx.update(|cx| Installation::shared(data.path(), Adapter::Swift, cx));
        cx.update(|cx| {
            server.update(cx, |s, cx| {
                s.on_settings_open(cx);
                s.on_settings_open(cx);
                assert!(matches!(s.status, Status::Checking));
                assert_eq!(s.generation, 1);
            })
        });
        cx.run_until_parked();
        let waiting = cx.update(|cx| {
            server.update(cx, |s, cx| {
                assert!(matches!(s.status, Status::Missing));
                assert!(!s.root.exists());
                s.discover = |adapter| {
                    Some(Tools::at(
                        adapter,
                        "sourcekit-lsp".into(),
                        "Swift".into(),
                        false,
                    ))
                };
                s.on_settings_open(cx);
                s.ready(cx).unwrap()
            })
        });
        cx.run_until_parked();
        assert!(!waiting.try_recv().unwrap().managed);
        cx.update(|cx| {
            server.update(cx, |s, cx| {
                assert!(matches!(s.status, Status::Ready(_)));
                s.on_settings_open(cx);
                assert_eq!(s.generation, 2);
                assert!(!s.root.exists());
                s.remove(cx);
                s.on_settings_open(cx);
                assert!(matches!(s.status, Status::Removed));
                assert!(s.ready(cx).is_none());
                assert!(marker(&s.root, s.adapter).exists());
                s.install(cx);
                assert!(matches!(s.status, Status::Checking));
            })
        });
        cx.run_until_parked();
        cx.update(|cx| {
            let s = server.read(cx);
            assert!(matches!(s.status, Status::Ready(_)));
            assert!(!marker(&s.root, s.adapter).exists());
            assert!(!install_record(&s.root, s.adapter).exists());
        });
    }

    #[gpui::test]
    fn first_use_keeps_swift_discovery_only(cx: &mut gpui::TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        let server = cx.update(|cx| Installation::shared(data.path(), Adapter::Swift, cx));
        let waiting = cx.update(|cx| server.update(cx, |s, cx| s.ready(cx).unwrap()));
        cx.run_until_parked();
        cx.update(|cx| {
            server.update(cx, |s, cx| {
                assert!(matches!(s.status, Status::Missing));
                assert!(waiting.is_closed() && s.ready(cx).is_none());
                assert!(!s.root.exists());
                assert!(s.claim_missing_notice());
            })
        });
        cx.update(|cx| {
            let other_window = Installation::shared(data.path(), Adapter::Swift, cx);
            assert!(!other_window.update(cx, |s, _| s.claim_missing_notice()));
            cx.default_global::<Installations>().0.clear();
            let relaunched = Installation::shared(data.path(), Adapter::Swift, cx);
            relaunched.update(cx, |s, _| {
                s.status = Status::Missing;
                assert!(s.claim_missing_notice());
            });
        });
    }

    #[gpui::test]
    fn removal_survives_pending_downloads_and_relaunch(cx: &mut gpui::TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        let installation =
            cx.update(|cx| Installation::shared(data.path(), Adapter::TypeScript, cx));
        cx.update(|cx| {
            assert_eq!(
                installation,
                Installation::shared(data.path(), Adapter::TypeScript, cx)
            );
            installation.update(cx, |s, cx| {
                s.fetch = |_, _| anyhow::bail!("offline");
                s.install(cx);
                s.on_first_use(cx);
                assert_eq!(s.generation, 1);
                assert!(s.ready(cx).is_some());
            });
        });
        cx.run_until_parked();
        cx.update(|cx| {
            installation.update(cx, |s, cx| {
                assert!(matches!(&s.status, Status::Failed(e) if e.contains("offline")));
                s.on_first_use(cx);
                assert_eq!(s.generation, 1);
                s.fetch = |_, archive| {
                    fs::write(archive, b"invalid archive")?;
                    Ok(())
                };
                s.install(cx);
            })
        });
        cx.run_until_parked();
        cx.update(|cx| {
            installation.update(cx, |s, cx| {
                assert!(matches!(&s.status, Status::Failed(e) if e.contains("checksum")));
                s.fetch = |_, _| anyhow::bail!("late reply");
                s.install(cx);
                let waiter = s.ready(cx).unwrap();
                s.remove(cx);
                assert!(waiter.is_closed());
            })
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(matches!(installation.read(cx).status, Status::Removed));
            cx.default_global::<Installations>().0.clear();
            Installation::shared(data.path(), Adapter::TypeScript, cx).update(cx, |s, cx| {
                s.on_first_use(cx);
                assert!(matches!(s.status, Status::Removed));
                assert_eq!(s.generation, 0);
            });
        });
    }

    #[gpui::test]
    #[ignore = "requires DIFFUSE_TEST_TSGO_ARCHIVE pointing at the pinned macOS package"]
    fn native_install_is_shared_removable_and_restorable(cx: &mut gpui::TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        let root = data.path().join("language-servers");
        let legacy = root.join("typescript/node_modules/@vtsls/language-server");
        fs::create_dir_all(&legacy).unwrap();
        fs::write(legacy.join("package.json"), "{}").unwrap();
        fs::write(root.join("other-server"), "keep").unwrap();
        let first = cx.update(|cx| use_test_archive(data.path(), cx));
        let waiters = cx.update(|cx| {
            let second = Installation::shared(data.path(), Adapter::TypeScript, cx);
            first.update(cx, |s, cx| s.install(cx));
            [first.clone(), second].map(|s| s.update(cx, |s, cx| s.ready(cx).unwrap()))
        });
        cx.run_until_parked();
        for wait in waiters {
            assert!(wait.try_recv().unwrap().server.is_file());
        }
        cx.update(|cx| {
            first.update(cx, |s, cx| {
                assert_eq!(s.generation, 1);
                assert!(!legacy.exists());
                s.remove(cx);
                assert!(install_record(&root, Adapter::TypeScript).exists());
                assert!(!Adapter::TypeScript.executable(&root).exists());
                assert!(root.join("other-server").is_file());
                s.on_first_use(cx);
                assert!(matches!(s.status, Status::Removed));
                s.install(cx);
            })
        });
        cx.run_until_parked();
        cx.update(|cx| {
            cx.default_global::<Installations>().0.clear();
            let restored = Installation::shared(data.path(), Adapter::TypeScript, cx);
            assert!(matches!(restored.read(cx).status, Status::Ready(_)));
        });
        // A partial package must wait for an explicit repair, even on a new launch.
        let binary = Adapter::TypeScript.executable(&root);
        fs::remove_file(&binary).unwrap();
        let missing = cx.update(|cx| {
            cx.default_global::<Installations>().0.clear();
            let server = use_test_archive(data.path(), cx);
            server.update(cx, |s, cx| s.on_first_use(cx));
            server
        });
        cx.run_until_parked();
        assert!(!binary.exists());
        cx.update(|cx| missing.update(cx, |s, cx| s.install(cx)));
        cx.run_until_parked();
        assert!(binary.is_file());
    }
}

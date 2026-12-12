//! The application owns one native server installation for all of its review windows.
use super::Tools;
use anyhow::{Context as _, Result, ensure};
use gpui::{App, AppContext, Context, Entity, Global};
use sha2::{Digest, Sha512};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;

pub const VERSION: &str = "7.0.2";

pub enum Status {
    Available,
    Installing(&'static str),
    Ready(Tools),
    Removed,
    Failed(String),
}

#[derive(Default)]
struct Installations(HashMap<PathBuf, Entity<Installation>>);
impl Global for Installations {}

pub struct Installation {
    root: PathBuf,
    pub status: Status,
    pub cleanup_error: Option<String>,
    generation: u64,
    waiting: Vec<async_channel::Sender<Tools>>,
}

impl Installation {
    pub fn shared(data: &Path, cx: &mut App) -> Entity<Self> {
        if let Some(existing) = cx.default_global::<Installations>().0.get(data) {
            return existing.clone();
        }
        let root = data.join("language-servers");
        let server = executable(&root);
        let status = if marker(&root).exists() {
            Status::Removed
        } else if server.is_file() {
            Status::Ready(Tools::new(server))
        } else {
            Status::Available
        };
        let new = cx.new(|_| Self {
            root,
            status,
            cleanup_error: None,
            generation: 0,
            waiting: Vec::new(),
        });
        cx.default_global::<Installations>()
            .0
            .insert(data.to_owned(), new.clone());
        new
    }

    pub fn on_first_use(&mut self, cx: &mut Context<Self>) {
        if matches!(self.status, Status::Available) {
            self.install(cx);
        }
    }

    pub fn ready(&mut self, cx: &mut Context<Self>) -> Option<async_channel::Receiver<Tools>> {
        self.on_first_use(cx);
        let (send, receive) = async_channel::bounded(1);
        match &self.status {
            Status::Ready(tools) => {
                let _ = send.try_send(tools.clone());
            }
            Status::Installing(_) => {
                self.waiting.retain(|waiter| !waiter.is_closed());
                self.waiting.push(send);
            }
            _ => return None,
        }
        Some(receive)
    }

    pub fn install(&mut self, cx: &mut Context<Self>) {
        self.install_from(download, cx);
    }

    fn install_from(
        &mut self,
        fetch: impl FnOnce(&str, &Path) -> Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.status, Status::Ready(_) | Status::Installing(_)) {
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        self.status = Status::Installing("Downloading");
        self.cleanup_error = None;
        let root = self.root.clone();
        let (tx, rx) = async_channel::unbounded();
        let work = cx.background_spawn(async move {
            prepare(&root, fetch, |stage| {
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
                    return;
                }
                s.status = match result.and_then(|stage| publish(stage, &s.root)) {
                    Ok(tools) => {
                        s.cleanup_error = retire_legacy(&s.root, cx).err().map(|e| e.to_string());
                        Status::Ready(tools)
                    }
                    Err(error) => Status::Failed(format!("{error:#}")),
                };
                for waiter in s.waiting.drain(..) {
                    if let Status::Ready(tools) = &s.status {
                        let _ = waiter.try_send(tools.clone());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn remove(&mut self, cx: &mut Context<Self>) {
        let mut remove = || -> Result<()> {
            fs::create_dir_all(&self.root)?;
            fs::write(marker(&self.root), [])?;
            self.generation += 1;
            if let Status::Ready(tools) = &self.status {
                tools.stop();
            }
            self.status = Status::Removed;
            self.waiting.clear();
            retire(&self.root, &destination(&self.root), cx)?;
            retire_legacy(&self.root, cx)
        };
        self.cleanup_error = remove().err().map(|e| e.to_string());
        cx.notify();
    }
}

fn marker(root: &Path) -> PathBuf {
    root.join("tsgo.disabled")
}
fn destination(root: &Path) -> PathBuf {
    root.join(format!("tsgo-{VERSION}"))
}
fn executable(root: &Path) -> PathBuf {
    destination(root).join("lib/tsc")
}

fn retire_legacy(root: &Path, cx: &mut Context<Installation>) -> Result<()> {
    let old = root.join("typescript");
    if old
        .join("node_modules/@vtsls/language-server/package.json")
        .is_file()
    {
        retire(root, &old, cx)?;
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

fn publish(stage: TempDir, root: &Path) -> Result<Tools> {
    let binary = executable(root);
    if !binary.is_file() {
        fs::rename(stage.path().join("package"), destination(root))?;
    }
    match fs::remove_file(marker(root)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    Ok(Tools::new(binary))
}

fn package(arch: &str) -> Result<(&'static str, &'static str)> {
    match arch {
        "aarch64" => Ok((
            "arm64",
            "828c336abf4cc12fda456a7a7f76b8294ab34630198ceb2618d08ce8b713817ba6f9d05f82c05530df8082f38209b82e5f289c93a2c986906ccf131e6c9f2cc8",
        )),
        "x86_64" => Ok((
            "x64",
            "499f716489ea02936534673db345b5552b24b5848e7bd705a8d388aa63751acf129a48ca65816dd35ec6e15c0fc404889ce0ee01d6d35bbb1788551ff3ddd180",
        )),
        _ => anyhow::bail!("Unsupported macOS architecture {arch}"),
    }
}

fn prepare(
    root: &Path,
    fetch: impl FnOnce(&str, &Path) -> Result<()>,
    progress: impl Fn(&'static str),
) -> Result<TempDir> {
    let (arch, expected) = package(std::env::consts::ARCH)?;
    fs::create_dir_all(root)?;
    let stage = tempfile::tempdir_in(root)?;
    let archive = stage.path().join("server.tgz");
    let package = format!("typescript-darwin-{arch}");
    fetch(
        &format!("https://registry.npmjs.org/@typescript/{package}/-/{package}-{VERSION}.tgz"),
        &archive,
    )?;
    progress("Verifying");
    let mut hash = Sha512::new();
    std::io::copy(&mut fs::File::open(&archive)?, &mut hash)?;
    ensure!(
        format!("{:x}", hash.finalize()) == expected,
        "TypeScript package checksum mismatch"
    );
    progress("Installing");
    let unpack = Command::new("/usr/bin/tar")
        .arg("-xzf")
        .arg(&archive)
        .arg("-C")
        .arg(stage.path())
        .output()?;
    ensure!(unpack.status.success(), "Could not unpack TypeScript");
    let version = Command::new(stage.path().join("package/lib/tsc"))
        .arg("--version")
        .output()?;
    ensure!(
        version.status.success()
            && String::from_utf8_lossy(&version.stdout)
                .split_whitespace()
                .last()
                == Some(VERSION),
        "Unexpected native TypeScript version"
    );
    Ok(stage)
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
            "120",
            "--output",
        ])
        .arg(archive)
        .arg(url)
        .output()
        .context("Start TypeScript download")?;
    ensure!(
        result.status.success(),
        "Download failed: {}",
        String::from_utf8_lossy(&result.stderr).trim()
    );
    Ok(())
}

#[cfg(test)]
fn download(_: &str, archive: &Path) -> Result<()> {
    let local = std::env::var_os("DIFFUSE_TEST_TSGO_ARCHIVE").context("No offline test package")?;
    fs::copy(local, archive)?;
    Ok(())
}

#[cfg(test)]
pub fn test_install(data: &Path) -> Tools {
    let stage = prepare(data, download, |_| {}).unwrap();
    publish(stage, data).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn removal_survives_pending_downloads_and_relaunch(cx: &mut gpui::TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        let installation = cx.update(|cx| Installation::shared(data.path(), cx));
        cx.update(|cx| {
            assert_eq!(installation, Installation::shared(data.path(), cx));
            installation.update(cx, |s, cx| {
                s.install_from(|_, _| anyhow::bail!("offline"), cx);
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
                s.install_from(
                    |_, archive| {
                        fs::write(archive, b"invalid archive")?;
                        Ok(())
                    },
                    cx,
                );
            })
        });
        cx.run_until_parked();
        cx.update(|cx| {
            installation.update(cx, |s, cx| {
                assert!(matches!(&s.status, Status::Failed(e) if e.contains("checksum")));
                s.install_from(|_, _| anyhow::bail!("late reply"), cx);
                let waiter = s.ready(cx).unwrap();
                s.remove(cx);
                assert!(waiter.is_closed());
            })
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(matches!(installation.read(cx).status, Status::Removed));
            cx.default_global::<Installations>().0.clear();
            Installation::shared(data.path(), cx).update(cx, |s, cx| {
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
        let first = cx.update(|cx| Installation::shared(data.path(), cx));
        let waiters = cx.update(|cx| {
            let second = Installation::shared(data.path(), cx);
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
                assert!(!executable(&root).exists());
                assert!(root.join("other-server").is_file());
                s.on_first_use(cx);
                assert!(matches!(s.status, Status::Removed));
                s.install(cx);
            })
        });
        cx.run_until_parked();
        cx.update(|cx| {
            cx.default_global::<Installations>().0.clear();
            let restored = Installation::shared(data.path(), cx);
            assert!(matches!(restored.read(cx).status, Status::Ready(_)));
        });
    }
}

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
    Installing(&'static str),
    Ready(Tools),
    Removed,
    Failed(String),
}

#[derive(Default)]
struct Installations(HashMap<(PathBuf, Adapter), Entity<Installation>>);
impl Global for Installations {}

pub struct Installation {
    root: PathBuf,
    pub adapter: Adapter,
    pub status: Status,
    pub cleanup_error: Option<String>,
    generation: u64,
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
        let server = adapter.executable(&root);
        let status = if marker(&root, adapter).exists() {
            Status::Removed
        } else if server.is_file() {
            Status::Ready(Tools::at(adapter, server, adapter.version().into(), true))
        } else {
            Status::Available
        };
        let new = cx.new(|_| Self {
            root,
            adapter,
            status,
            cleanup_error: None,
            generation: 0,
            waiting: Vec::new(),
        });
        cx.default_global::<Installations>()
            .0
            .insert((data.to_owned(), adapter), new.clone());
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
        self.status = Status::Installing("Checking");
        let adapter = self.adapter;
        self.cleanup_error = None;
        let root = self.root.clone();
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
                s.status = match result.and_then(|stage| publish(stage, &s.root, adapter)) {
                    Ok(tools) => {
                        if adapter == Adapter::TypeScript {
                            s.cleanup_error =
                                retire_legacy(&s.root, cx).err().map(|e| e.to_string());
                        }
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

fn marker(root: &Path, adapter: Adapter) -> PathBuf {
    root.join(format!("{}.disabled", adapter.id()))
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

fn publish(stage: Prepared, root: &Path, adapter: Adapter) -> Result<Tools> {
    let tools = match stage {
        Prepared::System(tools) => tools,
        Prepared::Managed(stage) => {
            let binary = adapter.executable(root);
            if !binary.is_file() {
                fs::rename(adapter.destination(stage.path()), adapter.destination(root))?;
            }
            Tools::at(adapter, binary, adapter.version().into(), true)
        }
    };
    match fs::remove_file(marker(root, adapter)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    Ok(tools)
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
fn download(_: &str, archive: &Path) -> Result<()> {
    let local = std::env::var_os("DIFFUSE_TEST_TSGO_ARCHIVE").context("No offline test package")?;
    fs::copy(local, archive)?;
    Ok(())
}

#[cfg(test)]
pub fn test_install(data: &Path) -> Tools {
    let stage = packages::prepare(Adapter::TypeScript, data, download, |_| {}).unwrap();
    publish(stage, data, Adapter::TypeScript).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let first = cx.update(|cx| Installation::shared(data.path(), Adapter::TypeScript, cx));
        let waiters = cx.update(|cx| {
            let second = Installation::shared(data.path(), Adapter::TypeScript, cx);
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
    }
}

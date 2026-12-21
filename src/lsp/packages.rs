//! Pinned native packages. System tools are never installed into or removed from PATH.
use super::{LanguageAdapter as Adapter, Tools};
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256, Sha512};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::TempDir;

pub const TYPESCRIPT: &str = "7.0.2";
impl Adapter {
    pub fn version(self) -> &'static str {
        match self {
            Self::TypeScript => TYPESCRIPT,
            Self::Python => "1.4.0",
            Self::Go => "v0.24.0",
            Self::Rust => "2026-12-07",
            Self::Kotlin => "271.3588.0",
            Self::Swift => "Xcode",
        }
    }
    pub fn destination(self, root: &Path) -> PathBuf {
        root.join(format!("{}-{}", self.id(), self.version()))
    }
    pub fn executable(self, root: &Path) -> PathBuf {
        self.destination(root).join(self.executable_path())
    }
    pub(super) fn executable_path(self) -> &'static str {
        match self {
            Self::TypeScript => "lib/tsc",
            Self::Kotlin => "bin/intellij-server",
            _ => self.id(),
        }
    }
    fn package(self, arch: &str) -> Result<(String, &'static str)> {
        ensure!(
            matches!(arch, "aarch64" | "x86_64"),
            "Unsupported macOS architecture {arch}"
        );
        let arm = arch == "aarch64";
        let version = self.version();
        Ok(match self {
            Self::TypeScript => {
                let name = if arm {
                    "typescript-darwin-arm64"
                } else {
                    "typescript-darwin-x64"
                };
                (
                    format!("https://registry.npmjs.org/@typescript/{name}/-/{name}-{version}.tgz"),
                    if arm {
                        "828c336abf4cc12fda456a7a7f76b8294ab34630198ceb2618d08ce8b713817ba6f9d05f82c05530df8082f38209b82e5f289c93a2c986906ccf131e6c9f2cc8"
                    } else {
                        "499f716489ea02936534673db345b5552b24b5848e7bd705a8d388aa63751acf129a48ca65816dd35ec6e15c0fc404889ce0ee01d6d35bbb1788551ff3ddd180"
                    },
                )
            }
            Self::Rust => (
                format!(
                    "https://github.com/rust-lang/rust-analyzer/releases/download/{version}/rust-analyzer-{arch}-apple-darwin.gz"
                ),
                if arm {
                    "47d30cff7d3437433e55f182fa60f44a5a71ae7133c177617140a59202adf2ae"
                } else {
                    "18a5a622ff6f14b01660d82636b5ea8fd65347099c0dddd10cf6876589c043da"
                },
            ),
            Self::Python => (
                format!(
                    "https://github.com/astral-sh/ty/releases/download/{version}/ty-{arch}-apple-darwin.tar.gz"
                ),
                if arm {
                    "da95ca55f223889a881a1626369d627649fb89295bef5e9116ee866011f7e316"
                } else {
                    "39d5c84b3e09f443fa3af7b2a5440d53169c40e13252fdbfd8fe8920031aad6b"
                },
            ),
            Self::Kotlin => {
                let suffix = if arm { "-aarch64" } else { "" };
                (
                    format!(
                        "https://download.jetbrains.com/language-server/kotlin-server/{version}/kotlin-server-{version}{suffix}.sit"
                    ),
                    if arm {
                        "db72f02b4a70936133d66ffbe7540bbed1da3740ab4822dc6684edd04e51b296"
                    } else {
                        "75685e727b7bb0adcc9d17d9a955d108e4bf6e6c19a6ec838d97315da50cb85a"
                    },
                )
            }
            _ => bail!("{} requires its local toolchain", self.name()),
        })
    }
}

pub fn tool_path() -> Vec<PathBuf> {
    let mut dirs: Vec<_> = [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/local/go/bin",
        "/opt/homebrew/opt/rustup/bin",
        "/usr/bin",
        "/bin",
        "/usr/sbin",
        "/sbin",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect();
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        dirs.extend([".cargo/bin", "go/bin", ".local/bin"].map(|s| home.join(s)));
    }
    dirs
}
fn find(name: &str) -> Option<PathBuf> {
    tool_path()
        .into_iter()
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}
pub(super) fn go_tool() -> Option<PathBuf> {
    if cfg!(test) { None } else { find("go") }
}
fn output(program: &Path, args: &[&str]) -> Option<String> {
    let result = Command::new(program)
        .args(args)
        .current_dir("/")
        .stdin(Stdio::null())
        .env("RUSTUP_AUTO_INSTALL", "0")
        .env("GOTOOLCHAIN", "local")
        .output()
        .ok()?;
    result
        .status
        .success()
        .then(|| String::from_utf8_lossy(&result.stdout).trim().to_owned())
}
pub(super) fn discover(adapter: Adapter) -> Option<Tools> {
    let (path, version) = match adapter {
        Adapter::Swift => {
            let xcrun = Path::new("/usr/bin/xcrun");
            let path = output(xcrun, &["--find", "sourcekit-lsp"])
                .map(PathBuf::from)
                .or_else(|| find(adapter.id()))?;
            let version = output(xcrun, &["swift", "--version"])
                .and_then(|s| s.lines().next().map(str::to_owned))
                .unwrap_or("Swift toolchain".into());
            (path, version)
        }
        Adapter::Kotlin => {
            let path = find(adapter.id())?;
            (path, "Kotlin LSP".into())
        }
        _ => {
            let path = find(adapter.id())?;
            let args: &[&str] = if adapter == Adapter::Go {
                &["version"]
            } else {
                &["--version"]
            };
            let version = output(&path, args)?;
            let version = version.lines().next()?.to_owned();
            (path, version)
        }
    };
    Some(Tools::at(adapter, path, version, false))
}

pub enum Prepared {
    System(Tools),
    Managed(TempDir),
}
pub fn prepare(
    adapter: Adapter,
    root: &Path,
    fetch: impl FnOnce(&str, &Path) -> Result<()>,
    progress: impl Fn(&'static str),
) -> Result<Prepared> {
    if !cfg!(test)
        && let Some(tools) = discover(adapter)
    {
        return Ok(Prepared::System(tools));
    }
    if adapter == Adapter::Swift {
        bail!("Install Xcode or a Swift toolchain with SourceKit-LSP, then retry.")
    }
    fs::create_dir_all(root)?;
    let stage = tempfile::tempdir_in(root)?;
    let dir = adapter.destination(stage.path());
    fs::create_dir(&dir)?;
    if adapter == Adapter::Go {
        let go = go_tool().context("Install Go to use gopls, then retry.")?;
        progress("Compiling");
        let result = Command::new(go)
            .current_dir(stage.path())
            .env("GOBIN", &dir)
            .env("GOWORK", "off")
            .env("GOENV", "off")
            .env("GOTOOLCHAIN", "local")
            .env("GOFLAGS", "")
            .env("GOSUMDB", "sum.golang.org")
            .env("GONOSUMDB", "")
            .env("GOPRIVATE", "")
            .args([
                "install",
                &format!("golang.org/x/tools/gopls@{}", adapter.version()),
            ])
            .output()?;
        ensure!(
            result.status.success(),
            "gopls install failed. Check Go and network connectivity. {}",
            String::from_utf8_lossy(&result.stderr)
                .chars()
                .take(240)
                .collect::<String>()
        );
    } else {
        let (url, digest) = adapter.package(std::env::consts::ARCH)?;
        let archive = stage.path().join("server.gz");
        progress("Downloading");
        fetch(&url, &archive)?;
        progress("Verifying");
        let actual = if adapter == Adapter::TypeScript {
            let mut hash = Sha512::new();
            std::io::copy(&mut fs::File::open(&archive)?, &mut hash)?;
            format!("{:x}", hash.finalize())
        } else {
            let mut hash = Sha256::new();
            std::io::copy(&mut fs::File::open(&archive)?, &mut hash)?;
            format!("{:x}", hash.finalize())
        };
        ensure!(
            actual == digest,
            "{} package checksum mismatch",
            adapter.name()
        );
        progress("Installing");
        let result = if adapter == Adapter::Rust {
            Command::new("/usr/bin/gzip")
                .arg("-dc")
                .arg(&archive)
                .stdout(fs::File::create(dir.join(adapter.id()))?)
                .status()?
        } else {
            Command::new("/usr/bin/tar")
                .arg("-xf")
                .arg(&archive)
                .arg("-C")
                .arg(&dir)
                .arg("--strip-components=1")
                .status()?
        };
        ensure!(result.success(), "Unable to extract {}", adapter.id());
        fs::remove_file(archive)?;
    }
    let binary = adapter.executable(stage.path());
    ensure!(
        binary.is_file(),
        "{} executable missing from package",
        adapter.id()
    );
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o755))?;
    if adapter != Adapter::Kotlin {
        let args: &[&str] = if adapter == Adapter::Go {
            &["version"]
        } else {
            &["--version"]
        };
        let version = output(&binary, args).context("Language server version check failed")?;
        ensure!(
            adapter == Adapter::Rust || version.contains(adapter.version()),
            "Unexpected version of {}",
            adapter.id()
        );
    }
    Ok(Prepared::Managed(stage))
}

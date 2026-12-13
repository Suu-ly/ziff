use serde_json::{Value, json};
use std::{path::Path, process::Command};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LanguageAdapter {
    TypeScript,
    Go,
    Rust,
    Swift,
    Python,
    Kotlin,
}

impl LanguageAdapter {
    pub const ALL: [Self; 6] = [
        Self::TypeScript,
        Self::Go,
        Self::Rust,
        Self::Swift,
        Self::Python,
        Self::Kotlin,
    ];

    pub fn detect(path: &Path) -> Option<(Self, &'static str)> {
        let ext = path.extension()?.to_str()?;
        let lowercase;
        let key = if ext.bytes().any(|b| b.is_ascii_uppercase()) {
            lowercase = ext.to_ascii_lowercase();
            lowercase.as_str()
        } else {
            ext
        };
        Some(match key {
            "ts" | "mts" | "cts" => (Self::TypeScript, "typescript"),
            "tsx" => (Self::TypeScript, "typescriptreact"),
            "js" | "mjs" | "cjs" => (Self::TypeScript, "javascript"),
            "jsx" => (Self::TypeScript, "javascriptreact"),
            "go" => (Self::Go, "go"),
            "rs" => (Self::Rust, "rust"),
            "swift" => {
                // Use the same source policy for first-use installation and export.
                let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
                if name == "package.swift" || name.starts_with("package@swift-") {
                    return None;
                }
                (Self::Swift, "swift")
            }
            "py" | "pyi" => (Self::Python, "python"),
            "kt" => (Self::Kotlin, "kotlin"),
            "kts" => {
                let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
                if name.ends_with(".gradle.kts") || name.ends_with(".main.kts") {
                    return None;
                }
                (Self::Kotlin, "kotlin")
            }
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::TypeScript => "TypeScript / JavaScript",
            Self::Go => "Go",
            Self::Rust => "Rust",
            Self::Swift => "Swift",
            Self::Python => "Python",
            Self::Kotlin => "Kotlin",
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::TypeScript => "tsgo",
            Self::Go => "gopls",
            Self::Rust => "rust-analyzer",
            Self::Swift => "sourcekit-lsp",
            Self::Python => "ty",
            Self::Kotlin => "kotlin-lsp",
        }
    }
    pub fn markers(self) -> &'static [&'static str] {
        match self {
            Self::TypeScript => &["tsconfig.json", "jsconfig.json", "package.json"],
            Self::Go => &["go.mod", "go.work"],
            Self::Rust => &["Cargo.toml"],
            Self::Swift => &["Package.swift"],
            Self::Python => &[
                "pyproject.toml",
                "ty.toml",
                "setup.cfg",
                "setup.py",
                "pyrightconfig.json",
            ],
            Self::Kotlin => &[
                "build.gradle.kts",
                "settings.gradle.kts",
                "build.gradle",
                "settings.gradle",
                "pom.xml",
            ],
        }
    }

    pub fn configure(self, cmd: &mut Command) -> anyhow::Result<()> {
        cmd.env("PATH", std::env::join_paths(super::packages::tool_path())?)
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_PATH")
            .env_remove("PYTHONPATH")
            .env_remove("VIRTUAL_ENV")
            .env_remove("JAVA_TOOL_OPTIONS")
            .env_remove("JDK_JAVA_OPTIONS")
            .env_remove("_JAVA_OPTIONS");
        match self {
            Self::TypeScript => {
                cmd.args(["--lsp", "--stdio"]);
            }
            Self::Go => {
                cmd.arg("serve")
                    .env("GOTOOLCHAIN", "local")
                    .env("GOPROXY", "off")
                    .env("GOWORK", "off")
                    .env("GOFLAGS", "-mod=readonly")
                    .env("GOENV", "off")
                    .env("GOPACKAGESDRIVER", "off")
                    .env("CGO_ENABLED", "0")
                    .env("GOVCS", "*:off");
            }
            Self::Rust => {
                cmd.env("CARGO_NET_OFFLINE", "true")
                    .env("RUSTUP_AUTO_INSTALL", "0");
            }
            Self::Python => {
                cmd.arg("server")
                    .env("TY_UV", "off")
                    .env("PYTHONNOUSERSITE", "1");
            }
            Self::Kotlin => {
                cmd.arg("--stdio");
            }
            Self::Swift => {}
        }
        Ok(())
    }
    pub fn settings(self) -> Value {
        match self {
            Self::Go => {
                json!({"expandWorkspaceToModule":false,"diagnosticsTrigger":"Save","staticcheck":false,"semanticTokens":false})
            }
            Self::Rust => {
                json!({"cargo":{"buildScripts":{"enable":false},"autoreload":false},"procMacro":{"enable":false},"checkOnSave":false,"diagnostics":{"enable":false},"rustup":{"autoInstall":false}})
            }
            Self::Swift => json!({"backgroundIndexing":false}),
            Self::Python => json!({"diagnosticMode":"off"}),
            _ => json!({}),
        }
    }
}

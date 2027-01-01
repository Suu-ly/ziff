//! One catalog for the installed CLI, machine-readable discovery and viewer dispatch.
mod cli;
mod discovery;
mod ipc;
mod schema;

use crate::integration::{Position, ReviewProvider};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf, sync::mpsc};

pub(super) use cli::run_cli;
pub(super) use ipc::listen;
pub type Arguments = BTreeMap<String, String>;
pub(crate) const EXPLICIT_LATEST: &str = ":latest";

#[derive(Clone, Copy, Serialize)]
pub struct Input {
    pub name: &'static str,
    pub required: bool,
    pub format: &'static str,
}

impl Input {
    pub const fn required(name: &'static str, format: &'static str) -> Self {
        Self {
            name,
            format,
            required: true,
        }
    }
    pub const fn optional(name: &'static str, format: &'static str) -> Self {
        Self {
            name,
            format,
            required: false,
        }
    }
}

#[derive(Clone, Copy, Serialize)]
pub struct Action {
    pub name: &'static str,
    pub description: &'static str,
    pub inputs: &'static [Input],
    pub result: &'static str,
    #[serde(skip)]
    pub parse: fn(&Arguments) -> Result<Intent>,
}

/// Extensions can map their own commands to viewer operations. Parsing runs
/// before any UI state is touched and must have no side effects.
pub enum Intent {
    Resume,
    Status,
    Compare {
        direct: bool,
        source: String,
        target: String,
        source_rev: Option<String>,
        target_rev: Option<String>,
    },
    GroupList {
        review: String,
        cursor: Option<String>,
    },
    GroupApply {
        review: String,
        version: u64,
        plan: crate::groups::GroupPlan,
    },
    AddNote {
        review: String,
        position: Position,
        message: String,
    },
    OpenReview {
        link: String,
        selection: Option<String>,
    },
}

const OPEN_REVIEW_RESULT: &str = "review or choices";

impl Action {
    pub const fn open_review(name: &'static str, description: &'static str) -> Self {
        const INPUTS: &[Input] = &[
            Input::required("url", "review link"),
            Input::optional("select", "choice ID returned for this link"),
        ];
        Self {
            name,
            description,
            inputs: INPUTS,
            result: OPEN_REVIEW_RESULT,
            parse: |args| {
                Ok(Intent::OpenReview {
                    link: args["url"].clone(),
                    selection: args.get("select").cloned(),
                })
            },
        }
    }
    fn validate(&self, args: &Arguments) -> Result<Intent> {
        for key in args.keys() {
            ensure!(
                self.inputs.iter().any(|i| i.name == key),
                "Unknown option --{key} for {}",
                self.name
            );
        }
        for input in self.inputs {
            if input.required || args.contains_key(input.name) {
                ensure!(
                    args.get(input.name).is_some_and(|s| !s.trim().is_empty()),
                    "Expected --{}",
                    input.name
                );
            }
        }
        (self.parse)(args)
    }
}

const VERSION: u8 = 1;
#[derive(Clone, Copy)]
struct Command {
    spec: Action,
    guide: Option<discovery::Guide>,
}

impl Command {
    fn starts_viewer(&self) -> bool {
        self.guide.is_none_or(|guide| guide.starts_viewer)
    }
}

impl Action {
    const fn documented(self, guide: discovery::Guide) -> Command {
        Command {
            spec: self,
            guide: Some(guide),
        }
    }
}

const CORE: &[Command] = &[
    Action {
        name: "compare",
        description: "Resume the checkout workspace or open an explicit comparison",
        inputs: &[
            Input::optional("source", "branch or revision, defaults to HEAD"),
            Input::optional(
                "target",
                "branch or revision, defaults to the default branch",
            ),
            Input::optional(
                "mode",
                "auto (default) or direct to pin the target snapshot",
            ),
            Input::optional("source-rev", "latest, worktree or a commit"),
            Input::optional("target-rev", "latest, worktree or a commit"),
        ],
        result: "review",
        parse: cli::comparison,
    }
    .documented(discovery::COMPARE),
    Action {
        name: "status",
        description: "Inspect the current review and its ID",
        inputs: &[],
        result: "review",
        parse: |_| Ok(Intent::Status),
    }
    .documented(discovery::STATUS),
    Action {
        name: "group list",
        description: "List all changed files and their review groups, including filtered files",
        inputs: &[
            Input::required("review", "review ID from compare or status"),
            Input::optional("cursor", "next_cursor from the previous page"),
        ],
        result: "groups, files with group_id (null for Unassigned), version, next_cursor",
        parse: |args| {
            Ok(Intent::GroupList {
                review: args["review"].clone(),
                cursor: args.get("cursor").cloned(),
            })
        },
    }
    .documented(discovery::LIST),
    Action {
        name: "group apply",
        description: "Create groups and move only listed files in one saved update",
        inputs: &[
            Input::required("review", "review ID from compare or status"),
            Input::required("if-version", "version from group list"),
            Input::required("plan", "JSON group plan or - for stdin"),
        ],
        result: "saved with review, version, group_count and assigned_count",
        parse: |args| {
            Ok(Intent::GroupApply {
                review: args["review"].clone(),
                version: args["if-version"]
                    .parse()
                    .context("Expected numeric --if-version from group list")?,
                plan: serde_json::from_str(&args["plan"]).context("Expected a JSON group plan")?,
            })
        },
    }
    .documented(discovery::APPLY),
    Action {
        name: "note add",
        description: "Save a local note in the specified review",
        inputs: &[
            Input::required("review", "review ID"),
            Input::required("file", "repository-relative path on the selected side"),
            Input::required("side", "base or source"),
            Input::required("lines", "one-based line or inclusive start-end"),
            Input::optional("columns", "one-based UTF-16 start-end, end exclusive"),
            Input::required("message", "note text"),
        ],
        result: "saved",
        parse: cli::note,
    }
    .documented(discovery::NOTE),
];

pub(super) struct Registry {
    actions: BTreeMap<String, Command>,
    profile: &'static str,
    cli_version: &'static str,
}

impl Registry {
    pub(super) fn new(provider: Option<&dyn ReviewProvider>) -> Self {
        let mut actions: BTreeMap<_, _> =
            CORE.iter().map(|a| (a.spec.name.to_owned(), *a)).collect();
        if let Some(provider) = provider {
            for a in provider.agent_actions() {
                let name = format!("{} {}", provider.id(), a.name);
                let command = Command {
                    spec: *a,
                    guide: (a.result == OPEN_REVIEW_RESULT).then_some(discovery::OPEN_REVIEW),
                };
                assert!(
                    actions.insert(name.clone(), command).is_none(),
                    "Duplicate action {name}"
                );
            }
        }
        Self {
            actions,
            profile: provider.map_or("standard", ReviewProvider::id),
            cli_version: provider
                .map_or(env!("CARGO_PKG_VERSION"), ReviewProvider::edition_version),
        }
    }
    fn resolve(&self, request: &Invocation) -> Result<Intent> {
        ensure!(
            request.version == VERSION && request.profile == self.profile,
            "Incompatible Ziff version or edition"
        );
        self.actions
            .get(&request.action)
            .ok_or_else(|| anyhow::anyhow!("Unknown action {}", request.action))?
            .spec
            .validate(&request.args)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Invocation {
    version: u8,
    profile: String,
    directory: PathBuf,
    action: String,
    args: Arguments,
}

pub(crate) struct Request {
    pub directory: PathBuf,
    pub intent: Intent,
    pub reply: mpsc::Sender<Value>,
}

pub(crate) fn error(code: &str, message: impl std::fmt::Display) -> Value {
    json!({"error":{"code":code,"message":message.to_string()}})
}

//! One catalog for the installed CLI, machine-readable discovery and viewer dispatch.
mod cli;
mod ipc;

use crate::integration::{Position, ReviewProvider};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf, sync::mpsc};

pub(super) use cli::run_cli;
pub(super) use ipc::listen;
pub type Arguments = BTreeMap<String, String>;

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
            result: "review or choices",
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
const CORE: &[Action] = &[
    Action {
        name: "compare",
        description: "Open a branch or revision comparison",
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
    },
    Action {
        name: "status",
        description: "Inspect the current review and its ID",
        inputs: &[],
        result: "review",
        parse: |_| Ok(Intent::Status),
    },
    Action {
        name: "group list",
        description: "List all changed files and their review groups, including filtered files",
        inputs: &[
            Input::required("review", "review ID from status"),
            Input::optional("cursor", "next_cursor from the previous page"),
        ],
        result: "groups, files with group_id (null for Unassigned), version, next_cursor",
        parse: |args| {
            Ok(Intent::GroupList {
                review: args["review"].clone(),
                cursor: args.get("cursor").cloned(),
            })
        },
    },
    Action {
        name: "group apply",
        description: "Create groups and move only listed files in one saved update",
        inputs: &[
            Input::required("review", "review ID from status"),
            Input::required("if-version", "version from group list"),
            Input::required(
                "plan",
                r#"JSON or - for stdin. Example {"groups":[{"name":"API","files":["src/api.ts"]},{"id":1,"files":[2]}]}. Use name for new groups, id for existing groups, and paths or file IDs from group list."#,
            ),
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
    },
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
    },
];

pub(super) struct Registry {
    actions: BTreeMap<String, Action>,
    profile: &'static str,
}

impl Registry {
    pub(super) fn new(provider: Option<&dyn ReviewProvider>) -> Self {
        let mut actions: BTreeMap<_, _> = CORE.iter().map(|a| (a.name.to_owned(), *a)).collect();
        if let Some(provider) = provider {
            for a in provider.agent_actions() {
                let name = format!("{} {}", provider.id(), a.name);
                assert!(
                    actions.insert(name.clone(), *a).is_none(),
                    "Duplicate action {name}"
                );
            }
        }
        Self {
            actions,
            profile: provider.map_or("standard", ReviewProvider::id),
        }
    }
    fn describe(&self) -> Value {
        let actions: Vec<_> = self
            .actions
            .iter()
            .map(|(name, a)| {
                let mut spec = json!(a);
                spec["name"] = json!(name);
                spec
            })
            .collect();
        json!({
            "version": VERSION,
            "edition": self.profile,
            "actions": actions,
            "options": {"-C":"checkout path", "--json":"JSON result"}
        })
    }
    fn resolve(&self, request: &Invocation) -> Result<Intent> {
        ensure!(
            request.version == VERSION && request.profile == self.profile,
            "Incompatible Ziff version or edition"
        );
        self.actions
            .get(&request.action)
            .ok_or_else(|| anyhow::anyhow!("Unknown action {}", request.action))?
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

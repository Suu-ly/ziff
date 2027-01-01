use super::*;
use std::fmt::Write;

const USAGE: &str = "Usage: ziff [-C DIR] [PATH | TARGET[..[.]SOURCE] | TARGET SOURCE]
       ziff [-C DIR] ACTION [--option VALUE ...] [--json]
       ziff help [ACTION] | ziff ACTION --help | ziff ACTION -h
       ziff actions --json | ziff --version (-V)

-C DIR sets the checkout. Use ./PATH for a directory and -- before a revision
named like a command. TARGET..SOURCE and TARGET SOURCE compare snapshots.
TARGET...SOURCE uses the merge base. An omitted side means HEAD.
ziff and ziff compare resume the checkout. Use ziff compare --source HEAD
for a fresh comparison against the default branch.";

fn workflow() -> String {
    let [compare, status, list, apply, note] =
        [COMPARE, STATUS, LIST, APPLY, NOTE].map(|g| g.example);
    format!(
        r#"Examples (substitute your branches, changed path and line range)
  # Open a comparison (starts Ziff), or use status for a running viewer.
  {compare}
  {status}
  # If status is loading, retry. Once ready, set $review to the review field.
  {list}
  # Repeat with --cursor NEXT_CURSOR until next_cursor is null.
  # Set $version to the version from group list.
  {apply}
  {note}"#
    )
}

const RECOVERY: &str =
    "With --json, failures exit nonzero and return error.code and error.message on stdout.
On stale_review, inspect ziff status before retrying. On stale_groups, restart
ziff group list and rebuild the plan with the new version.";

#[derive(Clone, Copy)]
pub(super) struct Guide {
    pub(super) starts_viewer: bool,
    requires: &'static str,
    guidance: &'static str,
    example: &'static str,
    schema: fn() -> Value,
}

pub(super) const COMPARE: Guide = Guide {
    starts_viewer: true,
    requires: "A Git checkout. Starts Ziff if needed. Save or cancel any draft before switching.",
    guidance: "Without comparison options, resume this checkout or use its default comparison on first visit.
Saved Git comparisons open locally. If a remote tip changed, choose Update to fetch it.
Use ziff compare --source HEAD for a fresh comparison against the default branch.
On the same branch, the automatic target follows the source commit's first parent.
Use --target-rev latest to compare an older source against the branch tip.
Different branches use the merge base unless a commit or target revision is pinned.
Use --mode direct for the target tip or --source-rev worktree for local edits.
When branch names are known, pass them as --source and --target and pin commits
with --source-rev and --target-rev to keep the branch names in the pickers.
On ready, save review for notes and groups. Changing comparisons invalidates it.",
    example: "ziff compare --source topic --target main --json",
    schema: schema::review,
};

pub(super) const STATUS: Guide = Guide {
    starts_viewer: false,
    requires: "A running viewer. Use ziff compare to open a comparison.",
    guidance: "Retry status while loading. On ready, verify directory, source and target,
then pass review to --review. Check draft_open before switching comparisons.",
    example: "ziff status --json",
    schema: schema::status,
};

pub(super) const LIST: Guide = Guide {
    starts_viewer: false,
    requires: "A running viewer and the review ID from compare or status.",
    guidance: "Follow each non-null next_cursor with --cursor until null. Collect both arrays.
Use version for group apply. File IDs are scoped to this review.",
    example: r#"ziff group list --review "$review" --json"#,
    schema: schema::groups,
};

pub(super) const APPLY: Guide = Guide {
    starts_viewer: false,
    requires: "A running viewer, the current review ID and version from group list.",
    guidance: "Each entry in groups needs a new name or existing numeric id and a nonempty
files array of paths or file IDs from group list. List each group and file once.
Omitted files keep their assignments. A saved result confirms the entire batch.",
    example: r#"ziff group apply --review "$review" --if-version "$version" --plan '{"groups":[{"name":"App","files":["src/app.rs"]}]}' --json"#,
    schema: schema::groups_saved,
};

pub(super) const NOTE: Guide = Guide {
    starts_viewer: false,
    requires: "A running viewer and the review ID from compare or status.",
    guidance: "Choose a selectable range in the displayed diff. For a rename use the old
path on base. Omit --columns for whole lines. A saved result confirms the write.",
    example: r#"ziff note add --review "$review" --file src/app.rs --side source --lines 41-45 --message "Check this range" --json"#,
    schema: schema::note_saved,
};

pub(super) const OPEN_REVIEW: Guide = Guide {
    starts_viewer: true,
    requires: "A review link and matching local checkout. Starts Ziff if needed.",
    guidance: "On choose, repeat with --select and a choices[].id. On checkout_required,
retry from the target repository with -C DIR. On ready, use review for --review.",
    example: r#"ziff {name} --url "$url" --json"#,
    schema: schema::open_review,
};

fn help_topic(tokens: &[String]) -> Option<&[String]> {
    let (first, rest) = tokens.split_first()?;
    if matches!(first.as_str(), "help" | "--help" | "-h") {
        return Some(rest);
    }
    let (last, words) = tokens.split_last()?;
    if !matches!(last.as_str(), "-h" | "--help") {
        return None;
    }
    // Every action option takes a value. Keep literal flags in those slots,
    // and leave Git revisions following -- untouched.
    let end = words
        .iter()
        .position(|s| s.starts_with('-'))
        .unwrap_or(words.len());
    let (topic, options) = words.split_at(end);
    let complete = options
        .chunks(2)
        .all(|pair| matches!(pair, [key, _] if key.starts_with("--") && key != "--"));
    (!topic.is_empty() && complete).then_some(topic)
}

impl Registry {
    fn matching(&self, topic: &str) -> Result<Vec<(&String, &Command)>> {
        let prefix = format!("{topic} ");
        let actions: Vec<_> = self
            .actions
            .iter()
            .filter(|(name, _)| topic.is_empty() || *name == topic || name.starts_with(&prefix))
            .collect();
        ensure!(
            !actions.is_empty(),
            "Unknown help topic {topic}. See ziff --help"
        );
        Ok(actions)
    }

    fn describe(&self, topic: &str) -> Result<Value> {
        let actions: Vec<_> = self
            .matching(topic)?
            .into_iter()
            .map(|(name, command)| {
                let mut spec = json!(command.spec);
                spec["name"] = json!(name);
                spec["starts_viewer"] = json!(command.starts_viewer());
                if let Some(info) = command.guide {
                    spec["requires"] = json!(info.requires);
                    spec["guidance"] = json!(info.guidance);
                    spec["example"] = json!(info.example.replace("{name}", name));
                    spec["result_schema"] = (info.schema)();
                }
                spec
            })
            .collect();
        Ok(json!({
            "version":VERSION, "cli_version":self.cli_version, "edition":self.profile,
            "actions":actions, "options":{"-C":"checkout path", "--json":"JSON result"},
            "error_schema":schema::failure(), "recovery":RECOVERY
        }))
    }

    fn help(&self, topic: &str) -> Result<String> {
        let matches = self.matching(topic)?;
        let mut out = if topic.is_empty() {
            format!(
                "{USAGE}\n\n{}\n\nActions (use ziff help ACTION for details)",
                workflow()
            )
        } else if !self.actions.contains_key(topic) {
            format!("Usage: ziff [-C DIR] {topic} COMMAND [options] [--json]")
        } else {
            format!("Usage: ziff [-C DIR] {topic} [options] [--json]")
        };
        for (name, command) in matches {
            let action = &command.spec;
            write!(out, "\n\n  {name}    {}", action.description)?;
            for input in action.inputs {
                let required = if input.required { " (required)" } else { "" };
                write!(out, "\n    --{}  {}{required}", input.name, input.format)?;
            }
            if !topic.is_empty() {
                write!(out, "\n  Returns {}", action.result)?;
                if let Some(info) = command.guide {
                    write!(
                        out,
                        "\n\n{}\n{}\n\n  {}",
                        info.requires,
                        info.guidance,
                        info.example.replace("{name}", name)
                    )?;
                }
            }
        }
        write!(
            out,
            "\n\n{RECOVERY}\nUse ziff actions --json for inputs and response schemas."
        )?;
        Ok(out)
    }

    pub(crate) fn discovery(&self, tokens: &[String], json: bool) -> Result<Option<Value>> {
        if matches!(tokens, [flag] if matches!(flag.as_str(), "--version" | "-V")) {
            let version = self.cli_version;
            return Ok(Some(if json {
                json!({"cli_version":version, "edition":self.profile, "version":VERSION})
            } else {
                json!(format!(
                    "ziff {version} ({} edition, protocol {VERSION})",
                    self.profile
                ))
            }));
        }
        if tokens == ["actions"] {
            return self.describe("").map(Some);
        }
        let Some(words) = help_topic(tokens) else {
            return Ok(None);
        };
        let topic = words.join(" ");
        let output = if json {
            self.describe(if topic == "actions" { "" } else { &topic })?
        } else if topic == "actions" {
            json!(
                "Usage: ziff actions [--json]\nList this edition's commands, prerequisites, examples and response schemas. No viewer required."
            )
        } else {
            Value::String(self.help(&topic)?)
        };
        Ok(Some(output))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_flags_do_not_intercept_values_or_literal_revisions() {
        let registry = Registry::new(None);
        for args in [
            &["note", "add", "--message", "--help"][..],
            &["compare", "--source", "-h"],
            &["--", "help"],
            &["--", "--help"],
            &["--", "--version"],
        ] {
            let tokens = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            assert!(registry.discovery(&tokens, false).unwrap().is_none());
        }
    }

    #[test]
    fn each_registered_action_has_scoped_help() {
        let registry = Registry::new(None);
        for (name, command) in &registry.actions {
            let mut tokens: Vec<_> = name.split_whitespace().map(String::from).collect();
            tokens.push("--help".into());
            let help = registry.discovery(&tokens, false).unwrap().unwrap();
            assert!(help.as_str().unwrap().contains(command.spec.description));
            let json = registry.discovery(&tokens, true).unwrap().unwrap();
            assert_eq!(json["actions"][0]["name"], *name);
        }
    }
}

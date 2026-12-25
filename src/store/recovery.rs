//! Recover a readable profile without publishing anything until the reviewer agrees.
use super::*;
use crate::{
    groups::{Group, Groups, Scope, UNASSIGNED},
    integration::{ImportId, ReviewProvider},
};
use anyhow::ensure;
use serde_json::{Value, json};

pub(crate) struct LoadFailure {
    path: PathBuf,
    bytes: Option<Vec<u8>>,
    reason: anyhow::Error,
}

impl std::fmt::Debug for LoadFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoadFailure")
            .field("path", &self.path)
            .field("reason", &self.reason)
            .finish_non_exhaustive()
    }
}

impl LoadFailure {
    pub(super) fn access(path: &Path, reason: anyhow::Error) -> Self {
        Self {
            path: path.to_owned(),
            bytes: None,
            reason,
        }
    }

    pub(super) fn invalid(path: PathBuf, bytes: Vec<u8>, reason: anyhow::Error) -> Self {
        Self {
            path,
            bytes: Some(bytes),
            reason,
        }
    }

    pub(crate) fn prepare(
        self,
        dir: &Path,
        provider: Option<&dyn ReviewProvider>,
    ) -> (State, Recovery) {
        let mut recovery = Recovery {
            path: self.path,
            original: self.bytes,
            diagnostic: format!("{:#}", self.reason),
            action: RecoveryAction::Retry,
            changes: Vec::new(),
        };
        let Some(bytes) = &recovery.original else {
            return (State::default(), recovery);
        };
        let Ok(mut data @ Value::Object(_)) = serde_json::from_slice(bytes) else {
            recovery.action = RecoveryAction::StartFresh;
            return (State::default(), recovery);
        };
        if recovery.path != dir.join("review.json") {
            data = profiles::migrate(data, provider.filter(|p| p.owns_legacy_reviews()));
        }
        match repair(
            data,
            provider.map(ReviewProvider::id),
            &mut recovery.changes,
        ) {
            Ok(state) => {
                recovery.action = RecoveryAction::Repair;
                (state, recovery)
            }
            Err(e) => {
                // An unexpected schema cannot safely be replaced with defaults.
                recovery.diagnostic = format!("Could not validate the repaired data. {e}");
                (State::default(), recovery)
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecoveryAction {
    Repair,
    StartFresh,
    Retry,
}

impl RecoveryAction {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Repair => "Repair",
            Self::StartFresh => "Start fresh",
            Self::Retry => "Retry",
        }
    }
}

pub(crate) struct Recovery {
    pub path: PathBuf,
    pub action: RecoveryAction,
    pub diagnostic: String,
    original: Option<Vec<u8>>,
    changes: Vec<String>,
}

impl Recovery {
    pub fn preview(&self) -> String {
        let summary = match self.action {
            RecoveryAction::Repair => self.changes.join("\n"),
            RecoveryAction::StartFresh => "The new profile will use default settings and have no saved notes, groups or review progress.".into(),
            RecoveryAction::Retry => return String::new(),
        };
        format!(
            "{summary}\n\nZiff will keep a backup of {} before saving the new profile.",
            self.path.display()
        )
    }

    fn verify_source(&self, original: &[u8]) -> Result<()> {
        ensure!(
            fs::read(&self.path)? == original,
            "The original file changed. Retry to load the latest version."
        );
        Ok(())
    }

    pub fn publish(&self, state: &State, dir: &Path) -> Result<PathBuf> {
        self.publish_with_backup(state, dir, backup_original)
    }

    fn publish_with_backup(
        &self,
        state: &State,
        dir: &Path,
        backup: impl FnOnce(&Path, &[u8]) -> Result<PathBuf>,
    ) -> Result<PathBuf> {
        ensure!(
            self.action != RecoveryAction::Retry,
            "Reload the profile before saving."
        );
        let original = self.original.as_deref().context("Missing original file")?;
        let destination = dir.join("review.json");
        let legacy = self.path != destination;
        ensure!(
            !legacy || !destination.try_exists()?,
            "A profile already exists. Retry to load it."
        );
        self.verify_source(original)?;

        let staged = state.stage(dir)?;
        serde_json::from_reader::<_, State>(staged.reopen()?)
            .context("Could not validate the new profile")?;
        let backup = backup(dir, original).context("Could not back up review.json")?;
        // Check again after the potentially slow writes. An import must never
        // replace a profile another process created in the meantime.
        self.verify_source(original)?;
        if legacy {
            staged.persist_noclobber(destination)?;
        } else {
            staged.persist(destination)?;
        }
        Ok(backup)
    }
}

fn backup_original(dir: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let mut file = tempfile::Builder::new()
        .prefix("review.json.")
        .suffix(".bak")
        .tempfile_in(dir)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    Ok(file.keep()?.1)
}

fn repair(mut data: Value, provider: Option<&str>, changes: &mut Vec<String>) -> Result<State> {
    let fields = data.as_object_mut().context("Expected a profile object")?;
    let defaults = serde_json::to_value(State::default())?;
    for (name, value) in fields {
        match name.as_str() {
            "notes" => retain_records(value, "notes", changes, |note, _| {
                Note::deserialize(&*note)
                    .is_ok_and(|n| n.origin.is_none_or(|o| owned(&o.id.provider, provider)))
            }),
            "deleted_imports" => retain_records(value, "deleted comment IDs", changes, |id, _| {
                ImportId::deserialize(&*id).is_ok_and(|id| owned(&id.provider, provider))
            }),
            "reviewed" => retain_records(value, "review checklists", changes, repair_checklist),
            "groups" => retain_records(value, "group lists", changes, |list, changes| {
                repair_groups(list, provider, changes)
            }),
            _ => repair_setting(name, value, &defaults[name], changes),
        }
    }
    Ok(serde_json::from_value(data)?)
}

fn owned(owner: &str, provider: Option<&str>) -> bool {
    !owner.is_empty() && provider.is_none_or(|id| owner == id)
}

fn valid<T: serde::de::DeserializeOwned>(value: &Value) -> bool {
    T::deserialize(value).is_ok()
}

// Ask the actual State deserializer which fields are valid. Missing fields
// use the same defaults and compatibility rules as a normal startup.
fn valid_setting(name: &str, value: &Value) -> bool {
    match name {
        "include" | "exclude" => value
            .as_str()
            .is_some_and(|pattern| compile(pattern).is_ok()),
        _ => valid::<State>(&json!({(name): value})),
    }
}

fn repair_setting(name: &str, value: &mut Value, default: &Value, changes: &mut Vec<String>) {
    if valid_setting(name, value) {
        return;
    }
    match (name, &mut *value) {
        ("shortcuts" | "animations" | "remembered_colors", Value::Object(fields)) => {
            fields.retain(|key, part| {
                if valid_setting(name, &json!({(key):part})) {
                    return true;
                }
                changes.push(format!("Reset {name}.{key}"));
                if let Some(replacement) = default.get(key) {
                    part.clone_from(replacement);
                    true
                } else {
                    false
                }
            });
        }
        ("presets", Value::Array(items)) => {
            let mut repaired = default.clone();
            for (i, (label, _)) in PRESETS.iter().enumerate() {
                if let Some(item) = items.get(i).filter(|item| item.is_boolean()) {
                    repaired[i] = item.clone();
                } else {
                    changes.push(format!("Reset filter preset “{label}”"));
                }
            }
            if items.len() > PRESETS.len() {
                changes.push("Remove extra filter presets".into());
            }
            *value = repaired;
        }
        _ => {
            *value = default.clone();
            changes.push(format!("Reset {name}"));
        }
    }
}

fn retain_records(
    value: &mut Value,
    label: &str,
    changes: &mut Vec<String>,
    mut keep: impl FnMut(&mut Value, &mut Vec<String>) -> bool,
) {
    let Some(items) = value.as_array_mut() else {
        *value = json!([]);
        changes.push(format!("Exclude unreadable {label}"));
        return;
    };
    let mut index = 0;
    let mut skipped = Vec::new();
    items.retain_mut(|item| {
        index += 1;
        if keep(item, changes) {
            true
        } else {
            skipped.push(index.to_string());
            false
        }
    });
    if !skipped.is_empty() {
        changes.push(format!(
            "Exclude {label} at positions {}",
            skipped.join(", ")
        ));
    }
}

fn repair_checklist(list: &mut Value, changes: &mut Vec<String>) -> bool {
    let Some(files) = list.get_mut("files").and_then(Value::as_object_mut) else {
        return false;
    };
    files.retain(|path, version| {
        let keep = valid::<ReviewedVersion>(version);
        if !keep {
            changes.push(format!("Exclude review check for {path}"));
        }
        keep
    });
    valid::<BranchChecklist>(list)
}

fn repair_groups(list: &mut Value, provider: Option<&str>, changes: &mut Vec<String>) -> bool {
    match Scope::deserialize(&list[0]) {
        Ok(Scope::Branches { .. }) => {}
        Ok(Scope::MergeRequest {
            provider: owner, ..
        }) if owned(&owner, provider) => {}
        _ => return false,
    }
    let Some(groups) = list.get_mut(1).and_then(Value::as_object_mut) else {
        return false;
    };
    let Some(named) = groups.get_mut("named") else {
        return false;
    };
    let mut ids = HashSet::new();
    let mut ambiguous = HashSet::new();
    retain_records(named, "groups", changes, |group, _| {
        let Ok(group) = Group::deserialize(&*group) else {
            return false;
        };
        if group.id == UNASSIGNED {
            return false;
        }
        if !ids.insert(group.id) {
            ambiguous.insert(group.id);
            return false;
        }
        true
    });
    let Some(last) = ids.iter().max() else {
        return false;
    };
    if groups
        .get("last_id")
        .and_then(Value::as_u64)
        .is_none_or(|id| id < *last as u64)
    {
        groups.insert("last_id".into(), json!(last));
        changes.push("Restore group ID counter".into());
    }
    match groups.get_mut("assignments").and_then(Value::as_object_mut) {
        Some(paths) => paths.retain(|path, owner| {
            let keep = usize::deserialize(&*owner)
                .is_ok_and(|id| ids.contains(&id) && !ambiguous.contains(&id));
            if !keep {
                changes.push(format!("Exclude group assignment for {path}"));
            }
            keep
        }),
        None => {
            groups.insert("assignments".into(), json!({}));
            changes.push("Exclude unreadable group assignments".into());
        }
    }
    valid::<(Scope, Groups)>(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repair_preserves_siblings_in_settings_and_linked_records() {
        let scope = json!({"Branches":{"root":"/repo","source":"topic","target":"main"}});
        let version = json!({"original_path":"keep", "objects_and_modes":"012345"});
        let data = json!({
            "include":"[","exclude":"*.lock",
            "animations":{"workspace":false,"side":"off"},
            "shortcuts":{"Notes":"cmd-n","Find":true},
            "remembered_colors":{"accent":"Rose","background":"unknown"},
            "accent":false,"background":"Teal",
            "presets":[true,false,8,false],
            "reviewed":[false, {
                "repo":"/repo", "source":"topic", "target":"main",
                "files":{"keep":version, "broken":true}
            }],
            "groups":[null,[scope,{
                "last_id":0,
                "named":[{"id":2,"name":"Keep"},{"id":3,"name":false},{"id":4,"name":"A"},{"id":4,"name":"B"}],
                "assignments":{"keep":2,"orphan":3,"ambiguous":4}
            }]]
        });
        let mut changes = Vec::new();
        let state = repair(data, None, &mut changes).unwrap();
        let saved = serde_json::to_value(state).unwrap();
        assert_eq!(saved["include"], "");
        assert_eq!(saved["exclude"], "*.lock");
        assert_eq!(
            saved["animations"],
            json!({"workspace":false,"side":true,"floating":true})
        );
        assert_eq!(saved["shortcuts"], json!({"Notes":"cmd-n"}));
        assert_eq!(
            saved["remembered_colors"],
            json!({"accent":"Rose","background":"Theme"})
        );
        assert_eq!(saved["accent"], "Theme");
        assert_eq!(saved["background"], "Teal");
        assert_eq!(saved["presets"], json!([true, false, true, false, true]));
        assert_eq!(saved["reviewed"][0]["files"], json!({"keep":version}));
        assert_eq!(saved["groups"][0][1]["assignments"], json!({"keep":2}));
        assert_eq!(saved["groups"][0][1]["last_id"], 4);
        let preview = changes.join("\n");
        for name in [
            "animations.side",
            "shortcuts.Find",
            "remembered_colors.background",
            "broken",
            "orphan",
            "ambiguous",
        ] {
            assert!(preview.contains(name), "{preview}");
        }
    }

    #[test]
    fn failed_backup_or_conflicting_publication_leaves_source_untouched() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Ziff");
        fs::create_dir(&root).unwrap();
        let path = root.join("review.json");
        let original = b"{\"split\":4}";
        fs::write(&path, original).unwrap();
        let (dir, loaded) = load_profile(&root, None);
        let (state, recovery) = loaded.err().unwrap().prepare(&dir, None);
        let destination = dir.join("review.json");
        let failed = recovery.publish_with_backup(&state, &dir, |_, _| anyhow::bail!("No space"));
        assert!(failed.unwrap_err().to_string().contains("back up"));
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(!destination.exists());

        let conflict = recovery.publish_with_backup(&state, &dir, |dir, bytes| {
            let backup = backup_original(dir, bytes)?;
            fs::write(&destination, b"concurrent profile")?;
            Ok(backup)
        });
        assert!(conflict.is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read(&destination).unwrap(), b"concurrent profile");
        assert!(recovery.publish(&state, &dir).is_err());
    }

    #[test]
    fn source_is_checked_again_after_backup() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("review.json");
        fs::write(&path, b"{").unwrap();
        let (state, recovery) = State::load(tmp.path())
            .err()
            .unwrap()
            .prepare(tmp.path(), None);
        let result = recovery.publish_with_backup(&state, tmp.path(), |dir, bytes| {
            let backup = backup_original(dir, bytes)?;
            fs::write(&path, b"updated")?;
            Ok(backup)
        });
        assert!(result.unwrap_err().to_string().contains("changed"));
        assert_eq!(fs::read(&path).unwrap(), b"updated");
    }
}

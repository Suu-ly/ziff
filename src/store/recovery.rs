//! Pure legacy and preferences decoding. Publishing a repair belongs to the profile loader.
use super::*;
use crate::{
    groups::{Group, Groups, Scope, UNASSIGNED},
    integration::{ImportId, ReviewProvider},
};
use serde::de::{DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{Value, json};

pub(super) struct Decoded {
    pub state: State,
    pub notice: Option<String>,
}

pub(super) enum Source<'a> {
    Preferences,
    Combined,
    Previous(Option<&'a dyn ReviewProvider>),
}

// Consume the pairs before a JSON map can silently discard repeated keys.
struct Fields<'a> {
    changes: &'a mut Vec<String>,
    root: bool,
}

impl<'de> DeserializeSeed<'de> for Fields<'_> {
    type Value = Value;
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Fields<'_> {
    type Value = Value;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("JSON profile data")
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Value, S::Error> {
        let mut items = vec![];
        while let Some(v) = seq.next_element_seed(Fields {
            changes: self.changes,
            root: false,
        })? {
            items.push(v);
        }
        Ok(Value::Array(items))
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Value, M::Error> {
        let mut data = serde_json::Map::new();
        while let Some(key) = map.next_key::<String>()? {
            let value = map.next_value_seed(Fields {
                changes: self.changes,
                root: false,
            })?;
            let Some(old) = data.get_mut(&key) else {
                data.insert(key, value);
                continue;
            };
            self.changes.push(format!("Repaired repeated {key}"));
            if self.root
                && matches!(
                    key.as_str(),
                    "notes" | "groups" | "reviewed" | "deleted_imports"
                )
            {
                if let Value::Array(mut incoming) = value {
                    if let Value::Array(previous) = old {
                        previous.append(&mut incoming);
                    } else {
                        *old = Value::Array(incoming);
                    }
                }
            } else if let (Value::Object(a), Value::Object(b)) = (&mut *old, &value) {
                for (k, v) in b {
                    a.entry(k).or_insert_with(|| v.clone());
                }
            } else if old.is_null() || (self.root && valid_setting(&key, &value)) {
                *old = value;
            }
        }
        Ok(Value::Object(data))
    }
}

pub(super) fn decode(bytes: &[u8], source: Source<'_>, owner: Option<&str>) -> Result<Decoded> {
    use serde::Deserializer;
    let mut reader = serde_json::Deserializer::from_slice(bytes);
    let mut changes = Vec::new();
    let parsed = (&mut reader)
        .deserialize_map(Fields {
            changes: &mut changes,
            root: true,
        })
        .and_then(|fields| reader.end().map(|_| fields));
    let prefs = matches!(source, Source::Preferences);
    let Some(mut data) = parsed.ok().filter(Value::is_object) else {
        let message = if prefs {
            "Ziff restored default preferences because preferences.json was malformed. Review data was left alone."
        } else {
            "Ziff couldn’t read review.json and started fresh. The original file was preserved."
        };
        return Ok(Decoded {
            state: State::default(),
            notice: Some(message.into()),
        });
    };
    for key in ["version", "schema_version"] {
        anyhow::ensure!(
            data.get(key)
                .is_none_or(|v| v.as_u64().is_some_and(|n| n <= 1)),
            "Unsupported profile version"
        );
    }
    if let Source::Previous(provider) = source {
        data = profiles::migrate(data, provider);
    }
    if prefs {
        let fields = data.as_object_mut().unwrap();
        for key in ["notes", "groups", "reviewed", "deleted_imports"] {
            if fields.remove(key).is_some() {
                changes.push(format!("Removed unexpected {key}"));
            }
        }
    }
    let state = repair(data, owner, &mut changes)?;
    let notice = if changes.is_empty() {
        None
    } else {
        let name = if prefs {
            "preferences.json"
        } else {
            "review.json"
        };
        let mut summary = changes
            .iter()
            .take(3)
            .map(|s| s.chars().take(100).collect::<String>())
            .collect::<Vec<_>>()
            .join(". ");
        if changes.len() > 3 {
            summary.push_str(&format!(" and {} more repairs", changes.len() - 3));
        }
        Some(format!(
            "Ziff repaired {name} and kept the original. {summary}."
        ))
    };
    Ok(Decoded { state, notice })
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
    let mut state: State = serde_json::from_value(data)?;
    consolidate(&mut state, changes);
    Ok(state)
}

// Repeated arrays can contain more than one entry for a single database key.
fn consolidate(state: &mut State, changes: &mut Vec<String>) {
    use std::collections::HashMap;
    let mut imported = HashSet::new();
    state.notes.retain(|n| {
        if let Some(origin) = &n.origin
            && !imported.insert(origin.id.clone())
        {
            changes.push("Skipped a duplicate imported comment".into());
            return false;
        }
        true
    });
    let mut lists = HashMap::new();
    for list in std::mem::take(&mut state.reviewed.0) {
        let key = (list.repo.clone(), list.source.clone(), list.target.clone());
        let entries = &mut state.reviewed.0;
        let index = *lists.entry(key).or_insert(entries.len());
        if let Some(original) = entries.get_mut(index) {
            changes.push("Combined repeated checklists".into());
            original.files.extend(list.files);
        } else {
            entries.push(list);
        }
    }
    let mut scopes = HashMap::new();
    for (scope, groups) in std::mem::take(&mut state.groups.0) {
        let entries = &mut state.groups.0;
        let index = *scopes.entry(scope.clone()).or_insert(entries.len());
        if let Some((_, old)) = entries.get_mut(index) {
            changes.push("Combined repeated group lists".into());
            old.merge_recovered(groups);
        } else {
            entries.push((scope, groups));
        }
    }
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
                changes.push("Removed extra filter presets".into());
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
        changes.push(format!("Excluded unreadable {label}"));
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
            "Excluded {label} at positions {}",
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
            changes.push(format!("Excluded review check for {path}"));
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
        changes.push("Restored group ID counter".into());
    }
    match groups.get_mut("assignments").and_then(Value::as_object_mut) {
        Some(paths) => paths.retain(|path, owner| {
            let keep = usize::deserialize(&*owner)
                .is_ok_and(|id| ids.contains(&id) && !ambiguous.contains(&id));
            if !keep {
                changes.push(format!("Excluded group assignment for {path}"));
            }
            keep
        }),
        None => {
            groups.insert("assignments".into(), json!({}));
            changes.push("Excluded unreadable group assignments".into());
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
}

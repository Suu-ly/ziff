use super::*;
use crate::integration::{ReviewProvider, Target};
use serde_json::Value;

pub(crate) fn directory(root: &Path, provider: Option<&dyn ReviewProvider>) -> PathBuf {
    let name = provider.map_or("standard", ReviewProvider::id);
    assert!(
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    );
    assert!(provider.is_none() || !name.eq_ignore_ascii_case("standard"));
    root.join("Profiles").join(name)
}

pub(super) fn legacy_path(dir: &Path, root: Option<&Path>) -> Result<Option<PathBuf>> {
    let saved = dir.join("review.json");
    if saved.try_exists()? {
        return Ok(Some(saved));
    }
    if let Some(root) = root {
        for previous in [
            root.to_owned(),
            root.with_file_name("Diffuse"),
            root.with_file_name("Wallet Diff Viewer"),
        ] {
            let path = previous.join("review.json");
            if path.try_exists()? {
                return Ok(Some(path));
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
pub(crate) fn load_profile(
    root: &Path,
    provider: Option<&dyn ReviewProvider>,
) -> (PathBuf, Result<State>) {
    let dir = directory(root, provider);
    let profile = Profile::open(&dir, Some(root), provider);
    let loaded = if profile.storage.durable() {
        State::load(&dir)
    } else {
        Err(anyhow!("{:?}", profile.warnings))
    };
    (dir, loaded)
}

pub(super) fn migrate(mut data: Value, provider: Option<&dyn ReviewProvider>) -> Value {
    if let Some(keys) = data.get_mut("shortcuts").and_then(Value::as_object_mut) {
        let legacy = keys.remove("MergeRequest");
        if provider.is_none() {
            keys.remove("External");
        } else if let Some(key) = legacy {
            keys.entry("External").or_insert(key);
        }
    }
    if let Some(notes) = data.get_mut("notes").and_then(Value::as_array_mut) {
        notes.retain(|note| note["origin"].is_null() || provider.is_some());
        if let Some(p) = provider {
            for note in notes {
                if let Some(origin) = note.get_mut("origin").and_then(Value::as_object_mut) {
                    if let Some(target) = origin
                        .get_mut("id")
                        .and_then(|id| namespace(id, p.id()).ok())
                    {
                        origin.insert("label".into(), Value::String(p.label(&target)));
                    } else {
                        // Keep an invalid slot for record validation during migration.
                        // Never convert an unowned import into a local note.
                        *note = Value::Null;
                    }
                }
            }
        }
    }
    if let Some(p) = provider {
        if let Some(ids) = data
            .get_mut("deleted_imports")
            .and_then(Value::as_array_mut)
        {
            for id in ids {
                if namespace(id, p.id()).is_err() {
                    *id = Value::Null;
                }
            }
        }
    } else if let Some(state) = data.as_object_mut() {
        state.remove("deleted_imports");
        if let Some(groups) = state.get_mut("groups").and_then(Value::as_array_mut) {
            groups.retain(|list| list[0].get("MergeRequest").is_none());
        }
    }
    data
}

fn namespace(id: &mut Value, provider: &str) -> Result<Target> {
    let fields = id
        .as_object_mut()
        .context("Invalid imported note identity")?;
    if let Some(mr) = fields.remove("mr") {
        fields.insert("target".into(), mr);
    }
    let owner = fields
        .entry("provider")
        .or_insert_with(|| Value::String(provider.into()));
    anyhow::ensure!(
        owner.as_str() == Some(provider),
        "Unexpected owner in legacy review data"
    );
    Ok(serde_json::from_value(id["target"].clone())?)
}

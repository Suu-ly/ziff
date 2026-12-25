use super::*;
use crate::integration::{ReviewProvider, Target};
use serde_json::Value;

pub(crate) fn load_profile(
    root: &Path,
    provider: Option<&dyn ReviewProvider>,
) -> (PathBuf, Result<State, LoadFailure>) {
    let name = provider.map_or("standard", ReviewProvider::id);
    assert!(
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    );
    assert!(provider.is_none() || !name.eq_ignore_ascii_case("standard"));
    let dir = root.join("Profiles").join(name);
    let legacy_owner = provider.filter(|p| p.owns_legacy_reviews());
    let result = initialize(root, &dir, legacy_owner).and_then(|_| State::load(&dir));
    (dir, result)
}

fn initialize(
    root: &Path,
    dir: &Path,
    provider: Option<&dyn ReviewProvider>,
) -> Result<(), LoadFailure> {
    let saved = dir.join("review.json");
    if saved
        .try_exists()
        .map_err(|e| LoadFailure::access(&saved, e.into()))?
    {
        return Ok(());
    }
    for previous in [
        root.to_owned(),
        root.with_file_name("Diffuse"),
        root.with_file_name("Wallet Diff Viewer"),
    ] {
        let path = previous.join("review.json");
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(LoadFailure::access(&path, e.into())),
        };
        // Validate before publishing. The original file remains the rollback copy.
        let state: State = serde_json::from_slice(&bytes)
            .map(|data| migrate(data, provider))
            .and_then(serde_json::from_value)
            .map_err(|e| LoadFailure::invalid(path, bytes, e.into()))?;
        let bytes =
            serde_json::to_vec(&state).map_err(|e| LoadFailure::access(&saved, e.into()))?;
        return import_review(std::io::Cursor::new(bytes), dir)
            .map_err(|e| LoadFailure::access(&saved, e));
    }
    Ok(())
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
                        // Keep an invalid slot for strict validation and the repair preview.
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

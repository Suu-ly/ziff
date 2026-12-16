use super::*;
use crate::integration::{ReviewProvider, Target};
use serde_json::Value;

pub(crate) fn load_profile(
    root: &Path,
    provider: Option<&dyn ReviewProvider>,
) -> (PathBuf, Result<State>) {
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

fn initialize(root: &Path, dir: &Path, provider: Option<&dyn ReviewProvider>) -> Result<()> {
    if dir.join("review.json").try_exists()? {
        return Ok(());
    }
    for path in [
        root.to_owned(),
        root.with_file_name("Diffuse"),
        root.with_file_name("Wallet Diff Viewer"),
    ] {
        let bytes = match fs::read(path.join("review.json")) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        let data = migrate(serde_json::from_slice(&bytes)?, provider)?;
        // Validate before publishing. The original file remains the rollback copy.
        let state: State = serde_json::from_value(data)?;
        let bytes = serde_json::to_vec(&state)?;
        return import_review(std::io::Cursor::new(bytes), dir);
    }
    Ok(())
}

fn migrate(mut data: Value, provider: Option<&dyn ReviewProvider>) -> Result<Value> {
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
                if let Some(origin) = note.get_mut("origin").filter(|o| !o.is_null()) {
                    let target = namespace(&mut origin["id"], p.id())?;
                    origin["label"] = Value::String(p.label(&target));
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
                namespace(id, p.id())?;
            }
        }
    } else if let Some(state) = data.as_object_mut() {
        state.remove("deleted_imports");
    }
    Ok(data)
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

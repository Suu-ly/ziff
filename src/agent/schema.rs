//! Success responses are separate from the shared nonzero-exit error envelope.
use serde_json::{Value, json};

fn object(properties: Value) -> Value {
    let required: Vec<_> = properties.as_object().unwrap().keys().collect();
    json!({"type":"object", "properties":properties, "required":required})
}

fn target() -> Value {
    object(json!({"repo":{"type":"string"}, "number":{"type":"integer"}}))
}

pub(super) fn review() -> Value {
    let side = object(json!({
        "branch":{"type":"string"},
        "revision":{"enum":["latest", "worktree", "commit", "auto"]},
        "commit":{"type":"string", "description":"Underlying Git commit"},
        "snapshot":{"type":"string", "description":"Displayed revision, possibly a first parent, empty tree, merge base or private worktree ID"}
    }));
    object(json!({
        "status":{"const":"ready"},
        "review":{"type":"string", "description":"Opaque ID for this comparison. Pass as --review."},
        "directory":{"type":"string"},
        "source":side, "target":side,
        "base_kind":{"enum":["target","merge-base","first-parent","empty-tree"]},
        "merge_request":{"oneOf":[target(), {"type":"null"}]},
        "draft_open":{"type":"boolean"}
    }))
}

pub(super) fn status() -> Value {
    let loading = object(json!({"status":{"const":"loading"}}));
    json!({"oneOf":[review(), loading]})
}

pub(super) fn open_review() -> Value {
    let choice = object(json!({"id":{"type":"string"}, "label":{"type":"string"}}));
    let choose = object(json!({
        "status":{"const":"choose"}, "choices":{"type":"array", "items":choice}
    }));
    let checkout = object(json!({"status":{"const":"checkout_required"}, "target":target()}));
    json!({"oneOf":[review(), choose, checkout]})
}

pub(super) fn groups() -> Value {
    let file = object(json!({
        "id":{"type":"integer"}, "path":{"type":"string"}, "status":{"type":"string"},
        "group_id":{"type":["integer","null"], "description":"null means Unassigned"}
    }));
    let group = object(json!({"id":{"type":"integer"}, "name":{"type":"string"}}));
    object(json!({
        "status":{"const":"ready"}, "review":{"type":"string"}, "version":{"type":"integer"},
        "files":{"type":"array","items":file}, "groups":{"type":"array","items":group},
        "next_cursor":{"type":["string","null"]}
    }))
}

pub(super) fn groups_saved() -> Value {
    object(json!({
        "status":{"const":"saved"}, "review":{"type":"string"}, "version":{"type":"integer"},
        "group_count":{"type":"integer"}, "assigned_count":{"type":"integer"}
    }))
}

pub(super) fn note_saved() -> Value {
    object(json!({"status":{"const":"saved"}, "review":{"type":"string"}}))
}

pub(super) fn failure() -> Value {
    let error = object(json!({"code":{"type":"string"}, "message":{"type":"string"}}));
    object(json!({"error":error}))
}

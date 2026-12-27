use super::LanguageAdapter;
use serde_json::Value;
use std::sync::{Arc, Mutex, OnceLock};

// The dispatcher resolves the project asynchronously. Bind each lookup once
// to that exact worker, including any progress reported before the click.
#[derive(Clone, Default)]
pub struct DefinitionProgress(Arc<OnceLock<ServerProgress>>);

impl DefinitionProgress {
    pub(super) fn attach(&self, server: &ServerProgress) {
        let _ = self.0.set(server.clone());
    }

    pub fn message(&self) -> String {
        self.0.get().map_or_else(
            || "Preparing workspace…".into(),
            |server| server.0.lock().unwrap().message(),
        )
    }
}

#[derive(Clone, Default)]
pub(super) struct ServerProgress(Arc<Mutex<Status>>);

impl ServerProgress {
    pub fn starting(&self, adapter: LanguageAdapter) {
        self.0.lock().unwrap().phase = Phase::Starting(adapter);
    }

    pub fn initialized(&self) {
        self.0.lock().unwrap().phase = Phase::Running;
    }

    pub fn running(&self) -> bool {
        matches!(self.0.lock().unwrap().phase, Phase::Running)
    }

    pub fn update(&self, params: &Value) {
        self.0.lock().unwrap().update(params);
    }
}

#[derive(Default)]
enum Phase {
    #[default]
    Preparing,
    Starting(LanguageAdapter),
    Running,
}

#[derive(Default)]
struct Status {
    phase: Phase,
    work: Vec<Work>,
}

struct Work {
    token: Value,
    title: String,
    detail: Option<String>,
    percentage: Option<u64>,
}

fn line(value: &Value) -> Option<String> {
    let text: String = value
        .as_str()?
        .chars()
        .take(120)
        .filter(|c| !c.is_control())
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

impl Status {
    fn update(&mut self, params: &Value) {
        let token = &params["token"];
        if !token.is_i64() && !token.as_str().is_some_and(|s| s.len() <= 1024) {
            return;
        }
        let value = &params["value"];
        let index = self.work.iter().position(|item| item.token == *token);
        let mut work = match value["kind"].as_str() {
            Some("begin") => {
                let Some(title) = line(&value["title"]) else {
                    return;
                };
                if let Some(index) = index {
                    self.work.remove(index);
                } else if self.work.len() == 32 {
                    // Bound retained state even if a server never sends end.
                    self.work.remove(0);
                }
                Work {
                    token: token.clone(),
                    title,
                    detail: None,
                    percentage: None,
                }
            }
            Some("report") => {
                let Some(index) = index else { return };
                self.work.remove(index)
            }
            Some("end") => {
                if let Some(index) = index {
                    self.work.remove(index);
                }
                return;
            }
            _ => return,
        };
        if value["message"].is_string() {
            work.detail = line(&value["message"]);
        }
        if let Some(percent @ 0..=100) = value["percentage"].as_u64() {
            work.percentage = Some(percent);
        }
        self.work.push(work);
    }

    fn message(&self) -> String {
        if let Some(work) = self.work.last() {
            let mut label = work.title.clone();
            if let Some(percent) = work.percentage {
                label.push_str(&format!(" ({percent}%)"));
            }
            if let Some(detail) = &work.detail {
                label.push_str(": ");
                label.push_str(detail);
            }
            return label;
        }
        match self.phase {
            Phase::Preparing => "Preparing workspace…".into(),
            Phase::Starting(adapter) => format!("Starting {}…", adapter.id()),
            Phase::Running => "Finding definition…".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn late_click_sees_only_its_workers_active_tokens() {
        let lookup = DefinitionProgress::default();
        let server = ServerProgress::default();
        assert_eq!(lookup.message(), "Preparing workspace…");
        server.starting(LanguageAdapter::TypeScript);
        lookup.attach(&server);
        assert_eq!(lookup.message(), "Starting tsgo…");
        server.initialized();
        let begin = json!({"token":1,"value":{"kind":"begin","title":"Loading"}});
        server.update(&begin);
        let late = DefinitionProgress::default();
        late.attach(&server);
        assert_eq!(late.message(), "Loading");
        let other = ServerProgress::default();
        other.update(&begin);
        other.update(&json!({"token":1,"value":{"kind":"report","percentage":62}}));
        assert_eq!(lookup.message(), "Loading");
        server.update(&json!({"token":"1","value":{"kind":"begin","title":"Indexing"}}));
        server.update(&json!({"token":"1","value":{"kind":"report","message":"src/lib.rs"}}));
        server.update(&json!({"token":"1","value":{"kind":"report","percentage":32}}));
        assert_eq!(late.message(), "Indexing (32%): src/lib.rs");
        server.update(&json!({"token":"1","value":{"kind":"end"}}));
        assert_eq!(lookup.message(), "Loading");
        server.update(&json!({"token":1,"value":{"kind":"end"}}));
        server.update(&json!({"token":1,"value":{"kind":"report","message":"late"}}));
        assert_eq!(late.message(), "Finding definition…");
    }
}

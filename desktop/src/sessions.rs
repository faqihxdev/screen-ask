//! Command-tool sessions the capture card can reply to, and the tool used last.
use crate::{State, record};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager};

const KEPT_PER_TOOL: usize = 20;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub tool: String,
    pub session: String,
    pub title: String,
    /// None is Scratch.
    pub folder: Option<PathBuf>,
    /// Milliseconds since 1970.
    pub updated: u64,
    /// What it ran with last.
    #[serde(default)]
    pub model: Option<t3_client::ModelChoice>,
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sessions {
    last: Option<Last>,
    /// Newest first.
    items: Vec<Saved>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Last {
    tool: String,
    /// The default when the tool was used. A new default counts for more than an old choice.
    default: Option<String>,
}

impl Saved {
    pub fn key(&self) -> String {
        record::key(&self.tool, &self.session)
    }
}

impl Sessions {
    pub fn keys(&self) -> impl Iterator<Item = String> {
        self.items.iter().map(Saved::key)
    }

    pub fn of(&self, tool: &str) -> impl Iterator<Item = &Saved> {
        self.items.iter().filter(move |s| s.tool == tool)
    }

    /// The tool the capture card starts with. `on` is not empty.
    pub fn pick<'a>(&'a self, default: Option<&'a str>, on: &[&'a str]) -> &'a str {
        let last = self
            .last
            .as_ref()
            .filter(|l| l.default.as_deref() == default);
        [last.map(|l| l.tool.as_str()), default]
            .into_iter()
            .flatten()
            .find(|id| on.contains(id))
            .unwrap_or(on[0])
    }

    pub fn put(&mut self, saved: Saved, continued: Option<&str>) {
        self.items.retain(|s| {
            s.tool != saved.tool
                || (s.session != saved.session && Some(s.session.as_str()) != continued)
        });
        let tool = saved.tool.clone();
        self.items.insert(0, saved);
        let mut kept = 0;
        self.items.retain(|s| {
            kept += usize::from(s.tool == tool);
            s.tool != tool || kept <= KEPT_PER_TOOL
        });
    }
}

fn file(app: &AppHandle) -> Option<PathBuf> {
    Some(app.path().app_local_data_dir().ok()?.join("sessions.json"))
}

pub fn restore(app: &AppHandle) {
    if let Some(bytes) = file(app).and_then(|path| fs::read(path).ok()) {
        *app.state::<State>().sessions.lock().unwrap() =
            serde_json::from_slice(&bytes).unwrap_or_default();
    }
}

fn change(app: &AppHandle, change: impl FnOnce(&mut Sessions)) {
    let state = app.state::<State>();
    let mut sessions = state.sessions.lock().unwrap();
    change(&mut sessions);
    if let Some(path) = file(app)
        && let Ok(bytes) = serde_json::to_vec(&*sessions)
        && let Some(parent) = path.parent()
        && fs::create_dir_all(parent).is_ok()
    {
        let _ = fs::write(path, bytes);
    }
}

/// `continued` is the session the run resumed, which a tool may answer with a new id.
pub fn remember(app: &AppHandle, saved: Saved, continued: Option<&str>) {
    change(app, |sessions| sessions.put(saved, continued));
}

pub fn used(app: &AppHandle, tool: String, default: Option<String>) {
    change(app, |sessions| {
        sessions.last = Some(Last { tool, default });
    });
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(tool: &str, session: &str) -> Saved {
        Saved {
            tool: tool.into(),
            session: session.into(),
            title: session.into(),
            folder: None,
            updated: 0,
            model: None,
        }
    }

    #[test]
    fn old_sessions_go_per_tool_and_a_continued_one_moves_to_the_top() {
        let mut sessions = Sessions::default();
        sessions.put(saved("codex", "kept"), None);
        for n in 0..KEPT_PER_TOOL + 3 {
            sessions.put(saved("claude", &n.to_string()), None);
        }
        sessions.put(saved("claude", "5"), Some("5"));
        sessions.put(saved("claude", "renamed"), Some("6"));
        let ids: Vec<_> = sessions.of("claude").map(|s| s.session.as_str()).collect();
        assert_eq!(ids.len(), KEPT_PER_TOOL);
        assert_eq!(ids[..3], ["renamed", "5", "22"]);
        assert_eq!(ids.last(), Some(&"3"));
        assert_eq!(ids.iter().filter(|id| ["5", "6"].contains(id)).count(), 1);
        assert_eq!(sessions.of("codex").count(), 1);
    }

    #[test]
    fn the_last_tool_wins_until_the_default_changes() {
        let mut sessions = Sessions::default();
        let on = ["t3", "claude", "codex"];
        assert_eq!(sessions.pick(Some("claude"), &on), "claude");
        assert_eq!(sessions.pick(Some("gone"), &on), "t3");
        sessions.last = Some(Last {
            tool: "codex".into(),
            default: Some("claude".into()),
        });
        assert_eq!(sessions.pick(Some("claude"), &on), "codex");
        assert_eq!(sessions.pick(Some("t3"), &on), "t3");
        assert_eq!(sessions.pick(Some("claude"), &on[..2]), "claude");
    }
}

//! Command-line agents ScreenAsk can send a capture to: settings, built-in presets and runs.
//! The format is documented in docs/tools.md. T3 Code is not a command tool; the desktop
//! crate talks to it through t3-client and only reads `Settings::t3_enabled` here.

mod command;
mod output;
mod presets;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env, fs, io,
    path::{Path, PathBuf},
};

pub use command::{open, run};
use presets::{BUILT_IN, preset};

/// `settings.json`, the one file the Settings window and agents both edit.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Tool picked first in the capture card: "t3" or a key of `tools`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    /// Folders command tools can work in, besides Scratch.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<PathBuf>,
    /// Keyed by tool id. A built-in id ("t3", "claude", "codex", "antigravity") overrides
    /// only the fields it sets; any other id defines a custom tool.
    pub tools: BTreeMap<String, ToolEntry>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolEntry {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Starts a new session. Placeholders: {prompt} {image} {image_dir} {folder} {model}.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new: Option<Vec<String>>,
    /// Continues a session. Placeholders: {prompt} {image} {image_dir} {folder} {model} {session}.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume: Option<Vec<String>>,
    /// Opens a session in the tool's own terminal or app. Placeholders: {folder} {session}.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<Output>,
    /// Models offered for Quick answers. Empty means the tool's default model only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<String>>,
}

/// How a run's stdout becomes a reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Output {
    /// The whole of stdout is the reply. No session, so no follow-ups.
    Text,
    /// ScreenAsk JSON lines: {"session"}, {"text"}, {"status"}, {"link"}. See docs/tools.md.
    Jsonl,
    /// `claude -p --output-format json`.
    Claude,
    /// `codex exec --json`.
    Codex,
    /// `agy -p --output-format json`.
    Antigravity,
}

/// A tool with its preset and settings merged, ready to run.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Tool {
    pub id: String,
    pub name: String,
    pub new: Vec<String>,
    pub resume: Option<Vec<String>>,
    pub open: Option<Vec<String>>,
    pub output: Output,
    pub models: Vec<String>,
}

impl Settings {
    /// `%APPDATA%\ScreenAsk\settings.json` or `~/Library/Application Support/ScreenAsk/settings.json`.
    pub fn path() -> PathBuf {
        data_dir("APPDATA").join("settings.json")
    }

    /// A missing file is the default settings. A malformed file is an error naming the problem.
    pub fn load() -> Result<Self> {
        let path = Self::path();
        match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| format!("Invalid {}", path.display())),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(err).with_context(|| format!("Couldn’t read {}", path.display())),
        }
    }

    /// Writes atomically and keeps keys the app does not know.
    pub fn save(&self) -> Result<()> {
        todo!()
    }

    /// First run: enable every built-in tool `detect` finds and pick a default.
    pub fn first_run() -> Self {
        let t3 = env::var_os("T3CODE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join(".t3"));
        Self::for_installed(detect(), t3.is_dir())
    }

    fn for_installed(ids: Vec<String>, t3: bool) -> Self {
        let entry = |enabled| ToolEntry {
            enabled: Some(enabled),
            ..Default::default()
        };
        let default = ids.first().cloned().unwrap_or_else(|| "t3".into());
        let mut tools = BTreeMap::from([("t3".into(), entry(t3 || ids.is_empty()))]);
        tools.extend(ids.into_iter().map(|id| (id, entry(true))));
        Self {
            default: Some(default),
            folders: Vec::new(),
            tools,
        }
    }

    pub fn t3_enabled(&self) -> bool {
        todo!()
    }

    /// Enabled command tools in display order: built-ins first, then custom ids.
    pub fn tools(&self) -> Vec<Tool> {
        let custom = self.tools.keys().map(String::as_str);
        BUILT_IN
            .into_iter()
            .chain(custom.filter(|id| !BUILT_IN.contains(id)))
            .filter(|id| {
                self.tools
                    .get(*id)
                    .is_some_and(|entry| entry.enabled != Some(false))
            })
            .filter_map(|id| self.tool(id))
            .collect()
    }

    /// A command tool with its preset and settings merged, even when it is not enabled.
    pub fn tool(&self, id: &str) -> Option<Tool> {
        if id == "t3" {
            return None;
        }
        let entry = self.tools.get(id).cloned().unwrap_or_default();
        let base = preset(id);
        let set = |command: Option<Vec<String>>| command.filter(|args| !args.is_empty());
        let (name, new, resume, open, output, models) = match base {
            Some(t) => (t.name, Some(t.new), t.resume, t.open, t.output, t.models),
            None => (id.to_owned(), None, None, None, Output::Text, Vec::new()),
        };
        Some(Tool {
            id: id.to_owned(),
            name: entry.name.unwrap_or(name),
            new: set(entry.new).or(new)?,
            resume: set(entry.resume).or(resume),
            open: set(entry.open).or(open),
            output: entry.output.unwrap_or(output),
            models: entry.models.unwrap_or(models),
        })
    }
}

/// Ids of built-in command tools installed on this computer ("claude", "codex", "antigravity").
pub fn detect() -> Vec<String> {
    let dirs = command::search_dirs();
    BUILT_IN
        .into_iter()
        .filter(|id| preset(id).is_some_and(|tool| command::find(&tool.new[0], &dirs).is_some()))
        .map(str::to_owned)
        .collect()
}

pub struct Request<'a> {
    pub tool: &'a Tool,
    /// None runs in the Scratch folder.
    pub folder: Option<&'a Path>,
    /// Some continues that session with `resume`.
    pub session: Option<&'a str>,
    pub prompt: &'a str,
    /// Follow-ups typed in ScreenAsk have no image.
    pub image: Option<&'a Path>,
    pub model: Option<&'a str>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Completed,
    /// The agent stopped to ask for input or approval.
    Waiting,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub status: Status,
    pub text: Option<String>,
    pub session: Option<String>,
    pub link: Option<String>,
}

/// The folder runs without a chosen folder use.
pub fn scratch() -> PathBuf {
    data_dir("LOCALAPPDATA").join("scratch")
}

fn data_dir(variable: &str) -> PathBuf {
    let base = if cfg!(windows) {
        env::var_os(variable).map(PathBuf::from)
    } else {
        None
    };
    base.unwrap_or_else(|| home().join("Library/Application Support"))
        .join("ScreenAsk")
}

fn home() -> PathBuf {
    env::home_dir().expect("user profile")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(json: &str) -> Settings {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn settings_override_only_the_fields_they_set() {
        let tools = settings(
            r#"{"tools":{
                "zed":{"new":["zed-agent","{prompt}"]},
                "t3":{"enabled":true},
                "codex":{"enabled":false},
                "claude":{"name":"Work","models":["opus"]},
                "aider":{"name":"Aider","new":["aider","{prompt}"],"output":"jsonl"},
                "broken":{"name":"No command"}
            }}"#,
        )
        .tools();
        let ids: Vec<_> = tools.iter().map(|tool| tool.id.as_str()).collect();
        assert_eq!(ids, ["claude", "aider", "zed"]);
        let claude = preset("claude").unwrap();
        assert_eq!(tools[0].name, "Work");
        assert_eq!(tools[0].models, ["opus"]);
        assert_eq!(tools[0].new, claude.new);
        assert_eq!(tools[0].output, Output::Claude);
        assert_eq!(tools[1].output, Output::Jsonl);
        assert_eq!(tools[2].name, "zed");
        assert_eq!(tools[2].output, Output::Text);
        assert_eq!(tools[2].resume, None);
    }

    #[test]
    fn first_run_prefers_installed_agents() {
        let found = Settings::for_installed(vec!["codex".into(), "antigravity".into()], false);
        assert_eq!(found.default.as_deref(), Some("codex"));
        assert_eq!(found.tools["t3"].enabled, Some(false));
        assert_eq!(found.tools().len(), 2);
        let none = Settings::for_installed(Vec::new(), false);
        assert_eq!(none.default.as_deref(), Some("t3"));
        assert_eq!(none.tools["t3"].enabled, Some(true));
    }
}

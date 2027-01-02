//! Command-line agents ScreenAsk can send a capture to: settings, built-in presets and runs.
//! The format is documented in docs/tools.md. T3 Code is not a command tool; the desktop
//! crate talks to it through t3-client and only reads `Settings::t3_enabled` here.

mod command;
mod history;
mod models;
mod output;
mod presets;
mod steps;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    env, fs, io,
    path::{Path, PathBuf},
};

pub use command::{open, run};
pub use history::{History, Message, history};
pub use models::{Model, SPEEDS, Usual, has_settings, models, refresh, usual};
use presets::{BUILT_IN, preset};
pub use steps::{THINKING, WRITING, step};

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
    /// Built-in voice preferences.
    #[serde(default, skip_serializing_if = "VoiceSettings::is_default")]
    pub voice: VoiceSettings,
    /// Keys this version does not know, written back unchanged.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceSettings {
    pub auto_listen: bool,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            auto_listen: true,
            extra: Map::new(),
        }
    }
}

impl VoiceSettings {
    pub fn is_default(&self) -> bool {
        self.auto_listen && self.extra.is_empty()
    }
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
    /// Models to choose from. Empty means the tool's default, or the ones it is known to have.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<String>>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// How a run's stdout becomes events and a reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Output {
    /// The whole of stdout is the reply. No session, so no follow-ups.
    Text,
    /// ScreenAsk JSON lines, such as {"delta"}, {"activity"} and {"text"}. See docs/tools.md.
    Jsonl,
    /// `claude -p --output-format stream-json`, or `json`.
    Claude,
    /// `codex exec --json`.
    Codex,
    /// `agy -p --output-format stream-json`, or `json`.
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
        Self::read(&Self::path())
    }

    /// Writes atomically and keeps keys the app does not know.
    pub fn save(&self) -> Result<()> {
        self.write(&Self::path())
    }

    fn read(path: &Path) -> Result<Self> {
        match fs::read_to_string(path) {
            // Some Windows editors and PowerShell 5 start the file with a byte order mark.
            Ok(text) => serde_json::from_str(text.trim_start_matches('\u{feff}'))
                .context("settings.json has a mistake"),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(err).context("Couldn’t read settings.json"),
        }
    }

    fn write(&self, path: &Path) -> Result<()> {
        fs::create_dir_all(path.parent().context("No settings folder")?)?;
        let temp = path.with_extension("json.tmp");
        let saved = fs::write(&temp, serde_json::to_string_pretty(self)? + "\n")
            .and_then(|()| fs::rename(&temp, path));
        if saved.is_err() {
            let _ = fs::remove_file(&temp);
        }
        saved.context("Couldn’t save settings.json")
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
            tools,
            ..Default::default()
        }
    }

    /// On unless the file turns it off.
    pub fn t3_enabled(&self) -> bool {
        self.tools.get("t3").and_then(|t| t.enabled) != Some(false)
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
    pub effort: Option<&'a str>,
    pub speed: Option<&'a str>,
}

/// What a run reports while it works.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// More of the reply, in Markdown.
    Delta(String),
    /// The agent's current step, such as "Reading main.rs". Empty when there is none.
    Activity(String),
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
    /// The reply with everything the agent wrote before it.
    pub transcript: Option<String>,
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
    use serde_json::json;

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

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("screenask-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn a_missing_file_is_the_default_with_t3_on() {
        let settings = Settings::read(&folder("missing").join("settings.json")).unwrap();
        assert_eq!(settings, Settings::default());
        assert!(settings.t3_enabled());
        for (value, on) in [
            (json!({"tools":{"t3":{}}}), true),
            (json!({"tools":{"t3":{"enabled":true}}}), true),
            (json!({"tools":{"t3":{"enabled":false}}}), false),
        ] {
            let settings: Settings = serde_json::from_value(value).unwrap();
            assert_eq!(settings.t3_enabled(), on);
        }
    }

    #[test]
    fn saving_changes_one_thing_and_keeps_unknown_keys() {
        let folder = folder("keep");
        let path = folder.join("deeper/settings.json");
        let original = json!({
            "$schema": "https://example.com/schema.json",
            "default": "claude",
            "folders": ["C:/code/site"],
            "tools": {
                "claude": {"enabled": true, "note": {"mine": [1, 2]}},
                "gemini": {"name": "Gemini CLI", "new": ["gemini", "-p", "{prompt}"], "output": "text"}
            }
        });
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, format!("\u{feff}{original}")).unwrap();
        let mut settings = Settings::read(&path).unwrap();
        settings.default = Some("gemini".into());
        settings.write(&path).unwrap();
        let mut expected = original;
        expected["default"] = "gemini".into();
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved, expected);
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_malformed_file_is_an_error_that_says_where() {
        let folder = folder("broken");
        let path = folder.join("settings.json");
        fs::create_dir_all(&folder).unwrap();
        fs::write(&path, "{\n  \"folders\": 3\n}").unwrap();
        let error = format!("{:#}", Settings::read(&path).unwrap_err());
        assert!(error.contains("line 2"), "{error}");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn voice_settings_round_trip_and_preserve_unknown_fields() {
        // Missing `voice` defaults auto_listen to true and omits the section on serialization.
        let default_settings = settings(r#"{"default":"t3"}"#);
        assert!(default_settings.voice.auto_listen);
        assert!(default_settings.voice.is_default());
        let serialized = serde_json::to_value(&default_settings).unwrap();
        assert!(serialized.get("voice").is_none());

        // Explicit auto_listen: false plus unknown top-level and nested keys survive round-trip.
        let raw = json!({
            "default": "claude",
            "futureTop": "keep-me",
            "tools": {},
            "voice": {
                "auto_listen": false,
                "futureVoice": {"nested": [1, true]}
            }
        });
        let parsed: Settings = serde_json::from_value(raw.clone()).unwrap();
        assert!(!parsed.voice.auto_listen);
        assert!(!parsed.voice.is_default());
        let out = serde_json::to_value(&parsed).unwrap();
        assert_eq!(out, raw);

        // Even with auto_listen: true, unknown fields inside `voice` are still preserved.
        let raw_extra = json!({
            "tools": {},
            "voice": {
                "auto_listen": true,
                "device": "mic-1"
            }
        });
        let parsed_extra: Settings = serde_json::from_value(raw_extra.clone()).unwrap();
        assert!(parsed_extra.voice.auto_listen);
        assert!(!parsed_extra.voice.is_default());
        assert_eq!(serde_json::to_value(&parsed_extra).unwrap(), raw_extra);
    }
}

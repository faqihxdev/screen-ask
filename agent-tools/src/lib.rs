//! Command-line agents ScreenAsk can send a capture to: settings, built-in presets and runs.
//! The format is documented in docs/tools.md. T3 Code is not a command tool; the desktop
//! crate talks to it through t3-client and only reads `Settings::t3_enabled` here.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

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
    /// Starts a new session. Placeholders: {prompt} {image} {folder} {model}.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new: Option<Vec<String>>,
    /// Continues a session. Placeholders: {prompt} {image} {folder} {model} {session}.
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
        todo!()
    }

    /// A missing file is the default settings. A malformed file is an error naming the problem.
    pub fn load() -> Result<Self> {
        todo!()
    }

    /// Writes atomically and keeps keys the app does not know.
    pub fn save(&self) -> Result<()> {
        todo!()
    }

    /// First run: enable every built-in tool `detect` finds and pick a default.
    pub fn first_run() -> Self {
        todo!()
    }

    pub fn t3_enabled(&self) -> bool {
        todo!()
    }

    /// Enabled command tools in display order: built-ins first, then custom ids.
    pub fn tools(&self) -> Vec<Tool> {
        todo!()
    }
}

/// Ids of built-in command tools installed on this computer ("claude", "codex", "antigravity").
pub fn detect() -> Vec<String> {
    todo!()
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

/// Runs the tool to completion and parses its reply. Blocks; call it from a worker thread.
pub fn run(request: &Request) -> Result<Reply> {
    let _ = request;
    todo!()
}

/// Starts the tool's `open` command detached.
pub fn open(tool: &Tool, folder: Option<&Path>, session: &str) -> Result<()> {
    let _ = (tool, folder, session);
    todo!()
}

/// The folder runs without a chosen folder use.
pub fn scratch() -> PathBuf {
    todo!()
}

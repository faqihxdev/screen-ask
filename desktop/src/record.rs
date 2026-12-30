//! What ScreenAsk keeps of a session: its captures, and the turns it sent. The turns stand in for
//! a tool's own history when there is none, and tell which capture belongs to which T3 run.
use crate::{State, tools};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use tauri::{AppHandle, Manager};

/// Long enough for follow-ups that look at the capture again.
const CAPTURE_LIFE: Duration = Duration::from_secs(3 * 24 * 60 * 60);

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Turn {
    /// The T3 run. T3 keeps the texts itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ask: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
}

fn captures(app: &AppHandle) -> Result<PathBuf> {
    Ok(app.path().app_local_data_dir()?.join("captures"))
}

/// Tools can get access to the whole folder an image is in, so each one is alone in its own.
pub fn store(app: &AppHandle, png: &[u8]) -> Result<PathBuf> {
    let folder = captures(app)?.join(uuid::Uuid::new_v4().to_string());
    let image = folder.join("capture.png");
    fs::create_dir_all(&folder)
        .and_then(|()| fs::write(&image, png))
        .context("Couldn’t save the capture.")?;
    Ok(image)
}

pub fn discard(image: &Path) {
    if let Some(folder) = image.parent() {
        let _ = fs::remove_dir_all(folder);
    }
}

/// A session's history can name any path, so only ScreenAsk's own captures are read from it.
pub fn capture(app: &AppHandle, image: &Path) -> Option<PathBuf> {
    let own = captures(app).ok()?;
    own_capture(&own, image).then(|| image.to_owned())
}

fn own_capture(own: &Path, image: &Path) -> bool {
    let Ok(rest) = image.strip_prefix(own) else {
        return false;
    };
    let mut parts = rest.components().map(|part| part.as_os_str());
    let folder = parts.next().and_then(|name| name.to_str());
    folder.is_some_and(|name| uuid::Uuid::parse_str(name).is_ok())
        && parts.next().is_some_and(|name| name == "capture.png")
        && parts.next().is_none()
        && image.is_file()
}

fn folder(app: &AppHandle) -> Option<PathBuf> {
    Some(app.path().app_local_data_dir().ok()?.join("chats"))
}

/// Session ids come from the tools, so they are not safe to use as names.
fn name(key: &str) -> String {
    let mut name = String::with_capacity(key.len() + 6);
    for byte in key.bytes() {
        if byte.is_ascii_alphanumeric() || byte == b'-' {
            name.push(byte.into());
        } else {
            name.push_str(&format!("%{byte:02x}"));
        }
    }
    name + ".jsonl"
}

pub fn key(tool: &str, session: &str) -> String {
    format!("{tool} {session}")
}

/// `before` is the session's key until this turn, which a tool may answer with a new id.
pub fn add(app: &AppHandle, before: Option<&str>, key: &str, turn: &Turn) {
    let Some(folder) = folder(app) else { return };
    let path = folder.join(name(key));
    let _ = fs::create_dir_all(&folder);
    if let Some(before) = before.filter(|before| *before != key) {
        let _ = fs::rename(folder.join(name(before)), &path);
    }
    if let Ok(line) = serde_json::to_string(turn) {
        let file = OpenOptions::new().create(true).append(true).open(path);
        let _ = file.and_then(|mut file| writeln!(file, "{line}"));
    }
}

pub fn turns(app: &AppHandle, key: &str) -> Vec<Turn> {
    let file = folder(app).and_then(|folder| File::open(folder.join(name(key))).ok());
    file.map(|file| read(BufReader::new(file)))
        .unwrap_or_default()
}

fn read(lines: impl BufRead) -> Vec<Turn> {
    lines
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str(&line).ok())
        .collect()
}

fn older(path: &Path, life: Duration) -> bool {
    let time = fs::metadata(path).and_then(|m| m.modified()).ok();
    time.and_then(|time| time.elapsed().ok())
        .is_some_and(|age| age > life)
}

/// Removes old captures, and the turns of sessions that no longer show in the capture card.
pub fn prune(app: &AppHandle) {
    let entries = |folder: Option<PathBuf>| {
        let entries = folder.and_then(|folder| fs::read_dir(folder).ok());
        entries.into_iter().flatten().flatten().map(|e| e.path())
    };
    for path in entries(captures(app).ok()) {
        if older(&path, CAPTURE_LIFE) {
            let _ = fs::remove_dir_all(path);
        }
    }
    let state = app.state::<State>();
    let kept: Vec<_> = state
        .sessions
        .lock()
        .unwrap()
        .keys()
        .map(|key| name(&key))
        .collect();
    let t3 = name(&key(tools::T3, ""));
    let t3 = t3.trim_end_matches(".jsonl");
    for path in entries(folder(app)) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        // T3 keeps the texts, so its files are only of use while there are captures.
        let gone = if name.starts_with(t3) {
            older(&path, CAPTURE_LIFE)
        } else {
            !kept.iter().any(|kept| *kept == name)
        };
        if gone {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_inside_the_folder_and_a_broken_line_costs_one_turn() {
        assert_eq!(name(&key("x", "../a:b")), "x%20%2e%2e%2fa%3ab.jsonl");
        assert_ne!(name("a b"), name("a%20b"));
        let turns = read("{\"ask\":\"Why?\",\"reply\":\"So.\",\"new\":1}\n{\"ask\":\n".as_bytes());
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].reply.as_deref(), Some("So."));
    }

    #[test]
    fn only_own_captures_are_read() {
        let own = std::env::temp_dir().join(format!("screenask-own-{}", uuid::Uuid::new_v4()));
        let folder = own.join(uuid::Uuid::new_v4().to_string());
        let image = folder.join("capture.png");
        fs::create_dir_all(&folder).unwrap();
        fs::write(&image, [1]).unwrap();
        fs::write(own.join("secret.png"), [1]).unwrap();
        assert!(own_capture(&own, &image));
        assert!(!own_capture(&own, &own.join("secret.png")));
        assert!(!own_capture(&own, &folder.join("../secret.png")));
        assert!(!own_capture(
            &own,
            Path::new("\\\\server\\share\\capture.png")
        ));
        fs::remove_dir_all(own).unwrap();
    }
}

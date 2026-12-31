//! Reads a session from the files its tool keeps, turns made outside ScreenAsk included.
//! These files are private to the tools, so records of an unknown shape are skipped.
use crate::{Output, Tool, home};
use serde_json::Value;
use std::{
    collections::HashMap,
    env,
    fs::{self, File},
    io::{BufRead, BufReader, Seek, SeekFrom},
    path::{Path, PathBuf},
};

/// A long session can take hundreds of megabytes. Its last part is enough to read.
const LONGEST: u64 = 64 * 1024 * 1024;
const MESSAGES: usize = 200;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    pub messages: Vec<Message>,
    /// There are older messages than these.
    pub cut: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message {
    pub agent: bool,
    pub text: String,
    /// None is an image without a file.
    pub images: Vec<Option<PathBuf>>,
}

/// None when the tool keeps no history ScreenAsk can read.
pub fn history(tool: &Tool, session: &str) -> Option<History> {
    // The id becomes part of a path.
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    if session.is_empty() || !session.chars().all(plain) {
        return None;
    }
    let (path, parse): (_, fn(Lines) -> Vec<Message>) = match tool.output {
        Output::Claude => (claude_file(session)?, claude),
        Output::Codex => (codex_file(session)?, codex),
        Output::Antigravity => (antigravity_file(session)?, antigravity),
        Output::Text | Output::Jsonl => return None,
    };
    let (lines, cut) = tail(&path, LONGEST)?;
    let mut history = History {
        messages: join(parse(lines)),
        cut,
    };
    let extra = history.messages.len().saturating_sub(MESSAGES);
    if extra > 0 {
        history.messages.drain(..extra);
        history.cut = true;
    }
    (!history.messages.is_empty()).then_some(history)
}

pub fn folder(variable: &str, otherwise: &str) -> PathBuf {
    env::var_os(variable)
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(otherwise))
}

fn entries(folder: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries.map(|entry| entry.path()).collect()
}

/// One folder per working folder. Its name is encoded and can be shortened, so look in each.
fn claude_file(session: &str) -> Option<PathBuf> {
    let name = format!("{session}.jsonl");
    entries(&folder("CLAUDE_CONFIG_DIR", ".claude").join("projects"))
        .into_iter()
        .map(|folder| folder.join(&name))
        .find(|file| file.is_file())
}

/// `sessions/<year>/<month>/<day>/rollout-<time>-<session>.jsonl`
fn codex_file(session: &str) -> Option<PathBuf> {
    fn search(folder: &Path, end: &str, depth: usize) -> Option<PathBuf> {
        let mut entries = entries(folder);
        entries.sort();
        entries.into_iter().rev().find_map(|path| {
            if depth > 0 && path.is_dir() {
                return search(&path, end, depth - 1);
            }
            let name = path.file_name()?.to_str()?;
            name.ends_with(end).then_some(path)
        })
    }
    let home = folder("CODEX_HOME", ".codex");
    let end = format!("-{session}.jsonl");
    ["sessions", "archived_sessions"]
        .iter()
        .find_map(|folder| search(&home.join(folder), &end, 3))
}

fn antigravity_file(session: &str) -> Option<PathBuf> {
    let logs = home()
        .join(".gemini/antigravity-cli/brain")
        .join(session)
        .join(".system_generated/logs");
    ["transcript_full.jsonl", "transcript.jsonl"]
        .iter()
        .map(|name| logs.join(name))
        .find(|file| file.is_file())
}

type Lines = Box<dyn Iterator<Item = Vec<u8>>>;

/// The end of a file from a whole line on, and whether anything comes before it.
fn tail(path: &Path, longest: u64) -> Option<(Lines, bool)> {
    let mut file = File::open(path).ok()?;
    let start = file.metadata().ok()?.len().saturating_sub(longest);
    file.seek(SeekFrom::Start(start)).ok()?;
    let lines = BufReader::new(file).split(b'\n').map_while(Result::ok);
    Some((Box::new(lines.skip(usize::from(start > 0))), start > 0))
}

fn holds(line: &[u8], word: &str) -> bool {
    line.windows(word.len()).any(|part| part == word.as_bytes())
}

/// Several texts in one turn read as one reply, as they do while they stream.
fn join(messages: Vec<Message>) -> Vec<Message> {
    let mut joined: Vec<Message> = Vec::new();
    for message in messages {
        match joined.last_mut() {
            Some(last) if last.agent && message.agent => {
                last.text.push_str("\n\n");
                last.text.push_str(&message.text);
            }
            _ => joined.push(message),
        }
    }
    joined
}

/// ScreenAsk's prompts end with the image as an @ mention.
fn asked(text: &str, mut images: Vec<Option<PathBuf>>) -> Option<Message> {
    let mut text = text.trim();
    if let Some((before, mention)) = text.rsplit_once("@\"")
        && let Some(path) = mention.strip_suffix('"')
        && !path.contains(['"', '\n'])
        && (before.is_empty() || before.ends_with('\n'))
    {
        images.push(Some(path.into()));
        text = before.trim_end();
    }
    (!text.is_empty() || !images.is_empty()).then(|| Message {
        agent: false,
        text: text.to_owned(),
        images,
    })
}

fn answered(text: &str) -> Option<Message> {
    let text = text.trim();
    (!text.is_empty()).then(|| Message {
        agent: true,
        text: text.to_owned(),
        images: Vec::new(),
    })
}

/// Records form a tree. Going back in Claude Code starts a branch, so only the path to the last
/// message counts.
fn claude(lines: Lines) -> Vec<Message> {
    struct Node {
        parent: Option<String>,
        message: Option<Message>,
    }
    let mut nodes: HashMap<String, Node> = HashMap::new();
    let mut last = None;
    for line in lines {
        if !holds(&line, "\"uuid\"") {
            continue;
        }
        let Ok(record) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        if record["isSidechain"] == true {
            continue;
        }
        let Some(id) = record["uuid"].as_str() else {
            continue;
        };
        // A compacted session goes on from a record without a parent.
        let parent = ["parentUuid", "logicalParentUuid"]
            .iter()
            .find_map(|key| record[*key].as_str());
        if matches!(record["type"].as_str(), Some("user" | "assistant")) {
            last = Some(id.to_owned());
        }
        let node = Node {
            parent: parent.map(str::to_owned),
            message: claude_message(&record),
        };
        nodes.insert(id.to_owned(), node);
    }
    let mut messages = Vec::new();
    while let Some(node) = last.and_then(|id| nodes.remove(&id)) {
        messages.extend(node.message);
        last = node.parent;
    }
    messages.reverse();
    messages
}

fn claude_message(record: &Value) -> Option<Message> {
    if record["isMeta"] == true || record["isCompactSummary"] == true {
        return None;
    }
    let content = &record["message"]["content"];
    let blocks = || content.as_array().into_iter().flatten();
    let texts = || {
        let texts: Vec<_> = blocks()
            .filter(|block| block["type"] == "text")
            .filter_map(|block| block["text"].as_str())
            .collect();
        texts.join("\n\n")
    };
    match record["type"].as_str()? {
        "assistant" => answered(&texts()),
        "user" => {
            let text = content.as_str().map_or_else(texts, str::to_owned);
            // Slash commands, shell output and notices that Claude Code writes as the user.
            let noise = [
                "<command-",
                "<local-command-",
                "<bash-",
                "<task-notification>",
                "<system-reminder>",
                "[Request interrupted",
            ];
            if noise.iter().any(|start| text.starts_with(start)) {
                return None;
            }
            let images = blocks().filter(|block| block["type"] == "image");
            asked(&text, images.map(|_| None).collect())
        }
        // Typed while Claude Code was still working.
        "attachment" => {
            let queued = &record["attachment"];
            (queued["type"] == "queued_command" && queued["commandMode"] == "prompt")
                .then(|| asked(queued["prompt"].as_str()?, Vec::new()))?
        }
        _ => None,
    }
}

fn codex(lines: Lines) -> Vec<Message> {
    let message = |line: Vec<u8>| {
        if !holds(&line, "Message\"") {
            return None;
        }
        let record: Value = serde_json::from_slice(&line).ok()?;
        let item = &record["payload"]["item"];
        if record["payload"]["type"] != "item_completed" {
            return None;
        }
        let content = item["content"].as_array()?;
        let texts: Vec<_> = content.iter().filter_map(|c| c["text"].as_str()).collect();
        let text = texts.join("\n\n");
        match item["type"].as_str()? {
            "UserMessage" => {
                let images = content.iter().filter_map(|c| match c["type"].as_str()? {
                    "local_image" => Some(c["path"].as_str().map(PathBuf::from)),
                    "image" => Some(None),
                    _ => None,
                });
                asked(&text, images.collect())
            }
            "AgentMessage" => answered(&text),
            _ => None,
        }
    };
    lines.filter_map(message).collect()
}

fn antigravity(lines: Lines) -> Vec<Message> {
    let message = |line: Vec<u8>| {
        if !holds(&line, "\"USER_INPUT\"") && !holds(&line, "\"PLANNER_RESPONSE\"") {
            return None;
        }
        let record: Value = serde_json::from_slice(&line).ok()?;
        let content = record["content"].as_str()?;
        match record["type"].as_str()? {
            "USER_INPUT" => {
                let (_, request) = content.split_once("<USER_REQUEST>")?;
                let (request, _) = request.split_once("</USER_REQUEST>")?;
                asked(request, Vec::new())
            }
            "PLANNER_RESPONSE" => answered(content),
            _ => None,
        }
    };
    lines.filter_map(message).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(parse: fn(Lines) -> Vec<Message>, text: &str) -> Vec<Message> {
        let lines: Vec<_> = text
            .lines()
            .map(|line| line.as_bytes().to_owned())
            .collect();
        join(parse(Box::new(lines.into_iter())))
    }

    fn user(text: &str, image: Option<&str>) -> Message {
        Message {
            agent: false,
            text: text.into(),
            images: image.map(|path| Some(path.into())).into_iter().collect(),
        }
    }

    #[test]
    fn claude_follows_the_branch_that_was_kept() {
        let text = concat!(
            include_str!("../fixtures/claude-history.jsonl"),
            "not json\n{\"uuid\":7}\n{\"type\":\"future\",\"uuid\":\"f\",\"message\":[]}\n",
            r#"{"uuid":"old","parentUuid":"9def6350-c127-43df-9b1a-a3e4f1f850b1","type":"user","message":{"content":"Taken back"}}"#,
            "\n",
            r#"{"uuid":"c","parentUuid":null,"logicalParentUuid":"9def6350-c127-43df-9b1a-a3e4f1f850b1","type":"system","subtype":"compact_boundary"}"#,
            "\n",
            r#"{"uuid":"s","parentUuid":"c","type":"user","isCompactSummary":true,"message":{"content":"Summary"}}"#,
            "\n",
            r#"{"uuid":"n","parentUuid":"s","type":"user","message":{"content":"<command-name>/model</command-name>"}}"#,
            "\n",
            r#"{"uuid":"u","parentUuid":"n","type":"user","message":{"content":"And this?\n\n@\"/shots/1/capture.png\""}}"#,
            "\n",
            r#"{"uuid":"x","parentUuid":"u","isSidechain":true,"type":"assistant","message":{"content":[{"type":"text","text":"Subagent"}]}}"#,
            "\n",
            r#"{"uuid":"a","parentUuid":"u","type":"assistant","message":{"content":[{"type":"text","text":"A buzzard."}]}}"#,
        );
        let messages = read(claude, text);
        assert_eq!(messages.len(), 4, "{messages:?}");
        assert!(messages[0].text.starts_with("Run the shell command"));
        assert!(messages[1].agent && messages[1].text.contains("A kestrel is"));
        assert_eq!(messages[2], user("And this?", Some("/shots/1/capture.png")));
        assert_eq!(messages[3].text, "A buzzard.");
    }

    #[test]
    fn codex_takes_messages_and_leaves_what_it_adds_itself() {
        let text = concat!(
            include_str!("../fixtures/codex-history.jsonl"),
            r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","content":[{"type":"local_image","path":"/shots/1/capture.png"},{"type":"text","text":"And this?"}]}}}"#,
        );
        let messages = read(codex, text);
        assert_eq!(messages.len(), 3, "{messages:?}");
        assert!(messages[0].text.starts_with("Run the shell command"));
        assert!(messages[1].text.starts_with("I’ll run `echo hello`"));
        assert!(messages[1].text.contains("\n\n`echo hello` printed"));
        assert_eq!(messages[2], user("And this?", Some("/shots/1/capture.png")));
    }

    #[test]
    fn antigravity_unwraps_the_request() {
        let messages = read(
            antigravity,
            include_str!("../fixtures/antigravity-history.jsonl"),
        );
        assert_eq!(messages.len(), 2);
        assert_eq!(
            messages[0].text,
            "Run the shell command 'echo hello', then tell me in three sentences what a kestrel is."
        );
        assert!(messages[1].text.contains("A kestrel is"));
    }

    #[test]
    fn a_long_file_is_read_from_its_last_whole_lines() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        std::io::Write::write_all(&mut file, b"one\ntwo\nthree\n").unwrap();
        let read = |longest| {
            let (lines, cut) = tail(file.path(), longest).unwrap();
            (lines.collect::<Vec<_>>(), cut)
        };
        assert_eq!(read(8), (vec![b"three".to_vec()], true));
        assert_eq!(read(100).0.len(), 3);
        assert!(!read(100).1);
    }
}

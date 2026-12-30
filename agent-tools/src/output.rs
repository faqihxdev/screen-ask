use crate::{
    Event, Output, Reply, Status,
    steps::{THINKING, WRITING, short, step},
};
use serde_json::{Value, json};

/// Turns a tool's stdout into events as it arrives, and into a reply once it ends.
pub(crate) struct Reader<'a> {
    output: Output,
    sink: &'a mut dyn FnMut(Event),
    /// Bytes that do not make a whole line, or a whole character of plain text, yet.
    rest: Vec<u8>,
    transcript: String,
    /// The next text starts a new paragraph.
    apart: bool,
    /// Claude Code sends each text again once it is complete.
    partial: bool,
    activity: String,
    reply: Reply,
    status: Option<String>,
    error: Option<String>,
    ended: bool,
}

impl<'a> Reader<'a> {
    pub fn new(output: Output, sink: &'a mut dyn FnMut(Event)) -> Self {
        Self {
            output,
            sink,
            rest: Vec::new(),
            transcript: String::new(),
            apart: false,
            partial: false,
            activity: String::new(),
            reply: Reply {
                status: Status::Completed,
                text: None,
                transcript: None,
                session: None,
                link: None,
            },
            status: None,
            error: None,
            ended: false,
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.rest.extend_from_slice(bytes);
        if self.output == Output::Text {
            let whole = match std::str::from_utf8(&self.rest) {
                // The rest of a character can still be on its way.
                Err(err) if err.error_len().is_none() => err.valid_up_to(),
                _ => self.rest.len(),
            };
            let text: Vec<u8> = self.rest.drain(..whole).collect();
            return self.write(&String::from_utf8_lossy(&text));
        }
        let Some(end) = self.rest.iter().rposition(|byte| *byte == b'\n') else {
            return;
        };
        let lines: Vec<u8> = self.rest.drain(..=end).collect();
        for line in lines.split(|byte| *byte == b'\n') {
            self.line(line);
        }
    }

    pub fn finish(mut self) -> Reply {
        let rest = std::mem::take(&mut self.rest);
        if self.output == Output::Text {
            self.write(&String::from_utf8_lossy(&rest));
            self.reply.text = filled(&self.transcript);
        } else {
            self.line(&rest);
        }
        match self.output {
            Output::Jsonl => {
                self.reply.text = self.reply.text.take().or_else(|| filled(&self.transcript));
                self.reply.status = match self.status.as_deref() {
                    Some("waiting") => Status::Waiting,
                    Some("failed") => failed(self.reply.text.clone()),
                    _ => Status::Completed,
                };
            }
            // Codex also reports retries and warnings as errors, so one counts only when no turn ends.
            Output::Codex if !self.ended && self.error.is_some() => {
                self.reply.status = failed(self.error.take());
            }
            _ => {}
        }
        self.reply.transcript = match self.output {
            // The last `text` takes the place of the deltas.
            Output::Jsonl => self.reply.text.clone(),
            _ => transcript(&self.transcript, &self.reply),
        };
        self.reply
    }

    fn line(&mut self, line: &[u8]) {
        let Ok(value) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        match self.output {
            Output::Text => {}
            Output::Jsonl => self.jsonl(&value),
            Output::Claude => self.claude(&value),
            Output::Codex => self.codex(&value),
            Output::Antigravity => self.antigravity(&value),
        }
    }

    fn write(&mut self, text: &str) {
        let start = if self.transcript.trim().is_empty() {
            self.transcript.clear();
            text.trim_start()
        } else {
            text
        };
        if start.is_empty() {
            return;
        }
        let gap = std::mem::take(&mut self.apart) && !self.transcript.is_empty();
        let text = if gap {
            format!("\n\n{start}")
        } else {
            start.to_owned()
        };
        self.transcript.push_str(&text);
        (self.sink)(Event::Delta(text));
    }

    fn act(&mut self, activity: String) {
        if activity != self.activity {
            self.activity.clone_from(&activity);
            (self.sink)(Event::Activity(activity));
        }
    }

    fn compose(&mut self, text: &str) {
        self.act(WRITING.into());
        self.write(text);
    }

    fn jsonl(&mut self, line: &Value) {
        if let Some(delta) = line["delta"].as_str() {
            self.write(delta);
        }
        if let Some(activity) = line["activity"].as_str() {
            self.act(short(activity));
        }
        for (key, slot) in [
            ("text", &mut self.reply.text),
            ("session", &mut self.reply.session),
            ("link", &mut self.reply.link),
            ("status", &mut self.status),
        ] {
            if let Some(value) = text(line, key) {
                *slot = Some(value);
            }
        }
    }

    fn claude(&mut self, message: &Value) {
        // The `verbose` setting turns a single result object into an array of messages.
        if let Value::Array(messages) = message {
            for message in messages {
                self.claude(message);
            }
            return;
        }
        // Subagents report through the same stream.
        if message["parent_tool_use_id"].is_string() {
            return;
        }
        match message["type"].as_str() {
            Some("system") if message["status"] == "requesting" => self.act(THINKING.into()),
            Some("stream_event") => {
                let event = &message["event"];
                match event["type"].as_str() {
                    Some("content_block_start") => match event["content_block"]["type"].as_str() {
                        Some("text") => self.apart = true,
                        Some("thinking") => self.act(THINKING.into()),
                        _ => {}
                    },
                    Some("content_block_delta") => {
                        if let Some(text) = event["delta"]["text"].as_str() {
                            self.partial = true;
                            self.compose(text);
                        }
                    }
                    _ => {}
                }
            }
            Some("assistant") => {
                for block in message["message"]["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                {
                    match block["type"].as_str() {
                        Some("text") if !std::mem::take(&mut self.partial) => {
                            self.apart = true;
                            self.compose(block["text"].as_str().unwrap_or_default());
                        }
                        Some("tool_use") => {
                            let tool = block["name"].as_str().unwrap_or_default();
                            self.act(step(tool, &block["input"]));
                        }
                        _ => {}
                    }
                }
            }
            Some("result") => {
                self.reply.session = text(message, "session_id");
                self.reply.text = text(message, "result");
                let denials = message["permission_denials"].as_array();
                self.reply.status = if message["is_error"] == true {
                    failed(self.reply.text.take())
                } else if denials.is_some_and(|denials| !denials.is_empty()) {
                    Status::Waiting
                } else {
                    Status::Completed
                };
            }
            _ => {}
        }
    }

    fn codex(&mut self, event: &Value) {
        let item = &event["item"];
        match event["type"].as_str() {
            Some("thread.started") => self.reply.session = text(event, "thread_id"),
            Some("turn.started") => self.act(THINKING.into()),
            // `codex exec` has no text deltas. Each message comes whole.
            Some("item.completed") if item["type"] == "agent_message" => {
                if let Some(text) = text(item, "text") {
                    self.apart = true;
                    self.write(&text);
                    self.act(THINKING.into());
                    self.reply.text = Some(text);
                }
            }
            Some("item.completed") if item["type"] != "error" => self.act(THINKING.into()),
            Some("item.started") => self.codex_step(item),
            Some("error") => self.error = text(event, "message"),
            Some("turn.completed") => {
                self.ended = true;
                // Codex takes a few more seconds to save the session and exit.
                self.act("Finishing".into());
            }
            Some("turn.failed") => {
                self.ended = true;
                self.reply.status = failed(text(&event["error"], "message"));
            }
            _ => {}
        }
    }

    fn codex_step(&mut self, item: &Value) {
        let activity = match item["type"].as_str() {
            Some("reasoning") => THINKING.into(),
            Some("file_change") => {
                step("file_change", &json!({"path": item["changes"][0]["path"]}))
            }
            Some("mcp_tool_call") => step(item["tool"].as_str().unwrap_or_default(), &Value::Null),
            Some(kind @ ("command_execution" | "web_search" | "todo_list")) => step(kind, item),
            _ => return,
        };
        self.act(activity);
    }

    fn antigravity(&mut self, event: &Value) {
        let update = &event["step_update"];
        // `--output-format json` prints the result alone.
        let result = match event["event"].as_str() {
            Some("result") => &event["result"],
            Some("step_update") => {
                if update["step_type"] == "tool" && update["state"] == "ACTIVE" {
                    let tool = update["tool_name"].as_str().unwrap_or_default();
                    self.act(step(tool, &update["tool_info"]["parameters"]));
                } else if update["step_type"] == "tool" || update["step_type"] == "user_input" {
                    self.act(THINKING.into());
                }
                if let Some(delta) = update["text_delta"].as_str() {
                    self.compose(delta);
                }
                if update["step_type"] == "agent_response" && update["state"] == "DONE" {
                    self.apart = true;
                }
                return;
            }
            Some(_) => return,
            None => event,
        };
        self.reply.session = text(result, "conversation_id");
        self.reply.text = text(result, "response");
        self.reply.status = match result["status"].as_str() {
            Some("SUCCESS") => Status::Completed,
            Some("WAITING") => Status::Waiting,
            _ => failed(text(result, "error")),
        };
    }
}

/// Everything the agent wrote, unless its reply says something else.
fn transcript(written: &str, reply: &Reply) -> Option<String> {
    let written = written.trim();
    // Claude Code also writes its errors as text.
    let written = match &reply.status {
        Status::Failed(error) => written.strip_suffix(error.as_str()).unwrap_or(written),
        _ => written,
    };
    match &reply.text {
        Some(text) if !written.ends_with(text.as_str()) => Some(text.clone()),
        _ => filled(written),
    }
}

fn filled(text: &str) -> Option<String> {
    Some(text.trim().to_owned()).filter(|text| !text.is_empty())
}

fn text(value: &Value, key: &str) -> Option<String> {
    value[key].as_str().and_then(filled)
}

fn failed(message: Option<String>) -> Status {
    Status::Failed(message.unwrap_or_else(|| "The run failed.".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "00000000-0000-4000-8000-000000000001";

    /// Feeds a few bytes at a time, as a pipe would. Returns the streamed text and the steps too.
    fn read(output: Output, stdout: &str) -> (Reply, String, Vec<String>) {
        let (mut written, mut steps) = (String::new(), Vec::new());
        let mut sink = |event| match event {
            Event::Delta(text) => written.push_str(&text),
            Event::Activity(activity) => steps.push(activity),
        };
        let mut reader = Reader::new(output, &mut sink);
        for bytes in stdout.as_bytes().chunks(7) {
            reader.feed(bytes);
        }
        (reader.finish(), written, steps)
    }

    #[test]
    fn claude_streams_text_and_steps() {
        let (reply, written, steps) = read(
            Output::Claude,
            include_str!("../fixtures/claude-stream.jsonl"),
        );
        assert_eq!(reply.status, Status::Completed);
        assert_eq!(reply.session.as_deref(), Some(ID));
        assert!(written.starts_with("The shell command printed `hello`.\n\nA kestrel"));
        assert_eq!(reply.text.as_deref(), Some(written.as_str()));
        assert_eq!(reply.transcript, reply.text);
        assert_eq!(
            steps,
            [
                "Thinking",
                "Print hello via shell echo",
                "Thinking",
                "Writing"
            ]
        );
    }

    #[test]
    fn claude_keeps_text_between_steps_and_waits_after_a_denial() {
        let (reply, written, steps) = read(
            Output::Claude,
            include_str!("../fixtures/claude-stream-denied.jsonl"),
        );
        assert_eq!(reply.status, Status::Waiting);
        let text = reply.text.unwrap();
        assert!(text.starts_with("I couldn't create `hello.txt`."));
        assert!(written.starts_with("I'll read note.txt first"));
        assert!(written.contains("before anything else.\n\n`note.txt` doesn't exist"));
        assert!(written.ends_with(&text));
        assert_eq!(reply.transcript.as_deref(), Some(written.as_str()));
        for step in ["Reading note.txt", "Writing hello.txt"] {
            assert!(steps.iter().any(|s| s == step), "{steps:?}");
        }
    }

    #[test]
    fn claude_errors_are_not_replies() {
        let (reply, ..) = read(
            Output::Claude,
            include_str!("../fixtures/claude-stream-error.jsonl"),
        );
        assert_eq!(
            reply.status,
            Status::Failed("There's an issue with the selected model (nope-1). It may not exist or you may not have access to it.".into())
        );
        assert_eq!((reply.text, reply.transcript), (None, None));
    }

    #[test]
    fn claude_without_streaming_still_gives_a_result() {
        let done = format!(r#"{{"type":"result","result":"Green","session_id":"{ID}"}}"#);
        for stdout in [done.clone(), format!(r#"[{{"type":"system"}},{done}]"#)] {
            let (reply, ..) = read(Output::Claude, &stdout);
            assert_eq!(reply.status, Status::Completed);
            assert_eq!(reply.session.as_deref(), Some(ID));
            assert_eq!(reply.transcript.as_deref(), Some("Green"));
        }
    }

    #[test]
    fn codex_streams_each_message_and_command() {
        let (reply, written, steps) = read(
            Output::Codex,
            include_str!("../fixtures/codex-stream.jsonl"),
        );
        assert_eq!(reply.status, Status::Completed);
        assert_eq!(reply.session.as_deref(), Some(ID));
        let text = reply.text.unwrap();
        assert!(text.starts_with("`echo hello` printed `hello`."));
        assert!(written.starts_with("I’ll run `echo hello`"));
        assert!(written.ends_with(&format!("\n\n{text}")));
        assert!(steps.contains(&"Running echo hello".into()), "{steps:?}");
    }

    #[test]
    fn codex_errors_count_only_when_no_turn_ends() {
        let error = include_str!("../fixtures/codex-error.jsonl");
        let message =
            "The 'nope-1' model is not supported when using Codex with a ChatGPT account.";
        let failed = Status::Failed(message.into());
        assert_eq!(read(Output::Codex, error).0.status, failed);
        let (cut_short, _) = error.split_once(r#"{"type":"turn.failed""#).unwrap();
        assert_eq!(read(Output::Codex, cut_short).0.status, failed);
    }

    #[test]
    fn antigravity_streams_or_prints_one_result() {
        let (reply, written, steps) = read(
            Output::Antigravity,
            include_str!("../fixtures/antigravity-stream.jsonl"),
        );
        assert_eq!(reply.status, Status::Completed);
        assert_eq!(reply.session.as_deref(), Some(ID));
        assert_eq!(reply.text.as_deref(), Some(written.trim()));
        assert_eq!(
            steps,
            ["Thinking", "Running echo hello", "Thinking", "Writing"]
        );

        let (reply, ..) = read(
            Output::Antigravity,
            include_str!("../fixtures/antigravity.json"),
        );
        assert_eq!(reply.transcript.as_deref(), Some("Green"));
        assert_eq!(reply.session.as_deref(), Some(ID));
        let (reply, ..) = read(
            Output::Antigravity,
            include_str!("../fixtures/antigravity-error.json"),
        );
        assert!(
            matches!(&reply.status, Status::Failed(m) if m.starts_with("invalid model selection"))
        );
        assert_eq!((reply.text, reply.session), (None, None));
    }

    #[test]
    fn jsonl_streams_deltas_and_keeps_the_last_value_of_each_key() {
        let (reply, written, steps) = read(
            Output::Jsonl,
            "starting\n{\"session\":\"a\",\"activity\":\"Reading notes\"}\n{\"delta\":\"One \"}\n{\"delta\":\"two é\"}\n{\"status\":\"waiting\"}\n{\"link\":\"https://example.com\"}\n",
        );
        assert_eq!(written, "One two é");
        assert_eq!(steps, ["Reading notes"]);
        assert_eq!(reply.text.as_deref(), Some("One two é"));
        assert_eq!(reply.status, Status::Waiting);
        assert_eq!(reply.session.as_deref(), Some("a"));
        assert_eq!(reply.link.as_deref(), Some("https://example.com"));

        let (reply, ..) = read(
            Output::Jsonl,
            "{\"delta\":\"Draft: **done**\"}\n{\"text\":\"old\"}\n{\"text\":\"**done**\"}",
        );
        assert_eq!(reply.transcript.as_deref(), Some("**done**"));
    }

    #[test]
    fn text_is_all_of_stdout_and_never_splits_a_character() {
        let (reply, written, _) = read(Output::Text, "\nOne\n\n日本語 Two\r\n");
        assert_eq!(reply.text.as_deref(), Some("One\n\n日本語 Two"));
        assert_eq!(written.trim(), "One\n\n日本語 Two");
        assert_eq!(read(Output::Text, " \n").0.text, None);
    }
}

use crate::{Output, Reply, Status};
use serde_json::Value;

impl Output {
    pub(crate) fn parse(self, stdout: &str) -> Reply {
        let mut reply = Reply {
            status: Status::Completed,
            text: None,
            session: None,
            link: None,
        };
        match self {
            Self::Text => reply.text = filled(stdout),
            Self::Jsonl => jsonl(stdout, &mut reply),
            Self::Claude => claude(stdout, &mut reply),
            Self::Codex => codex(stdout, &mut reply),
            Self::Antigravity => antigravity(stdout, &mut reply),
        }
        reply
    }
}

fn filled(text: &str) -> Option<String> {
    Some(text.trim().to_owned()).filter(|text| !text.is_empty())
}

fn text(value: &Value, key: &str) -> Option<String> {
    value[key].as_str().and_then(filled)
}

fn lines(stdout: &str) -> impl Iterator<Item = Value> {
    stdout
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
}

fn failed(message: Option<String>) -> Status {
    Status::Failed(message.unwrap_or_else(|| "The run failed.".into()))
}

fn jsonl(stdout: &str, reply: &mut Reply) {
    let mut status = None;
    for line in lines(stdout) {
        for (key, slot) in [
            ("text", &mut reply.text),
            ("session", &mut reply.session),
            ("link", &mut reply.link),
            ("status", &mut status),
        ] {
            if let Some(value) = text(&line, key) {
                *slot = Some(value);
            }
        }
    }
    reply.status = match status.as_deref() {
        Some("waiting") => Status::Waiting,
        Some("failed") => failed(reply.text.clone()),
        _ => Status::Completed,
    };
}

fn claude(stdout: &str, reply: &mut Reply) {
    // The `verbose` setting turns the single result object into an array of messages.
    let result = match serde_json::from_str(stdout) {
        Ok(Value::Array(messages)) => messages.into_iter().rfind(|m| m["type"] == "result"),
        Ok(value) => Some(value),
        Err(_) => lines(stdout).filter(|m| m["type"] == "result").last(),
    };
    let Some(result) = result else { return };
    reply.session = text(&result, "session_id");
    reply.text = text(&result, "result");
    if result["is_error"] == true {
        reply.status = failed(reply.text.take());
    } else if result["permission_denials"]
        .as_array()
        .is_some_and(|denials| !denials.is_empty())
    {
        reply.status = Status::Waiting;
    }
}

fn codex(stdout: &str, reply: &mut Reply) {
    // Codex also reports retries and warnings as errors, so one counts only when no turn ends.
    let mut error = None;
    let mut ended = false;
    for event in lines(stdout) {
        match event["type"].as_str() {
            Some("thread.started") => reply.session = text(&event, "thread_id"),
            Some("item.completed") if event["item"]["type"] == "agent_message" => {
                reply.text = text(&event["item"], "text").or(reply.text.take());
            }
            Some("error") => error = text(&event, "message"),
            Some("turn.completed") => ended = true,
            Some("turn.failed") => {
                ended = true;
                reply.status = failed(text(&event["error"], "message"));
            }
            _ => {}
        }
    }
    if !ended && error.is_some() {
        reply.status = failed(error);
    }
}

fn antigravity(stdout: &str, reply: &mut Reply) {
    let Some(result) = serde_json::from_str(stdout)
        .ok()
        .or_else(|| lines(stdout).last())
    else {
        return;
    };
    reply.session = text(&result, "conversation_id");
    reply.text = text(&result, "response");
    reply.status = match result["status"].as_str() {
        Some("SUCCESS") => Status::Completed,
        Some("WAITING") => Status::Waiting,
        _ => failed(text(&result, "error")),
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "00000000-0000-4000-8000-000000000001";

    fn check(output: Output, stdout: &str, status: Status, text: Option<&str>) {
        let reply = output.parse(stdout);
        assert_eq!(reply.status, status);
        assert_eq!(reply.text.as_deref(), text);
        assert_eq!(reply.session.as_deref(), Some(ID));
    }

    #[test]
    fn claude_results() {
        let done = include_str!("../fixtures/claude.json");
        check(Output::Claude, done, Status::Completed, Some("Green"));
        check(
            Output::Claude,
            &format!(r#"[{{"type":"system"}},{done}]"#),
            Status::Completed,
            Some("Green"),
        );
        check(
            Output::Claude,
            include_str!("../fixtures/claude-denied.json"),
            Status::Waiting,
            Some(
                "I couldn't create `hello.txt` because permission to write the file wasn't granted. If you approve the write, I can try again.",
            ),
        );
        check(
            Output::Claude,
            include_str!("../fixtures/claude-error.json"),
            Status::Failed("There's an issue with the selected model (nope-1). It may not exist or you may not have access to it.".into()),
            None,
        );
    }

    #[test]
    fn codex_events() {
        check(
            Output::Codex,
            include_str!("../fixtures/codex.jsonl"),
            Status::Completed,
            Some("done"),
        );
        let error = include_str!("../fixtures/codex-error.jsonl");
        let message =
            "The 'nope-1' model is not supported when using Codex with a ChatGPT account.";
        let failed = Status::Failed(message.into());
        check(Output::Codex, error, failed.clone(), None);
        let (cut_short, _) = error.split_once(r#"{"type":"turn.failed""#).unwrap();
        check(Output::Codex, cut_short, failed, None);
    }

    #[test]
    fn antigravity_results() {
        check(
            Output::Antigravity,
            include_str!("../fixtures/antigravity.json"),
            Status::Completed,
            Some("Green"),
        );
        let reply = Output::Antigravity.parse(include_str!("../fixtures/antigravity-error.json"));
        assert!(
            matches!(&reply.status, Status::Failed(m) if m.starts_with("invalid model selection"))
        );
        assert_eq!((reply.text, reply.session), (None, None));
    }

    #[test]
    fn jsonl_keeps_the_last_value_of_each_key() {
        let reply = Output::Jsonl.parse(
            "starting\n{\"session\":\"a\",\"text\":\"draft\"}\n{\"text\":\"**done**\",\"status\":\"waiting\"}\n{\"link\":\"https://example.com\"}\n",
        );
        assert_eq!(
            reply,
            Reply {
                status: Status::Waiting,
                text: Some("**done**".into()),
                session: Some("a".into()),
                link: Some("https://example.com".into()),
            }
        );
    }

    #[test]
    fn text_is_all_of_stdout() {
        let reply = Output::Text.parse("\nOne\n\nTwo\r\n");
        assert_eq!(reply.text.as_deref(), Some("One\n\nTwo"));
        assert_eq!(reply.status, Status::Completed);
        assert_eq!(Output::Text.parse(" \n").text, None);
    }
}

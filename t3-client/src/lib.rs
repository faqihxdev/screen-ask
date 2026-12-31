mod directory;
mod follow;
mod pairing;
mod quick;
pub use directory::{Directory, Thread};
pub use follow::{Message, Progress, Step, asked, quick_prompt};
pub use quick::{Model, QuickModel};
mod rpc;
#[cfg(feature = "perf")]
pub use rpc::measure_delivery;
mod store;

use anyhow::{Context, Result, ensure};
pub use rpc::Client;
use rpc::field;
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::Arc;
use url::Url;
use uuid::Uuid;

#[derive(Clone, Serialize)]
pub struct Project {
    pub id: String,
    pub title: String,
}

#[derive(Clone)]
pub enum Destination {
    New(Option<Project>),
    Reply(Thread),
    Quick(QuickModel),
}

impl Destination {
    pub fn project(&self) -> Option<&Project> {
        match self {
            Self::New(project) => project.as_ref(),
            Self::Reply(thread) => thread.project.as_ref(),
            Self::Quick(_) => None,
        }
    }
}

#[derive(Debug)]
pub struct Unconfirmed;

impl std::fmt::Display for Unconfirmed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Unconfirmed thread reply")
    }
}

/// There is no stored connection, or the user keeps it from this app.
#[derive(Debug)]
pub struct Unreadable;

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Connect from the ScreenAsk menu.")
    }
}

pub struct Submission {
    pub destination: Destination,
    pub message: String,
    pub png: Arc<Vec<u8>>,
    pub request_id: Uuid,
}

#[derive(Clone)]
pub struct Launch {
    pub thread_id: String,
    pub run_id: String,
    pub link: Option<String>,
}

pub struct Update {
    pub status: String,
    /// Everything it wrote in the run.
    pub text: Option<String>,
}

/// Only connecting again helps.
pub fn expired(error: &anyhow::Error) -> bool {
    error.is::<Unreadable>()
        || matches!(
            error.downcast_ref::<ureq::Error>(),
            Some(ureq::Error::StatusCode(401 | 403))
        )
}

fn deep_link(raw: &str) -> Option<String> {
    let url = Url::parse(raw).ok()?;
    let mut parts = url.path_segments()?;
    if url.scheme() != "https" || url.host_str()? != "app.t3.codes" || parts.next()? != "threads" {
        return None;
    }
    let env = Uuid::parse_str(parts.next()?).ok()?;
    let id = parts.next()?;
    if id.is_empty() || parts.next().is_some() {
        return None;
    }
    Some(format!("t3code://threads/{env}/{id}"))
}

/// The first line of a message, as a title for its thread.
pub fn title(message: &str) -> String {
    let line = message.lines().next().unwrap_or_default();
    line.trim().chars().take(72).collect()
}

impl Submission {
    pub fn title(&self) -> String {
        match &self.destination {
            Destination::Reply(t) => t.title.clone(),
            Destination::New(_) | Destination::Quick(_) => title(&self.message),
        }
    }

    fn arguments(&self, attachment: &str) -> Value {
        let mut args = json!({"message":self.message,
            "attachments":[{"id":attachment,"name":"selection.png","type":"image","mimeType":"image/png","sizeBytes":self.png.len()}]});
        match &self.destination {
            Destination::Reply(thread) => args["threadId"] = thread.id.clone().into(),
            Destination::New(_) | Destination::Quick(_) => {
                args["title"] = self.title().into();
                args["clientRequestId"] = self.request_id.simple().to_string().into();
                if let Some(p) = self.destination.project() {
                    args["projectId"] = p.id.clone().into();
                } else {
                    args["scratch"] = true.into();
                }
                if let Destination::Quick(model) = &self.destination {
                    args["modelSelection"] = json!(model);
                    args["message"] = quick_prompt(&self.message).into();
                }
            }
        }
        args
    }
}

impl Client {
    pub fn launch(&mut self, request: &Submission) -> Result<Launch> {
        let reply=self.tool("t3_attachment_prepare_upload",json!({"upload":{"name":"selection.png","type":"image","mimeType":"image/png","sizeBytes":request.png.len()}}))?;
        let id = field(&reply, "attachmentId")?;
        let sent = self
            .upload(field(&reply, "relativeUrl")?, &request.png)
            .and_then(|_| {
                let args = request.arguments(id);
                match &request.destination {
                    Destination::New(_) | Destination::Quick(_) => {
                        let result = self.tool("t3_thread_launch", args)?;
                        launch_result(&result, None)
                    }
                    Destination::Reply(t) => {
                        // Attachment replies have no idempotency key. A lost response may mean delivery succeeded.
                        self.tool("t3_thread_send_attachments", args)
                            .and_then(|result| launch_result(&result, Some(t)))
                            .context(Unconfirmed)
                    }
                }
            });
        if sent.is_err() {
            let _ = self.tool("t3_attachment_discard", json!({"attachmentId":id}));
        }
        sent
    }

    /// Continues a thread with text only.
    pub fn send(&mut self, thread: &str, link: Option<&str>, message: &str) -> Result<Launch> {
        // As with attachments, a lost response may mean delivery succeeded.
        self.tool(
            "t3_thread_send",
            json!({"threadId":thread,"message":message}),
        )
        .and_then(|result| {
            let sent = launch_result(&result, None)?;
            ensure!(sent.thread_id == thread, "Unexpected thread");
            Ok(Launch {
                link: sent.link.or(link.map(str::to_owned)),
                ..sent
            })
        })
        .context(Unconfirmed)
    }
}

fn launch_result(result: &Value, target: Option<&Thread>) -> Result<Launch> {
    let id = field(result, "threadId")?;
    if let Some(t) = target {
        ensure!(t.id == id, "Unexpected thread");
    }
    Ok(Launch {
        thread_id: id.into(),
        run_id: field(result, "runId")?.into(),
        link: result["link"]
            .as_str()
            .and_then(deep_link)
            .or_else(|| target?.link.clone()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uses_project_defaults_and_stable_retry() {
        let mut req = Submission {
            destination: Destination::New(None),
            message: format!("{}\nsecond", "🌎".repeat(75)),
            png: vec![1, 2].into(),
            request_id: Uuid::new_v4(),
        };
        let first = req.arguments("a");
        assert_eq!(first["scratch"], true);
        assert_eq!(first["title"].as_str().unwrap().chars().count(), 72);
        req.destination = Destination::New(Some(Project {
            id: "p".into(),
            title: "Example".into(),
        }));
        let second = req.arguments("b");
        assert_eq!(second["projectId"], "p");
        for field in [
            "scratch",
            "runtimeMode",
            "interactionMode",
            "modelSelection",
        ] {
            assert!(second.get(field).is_none())
        }
        assert_eq!(first["clientRequestId"], second["clientRequestId"]);
    }
    #[test]
    fn reply_attaches_to_exact_thread_and_retains_its_link() {
        let thread = Thread {
            id: "t".into(),
            title: "Test".into(),
            project: None,
            link: Some("link".into()),
            updated: String::new(),
            status: String::new(),
            quiet: false,
        };
        let result = json!({"threadId":"t","runId":"r"});
        assert_eq!(
            launch_result(&result, Some(&thread))
                .unwrap()
                .link
                .as_deref(),
            Some("link")
        );
        assert!(launch_result(&json!({"threadId":"other","runId":"r"}), Some(&thread)).is_err());
        let req = Submission {
            destination: Destination::Reply(thread),
            message: "Follow up".into(),
            png: vec![1, 2].into(),
            request_id: Uuid::new_v4(),
        };
        assert_eq!(
            req.arguments("a"),
            json!({"threadId":"t","message":"Follow up","attachments":[{"id":"a","name":"selection.png","type":"image","mimeType":"image/png","sizeBytes":2}]})
        );
    }

    #[test]
    fn restricts_links() {
        let env = Uuid::new_v4();
        assert!(deep_link("file:///bad").is_none());
        assert!(deep_link("https://app.t3.codes/threads/no/x").is_none());
        assert_eq!(
            deep_link(&format!("https://app.t3.codes/threads/{env}/a%20b")).unwrap(),
            format!("t3code://threads/{env}/a%20b")
        );
    }
}

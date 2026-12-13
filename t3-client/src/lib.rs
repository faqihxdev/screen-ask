mod pairing;
mod rpc;
mod store;

use anyhow::{Context, Result, ensure};
pub use rpc::Client;
use rpc::field;
use serde::Serialize;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

#[derive(Clone, Serialize)]
pub struct Project {
    pub id: String,
    pub title: String,
}

pub struct Submission {
    pub project: Option<Project>,
    pub message: String,
    pub png: Vec<u8>,
    pub request_id: Uuid,
}

pub struct Launch {
    pub thread_id: String,
    pub run_id: String,
    pub link: Option<String>,
}

pub struct Update {
    pub status: String,
    pub answer: Option<String>,
}

pub fn expired(error: &anyhow::Error) -> bool {
    matches!(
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

impl Submission {
    fn arguments(&self, attachment: &str) -> Value {
        let title: String = self
            .message
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .chars()
            .take(72)
            .collect();
        let mut args = json!({"message":self.message,"title":title,"clientRequestId":self.request_id.simple().to_string(),
        "attachments":[{"id":attachment,"name":"selection.png","type":"image","mimeType":"image/png","sizeBytes":self.png.len()}]});
        if let Some(p) = &self.project {
            args["projectId"] = p.id.clone().into();
        } else {
            args["scratch"] = true.into();
        }
        args
    }
}

impl Client {
    pub fn projects(&mut self) -> Result<Vec<Project>> {
        let mut projects = vec![];
        let mut cursor = 0;
        loop {
            let page = self.tool("t3_project_list", json!({"cursor":cursor,"limit":100}))?;
            for p in page["projects"].as_array().context("Invalid projects")? {
                if p["archivedAt"].is_string()
                    || p["deletedAt"].is_string()
                    || p["title"] == "Scratch"
                {
                    continue;
                }
                projects.push(Project {
                    id: field(p, "id")?.into(),
                    title: field(p, "title")?.into(),
                });
            }
            if page["nextCursor"].is_null() {
                break;
            }
            let next = page["nextCursor"]
                .as_u64()
                .context("Invalid project cursor.")?;
            ensure!(next > cursor, "Invalid project cursor.");
            cursor = next;
        }
        Ok(projects)
    }

    pub fn launch(&mut self, request: &Submission) -> Result<Launch> {
        let reply=self.tool("t3_attachment_prepare_upload",json!({"upload":{"name":"selection.png","type":"image","mimeType":"image/png","sizeBytes":request.png.len()}}))?;
        let id = field(&reply, "attachmentId")?;
        let sent = self
            .upload(field(&reply, "relativeUrl")?, &request.png)
            .and_then(|_| self.tool("t3_thread_launch", request.arguments(id)));
        if sent.is_err() {
            let _ = self.tool("t3_attachment_discard", json!({"attachmentId":id}));
        }
        let result = sent?;
        Ok(Launch {
            thread_id: field(&result, "threadId")?.into(),
            run_id: field(&result, "runId")?.into(),
            link: result["link"].as_str().and_then(deep_link),
        })
    }

    pub fn read(&mut self, launch: &Launch) -> Result<Update> {
        let data = self.tool(
            "t3_thread_read",
            json!({"threadId":launch.thread_id,"limit":8,"maxCharsPerItem":600}),
        )?;
        update(&data, &launch.run_id)
    }
}

fn update(data: &Value, run_id: &str) -> Result<Update> {
    let run = data["recentRuns"]
        .as_array()
        .context("Missing runs")?
        .iter()
        .find(|r| r["runId"] == run_id)
        .context("Run unavailable")?;
    let answer = data["items"]
        .as_array()
        .context("Missing messages")?
        .iter()
        .filter(|i| {
            i["type"] == "assistant_message" && i["runId"] == run_id && i["text"].is_string()
        })
        .max_by_key(|i| i["position"].as_u64())
        .and_then(|i| i["text"].as_str())
        .map(String::from);
    Ok(Update {
        status: field(run, "status")?.into(),
        answer,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uses_project_defaults_and_stable_retry() {
        let mut req = Submission {
            project: None,
            message: format!("{}\nsecond", "🌎".repeat(75)),
            png: vec![1, 2],
            request_id: Uuid::new_v4(),
        };
        let first = req.arguments("a");
        assert_eq!(first["scratch"], true);
        assert_eq!(first["title"].as_str().unwrap().chars().count(), 72);
        req.project = Some(Project {
            id: "p".into(),
            title: "Example".into(),
        });
        let second = req.arguments("b");
        assert_eq!(second["projectId"], "p");
        for field in ["scratch", "runtimeMode", "interactionMode"] {
            assert!(second.get(field).is_none())
        }
        assert_eq!(first["clientRequestId"], second["clientRequestId"]);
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
    #[test]
    fn selects_last_answer_for_own_run() {
        let data = json!({"recentRuns":[{"runId":"r","status":"completed"}],"items":[
        {"type":"assistant_message","runId":"r","text":"yes","position":3},
        {"type":"assistant_message","runId":"r","text":"old","position":1},
        {"type":"assistant_message","runId":"x","text":"other","position":5}]});
        assert_eq!(update(&data, "r").unwrap().answer.unwrap(), "yes");
    }
}

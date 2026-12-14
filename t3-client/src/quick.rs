use crate::{Client, Launch};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct QuickModel {
    pub instance_id: String,
    pub model: String,
    pub options: BTreeMap<String, Value>,
}

#[derive(Serialize, Clone)]
pub struct Model {
    pub instance: String,
    pub provider: String,
    pub id: String,
    pub label: String,
    pub favorite: bool,
    pub options: Vec<Value>,
}

impl Model {
    pub fn accepts(&self, selection: &QuickModel) -> bool {
        self.instance == selection.instance_id
            && self.id == selection.model
            && selection.options.iter().all(|(key, value)| {
                self.options.iter().any(|opt| {
                    opt["id"] == *key
                        && opt["values"]
                            .as_array()
                            .is_some_and(|values| values.contains(value))
                })
            })
    }
}

impl Client {
    pub fn models(&mut self, search: &str) -> Result<Vec<Model>> {
        let args = if search.is_empty() {
            json!({})
        } else {
            json!({"search":search})
        };
        let catalog = self.tool("orchestrator_capabilities", args)?;
        let mut models = Vec::new();
        for provider in catalog["providers"].as_array().context("No providers")? {
            let Some(instance) = provider["providerInstanceId"].as_str() else {
                continue;
            };
            for model in provider["models"].as_array().into_iter().flatten() {
                let Some(id) = model["id"].as_str() else {
                    continue;
                };
                models.push(Model {
                    instance: instance.into(),
                    provider: provider["displayName"].as_str().unwrap_or(instance).into(),
                    id: id.into(),
                    label: model["label"].as_str().unwrap_or(id).into(),
                    favorite: model["favorite"] == true,
                    options: model["options"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|o| {
                            matches!(
                                o["id"].as_str(),
                                Some(
                                    "effort"
                                        | "reasoningEffort"
                                        | "thought_level"
                                        | "variant"
                                        | "fastMode"
                                        | "serviceTier"
                                )
                            )
                        })
                        .cloned()
                        .collect(),
                });
            }
        }
        models.sort_by_key(|m| !m.favorite);
        Ok(models)
    }

    pub fn settle_answer(&mut self, launch: &Launch) -> Result<bool> {
        let data = self.tool(
            "t3_thread_read",
            json!({"threadId":launch.thread_id,"limit":1,"maxCharsPerItem":600}),
        )?;
        if !can_settle(&data["thread"], launch) {
            return Ok(false);
        }
        self.organize(launch, "settle")?;
        Ok(true)
    }

    pub fn reopen_answer(&mut self, launch: &Launch) -> Result<()> {
        self.organize(launch, "unsettle")
    }

    fn organize(&mut self, launch: &Launch, action: &str) -> Result<()> {
        self.call(
            "t3_thread_organize",
            json!({"threadId":launch.thread_id,"action":action}),
        )?;
        Ok(())
    }
}

// A user may have continued or pinned the conversation during reply retrieval.
fn can_settle(t: &Value, launch: &Launch) -> bool {
    t["threadId"] == launch.thread_id
        && t["latestRunId"] == launch.run_id
        && t["status"] == "completed"
        && t["activeRunId"].is_null()
        && t["pendingRequestCount"] == 0
        && t["pendingBackgroundTasks"]
            .as_array()
            .is_none_or(Vec::is_empty)
        && t["pendingQuestionRequestIds"]
            .as_array()
            .is_none_or(Vec::is_empty)
        && ![
            "archived",
            "snoozed",
            "pinned",
            "settled",
            "blockedOnThreadWait",
        ]
        .iter()
        .any(|k| t[*k] == true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protects_active_or_changed_threads() {
        let launch = Launch {
            thread_id: "t".into(),
            run_id: "r".into(),
            link: None,
        };
        let t =
            json!({"threadId":"t","status":"completed","latestRunId":"r","pendingRequestCount":0});
        assert!(can_settle(&t, &launch));
        for (k, v) in [
            ("threadId", json!("other")),
            ("latestRunId", json!("new")),
            ("status", json!("waiting")),
            ("activeRunId", json!("busy")),
            ("pendingBackgroundTasks", json!([{}])),
            ("pendingRequestCount", json!(1)),
            ("pinned", json!(true)),
            ("archived", json!(true)),
        ] {
            let mut changed = t.clone();
            changed[k] = v;
            assert!(!can_settle(&changed, &launch));
        }
    }
}

use crate::{Client, rpc::field};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// A model and how it runs, such as its reasoning and speed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelChoice {
    pub instance_id: String,
    pub model: String,
    #[serde(default)]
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
    pub fn is(&self, choice: &ModelChoice) -> bool {
        self.instance == choice.instance_id && self.id == choice.model
    }

    pub fn takes(&self, option: &str, value: &Value) -> bool {
        self.options.iter().any(|known| {
            let values = known["values"].as_array();
            known["id"] == *option && values.is_some_and(|values| values.contains(value))
        })
    }

    pub fn accepts(&self, choice: &ModelChoice) -> bool {
        let mut options = choice.options.iter();
        self.is(choice) && options.all(|(option, value)| self.takes(option, value))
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
            // Not every provider in the list is turned on.
            if provider["canRunChildTask"] == false {
                continue;
            }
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

    /// The model a thread runs with now.
    pub fn model(&mut self, thread: &str) -> Result<ModelChoice> {
        let reply = self.tool("t3_thread_configure", json!({"threadId":thread}))?;
        let model = &reply["modelSelection"];
        let options = model["options"].as_array().into_iter().flatten();
        Ok(ModelChoice {
            instance_id: field(model, "instanceId")?.into(),
            model: field(model, "model")?.into(),
            options: options
                .filter_map(|o| Some((o["id"].as_str()?.to_owned(), o["value"].clone())))
                .collect(),
        })
    }

    /// Changes a thread's model from its next message on.
    pub fn set_model(&mut self, thread: &str, model: &ModelChoice) -> Result<()> {
        self.call(
            "t3_thread_configure",
            json!({"threadId":thread,"modelSelection":model}),
        )?;
        Ok(())
    }
}

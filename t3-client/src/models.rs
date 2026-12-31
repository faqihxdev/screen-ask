use crate::{Client, store};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs};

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
    /// The kind of provider, which has a logo.
    pub driver: String,
    pub id: String,
    pub label: String,
    pub favorite: bool,
    /// Left out of the list unless it is the default or in use.
    pub pinned: bool,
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

/// The model of new threads for every project that does not have its own.
pub const EVERYWHERE: &str = "*";

/// What new threads start with, by project id. T3 only tells for a thread that exists, so this
/// reads its settings. Empty when they are not as expected.
pub fn defaults() -> BTreeMap<String, ModelChoice> {
    let file = store::home().join("userdata/settings.json");
    let text = fs::read_to_string(file).unwrap_or_default();
    serde_json::from_str(&text).map_or_else(|_| BTreeMap::new(), |settings| starts_with(&settings))
}

fn starts_with(settings: &Value) -> BTreeMap<String, ModelChoice> {
    const DEFAULT: &str = "defaultModelSelection";
    // An older T3 keeps those of projects elsewhere.
    if settings["projectSettingsFolded"] != true {
        return BTreeMap::new();
    }
    let projects = settings["projectSettingsOverrides"].as_object();
    let projects = projects.into_iter().flatten();
    let own = projects.map(|(id, project)| (id.as_str(), &project[DEFAULT]));
    std::iter::once((EVERYWHERE, &settings[DEFAULT]))
        .chain(own)
        .filter_map(|(id, model)| Some((id.to_owned(), selected(model)?)))
        .collect()
}

/// T3 lists the options of a selection. Takes them by their id.
fn selected(model: &Value) -> Option<ModelChoice> {
    let options = model["options"].as_array().into_iter().flatten();
    Some(ModelChoice {
        instance_id: model["instanceId"].as_str()?.into(),
        model: model["model"].as_str()?.into(),
        options: options
            .filter_map(|o| Some((o["id"].as_str()?.to_owned(), o["value"].clone())))
            .collect(),
    })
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
                    driver: provider["driverKind"].as_str().unwrap_or(instance).into(),
                    id: id.into(),
                    label: model["label"].as_str().unwrap_or(id).into(),
                    favorite: model["favorite"] == true,
                    pinned: false,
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
        selected(&reply["modelSelection"]).context("No model")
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_threads_start_with_the_projects_model_or_the_one_for_all() {
        let mut settings = json!({
            "defaultModelSelection":{"instanceId":"codex","model":"a","options":[{"id":"reasoningEffort","value":"high"}]},
            "projectSettingsFolded":true,
            "projectSettingsOverrides":{
                "p":{"defaultModelSelection":{"instanceId":"claudeAgent","model":"b"}},
                "q":{"autoPull":true}
            }
        });
        let defaults = starts_with(&settings);
        assert_eq!(defaults.len(), 2);
        assert_eq!(defaults[EVERYWHERE].options["reasoningEffort"], "high");
        assert_eq!(defaults["p"].model, "b");
        settings["projectSettingsFolded"] = Value::Null;
        assert!(starts_with(&settings).is_empty());
        assert!(starts_with(&Value::Null).is_empty());
    }
}

use crate::{Tool, history::folder};
use serde::Deserialize;
use std::fs;

/// A model a tool offers, and how it can run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Model {
    pub id: String,
    pub name: Option<String>,
    /// How hard it can think, from least to most.
    pub efforts: Vec<String>,
    /// None when only the tool knows.
    pub effort: Option<String>,
    /// Whether it has a faster, dearer mode.
    pub fast: bool,
}

/// The speeds of a model that has a fast one.
pub const SPEEDS: [&str; 2] = ["default", "priority"];

/// The models to choose from besides the tool's default.
pub fn models(tool: &Tool) -> Vec<Model> {
    let known = match tool.id.as_str() {
        "codex" => codex(),
        _ => Vec::new(),
    };
    let mut models: Vec<_> = if tool.models.is_empty() {
        known
    } else {
        let model = |id: &String| {
            let known = known.iter().find(|model| model.id == *id).cloned();
            known.unwrap_or_else(|| Model {
                id: id.clone(),
                efforts: efforts(&tool.id),
                ..Default::default()
            })
        };
        tool.models.iter().map(model).collect()
    };
    // Settings can replace a command with one that leaves these out.
    let takes =
        |args: &[String], placeholder: &str| args.iter().any(|arg| arg.contains(placeholder));
    let mut commands = [Some(&tool.new), tool.resume.as_ref()]
        .into_iter()
        .flatten();
    let thinks = commands.all(|args| takes(args, "{effort}"));
    for model in &mut models {
        if !thinks {
            model.efforts.clear();
        }
        model.fast &= takes(&tool.new, "{speed}");
    }
    models
}

fn efforts(tool: &str) -> Vec<String> {
    let levels: &[&str] = match tool {
        "claude" => &["low", "medium", "high", "xhigh", "max"],
        _ => &[],
    };
    levels.iter().map(|level| (*level).to_owned()).collect()
}

/// The list Codex keeps of the models the account can use.
fn codex() -> Vec<Model> {
    let file = folder("CODEX_HOME", ".codex").join("models_cache.json");
    let text = fs::read_to_string(file).unwrap_or_default();
    listed(&text)
}

fn listed(text: &str) -> Vec<Model> {
    #[derive(Deserialize)]
    struct Cache {
        models: Vec<Entry>,
    }
    #[derive(Deserialize)]
    struct Entry {
        slug: String,
        display_name: Option<String>,
        visibility: Option<String>,
        #[serde(default)]
        priority: i64,
        default_reasoning_level: Option<String>,
        #[serde(default)]
        supported_reasoning_levels: Vec<Level>,
        #[serde(default)]
        service_tiers: Vec<Tier>,
    }
    #[derive(Deserialize)]
    struct Level {
        effort: String,
    }
    #[derive(Deserialize)]
    struct Tier {
        id: String,
    }
    let Ok(Cache { mut models }) = serde_json::from_str(text) else {
        return Vec::new();
    };
    models.retain(|model| model.visibility.as_deref() == Some("list"));
    models.sort_by_key(|model| model.priority);
    let model = |entry: Entry| Model {
        id: entry.slug,
        name: entry.display_name,
        efforts: entry
            .supported_reasoning_levels
            .into_iter()
            .map(|level| level.effort)
            .collect(),
        effort: entry.default_reasoning_level,
        fast: entry.service_tiers.iter().any(|tier| tier.id == SPEEDS[1]),
    };
    models.into_iter().map(model).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preset;

    #[test]
    fn codex_lists_what_its_cache_shows() {
        let models = listed(
            r#"{"etag":"x","models":[
                {"slug":"b","display_name":"B","visibility":"list","priority":2},
                {"slug":"hidden","visibility":"hide","priority":0},
                {"slug":"a","visibility":"list","priority":1,"default_reasoning_level":"low",
                 "supported_reasoning_levels":[{"effort":"low","description":"."},{"effort":"ultra"}],
                 "service_tiers":[{"id":"priority","name":"Fast"}]}
            ]}"#,
        );
        let ids: Vec<_> = models.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
        assert_eq!(models[0].efforts, ["low", "ultra"]);
        assert_eq!(models[0].effort.as_deref(), Some("low"));
        assert!(models[0].fast && !models[1].fast);
        assert!(listed("").is_empty() && listed(r#"{"models":7}"#).is_empty());
    }

    #[test]
    fn a_replaced_command_offers_only_what_it_takes() {
        let mut claude = preset("claude").unwrap();
        assert!(models(&claude).iter().all(|model| model.efforts.len() == 5));
        let command = vec!["claude".into(), "{prompt}".into()];
        let resume = claude.resume.replace(command.clone());
        assert!(models(&claude).iter().all(|model| model.efforts.is_empty()));
        claude.resume = resume;
        claude.new = command;
        assert!(models(&claude).iter().all(|model| model.efforts.is_empty()));
        assert_eq!(models(&claude).len(), 4);
    }
}

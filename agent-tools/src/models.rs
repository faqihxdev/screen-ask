use crate::{Tool, command, data_dir, history::folder, preset};
use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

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

/// How a tool runs when nothing is picked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usual {
    pub model: String,
    /// None when only the tool knows.
    pub effort: Option<String>,
    pub speed: Option<String>,
}

/// The models to choose from.
pub fn models(tool: &Tool) -> Vec<Model> {
    let known = match tool.id.as_str() {
        "claude" => pin(claude(), usual_claude(None)),
        "codex" => codex(),
        _ => Vec::new(),
    };
    offered(tool, known)
}

fn offered(tool: &Tool, known: Vec<Model>) -> Vec<Model> {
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

/// What the tool starts new sessions with, as its own settings have it. None when that can't be
/// known.
pub fn usual(tool: &Tool, project: Option<&Path>) -> Option<Usual> {
    if tool.new != preset(&tool.id)?.new {
        return None;
    }
    match tool.id.as_str() {
        "claude" => usual_claude(project),
        "codex" => usual_codex(project),
        _ => None,
    }
}

/// Whether a folder has settings of its own that could change what the tool starts with.
pub fn has_settings(tool: &Tool, project: &Path) -> bool {
    match tool.id.as_str() {
        "claude" => !claude_settings(project).is_empty(),
        "codex" => codex_changes(project),
        _ => false,
    }
}

fn claude_read(file: PathBuf) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(file).ok()?).ok()
}

/// The settings of a folder, with the file that wins first.
fn claude_settings(project: &Path) -> Vec<Value> {
    let files = ["settings.local.json", "settings.json"];
    let files = files.map(|name| project.join(".claude").join(name));
    files.into_iter().filter_map(claude_read).collect()
}

fn usual_claude(project: Option<&Path>) -> Option<Usual> {
    let user = folder("CLAUDE_CONFIG_DIR", ".claude").join("settings.json");
    claude_starts_with(
        &project.map(claude_settings).unwrap_or_default(),
        &claude_read(user).unwrap_or_default(),
        env::var("ANTHROPIC_MODEL").ok(),
        &claude(),
    )
}

fn claude_starts_with(
    project: &[Value],
    user: &Value,
    variable: Option<String>,
    (models, ids): &Listed,
) -> Option<Usual> {
    // These can give the short names another meaning, and the list is read without them.
    let renames = |settings: &Value| {
        let mut names = settings["env"].as_object().into_iter().flatten();
        names.any(|(name, _)| {
            ["ANTHROPIC_", "CLAUDE_CODE_USE_"]
                .iter()
                .any(|start| name.starts_with(start))
        })
    };
    if project.iter().any(renames) {
        return None;
    }
    let settings = || project.iter().chain([user]);
    let value = |key: &str| settings().find_map(|file| file[key].as_str());
    let variable = user["env"]["ANTHROPIC_MODEL"]
        .as_str()
        .or(variable.as_deref());
    let chosen = variable.or(value("model")).filter(|id| *id != "default");
    let model = chosen.map(str::to_owned).or_else(|| {
        let (_, usual) = ids.iter().find(|(id, _)| id == "default")?;
        let listed = |id: &str| models.iter().any(|model| model.id == id);
        let short = ids.iter().find(|(id, name)| name == usual && listed(id));
        Some(short.map_or(usual, |(id, _)| id).clone())
    })?;
    Some(Usual {
        model,
        effort: value("effortLevel").map(str::to_owned),
        speed: None,
    })
}

/// A version set in the settings stays that version, so it takes the place of its short name.
fn pin((mut models, ids): Listed, usual: Option<Usual>) -> Vec<Model> {
    let short = usual.and_then(|usual| {
        let mut ids = ids.iter().filter(|(_, name)| *name == usual.model);
        let place = ids.find_map(|(id, _)| models.iter().position(|model| model.id == *id))?;
        Some((place, usual.model))
    });
    if let Some((place, name)) = short {
        models[place].id = name;
    }
    models
}

fn codex_read(file: &Path) -> Option<toml::Table> {
    match fs::read_to_string(file) {
        Ok(text) => toml::from_str(&text).ok(),
        Err(_) => Some(toml::Table::new()),
    }
}

/// Codex follows these only in a folder it trusts, which it works out in ways of its own.
fn codex_changes(project: &Path) -> bool {
    let home = folder("CODEX_HOME", ".codex").join("config.toml");
    let files = project.ancestors();
    let mut files = files.map(|folder| folder.join(".codex/config.toml"));
    files.any(|file| {
        const KEYS: [&str; 5] = [
            "model",
            "model_reasoning_effort",
            "service_tier",
            "profile",
            "model_provider",
        ];
        file != home
            && codex_read(&file).is_none_or(|own| KEYS.iter().any(|key| own.contains_key(*key)))
    })
}

fn usual_codex(project: Option<&Path>) -> Option<Usual> {
    if project.is_some_and(codex_changes) {
        return None;
    }
    let home = folder("CODEX_HOME", ".codex").join("config.toml");
    codex_starts_with(&codex_read(&home)?, &codex())
}

fn codex_starts_with(settings: &toml::Table, models: &[Model]) -> Option<Usual> {
    let value = |key: &str| settings.get(key)?.as_str().map(str::to_owned);
    // A profile can change all of these.
    if settings.contains_key("profile") {
        return None;
    }
    // Without a setting, Codex takes the first model it lists.
    let model = value("model").or_else(|| Some(models.first()?.id.clone()))?;
    let known = models.iter().find(|known| known.id == model);
    // `fast` is the older name.
    let tier = value("service_tier").filter(|tier| ["fast", SPEEDS[1]].contains(&tier.as_str()));
    Some(Usual {
        effort: value("model_reasoning_effort").or_else(|| known?.effort.clone()),
        speed: tier.map(|_| SPEEDS[1].to_owned()),
        model,
    })
}

/// Asks Claude Code for its models, which it does not keep in a file as Codex does. Sends no
/// message. Blocks; call it from a worker thread.
pub fn refresh(tool: &Tool) -> Result<()> {
    const FRESH: Duration = Duration::from_secs(60 * 60);
    const RETRY: Duration = Duration::from_secs(5 * 60);
    static ASKED: Mutex<Option<Instant>> = Mutex::new(None);
    if tool.id != "claude" || preset("claude").is_none_or(|claude| claude.new != tool.new) {
        return Ok(());
    }
    let file = claude_file();
    let changed = fs::metadata(&file).and_then(|file| file.modified());
    if changed.is_ok_and(|at| at.elapsed().is_ok_and(|age| age < FRESH)) {
        return Ok(());
    }
    {
        let mut asked = ASKED.lock().unwrap();
        if asked.is_some_and(|at| at.elapsed() < RETRY) {
            return Ok(());
        }
        *asked = Some(Instant::now());
    }
    // Without the user's hooks and MCP servers it takes a third of a second.
    let args = [
        "claude",
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--no-session-persistence",
        "--strict-mcp-config",
        "--setting-sources",
        "user",
        "--settings",
        r#"{"disableAllHooks":true}"#,
    ];
    let hello =
        json!({"type":"control_request","request_id":"models","request":{"subtype":"initialize"}});
    let output = command::ask(&args.map(str::to_owned), &format!("{hello}\n"))?;
    let models = output.lines().find_map(|line| {
        let mut reply: Value = serde_json::from_str(line).ok()?;
        let models = reply["response"]["response"]["models"].take();
        models.is_array().then_some(models)
    });
    let models = models.context("Claude Code listed no models.")?;
    let parent = file.parent().context("No folder")?;
    fs::create_dir_all(parent)?;
    let new = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer(&new, &json!({ "models": models }))?;
    new.persist(file)?;
    Ok(())
}

fn claude_file() -> PathBuf {
    data_dir("LOCALAPPDATA").join("claude_models.json")
}

/// Claude Code's models, and each name it takes with the model behind it.
type Listed = (Vec<Model>, Vec<(String, String)>);

fn claude() -> Listed {
    let listed = claude_listed(&fs::read_to_string(claude_file()).unwrap_or_default());
    if !listed.0.is_empty() {
        return listed;
    }
    let alias = |id: &str| Model {
        id: id.into(),
        efforts: efforts("claude"),
        ..Default::default()
    };
    let aliases = ["opus", "fable", "sonnet", "haiku"];
    (aliases.map(alias).into(), Vec::new())
}

fn claude_listed(text: &str) -> Listed {
    #[derive(Deserialize)]
    struct Cache {
        models: Vec<Entry>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Entry {
        value: String,
        resolved_model: Option<String>,
        display_name: Option<String>,
        /// Older models, which its own menu keeps apart.
        #[serde(default)]
        overflow: bool,
        #[serde(default)]
        supported_effort_levels: Vec<String>,
    }
    let Ok(Cache { models }) = serde_json::from_str(text) else {
        return Default::default();
    };
    let behind = |entry: &Entry| Some((entry.value.clone(), entry.resolved_model.clone()?));
    let ids = models.iter().filter_map(behind).collect();
    let listed = models
        .into_iter()
        .filter(|entry| entry.value != "default" && !entry.overflow);
    let model = |entry: Entry| Model {
        id: entry.value,
        name: entry.display_name,
        efforts: entry.supported_effort_levels,
        ..Default::default()
    };
    (listed.map(model).collect(), ids)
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
        claude.models = vec!["opus".into(), "mine".into()];
        let models = |tool: &Tool| offered(tool, Vec::new());
        assert!(models(&claude).iter().all(|model| model.efforts.len() == 5));
        let command = vec!["claude".into(), "{prompt}".into()];
        let resume = claude.resume.replace(command.clone());
        assert!(models(&claude).iter().all(|model| model.efforts.is_empty()));
        claude.resume = resume;
        claude.new = command;
        assert!(models(&claude).iter().all(|model| model.efforts.is_empty()));
        assert_eq!(models(&claude).len(), 2);
    }

    #[test]
    fn claude_names_its_models_and_the_one_it_starts_with() {
        let listed = claude_listed(
            r#"{"models":[
                {"value":"default","resolvedModel":"claude-x-5","displayName":"Default (recommended)"},
                {"value":"x","resolvedModel":"claude-x-5","displayName":"X 5","supportedEffortLevels":["low","max"]},
                {"value":"claude-x-4","resolvedModel":"claude-x-4","displayName":"X 4","overflow":true}
            ]}"#,
        );
        let models = &listed.0;
        assert_eq!(models.len(), 1);
        assert_eq!(
            (&*models[0].id, models[0].name.as_deref()),
            ("x", Some("X 5"))
        );
        assert_eq!(models[0].efforts, ["low", "max"]);
        assert!(claude_listed("").0.is_empty());

        let usual = |project: &[Value], user: Value, variable: Option<&str>| {
            claude_starts_with(project, &user, variable.map(str::to_owned), &listed)
        };
        let model = |project: &[Value], user, variable| Some(usual(project, user, variable)?.model);
        let expect = |model: &str| Some(model.to_owned());
        assert_eq!(model(&[], json!({}), None), expect("x"));
        assert_eq!(model(&[], json!({"model":"y"}), None), expect("y"));
        assert_eq!(model(&[], json!({"model":"y"}), Some("z")), expect("z"));
        let project = [json!({"model":"claude-x-5"})];
        assert_eq!(
            model(&project, json!({"model":"y"}), None),
            expect("claude-x-5")
        );
        let project = [json!({"env":{"ANTHROPIC_DEFAULT_X_MODEL":"claude-x-4"}})];
        assert_eq!(usual(&project, json!({}), None), None);

        let pinned = usual(&[], json!({"model":"claude-x-5"}), None);
        let pinned = pin(listed.clone(), pinned);
        assert_eq!(pinned[0].id, "claude-x-5");
        assert_eq!(pinned[0].name.as_deref(), Some("X 5"));
    }

    #[test]
    fn codex_starts_with_its_settings_and_then_its_list() {
        let model = |id: &str| Model {
            id: id.into(),
            effort: Some("low".into()),
            ..Default::default()
        };
        let models = [model("a"), model("b")];
        let usual = |settings: &str| codex_starts_with(&toml::from_str(settings).unwrap(), &models);
        let expect = |model: &str, effort: &str, speed: Option<&str>| {
            Some(Usual {
                model: model.into(),
                effort: Some(effort.into()),
                speed: speed.map(str::to_owned),
            })
        };
        assert_eq!(usual(""), expect("a", "low", None));
        let home = "notes = \"\"\"\nmodel = \"no\"\n\"\"\"\nmodel = \"b\"\nmodel_reasoning_effort='high'\nservice_tier = \"fast\"\n[x]\nmodel = \"no\"";
        assert_eq!(usual(home), expect("b", "high", Some("priority")));
        assert_eq!(usual("profile = \"work\"\nmodel = \"b\""), None);
    }

    #[test]
    fn a_folder_with_its_own_codex_model_is_not_guessed() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("app");
        fs::create_dir_all(root.path().join(".codex")).unwrap();
        fs::create_dir(&folder).unwrap();
        let settings =
            |text: &str| fs::write(root.path().join(".codex/config.toml"), text).unwrap();
        settings("[mcp_servers.x]\ncommand = \"x\"");
        assert!(!codex_changes(&folder));
        settings("model = \"c\"");
        assert!(codex_changes(&folder));
        assert_eq!(usual_codex(Some(&folder)), None);
    }
}

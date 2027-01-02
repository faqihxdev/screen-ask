//! The capture card's tools, and sessions with the ones that run as commands.
use crate::{
    State, delivery,
    destinations::{self, Destinations},
    markdown,
    notice::{self, Notice},
    record,
    session::{Ask, Done, Event, Failure, Image, Message, Session, Sink},
    sessions::{self, Saved},
};
use agent_tools::{Reply, Request, Settings, Status, Tool};
use anyhow::Context;
use serde_json::json;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use t3_client::{Destination, EVERYWHERE, Model, ModelChoice};
use tauri::{AppHandle, Manager};

pub const T3: &str = "t3";
/// The most messages a chat shows from before it.
pub const HISTORY: usize = 200;

/// What one capture can be sent to, read from the settings when it starts.
pub struct Card {
    pub t3: bool,
    pub default: Option<String>,
    folders: Vec<PathBuf>,
    tools: Vec<Tool>,
}

#[derive(serde::Serialize)]
pub struct Choice {
    id: String,
    name: String,
    directory: Destinations,
    /// None when they have to be asked for. Empty when there is nothing to choose.
    models: Option<Vec<Model>>,
    /// What new sessions start with, by project or folder.
    defaults: Defaults,
}

/// None for a place whose default can't be known.
type Defaults = BTreeMap<String, Option<ModelChoice>>;

/// Where the page wants to send a capture.
#[derive(serde::Deserialize)]
pub struct Target {
    pub tool: String,
    pub project: Option<String>,
    pub thread: Option<String>,
    /// None leaves it to the tool, or to the session that gets a reply.
    pub model: Option<ModelChoice>,
}

impl Card {
    pub fn new(settings: Settings, paired: bool) -> Self {
        Self {
            t3: settings.t3_enabled() && paired,
            tools: settings.tools(),
            default: settings.default,
            folders: settings.folders,
        }
    }

    pub fn sample(app: &AppHandle) -> Self {
        let session = Saved {
            tool: "claude".into(),
            session: "sample".into(),
            title: "Why does this wrap?".into(),
            folder: Some("code/site".into()),
            updated: sessions::now(),
            model: Some(ModelChoice {
                instance_id: "claude".into(),
                model: "opus".into(),
                options: [("effort".into(), "high".into())].into(),
            }),
        };
        let state = app.state::<State>();
        state.sessions.lock().unwrap().put(session, None);
        *state.destinations.lock().unwrap() = Destinations::sample_t3();
        let settings = serde_json::from_value(serde_json::json!({
            "default": T3,
            "folders": ["code/site", "code/api"],
            "tools": {"claude": {"models": ["sonnet", "opus"]}, "gemini": {"name": "Gemini CLI", "new": ["gemini", "{prompt}"]}}
        }));
        Self::new(settings.expect("sample settings"), true)
    }

    pub fn is_empty(&self) -> bool {
        !self.t3 && self.tools.is_empty()
    }

    pub fn first(&self, app: &AppHandle) -> String {
        let t3 = self.t3.then_some(T3);
        let on: Vec<_> = t3
            .into_iter()
            .chain(self.tools.iter().map(|t| t.id.as_str()))
            .collect();
        let state = app.state::<State>();
        let sessions = state.sessions.lock().unwrap();
        sessions.pick(self.default.as_deref(), &on).to_owned()
    }

    pub fn choices(&self, app: &AppHandle) -> Vec<Choice> {
        let state = app.state::<State>();
        let t3 = self.t3.then(|| Choice {
            id: T3.into(),
            name: "T3 Code".into(),
            directory: state.destinations.lock().unwrap().with_current(),
            models: None,
            defaults: t3_defaults(),
        });
        t3.into_iter()
            .chain(self.tools.iter().map(|tool| Choice {
                id: tool.id.clone(),
                name: tool.name.clone(),
                directory: self.places(app, tool),
                models: Some(models(tool)),
                defaults: self.defaults(tool),
            }))
            .collect()
    }

    fn defaults(&self, tool: &Tool) -> Defaults {
        let folders = self.folders.iter();
        let own = folders.filter(|folder| agent_tools::has_settings(tool, folder));
        let own = own.map(|folder| (folder.to_string_lossy().into(), usual(tool, Some(folder))));
        std::iter::once((EVERYWHERE.into(), usual(tool, None)))
            .chain(own)
            .collect()
    }

    fn places(&self, app: &AppHandle, tool: &Tool) -> Destinations {
        let state = app.state::<State>();
        let sessions = state.sessions.lock().unwrap();
        let continues = tool.resume.is_some();
        let sessions = sessions.of(&tool.id).filter(|_| continues);
        Destinations::for_tool(&self.folders, sessions)
    }

    pub fn session_model(&self, app: &AppHandle, tool: &str, session: &str) -> Option<ModelChoice> {
        let tool = self.tools.iter().find(|t| t.id == tool)?;
        session_model(app, tool, session)
    }

    /// Resolves any capture or Quick Ask target into a runnable T3 or command session.
    pub fn resolve(
        &self,
        app: &AppHandle,
        target: Target,
        message: &str,
    ) -> Result<Session, String> {
        if target.tool != T3 {
            return Ok(Session::Tool(Box::new(self.command(app, target, message)?)));
        }
        if !self.t3 {
            return Err("Choose another tool.".into());
        }
        let state = app.state::<State>();
        let places = state.destinations.lock().unwrap();
        let to = places.resolve(target.project, target.thread)?;
        let model = match &to {
            Destination::New(None) => t3_default(places.scratch()),
            Destination::New(Some(project)) => t3_default(Some(&project.id)),
            Destination::Reply(_) => None,
        };
        let mut task = delivery::Task::new(to, message);
        task.model = model;
        Ok(Session::T3(Box::new(task)))
    }

    /// Checks what the page picked against what it was offered.
    pub fn command(
        &self,
        app: &AppHandle,
        target: Target,
        message: &str,
    ) -> Result<Command, String> {
        let tool = self.tools.iter().find(|t| t.id == target.tool);
        let tool = tool.ok_or("Choose another tool.")?;
        let mut command = Command {
            tool: tool.clone(),
            folder: None,
            session: None,
            link: None,
            title: t3_client::title(message),
            model: None,
        };
        if target.model.is_some_and(|model| !offers(tool, &model)) {
            return Err("Choose an available model.".into());
        }
        let folder = match self
            .places(app, tool)
            .resolve(target.project, target.thread)?
        {
            Destination::Reply(thread) => {
                command.model = session_model(app, tool, &thread.id);
                command.session = Some(thread.id);
                command.title = thread.title;
                thread.project
            }
            Destination::New(project) => {
                // The session then keeps the model that was on the card.
                let folder = project.as_ref().map(|project| Path::new(&project.id));
                command.model = usual(tool, folder);
                project
            }
        };
        command.folder = folder.map(|p| p.id.into());
        Ok(command)
    }
}

const EFFORT: &str = "effort";
const SPEED: &str = "serviceTier";

fn t3_defaults() -> Defaults {
    if crate::smoke_test() {
        let model = ModelChoice {
            instance_id: "claudeAgent".into(),
            model: "claude-opus-5-5".into(),
            options: [(EFFORT.into(), "high".into())].into(),
        };
        return [(EVERYWHERE.into(), Some(model))].into();
    }
    let defaults = t3_client::defaults().into_iter();
    defaults
        .map(|(place, model)| (place, Some(model)))
        .collect()
}

/// What a new T3 thread starts with.
pub fn t3_default(project: Option<&str>) -> Option<ModelChoice> {
    let mut defaults = t3_defaults();
    let own = project.and_then(|project| defaults.remove(project));
    own.or_else(|| defaults.remove(EVERYWHERE))?
}

/// What a tool's own settings start a new session with.
fn usual(tool: &Tool, folder: Option<&Path>) -> Option<ModelChoice> {
    let usual = agent_tools::usual(tool, folder)?;
    let options = [(EFFORT, usual.effort), (SPEED, usual.speed)];
    let choice = ModelChoice {
        instance_id: tool.id.clone(),
        model: usual.model,
        options: options
            .into_iter()
            .filter_map(|(id, value)| Some((id.to_owned(), value?.into())))
            .collect(),
    };
    Some(fit(tool, choice.clone()).unwrap_or(choice))
}

/// Brings the tools' own model lists up to date for the next capture.
pub fn refresh_models(app: &AppHandle) {
    crate::worker(app, |_| {
        for tool in Settings::load().iter().flat_map(Settings::tools) {
            let _ = agent_tools::refresh(&tool);
        }
    });
}

/// A tool's models in the shape of T3's, so the picker treats both alike.
pub fn models(tool: &Tool) -> Vec<Model> {
    let resume = tool.resume.iter().flatten();
    // Codex keeps the speed a session started with.
    let fixed = !resume.into_iter().any(|arg| arg.contains("{speed}"));
    let model = |model: agent_tools::Model| {
        let mut options = Vec::new();
        if !model.efforts.is_empty() {
            options.push(json!({"id": EFFORT, "values": model.efforts, "default": model.effort}));
        }
        if model.fast {
            let values = agent_tools::SPEEDS;
            options
                .push(json!({"id": SPEED, "values": values, "default": values[0], "fixed": fixed}));
        }
        Model {
            instance: tool.id.clone(),
            provider: tool.name.clone(),
            driver: match tool.id.as_str() {
                "claude" => "claudeAgent".into(),
                id => id.into(),
            },
            label: model.name.unwrap_or_else(|| model.id.clone()),
            id: model.id,
            favorite: false,
            pinned: model.pinned,
            options,
        }
    };
    agent_tools::models(tool).into_iter().map(model).collect()
}

/// Checks what a page picked.
pub fn offers(tool: &Tool, choice: &ModelChoice) -> bool {
    models(tool).iter().any(|model| model.accepts(choice))
}

/// The choice without what the tool's commands no longer take. None when the model is gone.
pub fn fit(tool: &Tool, mut choice: ModelChoice) -> Option<ModelChoice> {
    let models = models(tool);
    let model = models.iter().find(|model| model.is(&choice))?;
    choice
        .options
        .retain(|option, value| model.takes(option, value));
    Some(choice)
}

fn session_model(app: &AppHandle, tool: &Tool, session: &str) -> Option<ModelChoice> {
    let state = app.state::<State>();
    let sessions = state.sessions.lock().unwrap();
    let saved = sessions.of(&tool.id).find(|s| s.session == session)?;
    let model = saved.model.clone()?;
    Some(fit(tool, model.clone()).unwrap_or(model))
}

/// Stands in for T3's models in `--check-ui`.
pub fn sample_models() -> Vec<Model> {
    let model = |instance: &str, id: &str, options| Model {
        instance: instance.into(),
        provider: instance.into(),
        driver: instance.into(),
        id: id.into(),
        label: id.into(),
        favorite: false,
        pinned: false,
        options,
    };
    let effort = json!({"id": "effort", "values": ["low", "high"], "default": "low"});
    let speed = json!({"id": SPEED, "values": ["default", "priority"], "default": "default"});
    vec![
        model("codex", "gpt-6.3-astra", vec![effort.clone(), speed]),
        model("claudeAgent", "claude-opus-5-5", vec![effort]),
    ]
}

/// A session of a tool that runs as a command.
#[derive(Clone)]
pub struct Command {
    pub tool: Tool,
    /// None is Scratch.
    folder: Option<PathBuf>,
    session: Option<String>,
    link: Option<String>,
    pub title: String,
    /// What the session ran with last. None is the tool's default.
    pub model: Option<ModelChoice>,
}

impl Command {
    /// Takes the tool's commands as the settings have them now.
    pub fn update(&mut self, tool: Tool) {
        let model = self.model.take();
        self.model = model.map(|model| fit(&tool, model.clone()).unwrap_or(model));
        self.tool = tool;
    }

    /// Runs the tool with the question and blocks until it stops.
    pub fn turn(&mut self, app: &AppHandle, ask: &Ask, sink: Sink) -> Result<Done, Failure> {
        let stopped = |err: anyhow::Error| Failure::Stopped(format!("{err:#}"));
        let image = ask.png().map(|png| record::store(app, png)).transpose();
        let image = image.map_err(stopped)?;
        self.model = ask.model.clone().or(self.model.take());
        sink(Event::Delivered(Session::Tool(Box::new(self.clone()))));
        self.history(app, sink);
        let model = self.model.as_ref();
        let option = |id| model.and_then(|model| model.options.get(id)?.as_str());
        let request = Request {
            tool: &self.tool,
            folder: self.folder.as_deref(),
            session: self.session.as_deref(),
            prompt: &ask.text,
            image: image.as_deref(),
            model: model.map(|model| &*model.model),
            effort: option(EFFORT),
            speed: option(SPEED),
        };
        let result = agent_tools::run(&request, &mut |event| {
            sink(match event {
                agent_tools::Event::Delta(text) => Event::Delta(text),
                agent_tools::Event::Activity(step) => Event::Activity(step),
            });
        })
        .map_err(stopped)
        .and_then(|reply| match reply.status {
            Status::Failed(error) => Err(Failure::Stopped(error)),
            _ => Ok(Reply {
                session: reply.session.or(self.session.clone()),
                ..reply
            }),
        });
        // Nothing can look at the capture again without a session.
        let kept = result.as_ref().is_ok_and(|reply| reply.session.is_some());
        if let Some(image) = image.as_ref().filter(|_| !kept) {
            record::discard(image);
        }
        Ok(self.answered(app, ask, result?, image.filter(|_| kept)))
    }

    fn history(&self, app: &AppHandle, sink: Sink) {
        let Some(session) = &self.session else {
            return;
        };
        if let Some(history) = agent_tools::history(&self.tool, session) {
            let messages = history.messages.into_iter().map(|message| Message {
                agent: message.agent,
                text: t3_client::asked(&message.text).to_owned(),
                run: None,
                images: message
                    .images
                    .into_iter()
                    .map(|path| Image::found(app, path))
                    .collect(),
            });
            return sink(Event::History(messages.collect(), history.cut));
        }
        let turns = record::turns(app, &record::key(&self.tool.id, session));
        if turns.is_empty() {
            return;
        }
        let first = turns.len().saturating_sub(HISTORY / 2);
        let messages = turns.into_iter().skip(first).flat_map(|turn| {
            let images = turn.image.map(|path| Image::found(app, Some(path)));
            let ask = Message {
                agent: false,
                text: turn.ask,
                images: images.into_iter().collect(),
                run: None,
            };
            let reply = turn.reply.map(|text| Message {
                agent: true,
                text,
                images: Vec::new(),
                run: None,
            });
            [Some(ask), reply].into_iter().flatten()
        });
        sink(Event::History(messages.collect(), first > 0));
    }

    fn answered(
        &mut self,
        app: &AppHandle,
        ask: &Ask,
        reply: Reply,
        image: Option<PathBuf>,
    ) -> Done {
        let text = reply.transcript.or(reply.text);
        self.link = reply.link.or(self.link.take());
        if let Some(session) = reply.session {
            let before = self.key();
            let old = self.session.replace(session.clone());
            if self.tool.resume.is_some() {
                let saved = Saved {
                    tool: self.tool.id.clone(),
                    session,
                    title: self.title.clone(),
                    folder: self.folder.clone(),
                    updated: sessions::now(),
                    model: self.model.clone(),
                };
                let turn = record::Turn {
                    ask: ask.text.clone(),
                    image: image.clone(),
                    reply: text.clone(),
                    run: None,
                };
                record::add(app, before.as_deref(), &saved.key(), &turn);
                sessions::remember(app, saved, old.as_deref());
            }
        }
        let waiting = reply.status == Status::Waiting;
        Done {
            status: if waiting { "waiting" } else { "completed" }.into(),
            text,
            image,
        }
    }

    pub fn key(&self) -> Option<String> {
        let session = self.session.as_ref()?;
        Some(record::key(&self.tool.id, session))
    }

    pub fn place(&self) -> String {
        let folder = self.folder.as_deref().map(destinations::name);
        format!(
            "{} · {}",
            self.tool.name,
            folder.unwrap_or("Scratch".into())
        )
    }

    pub fn status(&self, status: &str) -> String {
        let name = &self.tool.name;
        match status {
            "completed" => format!("{name} replied"),
            "waiting" => format!("{name} needs your input"),
            _ => format!("{name} couldn’t finish the task"),
        }
    }

    fn command_opens(&self, session: Option<&str>) -> bool {
        let needs = |arg: &String| arg.contains("{session}");
        let command = self.tool.open.as_ref();
        command.is_some_and(|args| session.is_some() || !args.iter().any(needs))
    }

    fn web_link(&self) -> Option<String> {
        self.link.as_deref().and_then(markdown::web_url)
    }

    /// A session belongs to its run until that ends, so only a command without one can open then.
    pub fn opens(&self, busy: bool) -> bool {
        let session = self.session.as_deref().filter(|_| !busy);
        self.command_opens(session) || self.web_link().is_some()
    }

    pub fn open(&self, app: &AppHandle) {
        let session = self.session.as_deref();
        let result = if self.command_opens(session) {
            agent_tools::open(
                &self.tool,
                self.folder.as_deref(),
                session.unwrap_or_default(),
            )
        } else {
            self.web_link()
                .filter(|link| delivery::browse(link))
                .map(drop)
                .context("Its link didn’t open.")
        };
        if let Err(err) = result {
            let title = format!("Couldn’t open {}", self.tool.name);
            notice::show(app, Notice::plain(title, format!("{err:#}")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(tool: serde_json::Value) -> Command {
        let settings: Settings =
            serde_json::from_value(serde_json::json!({"tools": {"x": tool}})).unwrap();
        Command {
            tool: settings.tool("x").unwrap(),
            folder: None,
            session: None,
            link: None,
            title: String::new(),
            model: None,
        }
    }

    #[test]
    fn opening_needs_an_idle_session_and_a_command_for_it() {
        let mut full = command(serde_json::json!({
            "new": ["x"], "resume": ["x", "{session}"], "open": ["x", "{session}"]
        }));
        assert!(!full.opens(false));
        full.session = Some("s".into());
        assert!(full.opens(false) && !full.opens(true));

        let mut plain = command(serde_json::json!({"new": ["x"]}));
        plain.session = Some("s".into());
        assert!(!plain.opens(false));
        plain.link = Some("file:///C:/Windows/notepad.exe".into());
        assert!(!plain.opens(false));
        plain.link = Some("https://example.com".into());
        assert!(plain.opens(false));
        assert!(command(serde_json::json!({"new": ["x"], "open": ["x", "{folder}"]})).opens(true));
    }

    #[test]
    fn a_choice_has_to_be_one_the_tool_offers() {
        let tool = command(json!({"new": ["x", "{model}"], "models": ["sonnet"]})).tool;
        let choice = |instance: &str, model: &str| ModelChoice {
            instance_id: instance.into(),
            model: model.into(),
            options: Default::default(),
        };
        assert!(offers(&tool, &choice("x", "sonnet")));
        assert!(!offers(&tool, &choice("x", "--yolo")) && !offers(&tool, &choice("y", "sonnet")));
        let mut hard = choice("x", "sonnet");
        hard.options.insert(EFFORT.into(), "high".into());
        assert!(!offers(&tool, &hard));
        assert_eq!(fit(&tool, hard), Some(choice("x", "sonnet")));
        assert_eq!(fit(&tool, choice("x", "gone")), None);
    }
}

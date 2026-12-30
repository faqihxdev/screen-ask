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
use std::path::PathBuf;
use t3_client::{Destination, Model, QuickModel};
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
    /// None when the models have to be asked for.
    models: Option<Vec<Model>>,
}

/// Where the page wants to send a capture.
#[derive(serde::Deserialize)]
pub struct Target {
    pub tool: String,
    pub project: Option<String>,
    pub thread: Option<String>,
    pub quick: Option<QuickModel>,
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
        };
        let state = app.state::<State>();
        state.sessions.lock().unwrap().put(session, None);
        let settings = serde_json::from_value(serde_json::json!({
            "default": T3,
            "folders": ["code/site", "code/api"],
            "tools": {"claude": {}, "gemini": {"name": "Gemini CLI", "new": ["gemini", "{prompt}"]}}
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
            directory: state.destinations.lock().unwrap().clone(),
            models: None,
        });
        t3.into_iter()
            .chain(self.tools.iter().map(|tool| Choice {
                id: tool.id.clone(),
                name: tool.name.clone(),
                directory: self.places(app, tool),
                models: Some(models(tool)),
            }))
            .collect()
    }

    fn places(&self, app: &AppHandle, tool: &Tool) -> Destinations {
        let state = app.state::<State>();
        let sessions = state.sessions.lock().unwrap();
        let continues = tool.resume.is_some();
        let sessions = sessions.of(&tool.id).filter(|_| continues);
        Destinations::for_tool(&self.folders, sessions)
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
            quick: None,
        };
        if let Some(quick) = target.quick {
            if !models(tool).iter().any(|m| m.accepts(&quick)) {
                return Err("Choose an available Quick answer model.".into());
            }
            command.quick = Some(quick.model);
            return Ok(command);
        }
        let folder = match self
            .places(app, tool)
            .resolve(target.project, target.thread)?
        {
            Destination::Reply(thread) => {
                command.session = Some(thread.id);
                command.title = thread.title;
                thread.project
            }
            Destination::New(project) => project,
            Destination::Quick(_) => None,
        };
        command.folder = folder.map(|p| p.id.into());
        Ok(command)
    }
}

/// A tool without a list of models has one entry, its own default.
fn models(tool: &Tool) -> Vec<Model> {
    let default = tool.models.is_empty().then(String::new);
    default
        .iter()
        .chain(&tool.models)
        .map(|id| Model {
            instance: tool.id.clone(),
            provider: tool.name.clone(),
            id: id.clone(),
            label: label(id),
            favorite: false,
            options: Vec::new(),
        })
        .collect()
}

/// Aliases such as `sonnet` read as names. Versioned ids stay as they are.
fn label(model: &str) -> String {
    match model.chars().next() {
        None => "Default model".into(),
        Some(first) if model.chars().all(|c| c.is_ascii_lowercase()) => {
            format!("{}{}", first.to_ascii_uppercase(), &model[1..])
        }
        Some(_) => model.into(),
    }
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
    /// The Quick answer model. Empty is the tool's default.
    quick: Option<String>,
}

impl Command {
    /// Runs the tool with the question and blocks until it stops.
    pub fn turn(&mut self, app: &AppHandle, ask: &Ask, sink: Sink) -> Result<Done, Failure> {
        let stopped = |err: anyhow::Error| Failure::Stopped(format!("{err:#}"));
        let image = ask.png().map(|png| record::store(app, png)).transpose();
        let image = image.map_err(stopped)?;
        sink(Event::Delivered(Session::Tool(Box::new(self.clone()))));
        self.history(app, sink);
        let prompt = if image.is_some() && self.quick.is_some() {
            t3_client::quick_prompt(&ask.text)
        } else {
            ask.text.clone()
        };
        let request = Request {
            tool: &self.tool,
            folder: self.folder.as_deref(),
            session: self.session.as_deref(),
            prompt: &prompt,
            image: image.as_deref(),
            model: self.quick.as_deref().filter(|model| !model.is_empty()),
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
            if self.quick.is_none() && self.tool.resume.is_some() {
                let saved = Saved {
                    tool: self.tool.id.clone(),
                    session,
                    title: self.title.clone(),
                    folder: self.folder.clone(),
                    updated: sessions::now(),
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
        let place = match &self.quick {
            Some(model) => label(model),
            None => folder.unwrap_or("Scratch".into()),
        };
        format!("{} · {place}", self.tool.name)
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
            quick: None,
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
    fn quick_answers_offer_the_default_model_when_none_are_listed() {
        let mut tool = command(serde_json::json!({"new": ["x"]})).tool;
        let list = |tool: &Tool| {
            models(tool)
                .into_iter()
                .map(|m| m.label)
                .collect::<Vec<_>>()
        };
        assert_eq!(list(&tool), ["Default model"]);
        tool.models = vec!["sonnet".into(), "gpt-6.3-astra".into()];
        assert_eq!(list(&tool), ["Sonnet", "gpt-6.3-astra"]);
    }
}

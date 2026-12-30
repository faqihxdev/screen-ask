//! The capture card's tools, and chats with the ones that run as commands.
use crate::{
    State, answer, capture, delivery,
    destinations::Destinations,
    markdown,
    notice::{self, Action, Notice},
    session::{Conversation, Failure, Session},
    sessions::{self, Saved},
    worker,
};
use agent_tools::{Reply, Request, Settings, Status, Tool};
use anyhow::{Context, Result};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use t3_client::{Destination, Model, QuickModel, Update};
use tauri::{AppHandle, Manager};

pub const T3: &str = "t3";
/// Long enough for follow-ups that look at the capture again.
const CAPTURE_LIFE: Duration = Duration::from_secs(3 * 24 * 60 * 60);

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
    pub fn chat(&self, app: &AppHandle, target: Target, message: &str) -> Result<Chat, String> {
        let tool = self.tools.iter().find(|t| t.id == target.tool);
        let tool = tool.ok_or("Choose another tool.")?;
        let mut chat = Chat {
            tool: tool.clone(),
            folder: None,
            session: None,
            link: None,
            title: t3_client::title(message),
            quick: None,
            capture: None,
        };
        if let Some(quick) = target.quick {
            if !models(tool).iter().any(|m| m.accepts(&quick)) {
                return Err("Choose an available Quick answer model.".into());
            }
            chat.quick = Some(quick.model);
            return Ok(chat);
        }
        let folder = match self
            .places(app, tool)
            .resolve(target.project, target.thread)?
        {
            Destination::Reply(thread) => {
                chat.session = Some(thread.id);
                chat.title = thread.title;
                thread.project
            }
            Destination::New(project) => project,
            Destination::Quick(_) => None,
        };
        chat.folder = folder.map(|p| p.id.into());
        Ok(chat)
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

pub struct Capture {
    pub message: String,
    pub png: Vec<u8>,
}

#[derive(Clone)]
pub struct Chat {
    pub tool: Tool,
    /// None is Scratch.
    folder: Option<PathBuf>,
    session: Option<String>,
    link: Option<String>,
    title: String,
    /// The Quick answer model. Empty is the tool's default.
    quick: Option<String>,
    /// Kept until a run has answered it, so a failed one can be retried.
    pub capture: Option<Arc<Capture>>,
}

impl Chat {
    /// Runs the tool with the capture, or with a typed follow-up, and blocks until it stops.
    pub fn turn(&mut self, app: &AppHandle, message: Option<&str>) -> Result<Update, Failure> {
        // Two runs of one session would each miss what the other said.
        static RUNNING: Mutex<Option<HashMap<String, Arc<Mutex<()>>>>> = Mutex::new(None);
        let running = self.session.as_ref().map(|session| {
            let mut all = RUNNING.lock().unwrap();
            let key = format!("{} {session}", self.tool.id);
            all.get_or_insert_default().entry(key).or_default().clone()
        });
        let _running = running.as_ref().map(|r| r.lock().unwrap());

        let stopped = |err: anyhow::Error| Failure::Stopped(format!("{err:#}"));
        let capture = self.capture.clone().filter(|_| message.is_none());
        let image = capture
            .as_ref()
            .map(|c| store(app, &c.png))
            .transpose()
            .map_err(stopped)?;
        let prompt = match &capture {
            Some(c) if self.quick.is_some() => t3_client::quick_prompt(&c.message),
            Some(c) => c.message.clone(),
            None => message.unwrap_or_default().to_owned(),
        };
        let request = Request {
            tool: &self.tool,
            folder: self.folder.as_deref(),
            session: self.session.as_deref(),
            prompt: &prompt,
            image: image.as_deref(),
            model: self.quick.as_deref().filter(|model| !model.is_empty()),
        };
        let result = agent_tools::run(&request, &mut |_| ())
            .map_err(stopped)
            .and_then(|reply| match reply.status {
                Status::Failed(error) => Err(Failure::Stopped(error)),
                _ => Ok(Reply {
                    session: reply.session.or(self.session.clone()),
                    ..reply
                }),
            });
        if let Some(folder) = image.as_deref().and_then(Path::parent)
            && !result.as_ref().is_ok_and(|reply| reply.session.is_some())
        {
            let _ = fs::remove_dir_all(folder);
        }
        let reply = result?;
        Ok(self.answered(app, reply))
    }

    fn answered(&mut self, app: &AppHandle, reply: Reply) -> Update {
        self.capture = None;
        self.link = reply.link.or(self.link.take());
        if let Some(session) = reply.session {
            let before = self.session.replace(session.clone());
            if self.quick.is_none() && self.tool.resume.is_some() {
                let saved = Saved {
                    tool: self.tool.id.clone(),
                    session,
                    title: self.title.clone(),
                    folder: self.folder.clone(),
                    updated: sessions::now(),
                };
                sessions::remember(app, saved, before.as_deref());
            }
        }
        let waiting = reply.status == Status::Waiting;
        Update {
            status: if waiting { "waiting" } else { "completed" }.into(),
            answer: reply.text,
        }
    }

    pub fn title(&self, status: &str) -> String {
        let name = &self.tool.name;
        match status {
            "completed" => format!("{name} replied"),
            "waiting" => format!("{name} needs your input"),
            _ => format!("{name} couldn’t finish the task"),
        }
    }

    /// Whether a typed reply can continue the session.
    pub fn accepts(&self) -> bool {
        self.session.is_some() && self.tool.resume.is_some()
    }

    fn command_opens(&self, session: Option<&str>) -> bool {
        let needs = |arg: &String| arg.contains("{session}");
        let command = self.tool.open.as_ref();
        command.is_some_and(|args| session.is_some() || !args.iter().any(needs))
    }

    fn web_link(&self) -> Option<String> {
        self.link.as_deref().and_then(markdown::web_url)
    }

    pub fn opens(&self) -> bool {
        self.command_opens(self.session.as_deref()) || self.web_link().is_some()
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

pub fn send(app: &AppHandle, chat: Chat, monitor: Option<tauri::Monitor>) {
    worker(app, move |app| {
        if let Some(model) = &chat.quick
            && let Some(monitor) = monitor.or_else(|| capture::active_monitor(&app).ok())
        {
            let model = format!("{} · {}", chat.tool.name, label(model));
            return answer::follow(&app, Session::Tool(Box::new(chat)), &monitor, model);
        }
        let title = match (&chat.session, &chat.folder) {
            (Some(_), _) => format!("Sent to {}", chat.title),
            (None, Some(folder)) => format!("Started in {}", crate::destinations::name(folder)),
            (None, None) => "Started in Scratch".into(),
        };
        let message = chat.capture.as_ref().map(|c| c.message.clone());
        // The session is busy until it replies, so only a command without one can open now.
        let (label, action) = if chat.command_opens(None) {
            (
                "Open",
                Action::Continue(Session::Tool(Box::new(chat.clone()))),
            )
        } else {
            ("", Action::None)
        };
        notice::show(
            &app,
            Notice::new(title, message.unwrap_or_default(), label, action),
        );
        notice::converse(&app, &Conversation::new(Session::Tool(Box::new(chat))));
    });
}

fn captures(app: &AppHandle) -> Result<PathBuf> {
    Ok(app.path().app_local_data_dir()?.join("captures"))
}

/// Tools can get access to the whole folder an image is in, so each one is alone in its own.
fn store(app: &AppHandle, png: &[u8]) -> Result<PathBuf> {
    let folder = captures(app)?.join(uuid::Uuid::new_v4().to_string());
    let image = folder.join("capture.png");
    fs::create_dir_all(&folder)
        .and_then(|()| fs::write(&image, png))
        .context("Couldn’t save the capture.")?;
    Ok(image)
}

pub fn prune(app: &AppHandle) {
    let entries = captures(app).ok().and_then(|dir| fs::read_dir(dir).ok());
    for entry in entries.into_iter().flatten().flatten() {
        let age = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|time| time.elapsed().ok());
        if age.is_some_and(|age| age > CAPTURE_LIFE) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(tool: serde_json::Value) -> Chat {
        let settings: Settings =
            serde_json::from_value(serde_json::json!({"tools": {"x": tool}})).unwrap();
        Chat {
            tool: settings.tool("x").unwrap(),
            folder: None,
            session: None,
            link: None,
            title: String::new(),
            quick: None,
            capture: None,
        }
    }

    #[test]
    fn open_and_reply_need_a_session_and_a_command_for_it() {
        let mut full = chat(serde_json::json!({
            "new": ["x"], "resume": ["x", "{session}"], "open": ["x", "{session}"]
        }));
        assert!(!full.opens() && !full.accepts());
        full.session = Some("s".into());
        assert!(full.opens() && full.accepts());

        let mut plain = chat(serde_json::json!({"new": ["x"]}));
        plain.session = Some("s".into());
        assert!(!plain.opens() && !plain.accepts());
        plain.link = Some("file:///C:/Windows/notepad.exe".into());
        assert!(!plain.opens());
        plain.link = Some("https://example.com".into());
        assert!(plain.opens());
        assert!(chat(serde_json::json!({"new": ["x"], "open": ["x", "{folder}"]})).opens());
    }

    #[test]
    fn quick_answers_offer_the_default_model_when_none_are_listed() {
        let mut tool = chat(serde_json::json!({"new": ["x"]})).tool;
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

//! One agent session behind a chat, whichever tool runs it.
use crate::{delivery, record, tools};
use std::{borrow::Cow, path::PathBuf, sync::Arc, time::Duration};
use t3_client::{Model, ModelChoice};
use tauri::{AppHandle, Manager};

#[derive(Clone)]
pub enum Session {
    T3(Box<delivery::Task>),
    Tool(Box<tools::Command>),
    /// Stands in for a tool in `--check-ui`. The second question fails once (unless `quick`).
    Test {
        failed: bool,
        model: Option<ModelChoice>,
        quick: bool,
        turns: u32,
    },
}

/// A question on its way to the tool.
#[derive(Clone)]
pub struct Ask {
    pub text: String,
    pub image: Option<Image>,
    /// The same for every attempt, so T3 can tell a retry from a second question.
    pub id: uuid::Uuid,
    /// Runs this question and the ones after it. None changes nothing.
    pub model: Option<ModelChoice>,
}

#[derive(Clone)]
pub enum Image {
    /// A capture no tool has yet.
    Unsent(Arc<Vec<u8>>),
    File(PathBuf),
    Gone,
}

impl Ask {
    pub fn new(text: String, png: Option<Vec<u8>>) -> Self {
        Self {
            text,
            image: png.map(|png| Image::Unsent(png.into())),
            id: uuid::Uuid::new_v4(),
            model: None,
        }
    }

    pub fn png(&self) -> Option<&Arc<Vec<u8>>> {
        match &self.image {
            Some(Image::Unsent(png)) => Some(png),
            _ => None,
        }
    }
}

impl Image {
    /// An image that a session's history names.
    pub fn found(app: &AppHandle, path: Option<PathBuf>) -> Self {
        path.and_then(|path| record::capture(app, &path))
            .map_or(Self::Gone, Self::File)
    }

    pub fn read(&self) -> Option<Vec<u8>> {
        match self {
            Self::Unsent(png) => Some(png.to_vec()),
            Self::File(path) => std::fs::read(path).ok(),
            Self::Gone => None,
        }
    }
}

pub struct Message {
    pub agent: bool,
    pub text: String,
    pub images: Vec<Image>,
    /// The T3 run it belongs to.
    pub run: Option<String>,
}

/// What a turn reports while it runs.
pub enum Event {
    /// The tool has the question. This is the session from now on.
    Delivered(Session),
    /// Everything said in the session before this turn, and whether there is more.
    History(Vec<Message>, bool),
    /// The reply so far.
    Text(String),
    Delta(String),
    /// The agent's current step. Empty when there is none.
    Activity(String),
}

pub struct Done {
    pub status: String,
    /// The whole reply, when it differs from what the events said.
    pub text: Option<String>,
    /// Where the capture is now.
    pub image: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    NotSent,
    Expired,
    /// The question may have arrived, so it is never sent again on its own.
    Unconfirmed,
    /// Delivered, but the reply could not be read.
    Unchecked,
    /// A command tool stopped with this error.
    Stopped(String),
}

impl Failure {
    pub fn button(&self) -> &'static str {
        match self {
            Self::NotSent | Self::Stopped(_) => "Retry",
            Self::Expired => "Connect and retry",
            Self::Unconfirmed => "Send again",
            Self::Unchecked => "Check again",
        }
    }

    pub fn delivered(&self) -> bool {
        matches!(self, Self::Unchecked | Self::Stopped(_))
    }
}

pub type Sink<'a> = &'a mut dyn FnMut(Event);

impl Session {
    /// Runs one turn and blocks until its reply. Without a question, waits for the turn that is
    /// already running.
    pub fn turn(
        &mut self,
        app: &AppHandle,
        ask: Option<&Ask>,
        reconnect: bool,
        sink: Sink,
    ) -> Result<Done, Failure> {
        match self {
            Self::T3(task) => task.turn(app, ask, reconnect, sink),
            Self::Tool(command) => command.turn(app, ask.ok_or(Failure::Unchecked)?, sink),
            Self::Test {
                failed,
                model,
                quick,
                turns,
            } => test(app, ask, failed, model, *quick, turns, sink),
        }
    }

    /// Two captures with the same key belong to one chat. None until the session exists.
    pub fn key(&self) -> Option<String> {
        match self {
            Self::T3(task) => Some(record::key(tools::T3, task.thread()?)),
            Self::Tool(command) => command.key(),
            Self::Test { .. } => None,
        }
    }

    /// The T3 run it follows.
    pub fn run(&self) -> Option<&str> {
        match self {
            Self::T3(task) => Some(&task.launch.as_ref()?.run_id),
            _ => None,
        }
    }

    pub fn model(&self) -> Option<&ModelChoice> {
        match self {
            Self::T3(task) => task.model.as_ref(),
            Self::Tool(command) => command.model.as_ref(),
            Self::Test { model, .. } => model.as_ref(),
        }
    }

    /// The models it can go on with. Blocks.
    pub fn models(&self, search: &str) -> anyhow::Result<Vec<Model>> {
        match self {
            Self::T3(_) => t3_client::Client::open(false)?.models(search),
            Self::Tool(command) => Ok(tools::models(&command.tool)),
            Self::Test { .. } => Ok(tools::sample_models()),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::T3(task) => &task.title,
            Self::Tool(command) => &command.title,
            Self::Test { .. } => "Dinner?",
        }
    }

    /// Where the session runs, such as "Claude Code · site".
    pub fn place(&self) -> String {
        match self {
            Self::T3(task) => task.place(),
            Self::Tool(command) => command.place(),
            Self::Test { .. } => "Synthetic · Scratch".into(),
        }
    }

    pub fn title(&self, status: &str) -> Cow<'static, str> {
        match self {
            Self::Tool(command) => command.status(status).into(),
            _ => delivery::title(status).into(),
        }
    }

    pub fn explain<'a>(&self, failure: &'a Failure) -> (Cow<'static, str>, &'a str) {
        match failure {
            Failure::NotSent => ("Couldn’t send".into(), "Open T3 Code and try again."),
            Failure::Expired => ("Connection expired".into(), "Reconnect to send this."),
            Failure::Unconfirmed => (
                "Couldn’t confirm delivery".into(),
                "Check the thread before sending again to avoid a duplicate.",
            ),
            Failure::Unchecked => (
                "Couldn’t check the reply".into(),
                "Open the thread to check its progress.",
            ),
            Failure::Stopped(error) => (self.title("failed"), error),
        }
    }

    /// Stands in for a reply without text.
    pub fn silent(&self) -> &'static str {
        match self {
            Self::Tool(_) => "The reply has no text.",
            _ => "Open the thread in T3 Code to see the result.",
        }
    }

    /// Whether typed questions can ever follow in this session.
    pub fn converses(&self) -> bool {
        match self {
            Self::Tool(command) => command.tool.resume.is_some(),
            _ => true,
        }
    }

    /// Whether one can be sent now.
    pub fn accepts(&self) -> bool {
        self.converses() && (self.key().is_some() || matches!(self, Self::Test { .. }))
    }

    /// Where Open leads while a turn runs, or after it. None when there is nothing to open.
    pub fn opens(&self, busy: bool) -> Option<&str> {
        match self {
            Self::T3(task) => task.thread().map(|_| "T3"),
            Self::Tool(command) => command.opens(busy).then_some(&command.tool.name),
            Self::Test { .. } => Some("T3"),
        }
    }

    pub fn open(&self, app: &AppHandle) {
        match self {
            Self::T3(task) => task.open(app),
            Self::Tool(command) => command.open(app),
            Self::Test { .. } => (),
        }
    }

    /// Puts an answered Scratch thread away in T3. Returns whether it did.
    pub fn settle(&self) -> bool {
        matches!(self, Self::T3(task) if task.settle())
    }

    pub fn reopen(&self) -> anyhow::Result<()> {
        match self {
            Self::T3(task) => task.reopen(),
            _ => Ok(()),
        }
    }
}

/// Says enough to show every part of a chat.
fn test(
    app: &AppHandle,
    ask: Option<&Ask>,
    failed: &mut bool,
    model: &mut Option<ModelChoice>,
    quick: bool,
    turns: &mut u32,
    sink: Sink,
) -> Result<Done, Failure> {
    let text = ask.map_or("", |ask| &ask.text);
    let first = *turns == 0;
    if !quick && !first && !std::mem::replace(failed, true) {
        return Err(Failure::NotSent);
    }
    *turns += 1;
    *model = ask.and_then(|ask| ask.model.clone()).or(model.take());
    sink(Event::Delivered(Session::Test {
        failed: *failed,
        model: model.clone(),
        quick,
        turns: *turns,
    }));
    if quick {
        sink(Event::Activity("Thinking".into()));
        sink(Event::Delta(format!("Quick answer: {text}")));
    } else if first {
        let message = |agent, text: &str, images| Message {
            agent,
            text: text.into(),
            images,
            run: None,
        };
        let history = vec![
            message(false, "When do we land?\nLocal time", vec![Image::Gone]),
            message(true, "|Event|Time|\n|---|---|\n|Land|17:30|", Vec::new()),
        ];
        sink(Event::History(history, true));
        sink(Event::Activity("Reading plan.md".into()));
        sink(Event::Delta("**90 min".into()));
        sink(Event::Delta("utes**\n\n```txt\nexam".into()));
        sink(Event::Delta("ple\n```".into()));
        sink(Event::Activity("Running tests".into()));
    } else if text.starts_with("Closing") {
        while app
            .webview_windows()
            .keys()
            .any(|label| label.starts_with("chat-"))
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        sink(Event::Text(format!("Echo: {text}")));
    } else {
        sink(Event::Text(format!("Echo: {text}")));
    }
    Ok(Done {
        status: "completed".into(),
        text: None,
        image: None,
    })
}

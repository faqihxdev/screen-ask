use crate::{
    State, destinations,
    menu::{Controls, SHORTCUT},
    notice::{self, Action, Notice},
    record,
    session::{Ask, Done, Event, Failure, Image, Message, Session, Sink},
    settings, tools, worker,
};
use std::{collections::HashMap, path::PathBuf, sync::atomic::Ordering::Relaxed};
use t3_client::{
    Client, Destination, Launch, ModelChoice, Step, Submission, Thread, Unconfirmed, expired,
};
use tauri::{AppHandle, Manager};

pub fn pairing(app: &AppHandle) {
    notice::show(
        app,
        Notice::new(
            "Connect to T3 Code",
            "Allow full access to run tasks using each project’s default mode.",
            "Connect",
            Action::Connect,
        ),
    );
}

pub fn refresh(app: &AppHandle, interactive: bool) {
    if app.state::<State>().refreshing.swap(true, Relaxed) {
        return;
    }
    worker(app, move |app| {
        let state = app.state::<State>();
        let controls = app.state::<Controls>();
        let pair = !Client::paired() || state.reconnect.load(Relaxed);
        if pair && !interactive {
            pairing(&app);
        } else {
            let _ = controls.connect.set_enabled(false);
            let _ = controls.connect.set_text("Connecting…");
            settings::refresh(&app);
            match Client::open(pair).and_then(|mut c| destinations::load(&app, &mut c)) {
                Ok(()) => {
                    state.reconnect.store(false, Relaxed);
                    let _ = controls.connect.set_text("Refresh projects");
                    if interactive {
                        notice::show(
                            &app,
                            Notice::plain(
                                if pair {
                                    "Connected to T3 Code"
                                } else {
                                    "Projects updated"
                                },
                                if controls.registered {
                                    format!("Press {SHORTCUT} to capture.")
                                } else {
                                    "Choose Capture in the ScreenAsk menu.".to_string()
                                },
                            ),
                        );
                    }
                }
                Err(err) => {
                    let reconnect = pair || expired(&err);
                    state.reconnect.store(reconnect, Relaxed);
                    let _ = controls.connect.set_text(if reconnect {
                        "Reconnect to T3 Code…"
                    } else {
                        "Refresh projects"
                    });
                    notice::show(
                        &app,
                        Notice::new(
                            "T3 Code unavailable",
                            if reconnect {
                                "Open T3 Code and check Sharing & access."
                            } else {
                                "Open T3 Code to refresh your projects."
                            },
                            "Try again",
                            Action::Connect,
                        ),
                    );
                }
            }
            let _ = controls.connect.set_enabled(true);
        }
        state.refreshing.store(false, Relaxed);
        settings::refresh(&app);
    });
}

pub fn browse(link: &str) -> bool {
    let program = if cfg!(windows) {
        "explorer.exe"
    } else {
        "/usr/bin/open"
    };
    std::process::Command::new(program)
        .arg(link)
        .spawn()
        .is_ok()
}

pub fn open(app: &AppHandle, link: Option<String>) {
    if link.is_some_and(|link| browse(&link)) {
        return;
    }
    notice::show(
        app,
        Notice::plain(
            "Open T3 Code",
            "Find this thread in your recent conversations.",
        ),
    );
}

fn connect(app: &AppHandle, reconnect: bool) -> anyhow::Result<Client> {
    let client = Client::open(reconnect)?;
    if reconnect {
        app.state::<State>().reconnect.store(false, Relaxed);
        refresh(app, false);
    }
    Ok(client)
}

/// Whether the user has to approve the connection again. Updates the menu if so.
fn lost_access(app: &AppHandle, err: &anyhow::Error, reconnect: bool) -> bool {
    let state = app.state::<State>();
    let lost = expired(err) || (reconnect && state.reconnect.load(Relaxed));
    if lost {
        state.reconnect.store(true, Relaxed);
        let _ = app
            .state::<Controls>()
            .connect
            .set_text("Reconnect to T3 Code…");
    }
    lost
}

/// A thread in T3 Code, or the question that will start one.
#[derive(Clone)]
pub struct Task {
    to: Destination,
    pub title: String,
    pub launch: Option<Launch>,
    /// What the thread ran with last. None until that is known.
    pub model: Option<ModelChoice>,
}

impl Task {
    pub fn new(to: Destination, question: &str) -> Self {
        let title = match &to {
            Destination::Reply(thread) => thread.title.clone(),
            _ => t3_client::title(question),
        };
        Self {
            to,
            title,
            launch: None,
            model: None,
        }
    }

    pub fn thread(&self) -> Option<&str> {
        match (&self.launch, &self.to) {
            (Some(launch), _) => Some(&launch.thread_id),
            (None, Destination::Reply(thread)) => Some(&thread.id),
            _ => None,
        }
    }

    fn link(&self) -> Option<&str> {
        match (&self.launch, &self.to) {
            (Some(launch), _) => launch.link.as_deref(),
            (None, Destination::Reply(thread)) => thread.link.as_deref(),
            _ => None,
        }
    }

    pub fn place(&self) -> String {
        let project = self.to.project();
        format!("T3 Code · {}", project.map_or("Scratch", |p| &p.title))
    }

    fn submission(&self, ask: &Ask) -> Submission {
        let destination = match &self.launch {
            Some(launch) => Destination::Reply(Thread {
                id: launch.thread_id.clone(),
                title: self.title.clone(),
                project: self.to.project().cloned(),
                link: launch.link.clone(),
                updated: String::new(),
                status: String::new(),
                quiet: false,
            }),
            None => self.to.clone(),
        };
        Submission {
            destination,
            model: ask.model.clone(),
            message: ask.text.clone(),
            png: ask.png().cloned(),
            request_id: ask.id,
        }
    }

    pub fn turn(
        &mut self,
        app: &AppHandle,
        ask: Option<&Ask>,
        reconnect: bool,
        sink: Sink,
    ) -> Result<Done, Failure> {
        let failure = |err: anyhow::Error| {
            if lost_access(app, &err, reconnect) {
                Failure::Expired
            } else if err.is::<Unconfirmed>() {
                Failure::Unconfirmed
            } else {
                Failure::NotSent
            }
        };
        let mut client = connect(app, reconnect).map_err(|err| match ask {
            Some(_) => failure(err),
            None => Failure::Unchecked,
        })?;
        let mut image = None;
        if let Some(ask) = ask {
            let known = self.thread().map(str::to_owned);
            let first = self.launch.is_none();
            if let (Some(thread), Some(model)) = (&known, &ask.model) {
                client.set_model(thread, model).map_err(failure)?;
            }
            let request = self.submission(ask);
            let launch = match (request.png.is_some(), self.thread()) {
                (false, Some(thread)) => client.send(thread, self.link(), &ask.text),
                _ => client.launch(&request),
            }
            .map_err(failure)?;
            if first || request.png.is_some() {
                destinations::remember(app, &request, &launch);
            }
            if let Some(png) = &request.png {
                image = remember(app, &launch, png);
            }
            self.model = ask.model.clone();
            if self.model.is_none() {
                self.model = client.model(&launch.thread_id).ok();
            }
            self.launch = Some(launch);
            sink(Event::Delivered(Session::T3(Box::new(self.clone()))));
            if known.is_some() {
                self.history(app, &mut client, sink);
            }
        }
        let launch = self.launch.as_ref().ok_or(Failure::Unchecked)?;
        let update = client
            .wait_for_reply(launch, &mut |progress| {
                sink(Event::Text(progress.text));
                sink(Event::Activity(match progress.step {
                    Some(Step::Thinking) => agent_tools::THINKING.into(),
                    Some(Step::Writing) => agent_tools::WRITING.into(),
                    Some(Step::Tool(name, input)) => agent_tools::step(&name, &input),
                    None => String::new(),
                }));
            })
            .map_err(|_| Failure::Unchecked)?;
        Ok(Done {
            status: update.status,
            text: update.text,
            image,
        })
    }

    fn history(&self, app: &AppHandle, client: &mut Client, sink: Sink) {
        let Some(launch) = &self.launch else { return };
        let Ok((messages, cut)) = client.history(launch, tools::HISTORY) else {
            return;
        };
        let key = record::key(tools::T3, &launch.thread_id);
        let mut captures: HashMap<_, _> = record::turns(app, &key)
            .into_iter()
            .filter_map(|turn| Some((turn.run?, turn.image)))
            .collect();
        let messages = messages
            .into_iter()
            .map(|message| {
                let run = message.run_id.as_ref().filter(|_| !message.agent);
                let image = run.and_then(|run| captures.remove(run));
                Message {
                    agent: message.agent,
                    text: message.text,
                    run: message.run_id,
                    images: image
                        .map(|path| Image::found(app, path))
                        .into_iter()
                        .collect(),
                }
            })
            .collect();
        sink(Event::History(messages, cut));
    }

    pub fn open(&self, app: &AppHandle) {
        open(app, self.link().map(str::to_owned));
    }

    /// Threads in Scratch leave the active list once they are answered.
    pub fn settle(&self) -> bool {
        self.to.project().is_none()
            && self.launch.as_ref().is_some_and(|launch| {
                launch.link.is_some()
                    && Client::open(false)
                        .and_then(|mut c| c.settle(launch))
                        .unwrap_or(false)
            })
    }

    pub fn reopen(&self) -> anyhow::Result<()> {
        match &self.launch {
            Some(launch) => Client::open(false)?.reopen(launch),
            None => Ok(()),
        }
    }
}

/// T3 does not hand out the images of a thread, so the capture stays here for its thumbnail.
fn remember(app: &AppHandle, launch: &Launch, png: &[u8]) -> Option<PathBuf> {
    let image = record::store(app, png).ok()?;
    let key = record::key(tools::T3, &launch.thread_id);
    let turn = record::Turn {
        run: Some(launch.run_id.clone()),
        image: Some(image.clone()),
        ..Default::default()
    };
    record::add(app, None, &key, &turn);
    Some(image)
}

pub fn title(status: &str) -> &'static str {
    match status {
        "completed" => "T3 replied",
        "waiting" => "T3 needs your input",
        "failed" => "T3 couldn’t finish the task",
        "cancelled" => "Thread cancelled",
        _ => "Thread stopped",
    }
}

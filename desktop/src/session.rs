//! The session behind a shown reply, so a reply typed in ScreenAsk can continue it.
use crate::{answer, delivery, notice, settings, tools, worker};
use anyhow::Result;
use std::{
    borrow::Cow,
    sync::{Arc, Mutex},
};
use t3_client::{Client, Launch, Update, expired};
use tauri::{AppHandle, WebviewWindow};

#[derive(Clone)]
pub enum Session {
    T3 {
        launch: Launch,
        quick: bool,
    },
    Tool(Box<tools::Chat>),
    /// Stands in for a tool in `--check-ui`. Its first delivery fails.
    Test {
        failed: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    NotSent,
    Expired,
    /// The message may have arrived, so it is never sent again on its own.
    Unconfirmed,
    /// Delivered, but the reply could not be read.
    Unchecked,
    /// A command tool stopped with this error.
    Stopped(String),
}

impl Failure {
    fn text(&self) -> (&'static str, &str) {
        match self {
            Self::NotSent => ("Couldn’t send", "Open T3 Code and try again."),
            Self::Expired => ("Connection expired", "Reconnect to send this."),
            Self::Unconfirmed => (
                "Couldn’t confirm delivery",
                "Check the thread before sending again.",
            ),
            Self::Unchecked => (
                "Couldn’t check the reply",
                "Open the thread to check its progress.",
            ),
            Self::Stopped(error) => ("Couldn’t finish", error),
        }
    }
}

impl Session {
    /// Runs one turn and blocks until its reply. With a message, delivers it first and calls
    /// `delivered` once the tool has it. Without one, waits for the turn already running.
    pub fn turn(
        &mut self,
        app: &AppHandle,
        message: Option<&str>,
        reconnect: bool,
        delivered: impl FnOnce(&Self),
    ) -> Result<Update, Failure> {
        match self {
            Self::T3 { launch, quick } => {
                let quick = *quick;
                let mut client = match delivery::connect(app, reconnect) {
                    Ok(client) => client,
                    Err(_) if message.is_none() => return Err(Failure::Unchecked),
                    Err(err) if delivery::lost_access(app, &err, reconnect) => {
                        return Err(Failure::Expired);
                    }
                    Err(_) => return Err(Failure::NotSent),
                };
                if let Some(message) = message {
                    *launch = client.send(launch, message).map_err(|err| {
                        if expired(&err) {
                            delivery::lost_access(app, &err, reconnect);
                            Failure::Expired
                        } else {
                            Failure::Unconfirmed
                        }
                    })?;
                }
                let launch = launch.clone();
                delivered(self);
                client
                    .wait_for_reply(&launch, quick)
                    .map_err(|_| Failure::Unchecked)
            }
            Self::Tool(_) => {
                delivered(self);
                let Self::Tool(chat) = self else {
                    unreachable!()
                };
                chat.turn(app, message)
            }
            Self::Test { failed } => {
                if message.is_some() && !std::mem::replace(failed, true) {
                    return Err(Failure::NotSent);
                }
                delivered(self);
                Ok(Update {
                    status: "completed".into(),
                    answer: Some(match message {
                        Some(message) => format!("Echo: {message}"),
                        None => "**90 minutes**\n\n```txt\nexample\n```".into(),
                    }),
                })
            }
        }
    }

    pub fn title(&self, status: &str) -> Cow<'static, str> {
        match self {
            Self::Tool(chat) => chat.title(status).into(),
            _ => delivery::title(status).into(),
        }
    }

    pub fn explain<'a>(&self, failure: &'a Failure) -> (Cow<'static, str>, &'a str) {
        let (title, body) = failure.text();
        match (self, failure) {
            (Self::Tool(_), Failure::Stopped(_)) => (self.title("failed"), body),
            _ => (title.into(), body),
        }
    }

    /// Stands in for a reply without text.
    pub fn silent(&self) -> &'static str {
        match self {
            Self::Tool(_) => "The reply has no text.",
            _ => "View the thread in T3 Code.",
        }
    }

    /// The chat whose capture still needs an answer.
    pub fn unanswered(&self) -> Option<&tools::Chat> {
        match self {
            Self::Tool(chat) if chat.capture.is_some() => Some(chat),
            _ => None,
        }
    }

    /// Whether a typed reply can continue the session after a turn that ended with `status`.
    pub fn accepts(&self, status: &str) -> bool {
        match self {
            // T3 is waiting for an approval or an answer that only its own window can give.
            Self::T3 { .. } => status != "waiting",
            Self::Tool(chat) => chat.accepts(),
            Self::Test { .. } => true,
        }
    }

    /// Where Open leads. None when there is nothing to open.
    pub fn opens(&self) -> Option<&str> {
        match self {
            Self::Tool(chat) => chat.opens().then_some(&chat.tool.name),
            _ => Some("T3"),
        }
    }

    pub fn open(&self, app: &AppHandle) {
        match self {
            Self::T3 { launch, .. } => delivery::open(app, launch.link.clone()),
            Self::Tool(chat) => chat.open(app),
            Self::Test { .. } => (),
        }
    }

    /// Puts a finished Quick answer away in the tool. Returns whether it did.
    pub fn settle(&self) -> bool {
        match self {
            Self::T3 { launch, quick } => {
                *quick
                    && launch.link.is_some()
                    && Client::open(false)
                        .and_then(|mut c| c.settle_answer(launch))
                        .unwrap_or(false)
            }
            Self::Tool(_) | Self::Test { .. } => false,
        }
    }

    pub fn reopen(&self) -> Result<()> {
        match self {
            Self::T3 { launch, .. } => Client::open(false)?.reopen_answer(launch),
            Self::Tool(_) | Self::Test { .. } => Ok(()),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Phase {
    #[default]
    Idle,
    Sending,
    Working,
    Failed,
}

/// What the reply box shows. `message` is on its way, or was not delivered.
#[derive(Clone, Default, serde::Serialize)]
pub struct Draft {
    phase: Phase,
    message: Option<String>,
    note: String,
    button: &'static str,
    #[serde(skip)]
    reconnect: bool,
}

impl Draft {
    fn failed(session: &Session, failure: &Failure, message: Option<String>) -> Self {
        let (title, hint) = session.explain(failure);
        Self {
            phase: Phase::Failed,
            message,
            note: if *failure == Failure::Unchecked {
                String::new()
            } else {
                format!("{title}. {hint}")
            },
            button: match failure {
                Failure::NotSent | Failure::Stopped(_) => "Retry",
                Failure::Expired => "Connect and retry",
                Failure::Unconfirmed => "Send again",
                Failure::Unchecked => "Check again",
            },
            reconnect: *failure == Failure::Expired,
        }
    }
}

struct State {
    session: Session,
    draft: Draft,
    accepts: bool,
}

/// A session shared by the window that shows it and the work that waits for its reply.
pub struct Conversation(Mutex<State>);

impl Conversation {
    /// Starts out claimed, waiting for the reply to the capture that opened the session.
    pub fn new(session: Session) -> Arc<Self> {
        Arc::new(Self(Mutex::new(State {
            session,
            draft: Draft {
                phase: Phase::Working,
                ..Draft::default()
            },
            accepts: true,
        })))
    }

    pub fn session(&self) -> Session {
        self.0.lock().unwrap().session.clone()
    }

    /// None when the session takes no typed replies.
    pub fn draft(&self) -> Option<Draft> {
        let state = self.0.lock().unwrap();
        (state.accepts && state.session.unanswered().is_none()).then(|| state.draft.clone())
    }

    /// Whether the run that should have answered the capture failed.
    pub fn stopped(&self) -> bool {
        let state = self.0.lock().unwrap();
        state.draft.phase == Phase::Failed && state.session.unanswered().is_some()
    }

    /// Claims the conversation for one turn, so a second click cannot send twice.
    fn begin(&self, message: Option<String>) -> Result<(), &'static str> {
        let mut state = self.0.lock().unwrap();
        if matches!(state.draft.phase, Phase::Sending | Phase::Working) {
            return Err("Still working");
        }
        let unanswered = state.session.unanswered().is_some();
        if !state.accepts
            || (unanswered && message.is_some())
            || message.as_ref().is_some_and(|m| m.trim().is_empty())
        {
            return Err("Type a reply to send");
        }
        state.draft = Draft {
            phase: if message.is_some() {
                Phase::Sending
            } else {
                Phase::Working
            },
            message,
            reconnect: state.draft.reconnect,
            ..Draft::default()
        };
        Ok(())
    }

    /// Runs the turn that `new` or `begin` claimed. `changed` is called when the message is delivered.
    pub fn run(&self, app: &AppHandle, changed: impl FnOnce()) -> Result<Update, Failure> {
        let (mut session, draft) = {
            let state = self.0.lock().unwrap();
            (state.session.clone(), state.draft.clone())
        };
        let message = draft.message.as_deref();
        let result = session.turn(app, message, draft.reconnect, |session| {
            let mut state = self.0.lock().unwrap();
            state.session = session.clone();
            state.draft.phase = Phase::Working;
            drop(state);
            changed();
        });
        let mut state = self.0.lock().unwrap();
        state.session = session;
        state.draft = match &result {
            Ok(update) => {
                state.accepts = state.session.accepts(&update.status);
                Draft::default()
            }
            Err(failure) => {
                let message = draft.message.filter(|_| *failure != Failure::Unchecked);
                Draft::failed(&state.session, failure, message)
            }
        };
        result
    }
}

/// Sends a typed reply, or without a message checks again for the one already on its way.
#[tauri::command]
pub async fn reply(
    app: AppHandle,
    window: WebviewWindow,
    message: Option<String>,
) -> Result<(), String> {
    if window.label() == "notice" {
        let conversation = notice::conversation(&app).ok_or("Invalid window")?;
        conversation.begin(message)?;
        worker(&app, move |app| notice::converse(&app, &conversation));
    } else {
        let job = answer::get(&app, &window)?;
        job.conversation.begin(message)?;
        worker(&app, move |app| answer::converse(&app, &job));
    }
    Ok(())
}

/// Switches the tool and picks one of its sessions. Ends in `checked`.
pub fn check_card(window: &WebviewWindow) -> tauri::Result<()> {
    window.eval(include_str!("check_card.js"))
}

/// Types into the reply box, sends twice and waits for the reply. Ends in `checked`.
pub fn check(window: &WebviewWindow) -> tauri::Result<()> {
    let height = f64::from(window.inner_size()?.height) / window.scale_factor()?;
    window.eval(format!(
        "({})({height})",
        include_str!("check_reply.js").trim_end()
    ))
}

#[tauri::command]
pub async fn checked(app: AppHandle, window: WebviewWindow, error: Option<String>) {
    if !crate::smoke_test() {
        return;
    }
    if let Some(error) = error {
        eprintln!("{}: {error}", window.label());
        app.exit(12);
    } else if window.label() == "capture" {
        notice::converse(&app, &Conversation::new(Session::Test { failed: false }));
        notice::show(&app, notice::Notice::plain("Second", "Queued reply"));
    } else if window.label() == "notice" {
        notice::resolve(app, window, false).await;
    } else if settings::create(&app).is_err() {
        app.exit(9);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conversation() -> Arc<Conversation> {
        Conversation::new(Session::T3 {
            launch: Launch {
                thread_id: "t".into(),
                run_id: "r".into(),
                link: None,
            },
            quick: false,
        })
    }

    #[test]
    fn one_reply_at_a_time_and_never_an_empty_one() {
        let chat = conversation();
        assert!(chat.begin(Some("Too early".into())).is_err());
        chat.0.lock().unwrap().draft = Draft::default();
        assert!(chat.begin(Some(" \n".into())).is_err());
        assert!(chat.begin(Some("And by train?".into())).is_ok());
        assert!(chat.begin(Some("And by train?".into())).is_err());
        assert!(chat.begin(None).is_err());
    }

    #[test]
    fn a_failed_reply_keeps_its_text_and_says_whether_it_may_have_arrived() {
        let text = Some("And by train?".to_string());
        let session = conversation().session();
        let lost = Draft::failed(&session, &Failure::Unconfirmed, text.clone());
        assert_eq!(lost.message, text);
        assert_eq!(
            lost.note,
            "Couldn’t confirm delivery. Check the thread before sending again."
        );
        assert_ne!(lost.button, "Retry");
        assert!(!lost.reconnect);
        assert!(Draft::failed(&session, &Failure::Expired, text).reconnect);
    }

    #[test]
    fn t3_requests_are_answered_in_t3() {
        let session = conversation().session();
        assert!(session.accepts("completed") && session.accepts("failed"));
        assert!(!session.accepts("waiting"));
    }
}

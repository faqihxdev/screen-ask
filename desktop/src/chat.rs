//! Chat windows, and the work that waits for the replies they show.
use crate::{
    State, capture, delivery, focus, glass, is_active, markdown,
    menu::Controls,
    notice::{self, Notice},
    record,
    session::{Ask, Done, Event, Failure, Image, Message, Session},
    sessions, settings,
    tools::{self, Card, Choice, Target},
    worker,
};
use agent_tools::Settings;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
};
use t3_client::{Client, ModelChoice};
use tauri::{
    AppHandle, LogicalSize, Manager, Monitor, PhysicalPosition, PhysicalSize, UserAttentionType,
    WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};

/// A Quick Ask window before the user submits its first prompt.
pub struct PendingAsk {
    pub card: Card,
    pub monitor: Monitor,
    pub borrowed: bool,
}

#[derive(Serialize)]
pub struct AskMetadata {
    tools: Vec<Choice>,
    tool: String,
    refresh: bool,
    auto_listen: bool,
}

#[derive(Serialize)]
pub struct MorphResult {
    morphed: bool,
}

/// A session, what was said in it, and the window that shows it.
pub struct Chat {
    label: String,
    talk: Mutex<Talk>,
    lifecycle: Mutex<Lifecycle>,
    /// The page knows there is something new and has not asked for it yet.
    told: AtomicBool,
    /// Comes to the front once the capture is over.
    held: AtomicBool,
    /// Stays above other windows while pinned.
    pinned: AtomicBool,
    placed: Mutex<Option<Place>>,
}

#[derive(Default)]
struct Lifecycle {
    opened: bool,
    settled: bool,
}

struct Talk {
    session: Session,
    history: Vec<Message>,
    /// Goes up with each new history, so its messages get new ids.
    generation: u32,
    /// The history has older messages that do not show.
    cut: bool,
    turns: Vec<Turn>,
    busy: bool,
    draft: String,
    /// A screenshot captured directly into this chat's reply box.
    pending_image: Option<Vec<u8>>,
    /// Increments on each pending_image change so the page always redraws replacements.
    image_rev: u32,
    /// Picked in the window for the next question.
    picked: Option<ModelChoice>,
}

struct Turn {
    ask: Ask,
    phase: Phase,
    /// The question is with the tool already, so only wait for the reply.
    waits: bool,
    /// The session as this turn left it, to look for its own reply and not a later one.
    sent: Option<Session>,
    reconnect: bool,
    text: String,
    activity: String,
    /// Goes up with each change to the reply.
    rev: u32,
}

#[derive(Clone, Debug, PartialEq)]
enum Phase {
    Queued,
    Sending,
    Working,
    /// Ended with this status.
    Done(String),
    Failed(Failure),
}

struct Job {
    session: Session,
    ask: Option<Ask>,
    reconnect: bool,
}

#[derive(Serialize)]
pub struct Content {
    title: String,
    place: String,
    /// Where Open leads.
    open: Option<String>,
    /// Whether questions can be typed here, and whether one can be sent now.
    converses: bool,
    ready: bool,
    cut: bool,
    draft: String,
    /// What the next question runs with. None when only the tool knows.
    model: Option<ModelChoice>,
    pinned: bool,
    image_rev: Option<u32>,
    items: Vec<Item>,
}

#[derive(Serialize)]
struct Item {
    id: String,
    rev: u32,
    /// None when the page has this revision.
    body: Option<Body>,
}

#[derive(Default, Serialize)]
struct Body {
    agent: bool,
    /// What Copy gives. None while the reply is still being written.
    text: Option<String>,
    html: String,
    images: usize,
    /// The one line that says what the agent is doing.
    activity: Option<String>,
    note: String,
    button: &'static str,
}

impl Turn {
    fn new(ask: Ask) -> Self {
        Self {
            ask,
            phase: Phase::Queued,
            waits: false,
            sent: None,
            reconnect: false,
            text: String::new(),
            activity: String::new(),
            rev: 0,
        }
    }

    fn running(&self) -> bool {
        matches!(self.phase, Phase::Sending | Phase::Working)
    }

    /// Whether the question can be sent again, or its reply looked for again.
    fn stuck(&self) -> bool {
        match &self.phase {
            Phase::Failed(_) => true,
            Phase::Done(status) => status == "waiting",
            _ => false,
        }
    }

    fn undelivered(&self) -> bool {
        matches!(&self.phase, Phase::Failed(failure) if !failure.delivered())
    }

    /// A note under the message, and the button that goes with it.
    fn note(&self, session: &Session) -> (String, &'static str) {
        match &self.phase {
            Phase::Queued if !self.waits => ("Queued".into(), ""),
            Phase::Failed(failure) => {
                let (title, hint) = session.explain(failure);
                (format!("{title}. {hint}"), failure.button())
            }
            Phase::Done(status) if status != "completed" => {
                let asks = status == "waiting" && matches!(session, Session::T3(_));
                let title = format!("{}.", session.title(status));
                (title, if asks { "Check again" } else { "" })
            }
            Phase::Done(_) if self.text.trim().is_empty() => (session.silent().into(), ""),
            _ => Default::default(),
        }
    }

    fn question(&self, session: &Session) -> Body {
        let shown = self.phase == Phase::Queued || self.undelivered();
        let (note, button) = if shown {
            self.note(session)
        } else {
            Default::default()
        };
        Body {
            text: Some(self.ask.text.clone()),
            images: self.ask.image.iter().len(),
            note,
            button,
            ..Default::default()
        }
    }

    fn reply(&self, session: &Session) -> Body {
        let activity = match self.phase {
            Phase::Sending => Some("Sending"),
            Phase::Working if self.activity.is_empty() => Some("Working"),
            Phase::Working => Some(&*self.activity),
            _ => None,
        };
        let (note, button) = self.note(session);
        Body {
            agent: true,
            text: (activity.is_none() && !self.text.is_empty()).then(|| self.text.clone()),
            html: markdown::render(&self.text),
            images: 0,
            activity: activity.map(str::to_owned),
            note,
            button,
        }
    }
}

impl Talk {
    /// T3 is waiting for an approval or an answer that only its own window can give.
    fn blocked(&self) -> bool {
        let last = self.turns.last().map(|turn| &turn.phase);
        matches!(self.session, Session::T3(_))
            && matches!(last, Some(Phase::Done(status)) if status == "waiting")
    }

    /// What the next question runs with.
    fn model(&self) -> Option<&ModelChoice> {
        self.pending().or(self.session.model())
    }

    /// Picked now, or with a question that has not got there yet. The session does not have it.
    fn pending(&self) -> Option<&ModelChoice> {
        let waiting = |turn: &&Turn| {
            matches!(turn.phase, Phase::Queued | Phase::Sending) || turn.undelivered()
        };
        let mut waiting = self.turns.iter().rev().take_while(waiting);
        self.picked
            .as_ref()
            .or_else(|| waiting.find_map(|turn| turn.ask.model.as_ref()))
    }

    fn current(&mut self) -> Option<&mut Turn> {
        self.turns.iter_mut().find(|turn| turn.running())
    }

    /// The next turn to run. Ends the work when there is none.
    fn next(&mut self) -> Option<Job> {
        let turn = self.turns.iter_mut().find(|t| t.phase == Phase::Queued);
        self.busy = turn.is_some();
        let turn = turn?;
        turn.phase = if turn.waits {
            Phase::Working
        } else {
            turn.text.clear();
            Phase::Sending
        };
        turn.activity.clear();
        turn.rev += 1;
        let sent = turn.sent.as_ref().filter(|_| turn.waits);
        Some(Job {
            session: sent.unwrap_or(&self.session).clone(),
            ask: (!turn.waits).then(|| turn.ask.clone()),
            reconnect: std::mem::take(&mut turn.reconnect),
        })
    }

    fn apply(&mut self, event: Event) {
        let Some(turn) = self.current() else { return };
        turn.rev += 1;
        match event {
            Event::Text(text) => turn.text = text,
            Event::Delta(text) => turn.text.push_str(&text),
            Event::Activity(step) => turn.activity = step,
            Event::Delivered(session) => {
                turn.phase = Phase::Working;
                turn.sent = Some(session.clone());
                self.session = session;
            }
            Event::History(messages, cut) => self.remember(messages, cut),
        }
    }

    /// The tool's own history has the turns that ended here, and those made elsewhere.
    fn remember(&mut self, mut messages: Vec<Message>, cut: bool) {
        let ended = |turn: &Turn| matches!(turn.phase, Phase::Done(_));
        // A turn still without its reply shows its own state, and so not in the history too.
        for turn in self.turns.iter().filter(|turn| !ended(turn)) {
            if let Some(run) = turn.sent.as_ref().and_then(Session::run) {
                messages.retain(|message| message.run.as_deref() != Some(run));
            }
        }
        let mut shown = Vec::new();
        for message in &self.history {
            shown.push((message.agent, message.text.trim()));
        }
        for turn in self.turns.iter().filter(|turn| ended(turn)) {
            shown.push((false, turn.ask.text.trim()));
            shown.extend(Some((true, turn.text.trim())).filter(|(_, text)| !text.is_empty()));
        }
        let new = messages.iter().map(|m| (m.agent, m.text.trim()));
        if shown.into_iter().eq(new) {
            return;
        }
        self.turns.retain(|turn| !ended(turn));
        self.history = messages;
        self.generation += 1;
        self.cut = cut;
    }

    fn finish(&mut self, session: Session, result: Result<Done, Failure>) {
        let Some(turn) = self.turns.iter_mut().find(|turn| turn.running()) else {
            return;
        };
        if !turn.waits {
            self.session = session;
        }
        turn.rev += 1;
        turn.phase = match result {
            Ok(done) => {
                turn.text = done.text.unwrap_or(std::mem::take(&mut turn.text));
                if let Some(path) = done.image {
                    turn.ask.image = Some(Image::File(path));
                }
                Phase::Done(done.status)
            }
            Err(failure) => {
                turn.reconnect = failure == Failure::Expired;
                Phase::Failed(failure)
            }
        };
    }

    /// Queues a turn that got stuck. A question goes to the end, where it will be answered.
    fn retry(&mut self, id: uuid::Uuid) -> bool {
        let stuck = |turn: &Turn| turn.ask.id == id && turn.stuck();
        let Some(at) = self.turns.iter().position(stuck) else {
            return false;
        };
        let model = self.pending().cloned();
        let mut turn = self.turns.remove(at);
        turn.waits = matches!(
            turn.phase,
            Phase::Done(_) | Phase::Failed(Failure::Unchecked)
        );
        if !turn.waits {
            self.picked = None;
            turn.ask.model = model;
        }
        turn.phase = Phase::Queued;
        turn.rev += 1;
        let at = if turn.waits { at } else { self.turns.len() };
        self.turns.insert(at, turn);
        true
    }

    fn items(&self, known: &HashMap<String, u32>) -> Vec<Item> {
        let mut items = Vec::new();
        let mut add = |id: String, rev, body: &dyn Fn() -> Body| {
            let body = (known.get(&id) != Some(&rev)).then(body);
            items.push(Item { id, rev, body });
        };
        for (n, message) in self.history.iter().enumerate() {
            add(format!("h{}-{n}", self.generation), 0, &|| Body {
                agent: message.agent,
                text: Some(message.text.clone()),
                html: if message.agent {
                    markdown::render(&message.text)
                } else {
                    String::new()
                },
                images: message.images.len(),
                ..Default::default()
            });
        }
        for turn in &self.turns {
            let id = turn.ask.id;
            // The question itself only changes with where it is.
            let place = match &turn.phase {
                Phase::Queued => 1,
                Phase::Failed(failure) if !failure.delivered() => turn.rev + 2,
                _ => 0,
            };
            add(format!("q{id}"), place, &|| turn.question(&self.session));
            if turn.phase != Phase::Queued && !turn.undelivered() {
                add(format!("r{id}"), turn.rev, &|| turn.reply(&self.session));
            }
        }
        items
    }

    fn image(&self, id: &str, n: usize) -> Option<&Image> {
        if let Some(at) = id.strip_prefix(&format!("h{}-", self.generation)) {
            return self.history.get(at.parse::<usize>().ok()?)?.images.get(n);
        }
        let turn = self
            .turns
            .iter()
            .find(|turn| id.strip_prefix('q') == Some(&turn.ask.id.to_string()))?;
        turn.ask.image.as_ref()
    }
}

impl Chat {
    fn new(session: Session) -> Arc<Self> {
        Self::with_label(format!("chat-{}", uuid::Uuid::new_v4()), session)
    }

    fn with_label(label: String, session: Session) -> Arc<Self> {
        Arc::new(Self {
            label,
            talk: Mutex::new(Talk {
                session,
                history: Vec::new(),
                generation: 0,
                cut: false,
                turns: Vec::new(),
                busy: false,
                draft: String::new(),
                pending_image: None,
                image_rev: 0,
                picked: None,
            }),
            lifecycle: Mutex::default(),
            told: AtomicBool::default(),
            held: AtomicBool::default(),
            pinned: AtomicBool::default(),
            placed: Mutex::default(),
        })
    }

    fn session(&self) -> Session {
        self.talk.lock().unwrap().session.clone()
    }

    /// Adds a question. Returns whether the caller has to start the work.
    fn push(&self, mut ask: Ask) -> bool {
        let mut talk = self.talk.lock().unwrap();
        ask.model = ask.model.or_else(|| talk.pending().cloned());
        talk.picked = None;
        talk.turns.push(Turn::new(ask));
        !std::mem::replace(&mut talk.busy, true)
    }

    fn window(&self, app: &AppHandle) -> Option<WebviewWindow> {
        app.get_webview_window(&self.label)
    }

    /// A minimised window counts as closed: nobody can read the reply in it.
    fn on_screen(&self, app: &AppHandle) -> Option<WebviewWindow> {
        self.window(app)
            .filter(|window| !window.is_minimized().unwrap_or(false))
    }

    /// Tells the page to look again. It gets everything new at once, however much that is.
    fn tell(&self, app: &AppHandle) {
        if let Some(window) = self.window(app)
            && !self.told.swap(true, SeqCst)
        {
            let _ = window.eval("window.refreshChat?.()");
        }
    }

    fn change<T>(&self, app: &AppHandle, change: impl FnOnce(&mut Talk) -> T) -> T {
        let result = change(&mut self.talk.lock().unwrap());
        self.tell(app);
        if crate::smoke_test() {
            // The check looks at every step, so none may be skipped.
            for _ in 0..200 {
                if self.window(app).is_none() || !self.told.load(SeqCst) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        result
    }
}

fn get(app: &AppHandle, window: &WebviewWindow) -> Result<Arc<Chat>, String> {
    let state = app.state::<State>();
    let chats = state.chats.lock().unwrap();
    let chat = chats.iter().find(|chat| chat.label == window.label());
    chat.cloned().ok_or("Chat closed".into())
}

pub fn is_asking(app: &AppHandle, label: &str) -> bool {
    app.state::<State>()
        .asks
        .lock()
        .unwrap()
        .contains_key(label)
}

pub fn asking_session_model(
    app: &AppHandle,
    label: &str,
    tool: &str,
    thread: &str,
) -> Result<Option<ModelChoice>, String> {
    let state = app.state::<State>();
    let asks = state.asks.lock().unwrap();
    let ask = asks.get(label).ok_or("Quick Ask closed.")?;
    Ok(ask.card.session_model(app, tool, thread))
}

/// Opens a compact frosted-glass Quick Ask bar without capturing the screen.
pub fn start_ask(app: &AppHandle) {
    if is_active(app) {
        return;
    }
    let state = app.state::<State>();
    let existing = state.asks.lock().unwrap().keys().next().cloned();
    if let Some(label) = existing {
        if let Some(window) = app.get_webview_window(&label) {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
        return;
    }
    if state.asking.swap(true, SeqCst) {
        return;
    }
    worker(app, |app| {
        let settings = Settings::load().ok();
        let t3 = settings.as_ref().is_some_and(Settings::t3_enabled);
        let card = settings.map(|s| Card::new(s, Client::paired()));
        let Some(card) = card.filter(|card| !card.is_empty()) else {
            app.state::<State>().asking.store(false, SeqCst);
            if !t3 {
                settings::open(&app);
            } else if app.get_webview_window("notice").is_none() {
                delivery::pairing(&app);
            }
            return;
        };
        record::prune(&app);
        tools::refresh_models(&app);
        let Ok(monitor) = capture::active_monitor(&app) else {
            app.state::<State>().asking.store(false, SeqCst);
            return;
        };
        if open_ask(&app, monitor, card).is_err() {
            app.state::<State>().asking.store(false, SeqCst);
            notice::show(
                &app,
                notice::Notice::plain("Couldn’t open Quick Ask", "Try again from the menu."),
            );
        }
    });
}

/// Restores a Quick Ask window that pivoted to Capture when that capture was cancelled or failed.
pub fn restore_ask(app: &AppHandle, label: &str) {
    if is_asking(app, label)
        && let Some(window) = app.get_webview_window(label)
    {
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Closes a Quick Ask window after its pivoted capture succeeded and took over.
pub fn discard_ask(app: &AppHandle, label: &str) {
    if let Some(pending) = app.state::<State>().asks.lock().unwrap().get_mut(label) {
        pending.borrowed = false;
    }
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.destroy();
    }
}

/// Brings an existing chat window to the front and focuses it after an attach capture cancels.
pub fn focus_chat(app: &AppHandle, label: &str) {
    let chat = app
        .state::<State>()
        .chats
        .lock()
        .unwrap()
        .iter()
        .find(|c| c.label == label)
        .cloned();
    if let Some(chat) = chat {
        let _ = front(app, &chat);
    }
}

fn open_ask(app: &AppHandle, monitor: Monitor, card: Card) -> Result<()> {
    let label = format!("chat-{}", uuid::Uuid::new_v4());
    let work = monitor.work_area();
    let scale = monitor.scale_factor();
    let work_w = f64::from(work.size.width) / scale;
    let width = 584_f64.min(work_w - 12.).max(MIN.0);
    let height = 148.;
    let x = work.position.x + ((f64::from(work.size.width) - width * scale) / 2.).round() as i32;
    let y = work.position.y + (f64::from(work.size.height) * 0.2).round() as i32;
    let borrowed = !focus::active();
    app.state::<State>().asks.lock().unwrap().insert(
        label.clone(),
        PendingAsk {
            card,
            monitor: monitor.clone(),
            borrowed,
        },
    );
    let build = crate::checkable(WebviewWindowBuilder::new(
        app,
        &label,
        WebviewUrl::App("chat.html?mode=ask".into()),
    ))
    .title("Quick Ask · ScreenAsk")
    .inner_size(width, height)
    .transparent(true)
    .shadow(false)
    .decorations(false)
    .resizable(false)
    .maximizable(false)
    .always_on_top(true)
    .accept_first_mouse(true)
    .visible(false)
    .on_navigation(|url| {
        matches!(
            (url.scheme(), url.host_str()),
            ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost"))
        ) && url.path() == "/chat.html"
    })
    .disable_drag_drop_handler()
    .build();
    let window = match build {
        Ok(window) => window,
        Err(err) => {
            app.state::<State>().asks.lock().unwrap().remove(&label);
            return Err(err.into());
        }
    };
    app.state::<State>().asking.store(false, SeqCst);
    crate::linger::keep(&window);
    glass::apply(&window);
    let position = PhysicalPosition::new(x, y);
    #[cfg(windows)]
    window.set_position(position)?;
    #[cfg(target_os = "macos")]
    window.set_position(position.to_logical::<f64>(scale))?;
    let (handle_app, handle_win, win_label) = (app.clone(), window.clone(), label.clone());
    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { .. } => {
            if let Ok(chat) = get(&handle_app, &handle_win) {
                keep_place(&handle_app, &chat, &handle_win);
            }
        }
        WindowEvent::Destroyed => {
            crate::voice::cancel_for(&handle_app, &win_label);
            let unsent = handle_app
                .state::<State>()
                .asks
                .lock()
                .unwrap()
                .remove(&win_label);
            if let Some(pending) = unsent {
                handle_app.state::<State>().asking.store(false, SeqCst);
                if pending.borrowed {
                    focus::back(&handle_app);
                }
            } else {
                let closed = win_label.clone();
                worker(&handle_app, move |app| tidy(&app, Some(&closed)));
                focus::back(&handle_app);
            }
        }
        _ => (),
    });
    Ok(())
}

/// Resizes a window cleanly while anchoring its top edge within the monitor's work area.
fn resize_anchored(
    window: &WebviewWindow,
    width_logical: Option<f64>,
    height_logical: f64,
) -> Result<()> {
    let monitor = window.current_monitor()?.context("Display unavailable")?;
    let work = monitor.work_area();
    let scale = monitor.scale_factor();
    let cur_pos = window.outer_position()?;
    let cur_size = window.inner_size()?;
    let margin = (6. * scale).round() as i32;
    let max_w = work.size.width.saturating_sub(2 * margin as u32);
    let max_h = work.size.height.saturating_sub(2 * margin as u32);
    let w = width_logical
        .map(|w| ((w * scale).round() as u32).min(max_w))
        .unwrap_or(cur_size.width);
    let h = ((height_logical.max(108.) * scale).round() as u32).min(max_h);
    let min_x = work.position.x + margin;
    let max_x = (work.position.x + work.size.width as i32 - w as i32 - margin).max(min_x);
    let min_y = work.position.y + margin;
    let max_y = (work.position.y + work.size.height as i32 - h as i32 - margin).max(min_y);
    let x = cur_pos.x.clamp(min_x, max_x);
    let y = cur_pos.y.clamp(min_y, max_y);
    let pos = PhysicalPosition::new(x, y);
    let size = PhysicalSize::new(w, h);
    #[cfg(windows)]
    let (target_pos, target_size) = (pos, size);
    #[cfg(target_os = "macos")]
    let (target_pos, target_size) = (pos.to_logical::<f64>(scale), size.to_logical::<f64>(scale));
    let move_first = cfg!(windows) && (y < cur_pos.y || x < cur_pos.x);
    if move_first {
        window.set_position(target_pos)?;
    }
    window.set_size(target_size)?;
    if !move_first {
        window.set_position(target_pos)?;
    }
    Ok(())
}

#[tauri::command]
pub fn ask_metadata(app: AppHandle, window: WebviewWindow) -> Result<AskMetadata, String> {
    let state = app.state::<State>();
    let asks = state.asks.lock().unwrap();
    let pending = asks.get(window.label()).ok_or("Quick Ask closed.")?;
    let stale = state.destinations.lock().unwrap().stale();
    let refresh = !crate::smoke_test() && pending.card.t3 && stale;
    let auto_listen = if crate::smoke_test() {
        true
    } else {
        Settings::load().map_or(true, |s| s.voice.auto_listen)
    };
    Ok(AskMetadata {
        tools: pending.card.choices(&app),
        tool: pending.card.first(&app),
        refresh,
        auto_listen,
    })
}

#[tauri::command]
pub async fn ask_ready(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    if !is_asking(&app, window.label()) {
        return Err("Quick Ask closed.".into());
    }
    if crate::smoke_test() {
        let script = include_str!("check_chat.js").trim_end();
        return window
            .eval(format!("({script})(\"ask\")"))
            .map_err(|e| e.to_string());
    }
    window.show().map_err(|e| e.to_string())?;
    window.set_focus().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ask_resize(app: AppHandle, window: WebviewWindow, height: f64) -> Result<(), String> {
    if !is_asking(&app, window.label()) {
        return Err("Quick Ask closed.".into());
    }
    resize_anchored(&window, None, height.clamp(108., 560.)).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ask_close(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    if !is_asking(&app, window.label()) {
        return Err("Quick Ask closed.".into());
    }
    crate::voice::cancel_for(&app, window.label());
    window.close().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ask_to_capture(
    app: AppHandle,
    window: WebviewWindow,
    draft: String,
) -> Result<(), String> {
    let borrowed = {
        let state = app.state::<State>();
        let asks = state.asks.lock().unwrap();
        asks.get(window.label())
            .ok_or("Quick Ask closed.")?
            .borrowed
    };
    crate::voice::cancel_for(&app, window.label());
    let _ = window.hide();
    capture::start_from_ask(&app, window.label().to_owned(), Some(draft), borrowed);
    Ok(())
}

#[tauri::command]
pub async fn ask_submit(
    app: AppHandle,
    window: WebviewWindow,
    message: String,
    target: Target,
) -> Result<MorphResult, String> {
    crate::voice::cancel_for(&app, window.label());
    if message.trim().is_empty() {
        return Err("Type a question to send.".into());
    }
    let state = app.state::<State>();
    let tool = target.tool.clone();
    let model = target.model.clone();
    let (session, default_tool) = {
        let asks = state.asks.lock().unwrap();
        let pending = asks.get(window.label()).ok_or("Quick Ask closed.")?;
        let session = if crate::smoke_test() {
            Session::Test {
                failed: false,
                model: model.clone(),
                quick: true,
                turns: 0,
            }
        } else {
            pending.card.resolve(&app, target, &message)?
        };
        (session, pending.card.default.clone())
    };
    let Some(pending) = state.asks.lock().unwrap().remove(window.label()) else {
        return Err("Quick Ask closed.".into());
    };
    if !crate::smoke_test() {
        sessions::used(&app, tool, default_tool);
    }
    let mut ask = Ask::new(message, None);
    ask.model = model;

    // Reuse any existing Chat for this session (open or closed/busy) so we never run two
    // workers concurrently on the same session or drop queued turns, images, or notifications.
    let key = session.key();
    let existing = {
        let mut chats = state.chats.lock().unwrap();
        key.as_ref().and_then(|k| {
            chats
                .iter()
                .position(|c| c.session().key().as_deref() == Some(k.as_str()))
                .map(|at| {
                    let chat = chats.remove(at);
                    if let (Session::Tool(old), Session::Tool(new)) =
                        (&mut chat.talk.lock().unwrap().session, &session)
                    {
                        old.update(new.tool.clone());
                    }
                    chats.push(chat.clone());
                    chat
                })
        })
    };
    if let Some(existing) = existing {
        if let Some(controls) = app.try_state::<Controls>() {
            let _ = controls.last_chat.set_enabled(true);
        }
        let idle = existing.push(ask);
        existing.tell(&app);
        let _ = open(&app, &existing, Some(&pending.monitor));
        notice::forget(&app, &existing);
        if idle {
            worker(&app, move |app| work(&app, &existing));
        }
        let _ = window.close();
        return Ok(MorphResult { morphed: false });
    }

    // No existing Chat for this session: morph this Quick Ask window in-place.
    let chat = {
        let mut chats = state.chats.lock().unwrap();
        let chat = Chat::with_label(window.label().to_owned(), session);
        chats.push(chat.clone());
        chat
    };
    if let Some(controls) = app.try_state::<Controls>() {
        let _ = controls.last_chat.set_enabled(true);
    }
    let _ = window.set_always_on_top(false);
    let _ = window.set_resizable(true);
    let _ = window.set_min_size(Some(LogicalSize::new(MIN.0, MIN.1)));
    let _ = window.set_title(&format!("{} · ScreenAsk", chat.session().name()));
    let _ = resize_anchored(&window, Some(544.), 560.);
    *chat.placed.lock().unwrap() = Place::of(&window);
    let idle = chat.push(ask);
    notice::forget(&app, &chat);
    if idle {
        let chat = chat.clone();
        worker(&app, move |app| work(&app, &chat));
    }
    Ok(MorphResult { morphed: true })
}

/// Attaches a capture to an existing chat's composer, or sends it immediately when `message` is set.
pub fn attach_capture(app: &AppHandle, label: &str, png: Vec<u8>, message: Option<String>) {
    let chat = {
        let state = app.state::<State>();
        let chats = state.chats.lock().unwrap();
        chats.iter().find(|c| c.label == label).cloned()
    };
    let Some(chat) = chat else {
        focus::back(app);
        return;
    };
    if let Some(text) = message {
        let idle = chat.push(Ask::new(text, Some(png)));
        chat.tell(app);
        let _ = front(app, &chat);
        notice::forget(app, &chat);
        if idle {
            work(app, &chat);
        }
    } else {
        chat.change(app, |talk| {
            talk.pending_image = Some(png);
            talk.image_rev = talk.image_rev.wrapping_add(1);
        });
        let _ = front(app, &chat);
    }
}

pub fn session(app: &AppHandle, window: &WebviewWindow) -> Result<Session, String> {
    Ok(get(app, window)?.session())
}

/// The session's chat, or a new one. It becomes the latest either way.
fn join(app: &AppHandle, session: Session) -> Arc<Chat> {
    let state = app.state::<State>();
    let mut chats = state.chats.lock().unwrap();
    let key = session.key();
    let same = |chat: &Arc<Chat>| key.is_some() && chat.session().key() == key;
    let chat = match chats.iter().position(same) {
        Some(at) => {
            let chat = chats.remove(at);
            // The tool's commands may have changed in the settings since.
            if let (Session::Tool(old), Session::Tool(new)) =
                (&mut chat.talk.lock().unwrap().session, session)
            {
                old.update(new.tool);
            }
            chat
        }
        None => Chat::new(session),
    };
    chats.push(chat.clone());
    // The menu waits for the main thread, which can be waiting for the chats.
    drop(chats);
    if let Some(controls) = app.try_state::<Controls>() {
        let _ = controls.last_chat.set_enabled(true);
    }
    chat
}

/// Lets go of chats that nobody can get back to. `closed` is a window on its way out.
fn tidy(app: &AppHandle, closed: Option<&str>) {
    let state = app.state::<State>();
    let mut chats = state.chats.lock().unwrap();
    let latest = chats.last().map(|chat| chat.label.clone());
    chats.retain(|chat| {
        latest.as_ref() == Some(&chat.label)
            || chat.talk.lock().unwrap().busy
            || (closed != Some(&chat.label) && chat.window(app).is_some())
    });
}

/// Sends a capture and opens the chat that shows its reply.
pub fn send(app: &AppHandle, session: Session, ask: Ask, monitor: &Monitor) {
    let chat = join(app, session);
    let idle = chat.push(ask);
    chat.tell(app);
    // Without a window, a notification says when the reply is there.
    let _ = open(app, &chat, Some(monitor));
    notice::forget(app, &chat);
    if idle {
        work(app, &chat);
    }
}

/// Runs the queued turns one after the other. Two at once would each miss what the other said.
fn work(app: &AppHandle, chat: &Arc<Chat>) {
    while let Some(job) = chat.change(app, Talk::next) {
        let mut session = job.session;
        let result = session.turn(app, job.ask.as_ref(), job.reconnect, &mut |event| {
            let delivered = matches!(event, Event::Delivered(_));
            chat.change(app, |talk| talk.apply(event));
            if let Some(ask) = job.ask.as_ref().filter(|ask| ask.image.is_some())
                && delivered
                && chat.on_screen(app).is_none()
            {
                let title = format!("Sent to {}", chat.session().place());
                notice::show(app, Notice::chat(chat, title, ask.text.clone(), false));
            }
        });
        let completed = result.as_ref().is_ok_and(|done| done.status == "completed");
        let (title, hint) = match &result {
            Ok(done) => (session.title(&done.status), session.silent().to_owned()),
            Err(failure) => {
                let (title, hint) = session.explain(failure);
                (title, hint.to_owned())
            }
        };
        let failed = result.is_err();
        let text = chat.change(app, |talk| {
            let id = talk.current().map(|turn| turn.ask.id);
            talk.finish(session.clone(), result);
            let turn = talk.turns.iter().find(|turn| Some(turn.ask.id) == id);
            turn.map(|turn| turn.text.clone()).unwrap_or_default()
        });
        match chat.on_screen(app) {
            Some(window) if window.is_focused().unwrap_or(false) => (),
            Some(window) => {
                let _ = window.request_user_attention(Some(UserAttentionType::Informational));
            }
            None => {
                let preview = Some(markdown::preview(&text)).filter(|t| !failed && !t.is_empty());
                let body = preview.unwrap_or(hint);
                notice::show(app, Notice::chat(chat, title, body, failed));
            }
        }
        if completed && !text.trim().is_empty() {
            // Serialize settlement with Open so that even a click during the RPC wins.
            let mut state = chat.lifecycle.lock().unwrap();
            if !state.opened {
                // `settle` also returns false for a thread that a reply left settled.
                state.settled |= session.settle();
            }
        }
    }
    tidy(app, None);
}

/// Brings back a chat, by default the latest one.
pub fn restore(app: &AppHandle, chat: Option<Arc<Chat>>) {
    if is_active(app) {
        return;
    }
    let chat = {
        let state = app.state::<State>();
        let mut chats = state.chats.lock().unwrap();
        let Some(chat) = chat.or_else(|| chats.last().cloned()) else {
            return;
        };
        if !chats.iter().any(|known| Arc::ptr_eq(known, &chat)) {
            chats.push(chat.clone());
        }
        chat
    };
    let _ = open(app, &chat, None);
    notice::forget(app, &chat);
}

/// Position in physical pixels, size in logical ones, so the size survives a change of scale.
#[derive(Clone, Copy, Serialize, Deserialize)]
struct Place {
    x: i32,
    y: i32,
    width: f64,
    height: f64,
}

impl Place {
    fn of(window: &WebviewWindow) -> Option<Self> {
        if window.is_minimized().ok()? {
            return None;
        }
        let scale = window.scale_factor().ok()?;
        let position = window.outer_position().ok()?;
        let size = window.inner_size().ok()?.to_logical::<f64>(scale);
        Some(Self {
            x: position.x,
            y: position.y,
            width: size.width,
            height: size.height,
        })
    }

    fn near(&self, other: &Self) -> bool {
        self.x.abs_diff(other.x) < 8 && self.y.abs_diff(other.y) < 8
    }

    fn same(&self, other: &Self) -> bool {
        self.near(other)
            && (self.width - other.width).abs() < 4.
            && (self.height - other.height).abs() < 4.
    }

    /// Keeps the whole window on the display, clear of the windows already there.
    fn fit(mut self, area: [i32; 4], scale: f64, others: &[Self]) -> Self {
        let [left, top, width, height] = area;
        self.width = self.width.min(f64::from(width) / scale).max(MIN.0);
        self.height = self.height.min(f64::from(height) / scale).max(MIN.1);
        let step = (26. * scale) as i32;
        for _ in 0..8 {
            if !others.iter().any(|other| self.near(other)) {
                break;
            }
            self.x -= step;
            self.y -= step;
        }
        let end = |start: i32, room: i32, size: f64| {
            (start + room - (size * scale).round() as i32).max(start)
        };
        self.x = self.x.clamp(left, end(left, width, self.width));
        self.y = self.y.clamp(top, end(top, height, self.height));
        self
    }
}

const MIN: (f64, f64) = (360., 300.);

fn file(app: &AppHandle) -> Option<PathBuf> {
    Some(
        app.path()
            .app_local_data_dir()
            .ok()?
            .join("chat-window.json"),
    )
}

/// Where the last chat window was left, or the bottom right corner of the display in use.
fn place(app: &AppHandle, monitor: Option<&Monitor>) -> Result<(f64, Place)> {
    let area = |monitor: &Monitor| {
        let area = monitor.work_area();
        let (at, size) = (area.position, area.size);
        [at.x, at.y, size.width as i32, size.height as i32]
    };
    let others: Vec<_> = app
        .webview_windows()
        .iter()
        .filter(|(label, _)| label.starts_with("chat-"))
        .filter_map(|(_, window)| Place::of(window))
        .collect();
    let saved: Option<Place> = file(app)
        .filter(|_| !crate::smoke_test())
        .and_then(|path| fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    if let Some(saved) = saved
        && let Some(monitor) = app.available_monitors()?.iter().find(|monitor| {
            let [left, top, width, height] = area(monitor);
            (left - 20..left + width - 80).contains(&saved.x)
                && (top - 20..top + height - 80).contains(&saved.y)
        })
    {
        let scale = monitor.scale_factor();
        return Ok((scale, saved.fit(area(monitor), scale, &others)));
    }
    let monitor = match (monitor, app.try_state::<Monitor>()) {
        (Some(monitor), _) => monitor.clone(),
        (None, Some(monitor)) => monitor.inner().clone(),
        (None, None) => capture::active_monitor(app)?,
    };
    let corner = Place {
        x: i32::MAX,
        y: i32::MAX,
        width: 544.,
        height: 660.,
    };
    let scale = monitor.scale_factor();
    let [left, top, width, height] = area(&monitor);
    // The transparent inset in chat.css is part of the card's 18px screen margin.
    let margin = (6. * scale) as i32;
    let area = [left, top, width - margin, height - margin];
    let first = corner.fit(area, scale, &[]);
    Ok((scale, first.fit(area, scale, &others)))
}

/// Gives the chat the keyboard, now or once the capture is over.
fn front(app: &AppHandle, chat: &Chat) -> tauri::Result<()> {
    chat.held.store(true, SeqCst);
    if !is_active(app)
        && chat.held.swap(false, SeqCst)
        && let Some(window) = chat.window(app)
    {
        window.unminimize()?;
        window.show()?;
        window.set_focus()?;
    }
    Ok(())
}

/// Brings up the chats that waited for the capture to end.
pub fn resume(app: &AppHandle) {
    let chats = app.state::<State>().chats.lock().unwrap().clone();
    for chat in chats.iter().filter(|chat| chat.held.load(SeqCst)) {
        let _ = front(app, chat);
    }
}

/// Shows the chat and gives it the keyboard.
fn open(app: &AppHandle, chat: &Arc<Chat>, monitor: Option<&Monitor>) -> Result<()> {
    if chat.window(app).is_some() {
        return Ok(front(app, chat)?);
    }
    let (scale, place) = place(app, monitor)?;
    chat.told.store(false, SeqCst);
    let title = format!("{} · ScreenAsk", chat.session().name());
    let window = crate::checkable(WebviewWindowBuilder::new(
        app,
        &chat.label,
        WebviewUrl::App("chat.html".into()),
    ))
    .title(title)
    .inner_size(place.width, place.height)
    .min_inner_size(MIN.0, MIN.1)
    .transparent(true)
    .shadow(false)
    .decorations(false)
    .resizable(true)
    .maximizable(false)
    .always_on_top(chat.pinned.load(SeqCst))
    .focused(false)
    .accept_first_mouse(true)
    .visible(false)
    .on_navigation(|url| {
        matches!(
            (url.scheme(), url.host_str()),
            ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost"))
        ) && url.path() == "/chat.html"
    })
    .disable_drag_drop_handler()
    .build()?;
    crate::linger::keep(&window);
    glass::apply(&window);
    let position = PhysicalPosition::new(place.x, place.y);
    #[cfg(windows)]
    {
        let _ = scale;
        window.set_position(position)?;
    }
    #[cfg(target_os = "macos")]
    window.set_position(position.to_logical::<f64>(scale))?;
    *chat.placed.lock().unwrap() = Some(place);
    let (app, chat, handle) = (app.clone(), chat.clone(), window.clone());
    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { .. } => keep_place(&app, &chat, &handle),
        WindowEvent::Destroyed => {
            crate::voice::cancel_for(&app, &chat.label);
            let label = chat.label.clone();
            worker(&app, move |app| tidy(&app, Some(&label)));
            focus::back(&app);
        }
        _ => (),
    });
    Ok(())
}

/// Remembers where the user moved the window. One that stayed where it was put says nothing new.
fn keep_place(app: &AppHandle, chat: &Chat, window: &WebviewWindow) {
    let placed = *chat.placed.lock().unwrap();
    if let Some(place) = Place::of(window)
        && !crate::smoke_test()
        && placed.is_none_or(|placed| !placed.same(&place))
        && let Some(path) = file(app)
        && let Ok(bytes) = serde_json::to_vec(&place)
        && let Some(parent) = path.parent()
        && fs::create_dir_all(parent).is_ok()
    {
        let _ = fs::write(path, bytes);
    }
}

/// Everything the page does not have yet.
#[tauri::command]
pub fn chat_content(
    app: AppHandle,
    window: WebviewWindow,
    known: HashMap<String, u32>,
) -> Result<Content, String> {
    let chat = get(&app, &window)?;
    let talk = chat.talk.lock().unwrap();
    chat.told.store(false, SeqCst);
    let blocked = talk.blocked();
    Ok(Content {
        title: talk.session.name().to_owned(),
        place: talk.session.place(),
        open: talk.session.opens(talk.busy).map(str::to_owned),
        converses: talk.session.converses() && !blocked,
        ready: talk.session.accepts() && !blocked,
        cut: talk.cut,
        draft: talk.draft.clone(),
        model: talk.model().cloned(),
        pinned: chat.pinned.load(SeqCst),
        image_rev: talk.pending_image.as_ref().map(|_| talk.image_rev),
        items: talk.items(&known),
    })
}

#[tauri::command]
pub fn chat_pin(app: AppHandle, window: WebviewWindow, pinned: bool) -> Result<(), String> {
    let chat = get(&app, &window)?;
    chat.pinned.store(pinned, SeqCst);
    window
        .set_always_on_top(pinned)
        .map_err(|e| e.to_string())?;
    chat.tell(&app);
    Ok(())
}

#[tauri::command]
pub fn chat_capture(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    crate::voice::cancel_for(&app, window.label());
    let chat = get(&app, &window)?;
    let title = {
        let talk = chat.talk.lock().unwrap();
        if !talk.session.accepts() || talk.blocked() {
            return Err("Wait for this answer to finish before capturing.".into());
        }
        talk.session.name().to_owned()
    };
    capture::start_for_chat(&app, window.label().to_owned(), title);
    Ok(())
}

#[tauri::command]
pub async fn chat_pending_image(
    app: AppHandle,
    window: WebviewWindow,
) -> Result<tauri::ipc::Response, String> {
    let chat = get(&app, &window)?;
    let bytes = chat
        .talk
        .lock()
        .unwrap()
        .pending_image
        .clone()
        .ok_or("No pending image")?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub fn chat_clear_image(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    let chat = get(&app, &window)?;
    chat.change(&app, |talk| {
        talk.pending_image = None;
        talk.image_rev = talk.image_rev.wrapping_add(1);
    });
    Ok(())
}

#[tauri::command]
pub async fn chat_image(
    app: AppHandle,
    window: WebviewWindow,
    id: String,
    n: usize,
) -> Result<tauri::ipc::Response, String> {
    let chat = get(&app, &window)?;
    let image = chat.talk.lock().unwrap().image(&id, n).cloned();
    let bytes = image.and_then(|image| image.read()).ok_or("No image")?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// The page is drawn and can be shown.
#[tauri::command]
pub async fn chat_ready(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    let chat = get(&app, &window)?;
    let show = || {
        if crate::smoke_test() {
            check_window(&app, &window, chat)
        } else {
            front(&app, &chat)
        }
    };
    show().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn chat_send(
    app: AppHandle,
    window: WebviewWindow,
    message: String,
) -> Result<(), String> {
    crate::voice::cancel_for(&app, window.label());
    let chat = get(&app, &window)?;
    let idle = {
        let mut talk = chat.talk.lock().unwrap();
        let has_text = !message.trim().is_empty();
        let has_image = talk.pending_image.is_some();
        if (!has_text && !has_image) || !talk.session.accepts() || talk.blocked() {
            return Err("Type a reply to send.".into());
        }
        talk.draft.clear();
        let image = talk.pending_image.take();
        if image.is_some() {
            talk.image_rev = talk.image_rev.wrapping_add(1);
        }
        let text = if has_text {
            message
        } else {
            "See attached screenshot.".into()
        };
        drop(talk);
        chat.push(Ask::new(text, image))
    };
    chat.tell(&app);
    if idle {
        worker(&app, move |app| work(&app, &chat));
    }
    Ok(())
}

#[tauri::command]
pub async fn chat_retry(app: AppHandle, window: WebviewWindow, id: String) -> Result<(), String> {
    let chat = get(&app, &window)?;
    let id = id.get(1..).and_then(|id| id.parse().ok());
    let id = id.ok_or("Invalid message")?;
    let idle = {
        let mut talk = chat.talk.lock().unwrap();
        // A second click finds the turn queued already.
        talk.retry(id) && !std::mem::replace(&mut talk.busy, true)
    };
    chat.tell(&app);
    if idle {
        worker(&app, move |app| work(&app, &chat));
    }
    Ok(())
}

/// Keeps what is typed for when the window opens again.
#[tauri::command]
pub fn chat_draft(app: AppHandle, window: WebviewWindow, text: String) -> Result<(), String> {
    get(&app, &window)?.talk.lock().unwrap().draft = text;
    Ok(())
}

/// Runs the next question, and the ones after it, with another model.
#[tauri::command]
pub fn chat_model(app: AppHandle, window: WebviewWindow, model: ModelChoice) -> Result<(), String> {
    let chat = get(&app, &window)?;
    let mut talk = chat.talk.lock().unwrap();
    let model = match &talk.session {
        Session::Tool(command) => tools::fit(&command.tool, model),
        _ => Some(model),
    };
    talk.picked = Some(model.ok_or("Choose an available model.")?);
    drop(talk);
    chat.tell(&app);
    Ok(())
}

#[tauri::command]
pub async fn chat_open(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    let chat = get(&app, &window)?;
    worker(&app, move |app| visit(&app, &chat));
    Ok(())
}

/// Opens the session where it lives, and keeps it in the active list there.
fn visit(app: &AppHandle, chat: &Chat) {
    let mut state = chat.lifecycle.lock().unwrap();
    let session = chat.session();
    state.opened = true;
    if state.settled && session.reopen().is_ok() {
        state.settled = false;
    }
    session.open(app);
}

/// Opens a T3 thread, through its chat when there is one.
pub fn open_thread(app: &AppHandle, thread: &str, link: Option<String>) {
    let key = Some(record::key(tools::T3, thread));
    let chats = app.state::<State>().chats.lock().unwrap().clone();
    match chats.iter().find(|chat| chat.session().key() == key) {
        Some(chat) => visit(app, chat),
        None => delivery::open(app, link),
    }
}

#[tauri::command]
pub async fn chat_close(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    crate::voice::cancel_for(&app, window.label());
    get(&app, &window)?;
    window.close().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn open_link(app: AppHandle, window: WebviewWindow, url: String) -> Result<(), String> {
    get(&app, &window)?;
    let url = markdown::web_url(&url).ok_or("Invalid link")?;
    delivery::open(&app, Some(url));
    Ok(())
}

/// Opens a chat with a stand-in for a tool. Its first turn starts once the page can watch it.
pub fn check(app: &AppHandle) -> Result<()> {
    let chat = join(
        app,
        Session::Test {
            failed: false,
            model: None,
            quick: false,
            turns: 0,
        },
    );
    let png = capture_core::Frame {
        width: 80,
        height: 40,
        rgba: vec![160; 80 * 40 * 4],
    }
    .encode(capture_core::Selection {
        rect: [0, 0, 80, 40],
        strokes: Vec::new(),
        arrows: Vec::new(),
        redactions: Vec::new(),
        scale: 1.,
    })
    .context("Test image")?;
    chat.push(Ask::new("How long until dinner?".into(), Some(png)));
    open(app, &chat, None)
}

/// Opens a Quick Ask window with sample tools to prove in-place morph in `--check-ui`.
pub fn check_ask(app: &AppHandle) -> Result<()> {
    let monitor = app.state::<Monitor>().inner().clone();
    let card = tools::Card::sample(app);
    open_ask(app, monitor, card)
}

fn check_window(app: &AppHandle, window: &WebviewWindow, chat: Arc<Chat>) -> tauri::Result<()> {
    let monitor = window.current_monitor()?;
    if monitor.as_ref().map(Monitor::position) != Some(app.state::<Monitor>().position()) {
        app.exit(8);
        return Ok(());
    }
    let first = chat.talk.lock().unwrap().turns.len() == 1;
    let stage = if cfg!(feature = "perf") && std::env::args_os().len() > 3 {
        "measure"
    } else if first {
        "first"
    } else {
        "reopened"
    };
    #[cfg(feature = "perf")]
    crate::perf::mark(app, "chat");
    let script = include_str!("check_chat.js").trim_end();
    window.eval(format!("({script})({stage:?})"))?;
    if first {
        worker(app, move |app| work(&app, &chat));
    }
    Ok(())
}

/// A check in the page is over.
#[tauri::command]
pub async fn checked(app: AppHandle, window: WebviewWindow, error: Option<String>) {
    if !crate::smoke_test() {
        return;
    }
    if let Some(error) = error {
        eprintln!("{}: {error}", window.label());
        return app.exit(12);
    }
    if window.label() == "capture" {
        notice::show(&app, Notice::plain("First", "It has to resize."));
        return notice::show(&app, Notice::plain("Second", "It waits for the first."));
    }
    if window.label() == "settings" {
        return app.exit(0);
    }
    #[cfg(feature = "perf")]
    if crate::perf::enabled() {
        crate::perf::stop(&app, "chat");
        crate::perf::save(&app);
        return app.exit(0);
    }
    let quick = get(&app, &window)
        .ok()
        .is_some_and(|chat| matches!(chat.session(), Session::Test { quick: true, .. }));
    if !quick {
        let _ = window.close();
        if check_ask(&app).is_err() {
            app.exit(10);
        }
        return;
    }
    let _ = window.close();
    if crate::settings::create(&app).is_err() {
        app.exit(9);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn talk() -> Talk {
        let chat = Chat::new(Session::Test {
            failed: false,
            model: None,
            quick: false,
            turns: 0,
        });
        chat.push(Ask::new("Dinner?".into(), None));
        Arc::into_inner(chat).unwrap().talk.into_inner().unwrap()
    }

    fn body(talk: &Talk, prefix: char) -> Option<Body> {
        let items = talk.items(&HashMap::new());
        let last = items.into_iter().rfind(|item| item.id.starts_with(prefix));
        last?.body
    }

    fn session() -> Session {
        Session::Test {
            failed: false,
            model: None,
            quick: false,
            turns: 0,
        }
    }

    #[test]
    fn a_lost_question_keeps_its_place_and_is_never_sent_twice_by_one_click() {
        let mut talk = talk();
        assert!(talk.next().unwrap().ask.is_some());
        talk.finish(session(), Err(Failure::Unconfirmed));
        assert!(talk.next().is_none() && !talk.busy);
        let question = body(&talk, 'q').unwrap();
        assert_eq!(
            (question.note.as_str(), question.button),
            (
                "Couldn’t confirm delivery. Check the thread before sending again to avoid a duplicate.",
                "Send again"
            )
        );
        assert!(body(&talk, 'r').is_none());
        let id = talk.turns[0].ask.id;
        assert!(talk.retry(id) && !talk.retry(id));
        assert_eq!(talk.next().unwrap().ask.unwrap().id, id);
        assert!(!talk.retry(id));
    }

    #[test]
    fn a_picked_model_goes_with_the_next_question_and_then_stays() {
        let model = |id: &str| ModelChoice {
            instance_id: "codex".into(),
            model: id.into(),
            options: Default::default(),
        };
        let shown = |talk: &Talk| talk.model().map(|model| model.model.clone());
        let chat = Chat::new(session());
        chat.talk.lock().unwrap().picked = Some(model("a"));
        chat.push(Ask::new("Dinner?".into(), None));
        let mut talk = Arc::into_inner(chat).unwrap().talk.into_inner().unwrap();
        assert!(talk.picked.is_none() && shown(&talk).as_deref() == Some("a"));
        let job = talk.next().unwrap();
        assert_eq!(job.ask.unwrap().model, Some(model("a")));
        talk.finish(session(), Err(Failure::NotSent));
        assert_eq!(shown(&talk).as_deref(), Some("a"));
        // Another model can be why it works the second time.
        talk.picked = Some(model("b"));
        assert!(talk.retry(talk.turns[0].ask.id));
        assert_eq!(talk.next().unwrap().ask.unwrap().model, Some(model("b")));
        let sent = Session::Test {
            failed: true,
            model: Some(model("b")),
            quick: false,
            turns: 1,
        };
        talk.apply(Event::Delivered(sent));
        assert_eq!(shown(&talk).as_deref(), Some("b"));
    }

    #[test]
    fn the_model_shown_is_the_one_the_next_question_gets() {
        let model = |id: &str| ModelChoice {
            instance_id: "codex".into(),
            model: id.into(),
            options: Default::default(),
        };
        let with = |id: &str| Session::Test {
            failed: false,
            model: Some(model(id)),
            quick: false,
            turns: 0,
        };
        let done = || Done {
            status: "completed".into(),
            text: Some("At 19:00.".into()),
            image: None,
        };
        let chat = Chat::new(with("a"));
        let ask = |text: &str| {
            let shown = chat.talk.lock().unwrap().model().cloned();
            chat.push(Ask::new(text.into(), None));
            let mut talk = chat.talk.lock().unwrap();
            let sent = talk.next().unwrap().ask.unwrap().model;
            assert_eq!(sent.or(talk.session.model().cloned()), shown);
            shown.unwrap().model
        };
        let finish = |session, result| chat.talk.lock().unwrap().finish(session, result);
        let pick = |id| chat.talk.lock().unwrap().picked = Some(model(id));
        pick("b");
        assert_eq!(ask("Lost"), "b");
        finish(with("a"), Err(Failure::NotSent));
        assert_eq!(ask("Sent"), "b");
        finish(with("b"), Ok(done()));
        pick("c");
        assert_eq!(ask("Sent too"), "c");
        finish(with("c"), Ok(done()));
        // The lost question does not bring its older choice back.
        assert_eq!(ask("Last"), "c");
        finish(with("c"), Ok(done()));
        let mut talk = chat.talk.lock().unwrap();
        let lost = talk.turns[0].ask.id;
        assert!(talk.retry(lost));
        assert_eq!(talk.next().unwrap().ask.unwrap().model, None);
    }

    #[test]
    fn an_unread_reply_is_looked_for_and_not_asked_again() {
        let mut talk = talk();
        talk.next();
        talk.apply(Event::Delivered(session()));
        talk.apply(Event::Delta("Half".into()));
        talk.finish(session(), Err(Failure::Unchecked));
        let reply = body(&talk, 'r').unwrap();
        assert_eq!(reply.text.as_deref(), Some("Half"));
        assert_eq!(reply.button, "Check again");
        assert!(talk.retry(talk.turns[0].ask.id));
        assert!(talk.next().unwrap().ask.is_none());
        assert_eq!(talk.turns[0].text, "Half");
    }

    #[test]
    fn a_turn_without_its_reply_is_followed_by_its_own_run() {
        let sent = |run: &str| {
            let mut task = delivery::Task::new(t3_client::Destination::New(None), "Dinner?");
            task.launch = Some(t3_client::Launch {
                thread_id: "t".into(),
                run_id: run.into(),
                link: None,
            });
            Session::T3(Box::new(task))
        };
        let message = |run: &str, agent, text: &str| Message {
            agent,
            text: text.into(),
            images: Vec::new(),
            run: Some(run.into()),
        };
        let mut talk = talk();
        talk.next();
        talk.apply(Event::Delivered(sent("a")));
        talk.finish(sent("a"), Err(Failure::Unchecked));
        talk.turns.push(Turn::new(Ask::new("Tea?".into(), None)));
        talk.next();
        talk.apply(Event::Delivered(sent("b")));
        // Looking again just before the history arrives must not show the turn twice either.
        for looks in [false, true] {
            assert!(!looks || talk.retry(talk.turns[0].ask.id));
            let history = vec![
                message("0", false, "Elsewhere"),
                message("a", false, "Dinner?"),
                message("a", true, "At"),
            ];
            talk.apply(Event::History(history, false));
            assert_eq!((talk.history.len(), talk.turns.len()), (1, 2));
        }
        talk.finish(sent("b"), Err(Failure::Unchecked));
        let job = talk.next().unwrap();
        assert_eq!(job.session.run(), Some("a"));
        talk.finish(job.session, Err(Failure::Unchecked));
        assert_eq!(talk.session.run(), Some("b"));
        assert_eq!(talk.turns[0].phase, Phase::Failed(Failure::Unchecked));
    }

    #[test]
    fn history_replaces_what_ended_here_only_when_it_says_more() {
        let mut talk = talk();
        talk.next();
        let done = |text: &str| Done {
            status: "completed".into(),
            text: Some(text.into()),
            image: None,
        };
        talk.finish(session(), Ok(done("At 19:00.")));
        talk.turns
            .push(Turn::new(Ask::new("And lunch?".into(), None)));
        talk.next();
        let message = |agent, text: &str| Message {
            agent,
            text: text.into(),
            images: Vec::new(),
            run: None,
        };
        let same = || vec![message(false, "Dinner?"), message(true, "At 19:00.\n")];
        talk.apply(Event::History(same(), false));
        assert_eq!((talk.history.len(), talk.turns.len()), (0, 2));
        let mut more = same();
        more.push(message(false, "Elsewhere"));
        talk.apply(Event::History(more, true));
        assert_eq!((talk.history.len(), talk.turns.len()), (3, 1));
        assert!(talk.cut && talk.current().is_some());
    }

    #[test]
    fn windows_stay_on_the_display_and_off_each_other() {
        let place = |x, y| Place {
            x,
            y,
            width: 500.,
            height: 600.,
        };
        let area = [0, 0, 1920, 1080];
        let far = place(5000, -40).fit(area, 1.5, &[]);
        assert_eq!((far.x, far.y), (1170, 0));
        let next = place(600, 100).fit(area, 1., &[place(600, 100), place(574, 74)]);
        assert_eq!((next.x, next.y), (548, 48));
        let small = place(0, 0).fit([0, 0, 400, 320], 1., &[]);
        assert_eq!((small.width, small.height), (400., 320.));
    }
}

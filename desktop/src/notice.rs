//! Small notifications, one at a time.
use crate::{
    State,
    chat::{self, Chat},
    delivery, focus, is_active, worker,
};
use std::{collections::VecDeque, sync::Arc};
use tauri::{
    AppHandle, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};

pub enum Action {
    None,
    Connect,
    Chat(Arc<Chat>),
    Update,
}

impl Action {
    fn shows(&self, chat: &Arc<Chat>) -> bool {
        matches!(self, Self::Chat(own) if Arc::ptr_eq(own, chat))
    }
}

#[derive(Clone, serde::Serialize)]
pub struct Content {
    pub title: String,
    body: String,
    label: String,
    sticky: bool,
    /// A click anywhere opens it.
    opens: bool,
}

pub struct Notice {
    content: Content,
    action: Action,
}
impl Notice {
    pub fn new(
        title: impl Into<String>,
        body: impl Into<String>,
        label: &str,
        action: Action,
    ) -> Self {
        Self {
            content: Content {
                title: title.into(),
                body: body.into(),
                label: label.into(),
                sticky: matches!(action, Action::Connect),
                opens: matches!(action, Action::Chat(_)),
            },
            action,
        }
    }
    pub fn plain(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self::new(title, body, "", Action::None)
    }
    pub fn chat(
        chat: &Arc<Chat>,
        title: impl Into<String>,
        body: impl Into<String>,
        sticky: bool,
    ) -> Self {
        let mut notice = Self::new(title, body, "Open chat", Action::Chat(chat.clone()));
        notice.content.sticky = sticky;
        notice
    }
}

#[derive(Default)]
pub struct Queue {
    items: VecDeque<Notice>,
    visible: bool,
    /// The window exists and reports when it goes away.
    built: bool,
    activate: bool,
    closing: bool,
}

/// A chat has one notification at most. Newer news takes the place of the old.
pub fn show(app: &AppHandle, notice: Notice) {
    {
        let state = app.state::<State>();
        let mut queue = state.notices.lock().unwrap();
        let leaving = usize::from(queue.closing);
        let old = queue.items.iter_mut().skip(leaving).find(|old| {
            let Action::Chat(chat) = &notice.action else {
                return false;
            };
            old.action.shows(chat)
        });
        match old {
            Some(old) => *old = notice,
            None => queue.items.push_back(notice),
        }
    }
    if let Some(window) = app.get_webview_window("notice") {
        let _ = window.eval("window.refreshNotice?.()");
    }
    resume(app);
}

/// Takes away what an open chat already says. Call it once the chat's window is built: on macOS a
/// window built just after another is destroyed can take its id and get the event that says the
/// old one is gone (tauri-apps/tauri#16717).
pub fn forget(app: &AppHandle, chat: &Arc<Chat>) {
    let state = app.state::<State>();
    let mut queue = state.notices.lock().unwrap();
    let shown = queue.visible.then(|| queue.items.pop_front()).flatten();
    queue.items.retain(|notice| !notice.action.shows(chat));
    let Some(shown) = shown else { return };
    let close = shown.action.shows(chat) && !queue.closing;
    queue.items.push_front(shown);
    if close {
        queue.closing = true;
        let built = queue.built;
        drop(queue);
        // Otherwise `create` sees that it has to close.
        if built && let Some(window) = app.get_webview_window("notice") {
            let _ = window.destroy();
        }
    }
}

/// Shows a window without taking the keyboard from the app in use. tao forgets
/// `focused(false)` once a window exists, so a plain `show` would activate it.
pub fn present(window: &WebviewWindow) -> tauri::Result<()> {
    if window.is_visible()? {
        return Ok(());
    }
    window.set_focusable(false)?;
    window.show()?;
    window.set_focusable(true)
}

pub fn resume(app: &AppHandle) {
    let state = app.state::<State>();
    let mut queue = state.notices.lock().unwrap();
    if is_active(app) || queue.visible || queue.items.is_empty() {
        return;
    }
    queue.visible = true;
    drop(queue);
    worker(app, |app| {
        if create(&app).is_err() {
            let state = app.state::<State>();
            let mut queue = state.notices.lock().unwrap();
            queue.visible = false;
            if std::mem::take(&mut queue.closing) {
                queue.items.pop_front();
            }
        }
    });
}

fn create(app: &AppHandle) -> anyhow::Result<()> {
    let screen = match app.try_state::<tauri::Monitor>() {
        Some(display) => display.inner().clone(),
        None => crate::capture::active_monitor(app)?,
    };
    let bounds = screen.work_area();
    let scale = screen.scale_factor();
    // The transparent inset in notice.css is part of the card's 18px screen margin.
    let inset = 12_f64;
    let margin = 18. - inset;
    let width = (388. + 2. * inset).min(f64::from(bounds.size.width) / scale - 2. * margin);
    let height = 152. + 2. * inset;
    let position = PhysicalPosition::new(
        bounds.position.x + bounds.size.width as i32 - ((width + margin) * scale) as i32,
        bounds.position.y + bounds.size.height as i32 - ((height + margin) * scale) as i32,
    );
    let window = crate::awake(WebviewWindowBuilder::new(
        app,
        "notice",
        WebviewUrl::App("notice.html".into()),
    ))
    .title("ScreenAsk")
    .inner_size(width, height)
    .transparent(true)
    .shadow(false)
    .decorations(false)
    .resizable(false)
    .skip_taskbar(true)
    .focused(false)
    .accept_first_mouse(true)
    .always_on_top(true)
    .visible(false)
    .on_navigation(|url| {
        matches!(
            (url.scheme(), url.host_str()),
            ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost"))
        ) && url.path() == "/notice.html"
    })
    .build()?;
    crate::linger::keep(&window);
    crate::glass::apply(&window);
    #[cfg(windows)]
    window.set_position(position)?;
    #[cfg(target_os = "macos")]
    window.set_position(position.to_logical::<f64>(scale))?;
    if let Some(controls) = app.try_state::<crate::menu::Controls>() {
        let _ = controls.review.set_enabled(true);
    }
    let handle = app.clone();
    window.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Destroyed) {
            worker(&handle, |app| advance(&app));
        }
    });
    let state = app.state::<State>();
    let mut queue = state.notices.lock().unwrap();
    queue.built = true;
    let closing = queue.closing;
    drop(queue);
    if closing {
        let _ = window.destroy();
    }
    Ok(())
}

#[tauri::command]
pub async fn resize(window: WebviewWindow, height: u32) -> Result<(), String> {
    if window.label() != "notice" {
        return Err("Invalid window".into());
    }
    let monitor = window
        .current_monitor()
        .map_err(|e| e.to_string())?
        .ok_or("Display unavailable")?;
    let work = monitor.work_area();
    let scale = monitor.scale_factor();
    let size = window.inner_size().map_err(|e| e.to_string())?;
    let margin = (6. * scale).round() as i32;
    let h = ((height.clamp(80, 560) as f64 * scale).round() as u32)
        .min(work.size.height.saturating_sub(2 * margin as u32));
    let position = PhysicalPosition::new(
        work.position.x + work.size.width as i32 - size.width as i32 - margin,
        work.position.y + work.size.height as i32 - h as i32 - margin,
    );
    let target = tauri::PhysicalSize::new(size.width, h);
    #[cfg(windows)]
    let (pos, dimensions) = (position, target);
    #[cfg(target_os = "macos")]
    let (pos, dimensions) = (
        position.to_logical::<f64>(scale),
        target.to_logical::<f64>(scale),
    );
    // AppKit resizes from the bottom left, so there the position always comes last.
    let move_first = cfg!(windows) && h > size.height;
    if move_first {
        window.set_position(pos).map_err(|e| e.to_string())?;
    }
    window.set_size(dimensions).map_err(|e| e.to_string())?;
    if !move_first {
        window.set_position(pos).map_err(|e| e.to_string())?;
    }
    Ok(())
}

async fn check_resize(window: &WebviewWindow) -> bool {
    let geometry = || {
        let size = window.inner_size().ok()?;
        let y = window.inner_position().ok()?.y;
        Some((size.height, y + size.height as i32))
    };
    let (Some((initial, bottom)), Ok(scale)) = (geometry(), window.scale_factor()) else {
        return false;
    };
    let collapsed = (f64::from(initial) / scale).round() as u32;
    for height in [360, collapsed] {
        if resize(window.clone(), height).await.is_err() {
            return false;
        }
        let Some((actual, edge)) = geometry() else {
            return false;
        };
        if edge.abs_diff(bottom) > 2
            || (height == 360 && actual <= initial)
            || (height == collapsed && actual.abs_diff(initial) > 1)
        {
            return false;
        }
    }
    true
}

#[tauri::command]
pub fn content(app: AppHandle, window: WebviewWindow) -> Result<Content, String> {
    if window.label() != "notice" {
        return Err("Invalid window".into());
    }
    let state = app.state::<State>();
    let queue = state.notices.lock().unwrap();
    let n = queue.items.front().ok_or("Missing notification")?;
    Ok(n.content.clone())
}

#[tauri::command]
pub async fn resolve(app: AppHandle, window: WebviewWindow, act: bool) {
    if window.label() != "notice" {
        return;
    }
    {
        let state = app.state::<State>();
        let mut queue = state.notices.lock().unwrap();
        queue.activate = act;
        queue.closing = true;
    }
    let _ = window.destroy();
}

pub fn connect(app: &AppHandle) {
    let state = app.state::<State>();
    let prompted = state
        .notices
        .lock()
        .unwrap()
        .items
        .front()
        .is_some_and(|n| matches!(n.action, Action::Connect));
    if prompted && let Some(window) = app.get_webview_window("notice") {
        state.notices.lock().unwrap().activate = true;
        let _ = window.destroy();
    } else {
        delivery::refresh(app, true);
    }
}

fn advance(app: &AppHandle) {
    if let Some(controls) = app.try_state::<crate::menu::Controls>() {
        let _ = controls.review.set_enabled(false);
    }
    let state = app.state::<State>();
    let (act, current) = {
        let mut queue = state.notices.lock().unwrap();
        queue.visible = false;
        queue.built = false;
        queue.closing = false;
        (std::mem::take(&mut queue.activate), queue.items.pop_front())
    };
    if act && let Some(n) = current {
        match n.action {
            Action::Chat(chat) => chat::restore(app, Some(chat)),
            Action::Connect => delivery::refresh(app, true),
            Action::Update => crate::update::run(app),
            Action::None => (),
        }
    } else {
        focus::back(app);
    }
    resume(app);
}

/// Two notifications come before the chat in `--check-ui`, and one of the chat after it.
pub async fn check(app: &AppHandle, window: WebviewWindow) {
    let (chat, last) = {
        let state = app.state::<State>();
        let queue = state.notices.lock().unwrap();
        let front = queue.items.front();
        (
            front.is_some_and(|notice| matches!(notice.action, Action::Chat(_))),
            queue.items.len() == 1,
        )
    };
    if !chat && !last && !check_resize(&window).await {
        return app.exit(5);
    }
    // The chat's window comes first, for the reason in `forget`.
    if !chat && last && chat::check(app).is_err() {
        return app.exit(6);
    }
    resolve(app.clone(), window, chat).await;
}

use crate::{
    State, delivery, is_active, markdown,
    session::{Conversation, Draft, Failure, Session},
    tools, worker,
};
use std::{collections::VecDeque, sync::Arc};
use tauri::{
    AppHandle, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};

pub enum Action {
    None,
    Connect,
    Open(Option<String>),
    Continue(Session),
    Retry(Box<t3_client::Submission>, bool, tauri::Monitor),
    Rerun(Box<tools::Chat>),
    Update,
}

#[derive(Clone, serde::Serialize)]
pub struct Content {
    pub title: String,
    body: String,
    label: String,
    sticky: bool,
    html: Option<String>,
    draft: Option<Draft>,
    /// Others are waiting for this one to close.
    queued: bool,
}

pub struct Notice {
    content: Content,
    action: Action,
    conversation: Option<Arc<Conversation>>,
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
                sticky: matches!(
                    action,
                    Action::Retry(..) | Action::Rerun(_) | Action::Connect
                ),
                html: None,
                draft: None,
                queued: false,
            },
            action,
            conversation: None,
        }
    }
    pub fn plain(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self::new(title, body, "", Action::None)
    }
    fn follow_up(conversation: &Arc<Conversation>, title: &str, body: &str) -> Self {
        let session = conversation.session();
        let (label, action) = match session.unanswered().cloned() {
            Some(chat) => ("Retry", Action::Rerun(Box::new(chat))),
            None if session.opens().is_some() => ("Open", Action::Continue(session)),
            None => ("", Action::None),
        };
        Self {
            conversation: Some(conversation.clone()),
            ..Self::new(title, body, label, action)
        }
    }
    fn reply(conversation: &Arc<Conversation>, title: &str, body: &str) -> Self {
        let mut notice = Self::follow_up(conversation, title, body);
        notice.content.html = Some(markdown::render(body));
        notice
    }
}

#[derive(Default)]
pub struct Queue {
    items: VecDeque<Notice>,
    visible: bool,
    activate: bool,
    closing: bool,
}

pub fn show(app: &AppHandle, notice: Notice) {
    app.state::<State>()
        .notices
        .lock()
        .unwrap()
        .items
        .push_back(notice);
    refresh(app);
    resume(app);
}

fn refresh(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("notice") {
        let _ = window.eval("window.refreshNotice?.()");
    }
}

/// Runs the turn the conversation is claimed for and shows how it went.
pub fn converse(app: &AppHandle, conversation: &Arc<Conversation>) {
    let result = conversation.run(app, || refresh(app));
    let session = conversation.session();
    let notice = match &result {
        Ok(update) => {
            let title = session.title(&update.status);
            match &update.answer {
                Some(body) => Notice::reply(conversation, &title, body),
                None => Notice::follow_up(conversation, &title, session.silent()),
            }
        }
        Err(failure) => {
            let (title, body) = session.explain(failure);
            let mut notice = Notice::follow_up(conversation, &title, body);
            if matches!(failure, Failure::Stopped(_)) {
                notice.content.html = Some(markdown::plain(body));
            }
            notice
        }
    };
    {
        let state = app.state::<State>();
        let mut queue = state.notices.lock().unwrap();
        let open = queue.visible && !queue.closing;
        let current = queue.items.front_mut().filter(|n| {
            open && n
                .conversation
                .as_ref()
                .is_some_and(|c| Arc::ptr_eq(c, conversation))
        });
        let Some(current) = current else {
            drop(queue);
            return show(app, notice);
        };
        // The reply being answered stays readable when the answer to it was not delivered.
        if matches!(result, Ok(_) | Err(Failure::Unchecked)) {
            *current = notice;
        }
    }
    refresh(app);
}

pub fn conversation(app: &AppHandle) -> Option<Arc<Conversation>> {
    let state = app.state::<State>();
    let queue = state.notices.lock().unwrap();
    queue.items.front()?.conversation.clone()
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
            app.state::<State>().notices.lock().unwrap().visible = false;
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
    let window = WebviewWindowBuilder::new(app, "notice", WebviewUrl::App("notice.html".into()))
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

pub async fn check_resize(window: &WebviewWindow) -> bool {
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
    Ok(Content {
        draft: n.conversation.as_ref().and_then(|c| c.draft()),
        queued: queue.items.len() > 1,
        ..n.content.clone()
    })
}

pub fn showing_reply(app: &AppHandle) -> bool {
    let state = app.state::<State>();
    let queue = state.notices.lock().unwrap();
    queue.visible
        && queue
            .items
            .front()
            .is_some_and(|n| n.content.html.is_some())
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
        queue.closing = false;
        (std::mem::take(&mut queue.activate), queue.items.pop_front())
    };
    if act && let Some(n) = current {
        match n.action {
            Action::Open(link) => delivery::open(app, link),
            Action::Continue(session) => session.open(app),
            Action::Connect => delivery::refresh(app, true),
            Action::Retry(req, auth, monitor) => delivery::send(app, *req, auth, monitor),
            Action::Rerun(chat) => tools::send(app, *chat, None),
            Action::Update => crate::update::run(app),
            Action::None => (),
        }
    }
    resume(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_reply_notices_render_markdown_and_keep_the_original_for_copy() {
        let body = "**Tokyo** at `17:30`\n\n[Info](https://example.com) <script>bad()</script>";
        let conversation = Conversation::new(Session::Test { failed: false });
        let reply = Notice::reply(&conversation, "T3 replied", body);
        assert_eq!(reply.content.body, body);
        let html = reply.content.html.unwrap();
        assert!(html.contains("<strong>Tokyo</strong>"));
        assert!(html.contains("<code>17:30</code>"));
        assert!(html.contains("<a href="));
        assert!(!html.contains("<script>"));
        let confirmation = Notice::new("Started in Scratch", body, "Open", Action::Open(None));
        assert_eq!(confirmation.content.body, body);
        assert!(confirmation.content.html.is_none());
    }
}

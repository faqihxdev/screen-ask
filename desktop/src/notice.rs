use crate::{State, delivery, is_active, worker};
use std::collections::VecDeque;
use tauri::{
    AppHandle, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};

pub enum Action {
    None,
    Connect,
    Open(Option<String>),
    Retry(Box<t3_client::Submission>, bool, tauri::Monitor),
}

#[derive(serde::Serialize)]
pub struct Notice {
    title: String,
    body: String,
    label: String,
    sticky: bool,
    reply: bool,
    #[serde(skip)]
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
            title: title.into(),
            body: body.into(),
            label: label.into(),
            sticky: matches!(action, Action::Retry(..) | Action::Connect),
            reply: false,
            action,
        }
    }
    pub fn plain(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self::new(title, body, "", Action::None)
    }
    pub fn reply(title: String, body: String, link: Option<String>) -> Self {
        Self {
            reply: true,
            ..Self::new(title, body, "Open", Action::Open(link))
        }
    }
}

#[derive(Default)]
pub struct Queue {
    items: VecDeque<Notice>,
    visible: bool,
    activate: bool,
}

pub fn show(app: &AppHandle, notice: Notice) {
    app.state::<State>()
        .notices
        .lock()
        .unwrap()
        .items
        .push_back(notice);
    resume(app);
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
        .always_on_top(true)
        .visible(false)
        .build()?;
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
pub async fn resize_reply(window: WebviewWindow, height: u32) -> Result<(), String> {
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
    let h = ((height.clamp(176, 560) as f64 * scale).round() as u32)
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
    if h > size.height {
        window.set_position(pos).map_err(|e| e.to_string())?;
    }
    window.set_size(dimensions).map_err(|e| e.to_string())?;
    if h <= size.height {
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
    let Some((initial, bottom)) = geometry() else {
        return false;
    };
    for height in [360, 176] {
        if resize_reply(window.clone(), height).await.is_err() {
            return false;
        }
        let Some((actual, edge)) = geometry() else {
            return false;
        };
        if edge.abs_diff(bottom) > 2
            || (height == 360 && actual <= initial)
            || (height == 176 && actual.abs_diff(initial) > 1)
        {
            return false;
        }
    }
    true
}

#[tauri::command]
pub fn content(
    app: AppHandle,
    window: WebviewWindow,
) -> Result<(String, String, String, bool, bool), String> {
    if window.label() != "notice" {
        return Err("Invalid window".into());
    }
    let state = app.state::<State>();
    let queue = state.notices.lock().unwrap();
    let n = queue.items.front().ok_or("Missing notification")?;
    Ok((
        n.title.clone(),
        n.body.clone(),
        n.label.clone(),
        n.sticky,
        n.reply,
    ))
}

#[tauri::command]
pub async fn resolve(app: AppHandle, window: WebviewWindow, act: bool) {
    if window.label() != "notice" {
        return;
    }
    app.state::<State>().notices.lock().unwrap().activate = act;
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
        (std::mem::take(&mut queue.activate), queue.items.pop_front())
    };
    if act && let Some(n) = current {
        match n.action {
            Action::Open(link) => delivery::open(app, link),
            Action::Connect => delivery::refresh(app, true),
            Action::Retry(req, auth, monitor) => delivery::send(app, *req, auth, monitor),
            Action::None => (),
        }
    }
    resume(app);
}

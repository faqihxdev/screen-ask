use crate::{
    State, chat, delivery, focus, notice, record,
    session::{Ask, Session},
    sessions, settings,
    tools::{self, Card, Choice, Target},
    worker,
};
use agent_tools::Settings;
use anyhow::{Context, Result};
use capture_core::{Frame, Selection};
use std::sync::atomic::Ordering;
use t3_client::{Client, Destination, Model, ModelChoice};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

#[derive(PartialEq)]
struct Display {
    name: Option<String>,
    origin: (i32, i32),
    pixels: (u32, u32),
    scale: f64,
}

pub struct Frozen {
    image: Frame,
    monitor: tauri::Monitor,
    display: Display,
    card: Card,
    /// Another app was in use, so it gets the keyboard back.
    borrowed: bool,
}

pub struct Area {
    display: Display,
    rect: [u32; 4],
}

#[derive(serde::Serialize)]
pub struct Metadata {
    width: u32,
    height: u32,
    tools: Vec<Choice>,
    /// Id of the tool to start with.
    tool: String,
    refresh: bool,
    previous: Option<[u32; 4]>,
}

pub fn start(app: &AppHandle) {
    if app.state::<State>().active.swap(true, Ordering::SeqCst) {
        if let Some(window) = app.get_webview_window("capture") {
            let _ = window.set_focus();
        }
        return;
    }
    worker(app, |app| {
        let settings = Settings::load().ok();
        let t3 = settings.as_ref().is_some_and(Settings::t3_enabled);
        let card = settings.map(|s| Card::new(s, Client::paired()));
        let Some(card) = card.filter(|card| !card.is_empty()) else {
            finish(&app);
            if !t3 {
                settings::open(&app);
            } else if app.get_webview_window("notice").is_none() {
                delivery::pairing(&app);
            }
            return;
        };
        record::prune(&app);
        tools::refresh_models(&app);
        if popups(&app, false) {
            std::thread::sleep(std::time::Duration::from_millis(70));
        }
        if begin(&app, card).is_err() {
            if let Some(window) = app.get_webview_window("capture") {
                let _ = window.destroy();
            }
            finish(&app);
            notice::show(
                &app,
                notice::Notice::plain(
                    "Capture unavailable",
                    if cfg!(target_os = "macos") {
                        "Allow Screen Recording in Privacy & Security. Reopen ScreenAsk and try again."
                    } else {
                        "Move the pointer to an active display and try again."
                    },
                ),
            );
        }
    });
}

fn popups(app: &AppHandle, show: bool) -> bool {
    let mut found = false;
    for (label, window) in app.webview_windows() {
        let away = window.is_minimized().unwrap_or(false);
        if label == "notice" || (label.starts_with("chat-") && !away) {
            found = true;
            let _ = if show {
                notice::present(&window)
            } else {
                window.hide()
            };
        }
    }
    found
}
fn finish(app: &AppHandle) {
    let state = app.state::<State>();
    let unsent = state.frame.lock().unwrap().take();
    state.active.store(false, Ordering::SeqCst);
    popups(app, true);
    chat::resume(app);
    notice::resume(app);
    // After a capture is sent, its chat takes the keyboard.
    if unsent.is_some_and(|frame| frame.borrowed) {
        focus::back(app);
    }
}

#[cfg(target_os = "macos")]
fn permission() -> Result<()> {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn CGRequestScreenCaptureAccess() -> bool;
    }
    anyhow::ensure!(
        unsafe { CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess() },
        "Allow ScreenAsk under System Settings → Privacy & Security → Screen Recording, then reopen it."
    );
    Ok(())
}

fn begin(app: &AppHandle, card: Card) -> Result<()> {
    #[cfg(target_os = "macos")]
    permission()?;
    let monitor = active_monitor(app)?;
    let scale = if cfg!(windows) {
        1.
    } else {
        monitor.scale_factor()
    };
    let pos = monitor.position().to_logical::<f64>(scale);
    let screen = xcap::Monitor::from_point(pos.x.round() as i32 + 1, pos.y.round() as i32 + 1)?;
    let image = screen
        .capture_image()
        .context("Check screen recording permissions and try again.")?;
    let mut frame = Frame {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
    };
    for p in frame.rgba.as_chunks_mut::<4>().0 {
        p[3] = 255;
    }
    open_overlay(app, monitor, frame, card)
}

pub fn open_overlay(
    app: &AppHandle,
    monitor: tauri::Monitor,
    frame: Frame,
    card: Card,
) -> Result<()> {
    let display = Display {
        name: monitor.name().cloned(),
        origin: (monitor.position().x, monitor.position().y),
        pixels: (frame.width, frame.height),
        scale: monitor.scale_factor(),
    };
    *app.state::<State>().frame.lock().unwrap() = Some(Frozen {
        image: frame,
        monitor: monitor.clone(),
        display,
        card,
        borrowed: !focus::active(),
    });
    let window = crate::checkable(WebviewWindowBuilder::new(
        app,
        "capture",
        WebviewUrl::App("index.html".into()),
    ))
    .title("ScreenAsk")
    .visible(false)
    .decorations(false)
    .shadow(false)
    .skip_taskbar(true)
    .resizable(false)
    .always_on_top(true)
    .visible_on_all_workspaces(true)
    .on_navigation(|url| {
        matches!(
            (url.scheme(), url.host_str()),
            ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost"))
        ) && matches!(url.path(), "/" | "/index.html")
    })
    .disable_drag_drop_handler()
    .build()?;
    crate::linger::keep(&window);
    #[cfg(windows)]
    {
        disable_transitions(&window)?;
        window.set_position(*monitor.position())?;
        window.set_size(*monitor.size())?;
    }
    #[cfg(target_os = "macos")]
    {
        let scale = monitor.scale_factor();
        // AppKit resizes from the bottom left, so the position has to come last.
        window.set_size(monitor.size().to_logical::<f64>(scale))?;
        window.set_position(monitor.position().to_logical::<f64>(scale))?;
    }
    let handle = app.clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            finish(&handle)
        }
    });
    Ok(())
}

#[cfg(windows)]
fn disable_transitions(window: &WebviewWindow) -> Result<()> {
    use windows::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute};
    let disabled = 1_i32;
    // DWM animates the entire frozen desktop unless this is set before first show.
    unsafe {
        DwmSetWindowAttribute(
            window.hwnd()?,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            (&raw const disabled).cast(),
            size_of_val(&disabled) as u32,
        )
    }
    .context("Could not disable capture transitions")
}

pub fn active_monitor(app: &AppHandle) -> Result<tauri::Monitor> {
    let point = app.cursor_position()?;
    let primary = app.primary_monitor()?.context("No active screen.")?;
    // On macOS tao returns physical cursor pixels but tests display bounds in points.
    let scale = if cfg!(windows) {
        1.
    } else {
        primary.scale_factor()
    };
    Ok(app
        .monitor_from_point(point.x / scale, point.y / scale)?
        .unwrap_or(primary))
}

#[tauri::command]
pub fn metadata(app: AppHandle, window: WebviewWindow) -> Result<Metadata, String> {
    if window.label() != "capture" {
        return Err("Invalid window".into());
    }
    let state = app.state::<State>();
    let frame = state.frame.lock().unwrap();
    let frame = frame.as_ref().ok_or("No capture")?;
    let stale = state.destinations.lock().unwrap().stale();
    let refresh = !crate::smoke_test() && frame.card.t3 && stale;
    let previous = state
        .last_area
        .lock()
        .unwrap()
        .as_ref()
        .filter(|a| a.display == frame.display)
        .map(|a| a.rect);
    Ok(Metadata {
        width: frame.image.width,
        height: frame.image.height,
        tools: frame.card.choices(&app),
        tool: frame.card.first(&app),
        refresh,
        previous,
    })
}

#[tauri::command]
pub fn pixels(app: AppHandle, window: WebviewWindow) -> Result<tauri::ipc::Response, String> {
    if window.label() != "capture" {
        return Err("Invalid window".into());
    }
    let state = app.state::<State>();
    let frame = state.frame.lock().unwrap();
    Ok(tauri::ipc::Response::new(
        frame.as_ref().ok_or("No capture")?.image.rgba.clone(),
    ))
}

#[cfg(windows)]
#[tauri::command]
pub async fn share_pixels(app: AppHandle, window: WebviewWindow) -> Result<bool, String> {
    if window.label() != "capture" {
        return Err("Invalid window".into());
    }
    let (tx, mut rx) = tauri::async_runtime::channel(1);
    window
        .with_webview(move |view| {
            let state = app.state::<State>();
            let frame = state.frame.lock().unwrap();
            let sent = frame
                .as_ref()
                .is_some_and(|f| post_buffer(view, &f.image.rgba).is_ok());
            let _ = tx.try_send(sent);
        })
        .map_err(|e| e.to_string())?;
    Ok(rx.recv().await.unwrap_or(false))
}

#[cfg(windows)]
fn post_buffer(view: tauri::webview::PlatformWebview, rgba: &[u8]) -> Result<()> {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY, ICoreWebView2_17, ICoreWebView2Environment12,
    };
    use windows::core::{Interface, PCWSTR};
    let environment = view.environment().cast::<ICoreWebView2Environment12>()?;
    // The fresh mapping has exactly rgba.len() bytes and stays private until the copy finishes.
    unsafe {
        let target = view
            .controller()
            .CoreWebView2()?
            .cast::<ICoreWebView2_17>()?;
        let buffer = environment.CreateSharedBuffer(rgba.len() as u64)?;
        let mut dest = std::ptr::null_mut();
        buffer.Buffer(&mut dest)?;
        anyhow::ensure!(!dest.is_null(), "Missing shared buffer");
        std::ptr::copy_nonoverlapping(rgba.as_ptr(), dest, rgba.len());
        target.PostSharedBufferToScript(
            &buffer,
            COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY,
            PCWSTR::null(),
        )?;
    }
    Ok(())
}

#[tauri::command]
pub async fn reveal(
    app: AppHandle,
    window: WebviewWindow,
    loaded: bool,
    viewport: Option<[f64; 5]>,
) -> Result<(), String> {
    if crate::smoke_test() {
        if !loaded {
            app.exit(3);
        } else if window.label() == "capture" {
            let display = app.state::<tauri::Monitor>();
            let matches_screen = viewport.is_some_and(|[x, y, w, h, scale]| {
                x == 0.
                    && y == 0.
                    && (w * scale).round() == f64::from(display.size().width)
                    && (h * scale).round() == f64::from(display.size().height)
            });
            if !matches_screen
                || window.inner_position().ok().as_ref() != Some(display.position())
                || window.inner_size().ok().as_ref() != Some(display.size())
            {
                app.exit(4);
                return Ok(());
            }
            #[cfg(feature = "perf")]
            if crate::perf::enabled() {
                crate::perf::stop(&app, "overlay");
                return window
                    .eval(include_str!("../../perf/interact.js"))
                    .map_err(|e| e.to_string());
            }
            window
                .eval(include_str!("check_card.js"))
                .map_err(|e| e.to_string())?;
        } else {
            notice::check(&app, window).await;
        }
        return Ok(());
    }
    if window.label() == "notice" && crate::is_active(&app) {
        return Ok(());
    }
    if window.label() != "capture" {
        return notice::present(&window).map_err(|e| e.to_string());
    }
    window.show().map_err(|e| e.to_string())?;
    window.set_focus().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cancel(window: WebviewWindow) {
    if window.label() == "capture" {
        let _ = window.destroy();
    }
}

/// The models of T3 Code, or of the session in a chat window.
#[tauri::command]
pub async fn models(
    app: AppHandle,
    window: WebviewWindow,
    search: String,
) -> Result<Vec<Model>, String> {
    if search.len() > 256 {
        return Err("Unavailable".into());
    }
    let session = match window.label() {
        "capture" => None,
        _ => Some(chat::session(&app, &window)?),
    };
    tauri::async_runtime::spawn_blocking(move || match session {
        Some(session) => session.models(&search),
        None if crate::smoke_test() => Ok(tools::sample_models()),
        None => Client::open(false)?.models(&search),
    })
    .await
    .ok()
    .and_then(Result::ok)
    .ok_or("Couldn’t load models.".into())
}

/// What a thread or session runs with, for the capture that replies to it.
#[tauri::command]
pub async fn thread_model(
    app: AppHandle,
    window: WebviewWindow,
    tool: String,
    thread: String,
) -> Result<Option<ModelChoice>, String> {
    if window.label() != "capture" {
        return Err("Invalid window".into());
    }
    if tool != tools::T3 {
        let state = app.state::<State>();
        let frame = state.frame.lock().unwrap();
        let card = &frame.as_ref().ok_or("Capture closed.")?.card;
        return Ok(card.session_model(&app, &tool, &thread));
    }
    if crate::smoke_test() {
        return Err("Unavailable".into());
    }
    tauri::async_runtime::spawn_blocking(move || Client::open(false)?.model(&thread))
        .await
        .map_err(|e| e.to_string())?
        .map(Some)
        .map_err(|_| "Couldn’t read its model.".into())
}

#[tauri::command]
pub async fn submit(
    app: AppHandle,
    window: WebviewWindow,
    selection: Selection,
    message: String,
    target: Target,
) -> Result<(), String> {
    if window.label() != "capture" || message.trim().is_empty() {
        return Err("Type a question to send.".into());
    }
    let state = app.state::<State>();
    let mut slot = state.frame.lock().unwrap();
    let frozen = slot.as_ref().ok_or("Capture closed.")?;
    let tool = target.tool.clone();
    let model = target.model.clone();
    let session = if tool != tools::T3 {
        Session::Tool(Box::new(frozen.card.command(&app, target, &message)?))
    } else if !frozen.card.t3 {
        return Err("Choose another tool.".into());
    } else {
        let places = state.destinations.lock().unwrap();
        let to = places.resolve(target.project, target.thread)?;
        let model = match &to {
            Destination::New(None) => tools::t3_default(places.scratch()),
            Destination::New(Some(project)) => tools::t3_default(Some(&project.id)),
            Destination::Reply(_) => None,
        };
        let mut task = delivery::Task::new(to, &message);
        task.model = model;
        Session::T3(Box::new(task))
    };
    let frame = slot.take().ok_or("Capture closed.")?;
    drop(slot);
    sessions::used(&app, tool, frame.card.default.clone());
    *state.last_area.lock().unwrap() = Some(Area {
        display: frame.display,
        rect: selection.rect,
    });
    let _ = window.destroy();
    worker(&app, move |app| match frame.image.encode(selection) {
        Ok(png) => {
            let mut ask = Ask::new(message, Some(png));
            ask.model = model;
            chat::send(&app, session, ask, &frame.monitor);
        }
        Err(_) => {
            notice::show(
                &app,
                notice::Notice::plain("Couldn’t prepare this image", "Select the area again."),
            );
            focus::back(&app);
        }
    });
    Ok(())
}

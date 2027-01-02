use crate::{State, capture, delivery, focus, glass, menu, notice, worker};
use agent_tools::Settings;
use anyhow::Context;
use std::{
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};
use t3_client::Client;
use tauri::{
    AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

const T3: &str = "t3";
const BUILT_IN: [(&str, &str, &str); 4] = [
    (T3, "T3 Code", "https://t3.codes"),
    (
        "claude",
        "Claude Code",
        "https://code.claude.com/docs/en/setup",
    ),
    ("codex", "Codex", "https://developers.openai.com/codex/cli"),
    ("antigravity", "Antigravity", "https://antigravity.google/"),
];
const WIDTH: f64 = 384.;
const GEMINI_KEY_URL: &str = "https://aistudio.google.com/apikey";
#[cfg(windows)]
const SPEECH_PRIVACY_URL: &str = "ms-settings:privacy-speech";
#[cfg(target_os = "macos")]
const SPEECH_PRIVACY_URL: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_SpeechRecognition";

static SAMPLE_AUTO_LISTEN: AtomicBool = AtomicBool::new(true);

#[derive(serde::Serialize)]
struct Tool {
    id: String,
    name: String,
    on: bool,
    default: bool,
    /// Why the tool can't run yet.
    note: Option<&'static str>,
    install: bool,
}

#[derive(serde::Serialize)]
struct Problem {
    area: &'static str,
    text: String,
}

#[derive(serde::Serialize)]
pub struct View {
    /// Empty when the file can't be read, so nothing here can overwrite it.
    tools: Vec<Tool>,
    folders: Vec<PathBuf>,
    /// What the T3 Code row's button says when it needs one.
    connect: Option<&'static str>,
    login: bool,
    shortcut: Option<&'static str>,
    ask_shortcut: Option<&'static str>,
    auto_listen: bool,
    voice_key: bool,
    voice_os: &'static str,
    problem: Option<Problem>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    Tool {
        id: String,
        on: bool,
    },
    Default(String),
    Remove(PathBuf),
    Login(bool),
    #[serde(rename = "auto_listen")]
    AutoListen(bool),
}

/// Opens the window on a first run. T3 Code connects now if it already can.
pub fn start(app: &AppHandle) {
    worker(app, |app| {
        let first = !Settings::path().exists();
        if first {
            let mut settings = Settings::first_run();
            let paired = Client::paired();
            let t3 = paired || (Client::installed() && settings.tools().is_empty());
            settings.tools.entry(T3.into()).or_default().enabled = Some(t3);
            if t3 {
                settings.default = Some(T3.into());
            }
            let _ = settings.save();
            open(&app);
        }
        if Settings::load().is_ok_and(|s| s.t3_enabled()) && (!first || Client::paired()) {
            delivery::refresh(&app, false);
        }
    });
}

pub fn open(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("settings") {
        let _ = window.unminimize();
        let _ = window.set_focus();
        return refresh(app);
    }
    worker(app, |app| {
        if create(&app).is_err() {
            notice::show(
                &app,
                notice::Notice::plain("Couldn’t open Settings", "Try again from the menu."),
            );
        }
    });
}

pub fn refresh(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("settings") {
        let _ = window.eval("window.refreshSettings?.()");
    }
}

pub fn create(app: &AppHandle) -> anyhow::Result<()> {
    let monitor = match app.try_state::<tauri::Monitor>() {
        Some(display) => display.inner().clone(),
        None => capture::active_monitor(app)?,
    };
    let window = crate::checkable(WebviewWindowBuilder::new(
        app,
        "settings",
        WebviewUrl::App("settings.html".into()),
    ))
    .title("ScreenAsk Settings")
    .inner_size(WIDTH, 560.)
    .transparent(true)
    .shadow(false)
    .decorations(false)
    .resizable(false)
    .maximizable(false)
    .visible(false)
    .on_navigation(|url| {
        matches!(
            (url.scheme(), url.host_str()),
            ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost"))
        ) && url.path() == "/settings.html"
    })
    .disable_drag_drop_handler()
    .build()?;
    crate::linger::keep(&window);
    glass::apply(&window);
    let corner = monitor.work_area().position;
    #[cfg(windows)]
    window.set_position(corner)?;
    #[cfg(target_os = "macos")]
    window.set_position(corner.to_logical::<f64>(monitor.scale_factor()))?;
    let app = app.clone();
    window.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Destroyed) {
            focus::back(&app);
        }
    });
    Ok(())
}

fn enabled(settings: &Settings) -> Vec<String> {
    let t3 = settings.t3_enabled().then(|| T3.to_string());
    t3.into_iter()
        .chain(settings.tools().into_iter().map(|t| t.id))
        .collect()
}

fn preferred(settings: &Settings, on: &[String]) -> Option<String> {
    let chosen = settings.default.as_ref().filter(|id| on.contains(id));
    chosen.or(on.first()).cloned()
}

fn rows(settings: &Settings, on: &[String], installed: &[String]) -> Vec<Tool> {
    let default = preferred(settings, on);
    let row = |id: &str, name: &str, note| Tool {
        id: id.into(),
        name: name.into(),
        on: on.iter().any(|t| t == id),
        default: default.as_deref() == Some(id),
        note,
        install: false,
    };
    let entry = |id: &str| settings.tools.get(id);
    let named = |id: &str| entry(id).and_then(|t| t.name.clone());
    let commanded =
        |id: &str| entry(id).is_some_and(|t| t.new.as_ref().is_some_and(|args| !args.is_empty()));
    let mut rows = Vec::new();
    for (id, name, _) in BUILT_IN {
        let missing = !commanded(id) && !installed.iter().any(|t| t == id);
        rows.push(Tool {
            install: missing,
            ..row(
                id,
                named(id).as_deref().unwrap_or(name),
                missing.then_some("Not installed"),
            )
        });
    }
    for id in settings.tools.keys() {
        if !BUILT_IN.iter().any(|(known, ..)| known == id) {
            let note = (!commanded(id)).then_some("No command");
            rows.push(row(id, named(id).as_ref().unwrap_or(id), note));
        }
    }
    rows
}

fn view(app: &AppHandle, mut problem: Option<Problem>) -> View {
    if crate::smoke_test() {
        return sample();
    }
    let state = app.state::<State>();
    let paired = Client::paired();
    let (tools, folders, auto_listen) = match Settings::load() {
        Ok(settings) => {
            let mut installed = agent_tools::detect();
            if paired || Client::installed() {
                installed.push(T3.into());
            }
            let on = enabled(&settings);
            (
                rows(&settings, &on, &installed),
                settings.folders,
                settings.voice.auto_listen,
            )
        }
        Err(err) => {
            problem = Some(Problem {
                area: "file",
                text: format!("{err:#}"),
            });
            (Vec::new(), Vec::new(), true)
        }
    };
    let connect = (!paired || state.reconnect.load(Relaxed)).then(|| {
        if state.refreshing.load(Relaxed) {
            "Connecting…"
        } else if paired {
            "Reconnect"
        } else {
            "Connect"
        }
    });
    View {
        tools,
        folders,
        connect,
        login: menu::start_at_login(app, None).unwrap_or(false),
        shortcut: app
            .state::<menu::Controls>()
            .registered
            .then_some(menu::SHORTCUT),
        ask_shortcut: app
            .state::<menu::Controls>()
            .registered_ask
            .then_some(menu::ASK_SHORTCUT),
        auto_listen,
        voice_key: crate::voice::has_key(),
        voice_os: crate::voice::engine_label(),
        problem,
    }
}

fn sample() -> View {
    let settings: Settings = serde_json::from_value(serde_json::json!({
        "default": "claude",
        "folders": ["code/site", "code/api"],
        "tools": {"gemini": {"name": "Gemini CLI", "new": ["gemini", "-p", "{prompt}"]}}
    }))
    .expect("sample settings");
    let on = [T3, "claude", "gemini"].map(String::from);
    View {
        tools: rows(&settings, &on, &on),
        folders: settings.folders,
        connect: Some("Connect"),
        login: true,
        shortcut: Some(menu::SHORTCUT),
        ask_shortcut: Some(menu::ASK_SHORTCUT),
        auto_listen: SAMPLE_AUTO_LISTEN.load(Relaxed),
        voice_key: crate::voice::has_key(),
        voice_os: crate::voice::engine_label(),
        problem: None,
    }
}

fn edit(app: &AppHandle, change: impl FnOnce(&mut Settings)) -> View {
    static FILE: Mutex<()> = Mutex::new(());
    let saved = {
        let _guard = FILE.lock().unwrap();
        Settings::load().and_then(|mut settings| {
            change(&mut settings);
            settings.save()
        })
    };
    view(
        app,
        saved.err().map(|err| Problem {
            area: "file",
            text: format!("{err:#}"),
        }),
    )
}

/// The default stays put while it is on, whatever else changes.
fn switch(settings: &mut Settings, id: String, on: bool) {
    let before = preferred(settings, &enabled(settings));
    settings.tools.entry(id).or_default().enabled = Some(on);
    settings.default = before;
    settings.default = preferred(settings, &enabled(settings));
}

fn allowed(window: &WebviewWindow) -> Result<(), String> {
    (window.label() == "settings")
        .then_some(())
        .ok_or("Invalid window".into())
}

#[tauri::command]
pub async fn settings(app: AppHandle, window: WebviewWindow) -> Result<View, String> {
    allowed(&window)?;
    Ok(view(&app, None))
}

#[tauri::command]
pub async fn change_settings(
    app: AppHandle,
    window: WebviewWindow,
    change: Change,
) -> Result<View, String> {
    allowed(&window)?;
    Ok(match change {
        Change::Tool { id, on } => edit(&app, |s| switch(s, id, on)),
        Change::Default(id) => edit(&app, |s| s.default = Some(id)),
        Change::Remove(folder) => edit(&app, |s| s.folders.retain(|f| *f != folder)),
        Change::Login(on) => {
            let failed = menu::start_at_login(&app, Some(on)).is_err();
            view(
                &app,
                failed.then(|| Problem {
                    area: "login",
                    text: "Run the ScreenAsk installer and try again.".into(),
                }),
            )
        }
        Change::AutoListen(on) => {
            if crate::smoke_test() {
                SAMPLE_AUTO_LISTEN.store(on, Relaxed);
                view(&app, None)
            } else {
                edit(&app, |s| s.voice.auto_listen = on)
            }
        }
    })
}

#[tauri::command]
pub async fn add_folders(app: AppHandle, window: WebviewWindow) -> Result<View, String> {
    allowed(&window)?;
    let picked = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .pick_folders()
        .await;
    let Some(picked) = picked else {
        return Ok(view(&app, None));
    };
    Ok(edit(&app, |settings| {
        for folder in picked {
            let folder = folder.path().to_path_buf();
            if !settings.folders.contains(&folder) {
                settings.folders.push(folder);
            }
        }
    }))
}

/// Opens the settings file, connects T3 Code, or opens a built-in tool's install page.
#[tauri::command]
pub async fn settings_action(
    app: AppHandle,
    window: WebviewWindow,
    action: String,
) -> Result<View, String> {
    allowed(&window)?;
    if action == "connect" {
        notice::connect(&app);
    } else if action == "file" {
        let opened = edit_file();
        return Ok(view(
            &app,
            opened.err().map(|err| Problem {
                area: "file",
                text: format!("{err:#}"),
            }),
        ));
    } else if action == "gemini_key" {
        if !crate::smoke_test() {
            delivery::browse(GEMINI_KEY_URL);
        }
    } else if action == "speech_privacy" {
        if !crate::smoke_test() {
            delivery::browse(SPEECH_PRIVACY_URL);
        }
    } else if let Some((_, _, link)) = BUILT_IN.iter().find(|(id, ..)| *id == action) {
        delivery::browse(link);
    }
    Ok(view(&app, None))
}

fn edit_file() -> anyhow::Result<()> {
    let path = Settings::path();
    if !path.exists() {
        Settings::default().save()?;
    }
    #[cfg(windows)]
    let mut editor = std::process::Command::new("explorer.exe");
    #[cfg(target_os = "macos")]
    let mut editor = {
        let mut open = std::process::Command::new("/usr/bin/open");
        open.arg("-t");
        open
    };
    editor
        .arg(path)
        .spawn()
        .context("Couldn’t open settings.json")?;
    Ok(())
}

fn fit(window: &WebviewWindow, height: f64) -> anyhow::Result<bool> {
    let monitor = window.current_monitor()?.context("No display")?;
    let area = monitor.work_area();
    let scale = monitor.scale_factor();
    let wanted = (height * scale).ceil() as u32;
    let size = PhysicalSize::new(
        ((WIDTH * scale).round() as u32).min(area.size.width),
        wanted.min(area.size.height),
    );
    let room = PhysicalPosition::new(
        (area.size.width - size.width) as i32,
        (area.size.height - size.height) as i32,
    );
    let target = if window.is_visible()? {
        let at = window.outer_position()?;
        PhysicalPosition::new(
            at.x,
            at.y.min(area.position.y + room.y).max(area.position.y),
        )
    } else {
        PhysicalPosition::new(area.position.x + room.x / 2, area.position.y + room.y / 2)
    };
    #[cfg(windows)]
    {
        window.set_position(target)?;
        window.set_size(size)?;
    }
    #[cfg(target_os = "macos")]
    {
        window.set_size(size.to_logical::<f64>(scale))?;
        window.set_position(target.to_logical::<f64>(scale))?;
    }
    let actual = window.inner_size()?;
    Ok(wanted == size.height
        && actual.width.abs_diff(size.width) <= 1
        && actual.height.abs_diff(size.height) <= 1)
}

#[tauri::command]
pub async fn fit_settings(
    app: AppHandle,
    window: WebviewWindow,
    height: f64,
) -> Result<(), String> {
    allowed(&window)?;
    let fitted = fit(&window, height);
    if crate::smoke_test() {
        static CHECKED: AtomicBool = AtomicBool::new(false);
        if !CHECKED.swap(true, Relaxed) {
            if !(height > 400. && fitted.is_ok_and(|fits| fits)) {
                app.exit(9);
                return Ok(());
            }
            window
                .eval(include_str!("check_settings.js"))
                .map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    if !window.is_visible().unwrap_or(false) {
        window.show().map_err(|e| e.to_string())?;
        window.set_focus().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(value: serde_json::Value) -> Settings {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn the_default_is_the_chosen_tool_only_while_it_is_on() {
        let on = ["t3".to_string(), "claude".into()];
        for (chosen, expected) in [("claude", "claude"), ("codex", "t3"), ("gone", "t3")] {
            let settings = settings(serde_json::json!({ "default": chosen }));
            assert_eq!(preferred(&settings, &on).as_deref(), Some(expected));
        }
        assert_eq!(preferred(&Settings::default(), &[]), None);
    }

    #[test]
    fn rows_say_what_each_tool_still_needs() {
        let settings = settings(serde_json::json!({"tools": {
            "antigravity": {"new": ["my-agy", "{prompt}"]},
            "gemini": {"name": "Gemini CLI", "new": ["gemini", "{prompt}"]},
            "draft": {}
        }}));
        let rows = rows(&settings, &["claude".into()], &["claude".into()]);
        let shown: Vec<_> = rows
            .iter()
            .map(|t| (t.name.as_str(), t.note, t.install))
            .collect();
        assert_eq!(
            shown,
            [
                ("T3 Code", Some("Not installed"), true),
                ("Claude Code", None, false),
                ("Codex", Some("Not installed"), true),
                ("Antigravity", None, false),
                ("draft", Some("No command"), false),
                ("Gemini CLI", None, false),
            ]
        );
        assert!(rows[1].on && rows[1].default && !rows[0].on);
    }
}

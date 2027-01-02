use crate::{State, capture, chat, delivery, icon, notice, settings, update, worker};
use anyhow::Result;
use tauri::{
    AppHandle, Manager, Wry,
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
};
#[cfg(target_os = "macos")]
use tauri_plugin_autostart::ManagerExt;

pub struct Controls {
    pub registered: bool,
    pub registered_ask: bool,
    pub review: MenuItem<Wry>,
    pub connect: MenuItem<Wry>,
    pub last_chat: MenuItem<Wry>,
    pub open: MenuItem<Wry>,
    pub update: MenuItem<Wry>,
    login: CheckMenuItem<Wry>,
}

#[cfg(windows)]
fn sign_in(_: &AppHandle, change: Option<bool>) -> Result<bool> {
    let programs = std::path::PathBuf::from(
        std::env::var_os("APPDATA")
            .ok_or_else(|| anyhow::anyhow!("Startup folder unavailable."))?,
    )
    .join("Microsoft/Windows/Start Menu/Programs");
    let file = programs.join("Startup/ScreenAsk.lnk");
    if change == Some(true) && !file.exists() {
        std::fs::create_dir_all(file.parent().unwrap())?;
        std::fs::copy(programs.join("ScreenAsk.lnk"), &file)?;
    } else if change == Some(false) && file.exists() {
        std::fs::remove_file(&file)?;
    }
    Ok(file.is_file())
}
#[cfg(target_os = "macos")]
fn sign_in(app: &AppHandle, change: Option<bool>) -> Result<bool> {
    let login = app.autolaunch();
    match change {
        Some(true) => login.enable()?,
        Some(false) => login.disable()?,
        None => (),
    }
    Ok(login.is_enabled()?)
}

pub fn start_at_login(app: &AppHandle, change: Option<bool>) -> Result<bool> {
    let result = sign_in(app, change);
    if change.is_some() {
        let _ = app
            .state::<Controls>()
            .login
            .set_checked(sign_in(app, None).unwrap_or(false));
    }
    result
}

pub const SHORTCUT: &str = if cfg!(windows) {
    "Win + Shift + D"
} else {
    "Control + Option + Space"
};

pub const ASK_SHORTCUT: &str = if cfg!(windows) {
    "Win + Shift + E"
} else {
    "Control + Option + A"
};

pub fn install(app: &AppHandle, registered: bool, registered_ask: bool) -> Result<()> {
    let label = if !registered {
        "Capture"
    } else if cfg!(windows) {
        "Capture\tWin+Shift+D"
    } else {
        "Capture    ⌃⌥Space"
    };
    let ask_label = if !registered_ask {
        "Quick Ask"
    } else if cfg!(windows) {
        "Quick Ask\tWin+Shift+E"
    } else {
        "Quick Ask    ⌃⌥A"
    };
    let capture = MenuItem::with_id(app, "capture", label, true, None::<&str>)?;
    let ask = MenuItem::with_id(app, "ask", ask_label, true, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", "Open latest thread", false, None::<&str>)?;
    let last_chat = MenuItem::with_id(app, "last-chat", "Last chat", false, None::<&str>)?;
    let review = MenuItem::with_id(app, "review", "Show notification", false, None::<&str>)?;
    let connect = MenuItem::with_id(app, "connect", "Connect to T3 Code…", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Settings…", true, None::<&str>)?;
    let login = CheckMenuItem::with_id(
        app,
        "login",
        "Start at sign-in",
        true,
        sign_in(app, None).unwrap_or(false),
        None::<&str>,
    )?;
    let update = MenuItem::with_id(app, "update", "Check for updates", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit ScreenAsk", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let end = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(
        app,
        &[
            &capture, &ask, &open, &last_chat, &review, &sep, &settings, &update, &connect, &login,
            &end, &quit,
        ],
    )?;
    app.manage(Controls {
        registered,
        registered_ask,
        review,
        connect,
        open,
        last_chat,
        update,
        login,
    });
    let mut tooltip = if cfg!(windows) {
        "ScreenAsk\nClick to capture".to_string()
    } else {
        "ScreenAsk".to_string()
    };
    if registered {
        tooltip.push_str(&format!(" ({SHORTCUT})"));
    }
    let tray = TrayIconBuilder::new()
        .icon_templated(icon::current()?)
        .tooltip(tooltip)
        .menu(&menu)
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(|app, event| match event.id().as_ref() {
            "capture" => worker(app, |app| {
                std::thread::sleep(std::time::Duration::from_millis(180));
                capture::start(&app);
            }),
            "ask" => chat::start_ask(app),
            "last-chat" => worker(app, |app| chat::restore(&app, None)),
            "settings" => settings::open(app),
            "connect" => notice::connect(app),
            "review" => {
                if !crate::is_active(app)
                    && let Some(window) = app.get_webview_window("notice")
                {
                    let _ = window.set_focus();
                    let _ = window.eval(
                        "[...document.querySelectorAll('#action, .close')]
                            .find(e => e.offsetWidth).focus()",
                    );
                }
            }
            "open" => worker(app, |app| {
                let state = app.state::<State>();
                let latest = state.destinations.lock().unwrap().latest().cloned();
                match latest {
                    Some(thread) => chat::open_thread(&app, &thread.id, thread.link),
                    None => delivery::open(&app, None),
                }
            }),
            "login" => {
                let checked = app.state::<Controls>().login.is_checked().ok();
                if start_at_login(app, checked).is_err() {
                    notice::show(
                        app,
                        notice::Notice::plain(
                            "Sign-in setting unchanged",
                            "Run the ScreenAsk installer and try again.",
                        ),
                    );
                }
                settings::refresh(app);
            }
            "update" => worker(app, |app| update::run(&app)),
            "quit" => app.exit(0),
            _ => (),
        });
    #[cfg(windows)]
    let tray = tray.on_tray_icon_event(|tray, event| {
        use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
        if matches!(
            event,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
        ) {
            capture::start(tray.app_handle())
        }
    });
    icon::follow(&tray.build(app)?);
    Ok(())
}

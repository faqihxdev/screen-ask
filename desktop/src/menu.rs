use crate::{State, capture, delivery, icon, notice, settings, update, worker};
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
    pub review: MenuItem<Wry>,
    pub connect: MenuItem<Wry>,
    pub last_answer: MenuItem<Wry>,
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

pub fn install(app: &AppHandle, registered: bool) -> Result<()> {
    let label = if !registered {
        "Capture"
    } else if cfg!(windows) {
        "Capture\tWin+Shift+D"
    } else {
        "Capture    ⌃⌥Space"
    };
    let capture = MenuItem::with_id(app, "capture", label, true, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", "Open latest thread", false, None::<&str>)?;
    let last_answer =
        MenuItem::with_id(app, "last-answer", "Last quick answer", false, None::<&str>)?;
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
            &capture,
            &open,
            &last_answer,
            &review,
            &sep,
            &settings,
            &update,
            &connect,
            &login,
            &end,
            &quit,
        ],
    )?;
    app.manage(Controls {
        registered,
        review,
        connect,
        open,
        last_answer,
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
            "last-answer" => worker(app, |app| crate::answer::restore(&app)),
            "settings" => settings::open(app),
            "connect" => notice::connect(app),
            "review" => {
                if !crate::is_active(app)
                    && let Some(window) = app.get_webview_window("notice")
                {
                    let _ = window.set_focus();
                    let _ = window.eval(
                        "[...document.querySelectorAll('.reply textarea, #action, .close')]
                            .sort((a, b) => b.matches('textarea') - a.matches('textarea'))
                            .find(e => e.offsetWidth).focus()",
                    );
                }
            }
            "open" => {
                let link = app
                    .state::<State>()
                    .destinations
                    .lock()
                    .unwrap()
                    .latest()
                    .and_then(|t| t.link.clone());
                delivery::open(app, link);
            }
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

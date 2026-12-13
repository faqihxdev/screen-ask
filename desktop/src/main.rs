#![cfg_attr(windows, windows_subsystem = "windows")]

mod capture;
mod delivery;
mod menu;
mod notice;

use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
use t3_client::Project;
use tauri::{AppHandle, Manager, RunEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

#[derive(Default)]
struct State {
    active: AtomicBool,
    refreshing: AtomicBool,
    reconnect: AtomicBool,
    frame: Mutex<Option<capture_core::Frame>>,
    projects: Mutex<Vec<Project>>,
    latest: Mutex<Option<String>>,
    notices: Mutex<notice::Queue>,
}

fn main() {
    let builder = tauri::Builder::default()
        .manage(State::default())
        .invoke_handler(tauri::generate_handler![
            capture::metadata,
            capture::pixels,
            capture::reveal,
            capture::cancel,
            capture::submit,
            notice::content,
            notice::resolve
        ]);
    let context = tauri::generate_context!();
    if smoke_test() {
        builder
            .setup(|app| {
                #[cfg(target_os = "macos")]
                app.set_activation_policy(tauri::ActivationPolicy::Accessory);
                *app.state::<State>().frame.lock().unwrap() = Some(capture_core::Frame {
                    width: 1920,
                    height: 1080,
                    rgba: vec![255; 1920 * 1080 * 4],
                });
                tauri::WebviewWindowBuilder::new(
                    app,
                    "capture",
                    tauri::WebviewUrl::App("index.html".into()),
                )
                .visible(false)
                .build()?;
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_secs(20));
                    std::process::exit(2);
                });
                Ok(())
            })
            .run(context)
            .expect("UI test");
        return;
    }
    let app = builder
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            capture::start(app)
        }))
        .plugin(tauri_plugin_autostart::init(Default::default(), None))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _, event| {
                    if event.state == ShortcutState::Pressed {
                        capture::start(app);
                    }
                })
                .build(),
        )
        .setup(|app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            let handle = app.handle();
            let shortcut = handle.global_shortcut().register("Ctrl+Alt+Space").is_ok();
            menu::install(handle, shortcut)?;
            if !shortcut {
                notice::show(
                    handle,
                    notice::Notice::plain(
                        "Shortcut unavailable",
                        "Choose Capture in the ScreenAsk menu. Another app is using the shortcut.",
                    ),
                );
            }
            delivery::refresh(handle, false);
            Ok(())
        })
        .build(context)
        .expect("ScreenAsk startup");
    app.run(|_, event| {
        if let RunEvent::ExitRequested {
            api, code: None, ..
        } = event
        {
            api.prevent_exit()
        }
    });
}

fn smoke_test() -> bool {
    std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--check-ui")
}

fn worker(app: &AppHandle, task: impl FnOnce(AppHandle) + Send + 'static) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || task(app));
}

fn is_active(app: &AppHandle) -> bool {
    app.state::<State>().active.load(Ordering::Acquire)
}

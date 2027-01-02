#![cfg_attr(windows, windows_subsystem = "windows")]

mod capture;
mod chat;
mod check_tool;
mod clipboard;
mod delivery;
mod destinations;
mod focus;
mod glass;
mod icon;
mod linger;
mod markdown;
mod menu;
mod notice;
#[cfg(feature = "perf")]
mod perf;
mod record;
mod session;
mod sessions;
mod settings;
mod tools;
mod update;
mod voice;

use std::{
    collections::HashMap,
    str::FromStr,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tauri::{AppHandle, Manager, RunEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

#[derive(Default)]
struct State {
    active: AtomicBool,
    asking: AtomicBool,
    refreshing: AtomicBool,
    reconnect: AtomicBool,
    frame: Mutex<Option<capture::Frozen>>,
    last_area: Mutex<Option<capture::Area>>,
    destinations: Mutex<destinations::Destinations>,
    sessions: Mutex<sessions::Sessions>,
    asks: Mutex<HashMap<String, chat::PendingAsk>>,
    chats: Mutex<Vec<std::sync::Arc<chat::Chat>>>,
    notices: Mutex<notice::Queue>,
    voice: voice::VoiceHub,
}

fn main() {
    // Before the single-instance plugin, which would start a capture in the running app.
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|arg| arg == "--check-tool") {
        let id = args.next().unwrap_or_default();
        std::process::exit(check_tool::run(&id.to_string_lossy()));
    }
    #[cfg(feature = "perf")]
    let start = std::time::Instant::now();
    let builder = tauri::Builder::default()
        .manage(State::default())
        .invoke_handler(tauri::generate_handler![
            capture::metadata,
            capture::pixels,
            #[cfg(windows)]
            capture::share_pixels,
            capture::reveal,
            capture::cancel,
            capture::copy_crop,
            capture::submit,
            capture::models,
            capture::thread_model,
            chat::ask_metadata,
            chat::ask_ready,
            chat::ask_resize,
            chat::ask_submit,
            chat::ask_to_capture,
            chat::ask_close,
            chat::chat_content,
            chat::chat_image,
            chat::chat_pending_image,
            chat::chat_clear_image,
            chat::chat_capture,
            chat::chat_pin,
            chat::chat_ready,
            chat::chat_send,
            chat::chat_retry,
            chat::chat_draft,
            chat::chat_model,
            chat::chat_open,
            chat::chat_close,
            chat::checked,
            chat::open_link,
            destinations::destinations,
            notice::content,
            notice::resize,
            notice::resolve,
            settings::settings,
            settings::change_settings,
            settings::add_folders,
            settings::settings_action,
            settings::fit_settings,
            voice::voice_start,
            voice::voice_stop,
            voice::voice_cancel,
            voice::voice_set_key,
            voice::voice_clear_key,
            #[cfg(feature = "perf")]
            perf::measured
        ]);
    let context = tauri::generate_context!();
    if smoke_test() {
        builder
            .setup(move |app| {
                #[cfg(target_os = "macos")]
                app.set_activation_policy(tauri::ActivationPolicy::Accessory);
                let monitor = match std::env::args_os().nth(2) {
                    Some(index) => app
                        .available_monitors()?
                        .into_iter()
                        .nth(index.to_string_lossy().parse()?)
                        .ok_or("Invalid display index")?,
                    None => capture::active_monitor(app.handle())?,
                };
                app.manage(monitor.clone());
                #[cfg(feature = "perf")]
                perf::prepare(app.handle(), start);
                let size = monitor.size();
                let mut rgba = vec![255; size.width as usize * size.height as usize * 4];
                for (y, row) in rgba.chunks_exact_mut(size.width as usize * 4).enumerate() {
                    for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                        *pixel = [x as u8, y as u8, ((x >> 8) + 37 * (y >> 8)) as u8, 255];
                    }
                }
                let frame = capture_core::Frame {
                    width: size.width,
                    height: size.height,
                    rgba,
                };
                #[cfg(feature = "perf")]
                perf::mark(app.handle(), "overlay");
                let card = tools::Card::sample(app.handle());
                capture::open_overlay(app.handle(), monitor, frame, card)?;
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
    let capture_key = if cfg!(windows) {
        "Super+Shift+D"
    } else {
        "Ctrl+Alt+Space"
    };
    let ask_key = if cfg!(windows) {
        "Super+Shift+E"
    } else {
        "Ctrl+Alt+A"
    };
    let ask_shortcut = Shortcut::from_str(ask_key).expect("Quick Ask shortcut");
    let app = builder
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            capture::start(app)
        }))
        .plugin(tauri_plugin_autostart::init(Default::default(), None))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(update::Ready::default())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    if event.state == ShortcutState::Pressed {
                        if *shortcut == ask_shortcut {
                            chat::start_ask(app);
                        } else {
                            capture::start(app);
                        }
                    }
                })
                .build(),
        )
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            let handle = app.handle();
            handle
                .state::<State>()
                .destinations
                .lock()
                .unwrap()
                .restore(handle);
            sessions::restore(handle);
            record::prune(handle);
            let registered = handle.global_shortcut().register(capture_key).is_ok();
            let registered_ask = handle.global_shortcut().register(ask_key).is_ok();
            menu::install(handle, registered, registered_ask)?;
            if !registered {
                notice::show(
                    handle,
                    notice::Notice::plain(
                        "Shortcut unavailable",
                        "Choose Capture in the ScreenAsk menu. Another app is using the shortcut.",
                    ),
                );
            }
            settings::start(handle);
            tools::refresh_models(handle);
            update::watch(handle);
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

/// The check keeps its windows hidden, and WebKit slows hidden pages down. It stores nothing,
/// because the installed app keeps its choices in the same place.
fn checkable<'a, R: tauri::Runtime, M: Manager<R>>(
    builder: tauri::WebviewWindowBuilder<'a, R, M>,
) -> tauri::WebviewWindowBuilder<'a, R, M> {
    if smoke_test() {
        builder
            .incognito(true)
            .background_throttling(tauri::utils::config::BackgroundThrottlingPolicy::Disabled)
    } else {
        builder
    }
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
    app.state::<State>().active.load(Ordering::SeqCst)
}

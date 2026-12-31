//! Keeps a window and its page in memory for a moment after the window is gone. On macOS:
//! - WebKit can free a page while it is still drawing it and then crash
//!   (https://bugs.webkit.org/show_bug.cgi?id=315871).
//! - A window's id is its address, so a new window could take the id of one just freed and get the
//!   event that says the old one is gone (https://github.com/tauri-apps/tauri/issues/16717).
use tauri::WebviewWindow;

#[cfg(target_os = "macos")]
pub fn keep(window: &WebviewWindow) {
    use objc2::{rc::Retained, runtime::AnyObject};
    use std::{
        cell::RefCell,
        collections::HashMap,
        sync::atomic::{AtomicU64, Ordering},
        time::Duration,
    };
    use tauri::{Manager, WindowEvent};

    thread_local! {
        // Only the main thread touches these.
        static HELD: RefCell<HashMap<u64, [Option<Retained<AnyObject>>; 2]>> = RefCell::default();
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let app = window.app_handle().clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            let app = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(1));
                let _ = app.run_on_main_thread(move || {
                    HELD.with(|all| all.borrow_mut().remove(&id));
                });
            });
        }
    });
    // Comes after the listener: a window closed in between would otherwise be held for good.
    let _ = window.with_webview(move |view| {
        let held = [view.ns_window(), view.inner()].map(|object| {
            // SAFETY: the window is open and owns the page, so both are live objects here.
            unsafe { Retained::retain(object.cast::<AnyObject>()) }
        });
        HELD.with(|all| all.borrow_mut().insert(id, held));
    });
}

#[cfg(not(target_os = "macos"))]
pub fn keep(_: &WebviewWindow) {}

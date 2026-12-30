//! Keeps a page alive for a moment after its window is gone. WebKit on macOS can free a page while
//! it is still drawing it and then crash (https://bugs.webkit.org/show_bug.cgi?id=315871).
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
        // Only the main thread touches the pages.
        static PAGES: RefCell<HashMap<u64, Retained<AnyObject>>> = RefCell::default();
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let _ = window.with_webview(move |view| {
        // SAFETY: the window owns the page, so it is a live object here.
        if let Some(page) = unsafe { Retained::retain(view.inner().cast::<AnyObject>()) } {
            PAGES.with(|pages| pages.borrow_mut().insert(id, page));
        }
    });
    let app = window.app_handle().clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            let app = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(1));
                let _ = app.run_on_main_thread(move || {
                    PAGES.with(|pages| pages.borrow_mut().remove(&id));
                });
            });
        }
    });
}

#[cfg(not(target_os = "macos"))]
pub fn keep(_: &WebviewWindow) {}

//! Gives the keyboard back when ScreenAsk is done with it. Windows does that by itself. macOS keeps
//! an app active after its last window closes, so what is typed next goes nowhere.
use tauri::AppHandle;

/// Whether ScreenAsk is the app in use.
#[cfg(target_os = "macos")]
pub fn active() -> bool {
    objc2_app_kit::NSRunningApplication::currentApplication().isActive()
}

#[cfg(not(target_os = "macos"))]
pub fn active() -> bool {
    false
}

/// Goes back to the app that was in use, unless one of our windows has the keyboard by then or is
/// about to take it.
#[cfg(target_os = "macos")]
pub fn back(app: &AppHandle) {
    use objc2::{MainThreadMarker, runtime::NSObjectProtocol, sel};
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationOptions, NSRunningApplication, NSWorkspace,
    };
    use tauri::Manager;

    // From another thread this waits its turn, so a window that is closing is gone when it runs.
    crate::worker(app, |app| {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let ours = NSApplication::sharedApplication(mtm);
            if !ours.isActive() || ours.keyWindow().is_some() {
                return;
            }
            // A window stays hidden until its page is ready.
            let coming = handle.webview_windows().iter().any(|(label, window)| {
                label != "notice"
                    && !window.is_visible().unwrap_or(true)
                    && !window.is_minimized().unwrap_or(true)
            });
            if coming {
                return;
            }
            // ScreenAsk has no menu bar of its own, so the bar still belongs to the app before it.
            let Some(before) = NSWorkspace::sharedWorkspace().menuBarOwningApplication() else {
                return;
            };
            if before == NSRunningApplication::currentApplication() {
                return;
            }
            // New in macOS 14, which lets an app activate another only after giving way to it.
            if ours.respondsToSelector(sel!(yieldActivationToApplication:)) {
                ours.yieldActivationToApplication(&before);
            }
            before.activateWithOptions(NSApplicationActivationOptions::empty());
        });
    });
}

#[cfg(not(target_os = "macos"))]
pub fn back(_: &AppHandle) {}

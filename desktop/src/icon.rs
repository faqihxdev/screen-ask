//! The tray icon. Windows blurs any frame except the one drawn for its exact icon size, and a mark
//! with no tile needs darker shades on a light taskbar. macOS tints a single image itself.
pub use platform::{current, follow};

#[cfg(windows)]
mod platform {
    use std::sync::{LazyLock, OnceLock};
    use tauri::{
        AppHandle, Result,
        image::Image,
        tray::{TrayIcon, TrayIconId},
        utils::platform::WINDOWS_APP_ICON_RESOURCE_ID as DARK,
    };
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM, LRESULT, WPARAM},
            System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
            UI::{
                HiDpi::{GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi},
                Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
                WindowsAndMessaging::{
                    FindWindowW, KillTimer, RegisterWindowMessageW, SM_CXSMICON, SetTimer,
                    WM_NCDESTROY, WM_SETTINGCHANGE, WM_TIMER,
                },
            },
        },
        core::w,
    };

    /// icons/light.ico, which build.rs adds after the app's own icon.
    const LIGHT: u16 = DARK + 1;
    const REDRAW: usize = 1;
    /// The taskbar sends this when it starts and when the main display's scale changes.
    static TASKBAR_CREATED: LazyLock<u32> =
        LazyLock::new(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    /// Keeping the tray itself would stop Tauri from removing its icon on quitting.
    static TRAY: OnceLock<(AppHandle, TrayIconId)> = OnceLock::new();

    pub fn current() -> Result<Image<'static>> {
        let mut light = 0_u32;
        let mut length = size_of_val(&light) as u32;
        let size = unsafe {
            // Windows versions without this setting have a dark taskbar.
            let _ = RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
                w!("SystemUsesLightTheme"),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut light).cast()),
                Some(&raw mut length),
            );
            let taskbar = FindWindowW(w!("Shell_TrayWnd"), None).unwrap_or_default();
            let dpi = match GetDpiForWindow(taskbar) {
                // There is no taskbar yet.
                0 => GetDpiForSystem(),
                dpi => dpi,
            };
            GetSystemMetricsForDpi(SM_CXSMICON, dpi) as u32
        };
        Image::from_icon_resource(if light == 0 { DARK } else { LIGHT }, size, size)
    }

    /// Redraws the icon when the taskbar's colour or scale changes. Best effort: without it, the
    /// next start picks the right one.
    pub fn follow(tray: &TrayIcon) {
        let _ = TRAY.set((tray.app_handle().clone(), tray.id().clone()));
        let _ = tray.with_inner_tray_icon(|tray| unsafe {
            SetWindowSubclass(HWND(tray.window_handle()), Some(on_message), 0, 0)
        });
    }

    unsafe extern "system" fn on_message(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        match message {
            // One change can bring several of these, and the taskbar may change after the first.
            // Restarting the timer leaves a single redraw, half a second after the last.
            _ if message == WM_SETTINGCHANGE || message == *TASKBAR_CREATED => unsafe {
                SetTimer(Some(window), REDRAW, 500, None);
            },
            WM_TIMER if wparam.0 == REDRAW => {
                let _ = unsafe { KillTimer(Some(window), REDRAW) };
                if let Some(tray) = TRAY.get().and_then(|(app, id)| app.tray_by_id(id)) {
                    let _ = current().and_then(|icon| tray.set_icon(Some(icon)));
                }
            }
            WM_NCDESTROY => {
                let _ = unsafe { RemoveWindowSubclass(window, Some(on_message), 0) };
            }
            _ => (),
        }
        unsafe { DefSubclassProc(window, message, wparam, lparam) }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use tauri::{Result, image::Image, tray::TrayIcon};

    pub fn current() -> Result<Image<'static>> {
        Image::from_bytes(include_bytes!("../icons/template.png"))
    }

    pub fn follow(_: &TrayIcon) {}
}

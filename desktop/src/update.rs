use crate::{
    menu::Controls,
    notice::{self, Action, Notice},
};
use std::{fs, path::PathBuf, sync::Mutex, time::Duration};
use tauri::{AppHandle, Manager, async_runtime::block_on};
use tauri_plugin_updater::{Update, UpdaterExt};

const HOUR: Duration = Duration::from_secs(60 * 60);

/// An update that is downloaded and waits for a restart.
#[derive(Default)]
pub struct Ready(Mutex<Option<(Update, Vec<u8>)>>);

/// Checks at startup, then daily, because the app can stay open for weeks.
pub fn watch(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        loop {
            if due(&app) {
                check(&app, false);
            }
            std::thread::sleep(HOUR);
        }
    });
}

/// Restarts into a ready update, or looks for one.
pub fn run(app: &AppHandle) {
    let ready = app.state::<Ready>().0.lock().unwrap().take();
    match ready {
        Some((update, bytes)) => install(app, &update, &bytes),
        None => check(app, true),
    }
}

fn check(app: &AppHandle, asked: bool) {
    let item = &app.state::<Controls>().update;
    let state = app.state::<Ready>();
    let mut ready = state.0.lock().unwrap();
    let _ = item.set_enabled(false);
    let found = match ready.take() {
        Some(update) => Ok(Some(update)),
        None => block_on(download(app)),
    };
    if let (Ok(_), Some(file)) = (&found, stamp(app)) {
        let _ = file.parent().map(fs::create_dir_all);
        let _ = fs::write(file, "checked");
    }
    let notice = match &found {
        Ok(Some((update, _))) => {
            let _ = item.set_text("Restart to update");
            Some(Notice::new(
                "Update ready",
                format!("ScreenAsk {}", update.version),
                "Restart",
                Action::Update,
            ))
        }
        Ok(None) => asked.then(|| {
            Notice::plain(
                "Up to date",
                format!("ScreenAsk {}", app.package_info().version),
            )
        }),
        Err(_) => asked.then(|| {
            Notice::plain(
                "Couldn’t check for updates",
                "Check your connection and try again.",
            )
        }),
    };
    *ready = found.ok().flatten();
    let _ = item.set_enabled(true);
    drop(ready);
    if let Some(notice) = notice {
        notice::show(app, notice);
    }
}

async fn download(app: &AppHandle) -> tauri_plugin_updater::Result<Option<(Update, Vec<u8>)>> {
    let updater = app
        .updater_builder()
        .timeout(Duration::from_secs(30))
        .build()?;
    let Some(mut update) = updater.check().await? else {
        return Ok(None);
    };
    update.timeout = Some(HOUR / 4);
    let bytes = update.download(|_, _| (), || ()).await?;
    Ok(Some((update, bytes)))
}

fn install(app: &AppHandle, update: &Update, bytes: &[u8]) {
    // On Windows this exits, and the installer starts the new version.
    if update.install(bytes).is_ok() {
        app.restart();
    }
    let _ = app.state::<Controls>().update.set_text("Check for updates");
    notice::show(
        app,
        Notice::plain(
            "Couldn’t update",
            "Download the latest version from GitHub.",
        ),
    );
}

/// Its age is the time since the last check that worked.
fn stamp(app: &AppHandle) -> Option<PathBuf> {
    Some(app.path().app_local_data_dir().ok()?.join("update-check"))
}

fn due(app: &AppHandle) -> bool {
    stamp(app)
        .and_then(|file| fs::metadata(file).ok()?.modified().ok()?.elapsed().ok())
        .is_none_or(|age| age >= 24 * HOUR)
}

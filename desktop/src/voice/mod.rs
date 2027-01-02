//! Standalone built-in voice hub.
//! Stays completely idle (`None`) until `voice_start`, then routes audio to Gemini Live when
//! an API key is configured, the OS speech engine otherwise, or the deterministic mock engine
//! under `--check-ui`.

pub mod audio;
pub mod gemini;
mod mock;
#[cfg(target_os = "macos")]
mod os_macos;
#[cfg(windows)]
mod os_windows;
pub mod secret;

use crate::State;
use serde::Serialize;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ctrl {
    Finish,
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum VoiceEvent {
    Level { rms: f32 },
    Transcript { text: String, is_final: bool },
    Stopped,
    Error { message: String },
}

#[derive(Clone, Debug, Serialize)]
struct VoicePayload {
    session: u64,
    #[serde(flatten)]
    event: VoiceEvent,
}

enum StopChannel {
    Async(tokio::sync::mpsc::UnboundedSender<Ctrl>),
    Sync(std::sync::mpsc::Sender<Ctrl>),
}

impl StopChannel {
    fn send(&self, ctrl: Ctrl) {
        match self {
            Self::Async(tx) => {
                let _ = tx.send(ctrl);
            }
            Self::Sync(tx) => {
                let _ = tx.send(ctrl);
            }
        }
    }
}

struct ActiveSession {
    id: u64,
    label: String,
    cancelled: Arc<AtomicBool>,
    ctrl: StopChannel,
}

#[derive(Default)]
struct HubState {
    next_id: u64,
    active: Option<ActiveSession>,
}

/// Manages at most one active voice capture session across all ScreenAsk windows.
#[derive(Default)]
pub struct VoiceHub {
    inner: Mutex<HubState>,
}

impl VoiceHub {
    fn take_previous(&self) -> Option<(String, u64)> {
        let mut guard = self.inner.lock().unwrap();
        let prev = guard.active.take()?;
        prev.cancelled.store(true, Ordering::SeqCst);
        prev.ctrl.send(Ctrl::Cancel);
        Some((prev.label, prev.id))
    }

    fn install(&self, label: String, cancelled: Arc<AtomicBool>, ctrl: StopChannel) -> u64 {
        let mut guard = self.inner.lock().unwrap();
        guard.next_id += 1;
        let id = guard.next_id;
        guard.active = Some(ActiveSession {
            id,
            label,
            cancelled,
            ctrl,
        });
        id
    }

    fn clear_if_current(&self, id: u64) -> bool {
        let mut guard = self.inner.lock().unwrap();
        if guard.active.as_ref().is_some_and(|s| s.id == id) {
            guard.active = None;
            return true;
        }
        false
    }

    fn finish_for(&self, label: &str) -> bool {
        let guard = self.inner.lock().unwrap();
        let Some(active) = guard.active.as_ref() else {
            return false;
        };
        if active.label != label {
            return false;
        }
        active.ctrl.send(Ctrl::Finish);
        true
    }

    fn cancel_owned(&self, label: &str) -> Option<u64> {
        let mut guard = self.inner.lock().unwrap();
        if guard.active.as_ref().is_some_and(|s| s.label == label)
            && let Some(active) = guard.active.take()
        {
            active.cancelled.store(true, Ordering::SeqCst);
            active.ctrl.send(Ctrl::Cancel);
            return Some(active.id);
        }
        None
    }

    #[cfg(test)]
    fn is_idle(&self) -> bool {
        self.inner.lock().unwrap().active.is_none()
    }
}

pub fn has_key() -> bool {
    secret::has_key()
}

pub fn engine_label() -> &'static str {
    if cfg!(windows) {
        "Windows Speech"
    } else {
        "macOS Speech"
    }
}

/// Silently cancels any active voice session belonging to `label` (e.g. on window close or submit).
pub fn cancel_for(app: &AppHandle, label: &str) {
    let hub = &app.state::<State>().voice;
    let _ = hub.cancel_owned(label);
}

fn emit(app: &AppHandle, label: &str, session: u64, event: VoiceEvent) {
    let _ = app.emit_to(label, "voice", VoicePayload { session, event });
}

fn allowed_voice_window(window: &WebviewWindow) -> Result<(), String> {
    let label = window.label();
    if label == "capture" || label.starts_with("chat-") {
        Ok(())
    } else {
        Err("Invalid window.".into())
    }
}

fn allowed_settings_window(window: &WebviewWindow) -> Result<(), String> {
    (window.label() == "settings")
        .then_some(())
        .ok_or_else(|| "Invalid window.".into())
}

#[tauri::command]
pub async fn voice_start(app: AppHandle, window: WebviewWindow) -> Result<u64, String> {
    allowed_voice_window(&window)?;
    let label = window.label().to_owned();
    let hub = &app.state::<State>().voice;

    // Replace any existing voice session cleanly and notify the previous window.
    if let Some((prev_label, prev_id)) = hub.take_previous() {
        emit(&app, &prev_label, prev_id, VoiceEvent::Stopped);
    }

    let cancelled = Arc::new(AtomicBool::new(false));

    if crate::smoke_test() {
        let (ctrl_tx, ctrl_rx) = tokio::sync::mpsc::unbounded_channel();
        let id = hub.install(
            label.clone(),
            cancelled.clone(),
            StopChannel::Async(ctrl_tx),
        );
        let app_bg = app.clone();
        let label_bg = label.clone();
        tauri::async_runtime::spawn(async move {
            mock::run(ctrl_rx, cancelled.clone(), |ev| {
                if !cancelled.load(Ordering::SeqCst) {
                    emit(&app_bg, &label_bg, id, ev);
                }
            })
            .await;
            app_bg.state::<State>().voice.clear_if_current(id);
        });
        return Ok(id);
    }

    if let Some(key) = secret::read_key() {
        return start_gemini(&app, label, key, cancelled);
    }

    start_os_speech(&app, label, cancelled)
}

fn start_gemini(
    app: &AppHandle,
    label: String,
    key: String,
    cancelled: Arc<AtomicBool>,
) -> Result<u64, String> {
    let (pcm_tx, pcm_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<i16>>();
    let (ctrl_tx, ctrl_rx) = tokio::sync::mpsc::unbounded_channel::<Ctrl>();

    let id_slot = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let err_app = app.clone();
    let err_label = label.clone();
    let err_cancelled = cancelled.clone();
    let err_id = id_slot.clone();
    let audio = audio::AudioCapture::start(Some(pcm_tx), move |message| {
        if !err_cancelled.load(Ordering::SeqCst) {
            let sid = err_id.load(Ordering::SeqCst);
            emit(&err_app, &err_label, sid, VoiceEvent::Error { message });
            emit(&err_app, &err_label, sid, VoiceEvent::Stopped);
        }
    })
    .map_err(|e| format!("{e:#}"))?;

    let id = app.state::<State>().voice.install(
        label.clone(),
        cancelled.clone(),
        StopChannel::Async(ctrl_tx),
    );
    id_slot.store(id, Ordering::SeqCst);

    let app_bg = app.clone();
    let label_bg = label;
    tauri::async_runtime::spawn(async move {
        let audio = Arc::new(audio);
        let level_app = app_bg.clone();
        let level_label = label_bg.clone();
        let level_audio = audio.clone();
        let level_cancelled = cancelled.clone();
        let meter = tauri::async_runtime::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_millis(33));
            loop {
                tick.tick().await;
                if level_cancelled.load(Ordering::SeqCst) {
                    break;
                }
                emit(
                    &level_app,
                    &level_label,
                    id,
                    VoiceEvent::Level {
                        rms: level_audio.level(),
                    },
                );
            }
        });

        let result = gemini::run_live(key, pcm_rx, ctrl_rx, |ev| {
            if !cancelled.load(Ordering::SeqCst) {
                emit(&app_bg, &label_bg, id, ev);
            }
        })
        .await;

        meter.abort();
        drop(audio);
        let still_current = app_bg.state::<State>().voice.clear_if_current(id);
        if cancelled.load(Ordering::SeqCst) || !still_current {
            return;
        }
        if let Err(err) = result {
            emit(
                &app_bg,
                &label_bg,
                id,
                VoiceEvent::Error {
                    message: format!("{err:#}"),
                },
            );
        }
        emit(&app_bg, &label_bg, id, VoiceEvent::Stopped);
    });

    Ok(id)
}

fn start_os_speech(
    app: &AppHandle,
    label: String,
    cancelled: Arc<AtomicBool>,
) -> Result<u64, String> {
    let (ctrl_tx, ctrl_rx) = std::sync::mpsc::channel::<Ctrl>();
    let id = app.state::<State>().voice.install(
        label.clone(),
        cancelled.clone(),
        StopChannel::Sync(ctrl_tx),
    );

    let app_bg = app.clone();
    let label_bg = label;
    let cancelled_bg = cancelled.clone();
    let dispatch = move |ev: VoiceEvent| {
        if cancelled_bg.load(Ordering::SeqCst) {
            return;
        }
        let stopped = matches!(ev, VoiceEvent::Stopped);
        if stopped {
            app_bg.state::<State>().voice.clear_if_current(id);
        }
        emit(&app_bg, &label_bg, id, ev);
    };

    #[cfg(windows)]
    let started = os_windows::spawn(ctrl_rx, cancelled, dispatch);
    #[cfg(target_os = "macos")]
    let started = os_macos::spawn(ctrl_rx, cancelled, dispatch);

    if let Err(err) = started {
        app.state::<State>().voice.clear_if_current(id);
        return Err(format!("{err:#}"));
    }
    Ok(id)
}

#[tauri::command]
pub async fn voice_stop(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    allowed_voice_window(&window)?;
    let _ = app.state::<State>().voice.finish_for(window.label());
    Ok(())
}

#[tauri::command]
pub async fn voice_cancel(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    allowed_voice_window(&window)?;
    let label = window.label();
    if let Some(id) = app.state::<State>().voice.cancel_owned(label) {
        emit(&app, label, id, VoiceEvent::Stopped);
    }
    Ok(())
}

#[tauri::command]
pub async fn voice_set_key(
    app: AppHandle,
    window: WebviewWindow,
    key: String,
) -> Result<(), String> {
    allowed_settings_window(&window)?;
    let trimmed = key.trim().to_owned();
    if trimmed.is_empty() {
        return Err("Paste your Gemini API key.".into());
    }
    let check_value = trimmed.clone();
    tauri::async_runtime::spawn_blocking(move || gemini::check_key(&check_value))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))?;
    secret::write_key(&trimmed).map_err(|e| format!("{e:#}"))?;
    crate::settings::refresh(&app);
    Ok(())
}

#[tauri::command]
pub async fn voice_clear_key(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    allowed_settings_window(&window)?;
    secret::delete_key().map_err(|e| format!("{e:#}"))?;
    crate::settings::refresh(&app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_hub_cancel_and_teardown_respects_window_ownership() {
        let hub = VoiceHub::default();
        assert!(hub.is_idle());

        let cancelled_a = Arc::new(AtomicBool::new(false));
        let (tx_a, mut rx_a) = tokio::sync::mpsc::unbounded_channel();
        let id_a = hub.install(
            "chat-a".into(),
            cancelled_a.clone(),
            StopChannel::Async(tx_a),
        );
        assert!(!hub.is_idle());

        // Canceling or finishing from another window leaves chat-a untouched.
        assert!(hub.cancel_owned("chat-b").is_none());
        assert!(!hub.finish_for("chat-b"));
        assert!(!cancelled_a.load(Ordering::SeqCst));
        assert!(rx_a.try_recv().is_err());

        // Finishing for the owner sends Finish without dropping the session yet.
        assert!(hub.finish_for("chat-a"));
        assert_eq!(rx_a.try_recv().unwrap(), Ctrl::Finish);
        assert!(!hub.is_idle());

        // Canceling for the owner marks cancelled, sends Cancel, and clears slot to idle.
        assert_eq!(hub.cancel_owned("chat-a"), Some(id_a));
        assert!(cancelled_a.load(Ordering::SeqCst));
        assert_eq!(rx_a.try_recv().unwrap(), Ctrl::Cancel);
        assert!(hub.is_idle());
        assert!(!hub.clear_if_current(id_a));
    }

    #[test]
    fn voice_hub_replaces_previous_session_cleanly() {
        let hub = VoiceHub::default();
        let cancelled_1 = Arc::new(AtomicBool::new(false));
        let (tx_1, mut rx_1) = tokio::sync::mpsc::unbounded_channel();
        let id_1 = hub.install(
            "capture".into(),
            cancelled_1.clone(),
            StopChannel::Async(tx_1),
        );

        let (prev_label, prev_id) = hub.take_previous().unwrap();
        assert_eq!(prev_label, "capture");
        assert_eq!(prev_id, id_1);
        assert!(cancelled_1.load(Ordering::SeqCst));
        assert_eq!(rx_1.try_recv().unwrap(), Ctrl::Cancel);

        let cancelled_2 = Arc::new(AtomicBool::new(false));
        let (tx_2, _rx_2) = tokio::sync::mpsc::unbounded_channel();
        let id_2 = hub.install("chat-1".into(), cancelled_2, StopChannel::Async(tx_2));
        assert_ne!(id_1, id_2);
        // Stale session completion cannot clear the newer session.
        assert!(!hub.clear_if_current(id_1));
        assert!(!hub.is_idle());
        assert!(hub.clear_if_current(id_2));
        assert!(hub.is_idle());
    }
}

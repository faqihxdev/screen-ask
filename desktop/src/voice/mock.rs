//! Deterministic zero-mic, zero-network voice engine used strictly during `--check-ui`.
//! Emits realistic level bars and interim transcripts (`"Check "` -> `"Check build"`), then
//! quiet silence ticks, and on `Ctrl::Finish` emits a cleaned final transcript (`"Check build."`)
//! after a short delay so smoke tests exercise final-then-ring auto-send and post-stop edit protection.

use crate::voice::{Ctrl, VoiceEvent};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc::UnboundedReceiver;

async fn finish<F>(
    ctrl: &mut UnboundedReceiver<Ctrl>,
    cancelled: &Arc<AtomicBool>,
    heard: bool,
    emit: &mut F,
) where
    F: FnMut(VoiceEvent),
{
    // Brief finalizing window mimics Gemini SMART cleanup after `activityEnd`, allowing
    // tests to verify that a user edit during finalization cancels the late transcript.
    tokio::select! {
        _ = tokio::time::sleep(Duration::from_millis(70)) => {}
        c = ctrl.recv() => {
            if !matches!(c, Some(Ctrl::Finish)) {
                return;
            }
        }
    }
    if cancelled.load(Ordering::SeqCst) {
        return;
    }
    if heard {
        emit(VoiceEvent::Transcript {
            text: "Check build.".into(),
            is_final: true,
        });
    }
    emit(VoiceEvent::Stopped);
}

pub async fn run<F>(mut ctrl: UnboundedReceiver<Ctrl>, cancelled: Arc<AtomicBool>, mut emit: F)
where
    F: FnMut(VoiceEvent),
{
    let script: &[(u64, VoiceEvent)] = &[
        (20, VoiceEvent::Level { rms: 0.22 }),
        (30, VoiceEvent::Level { rms: 0.48 }),
        (
            10,
            VoiceEvent::Transcript {
                text: "Check ".into(),
                is_final: false,
            },
        ),
        (70, VoiceEvent::Level { rms: 0.56 }),
        (
            15,
            VoiceEvent::Transcript {
                text: "Check build".into(),
                is_final: false,
            },
        ),
        (35, VoiceEvent::Level { rms: 0.08 }),
    ];

    let mut heard = false;

    for (delay_ms, event) in script {
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(*delay_ms)) => {
                if cancelled.load(Ordering::SeqCst) {
                    return;
                }
                if matches!(event, VoiceEvent::Transcript { .. }) {
                    heard = true;
                }
                emit(event.clone());
            }
            c = ctrl.recv() => match c {
                Some(Ctrl::Finish) => {
                    finish(&mut ctrl, &cancelled, heard, &mut emit).await;
                    return;
                }
                _ => return,
            }
        }
    }

    // Hold open with quiet ambient levels so Quick Ask's silence timer + voice_stop flow runs.
    let mut tick = tokio::time::interval(Duration::from_millis(45));
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if cancelled.load(Ordering::SeqCst) {
                    return;
                }
                emit(VoiceEvent::Level { rms: 0.01 });
            }
            c = ctrl.recv() => match c {
                Some(Ctrl::Finish) => {
                    finish(&mut ctrl, &cancelled, heard, &mut emit).await;
                    return;
                }
                _ => return,
            }
        }
    }
}

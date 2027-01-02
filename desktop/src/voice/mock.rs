//! Deterministic zero-mic, zero-network voice engine used strictly during `--check-ui`.
//! Emits realistic level bars and incremental transcripts (`"Check "` -> `"Check build"`),
//! then quiet silence ticks so smoke tests exercise auto-listen, typing cancel, auto-send ring,
//! Esc cancel, and `#mic` toggle without touching real hardware or network.

use crate::voice::{Ctrl, VoiceEvent};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc::UnboundedReceiver;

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
        (90, VoiceEvent::Level { rms: 0.56 }),
        (
            15,
            VoiceEvent::Transcript {
                text: "Check build".into(),
                is_final: true,
            },
        ),
        (35, VoiceEvent::Level { rms: 0.08 }),
    ];

    for (delay_ms, event) in script {
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(*delay_ms)) => {
                if cancelled.load(Ordering::SeqCst) {
                    return;
                }
                emit(event.clone());
            }
            c = ctrl.recv() => match c {
                Some(Ctrl::Finish) => {
                    if !cancelled.load(Ordering::SeqCst) {
                        emit(VoiceEvent::Stopped);
                    }
                    return;
                }
                _ => return,
            }
        }
    }

    // Hold open with quiet ambient levels so Quick Ask's silence timer + auto-send ring can run.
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
                    if !cancelled.load(Ordering::SeqCst) {
                        emit(VoiceEvent::Stopped);
                    }
                    return;
                }
                _ => return,
            }
        }
    }
}

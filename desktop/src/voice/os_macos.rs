//! Zero-key macOS speech recognition fallback via Apple's Speech framework.
//! Captures 16 kHz mono audio through `cpal` (providing live level bars) and feeds PCM
//! buffers into `SFSpeechAudioBufferRecognitionRequest` (`shouldReportPartialResults = true`,
//! on-device when supported).

use crate::voice::{
    Ctrl, VoiceEvent,
    audio::{AudioCapture, RATE},
};
use anyhow::{Context, Result, anyhow, bail};
use block2::RcBlock;
use objc2::{AnyThread, runtime::NSObjectProtocol, sel};
use objc2_avf_audio::{AVAudioFormat, AVAudioPCMBuffer};
use objc2_foundation::{NSError, NSLocale};
use objc2_speech::{
    SFSpeechAudioBufferRecognitionRequest, SFSpeechRecognitionResult, SFSpeechRecognizer,
    SFSpeechRecognizerAuthorizationStatus,
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

fn ensure_authorized(cancelled: &Arc<AtomicBool>) -> Result<()> {
    let status = unsafe { SFSpeechRecognizer::authorizationStatus() };
    let final_status = if status == SFSpeechRecognizerAuthorizationStatus::NotDetermined {
        let (tx, rx) = mpsc::sync_channel(1);
        let block = RcBlock::new(move |next: SFSpeechRecognizerAuthorizationStatus| {
            let _ = tx.send(next);
        });
        unsafe { SFSpeechRecognizer::requestAuthorization(&block) };
        loop {
            if cancelled.load(Ordering::SeqCst) {
                return Ok(());
            }
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(next) => break next,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    bail!("Speech Recognition permission request was interrupted.")
                }
            }
        }
    } else {
        status
    };
    if final_status != SFSpeechRecognizerAuthorizationStatus::Authorized {
        bail!("Allow Speech Recognition in System Settings → Privacy & Security.");
    }
    Ok(())
}

pub fn spawn<F>(ctrl_rx: mpsc::Receiver<Ctrl>, cancelled: Arc<AtomicBool>, emit: F) -> Result<()>
where
    F: Fn(VoiceEvent) + Send + Sync + 'static,
{
    let emit = Arc::new(emit);
    let (pcm_tx, mut pcm_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<i16>>();
    let mic_dead = Arc::new(AtomicBool::new(false));
    let mic_error = Arc::new(Mutex::new(None::<String>));
    let err_dead = mic_dead.clone();
    let err_slot = mic_error.clone();
    let err_cancelled = cancelled.clone();
    let audio = AudioCapture::start(Some(pcm_tx), move |message| {
        if !err_cancelled.load(Ordering::SeqCst) {
            *err_slot.lock().unwrap() = Some(message);
            err_dead.store(true, Ordering::SeqCst);
        }
    })?;

    if cancelled.load(Ordering::SeqCst) {
        drop(audio);
        return Ok(());
    }

    thread::Builder::new()
        .name("screenask-mac-speech".into())
        .spawn(move || {
            let meter_stop = Arc::new(AtomicBool::new(false));
            let meter_flag = meter_stop.clone();
            let meter_dead = mic_dead.clone();
            let level_emit = emit.clone();
            let level_cancelled = cancelled.clone();
            let audio_slot = Arc::new(Mutex::new(Some(audio)));
            let meter_audio = audio_slot.clone();
            let meter = thread::Builder::new()
                .name("screenask-mac-meter".into())
                .spawn(move || {
                    while !meter_flag.load(Ordering::Relaxed)
                        && !meter_dead.load(Ordering::SeqCst)
                        && !level_cancelled.load(Ordering::SeqCst)
                    {
                        let rms = match meter_audio.lock().unwrap().as_ref() {
                            Some(capture) => capture.level(),
                            None => break,
                        };
                        level_emit(VoiceEvent::Level { rms });
                        thread::sleep(Duration::from_millis(33));
                    }
                })
                .ok();

            let outcome = run_session(
                &ctrl_rx,
                &mut pcm_rx,
                &cancelled,
                &mic_dead,
                &audio_slot,
                &meter_stop,
                &emit,
            );
            meter_stop.store(true, Ordering::Relaxed);
            if let Some(handle) = meter {
                let _ = handle.join();
            }
            let _ = audio_slot.lock().unwrap().take();

            if cancelled.load(Ordering::SeqCst) {
                return;
            }
            let failure = mic_error
                .lock()
                .unwrap()
                .take()
                .or_else(|| outcome.err().map(|err| format!("{err:#}")));
            if let Some(message) = failure {
                emit(VoiceEvent::Error { message });
            }
            emit(VoiceEvent::Stopped);
        })
        .context("Couldn’t start macOS speech thread.")?;

    Ok(())
}

fn run_session<F>(
    ctrl_rx: &mpsc::Receiver<Ctrl>,
    pcm_rx: &mut tokio::sync::mpsc::UnboundedReceiver<Vec<i16>>,
    cancelled: &Arc<AtomicBool>,
    mic_dead: &Arc<AtomicBool>,
    audio_slot: &Arc<Mutex<Option<AudioCapture>>>,
    meter_stop: &Arc<AtomicBool>,
    emit: &Arc<F>,
) -> Result<()>
where
    F: Fn(VoiceEvent) + Send + Sync + 'static,
{
    ensure_authorized(cancelled)?;
    if cancelled.load(Ordering::SeqCst) {
        return Ok(());
    }

    let locale = NSLocale::currentLocale();
    let recognizer = unsafe {
        SFSpeechRecognizer::initWithLocale(SFSpeechRecognizer::alloc(), &locale)
            .or_else(|| SFSpeechRecognizer::init(SFSpeechRecognizer::alloc()))
    }
    .ok_or_else(|| anyhow!("macOS Speech Recognition isn’t available for this language."))?;
    if !unsafe { recognizer.isAvailable() } {
        bail!("macOS Speech Recognition is currently unavailable.");
    }

    let request = unsafe { SFSpeechAudioBufferRecognitionRequest::new() };
    unsafe {
        request.setShouldReportPartialResults(true);
        if request.respondsToSelector(sel!(setAddsPunctuation:)) {
            request.setAddsPunctuation(true);
        }
        if recognizer.supportsOnDeviceRecognition() {
            request.setRequiresOnDeviceRecognition(true);
        }
    }

    let format = unsafe {
        AVAudioFormat::initStandardFormatWithSampleRate_channels(
            AVAudioFormat::alloc(),
            f64::from(RATE),
            1,
        )
    }
    .ok_or_else(|| anyhow!("Couldn’t configure speech audio format."))?;

    let (done_tx, done_rx) = mpsc::channel::<std::result::Result<(), String>>();
    let cb_cancelled = cancelled.clone();
    let cb_emit = emit.clone();
    let handler = RcBlock::new(
        move |result: *mut SFSpeechRecognitionResult, error: *mut NSError| {
            if cb_cancelled.load(Ordering::SeqCst) {
                return;
            }
            if let Some(res) = unsafe { result.as_ref() } {
                let text = unsafe { res.bestTranscription().formattedString().to_string() };
                let is_final = unsafe { res.isFinal() };
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    cb_emit(VoiceEvent::Transcript {
                        text: trimmed.to_owned(),
                        is_final,
                    });
                }
                if is_final {
                    let _ = done_tx.send(Ok(()));
                }
            } else if let Some(err) = unsafe { error.as_ref() } {
                let msg = err.localizedDescription().to_string();
                let _ = done_tx.send(Err(msg));
            }
        },
    );

    let task = unsafe { recognizer.recognitionTaskWithRequest_resultHandler(&request, &handler) };

    let mut finishing = false;
    loop {
        if cancelled.load(Ordering::SeqCst) || mic_dead.load(Ordering::SeqCst) {
            unsafe {
                request.endAudio();
                task.cancel();
            }
            return Ok(());
        }

        if !finishing {
            loop {
                match pcm_rx.try_recv() {
                    Ok(chunk) => {
                        if !chunk.is_empty() {
                            append_pcm(&request, &format, &chunk);
                        }
                    }
                    Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                    Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                        unsafe {
                            request.endAudio();
                            task.cancel();
                        }
                        bail!("Microphone disconnected.");
                    }
                }
            }
            match ctrl_rx.try_recv() {
                Ok(Ctrl::Finish) => {
                    finishing = true;
                    meter_stop.store(true, Ordering::SeqCst);
                    let _ = audio_slot.lock().unwrap().take();
                    while let Ok(chunk) = pcm_rx.try_recv() {
                        if !chunk.is_empty() {
                            append_pcm(&request, &format, &chunk);
                        }
                    }
                    unsafe { request.endAudio() };
                }
                Ok(Ctrl::Cancel) | Err(mpsc::TryRecvError::Disconnected) => {
                    unsafe {
                        request.endAudio();
                        task.cancel();
                    }
                    return Ok(());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        match done_rx.recv_timeout(Duration::from_millis(25)) {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(message)) => {
                if finishing {
                    return Ok(());
                }
                bail!(message);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if finishing {
                    // Wait up to ~1.5 s after endAudio for the final transcription callback.
                    let deadline = std::time::Instant::now() + Duration::from_millis(1500);
                    while std::time::Instant::now() < deadline {
                        if cancelled.load(Ordering::SeqCst) {
                            unsafe { task.cancel() };
                            return Ok(());
                        }
                        if done_rx.recv_timeout(Duration::from_millis(25)).is_ok() {
                            return Ok(());
                        }
                    }
                    unsafe { task.finish() };
                    return Ok(());
                }
            }
        }
    }
}

fn append_pcm(
    request: &SFSpeechAudioBufferRecognitionRequest,
    format: &AVAudioFormat,
    samples: &[i16],
) {
    let Some(buffer) = (unsafe {
        AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(
            AVAudioPCMBuffer::alloc(),
            format,
            samples.len() as u32,
        )
    }) else {
        return;
    };
    unsafe {
        let channels = buffer.floatChannelData();
        if channels.is_null() {
            return;
        }
        let dst = (*channels).as_ptr();
        for (i, &sample) in samples.iter().enumerate() {
            *dst.add(i) = f32::from(sample) / 32768.0;
        }
        buffer.setFrameLength(samples.len() as u32);
        request.appendAudioPCMBuffer(&buffer);
    }
}

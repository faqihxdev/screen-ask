//! Zero-key Windows speech recognition fallback.
//! Runs on a dedicated COM thread: tries WinRT `SpeechRecognizer` (Dictation) first, and on
//! privacy refusal (`0x80045509`) or activation/compilation failure falls back seamlessly to
//! offline SAPI 5.4 in-proc (`SpInprocRecognizer` + `SpMMAudioIn`). Keeps `cpal` open in
//! shared WASAPI mode for live 30 Hz level bars.

use crate::voice::{Ctrl, VoiceEvent, audio::AudioCapture};
use anyhow::{Context, Result, bail};
use std::{
    ffi::c_void,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Foundation::TypedEventHandler,
    Media::SpeechRecognition::{
        ISpeechRecognitionConstraint, SpeechContinuousRecognitionCompletedEventArgs,
        SpeechContinuousRecognitionResultGeneratedEventArgs, SpeechContinuousRecognitionSession,
        SpeechRecognitionHypothesisGeneratedEventArgs, SpeechRecognitionResultStatus,
        SpeechRecognitionScenario, SpeechRecognitionTopicConstraint, SpeechRecognizer,
    },
    Win32::{
        Media::Speech::{
            ISpAudio, ISpObjectToken, ISpObjectTokenCategory, ISpRecoContext, ISpRecoGrammar,
            ISpRecoResult, ISpRecognizer, SPCAT_AUDIOIN, SPEI_END_SR_STREAM, SPEI_HYPOTHESIS,
            SPEI_RECOGNITION, SPEI_RESERVED1, SPEI_RESERVED2, SPET_LPARAM_IS_OBJECT,
            SPET_LPARAM_IS_POINTER, SPET_LPARAM_IS_STRING, SPEVENT, SPEVENTENUM, SPLO_STATIC,
            SPRS_ACTIVE, SPRS_INACTIVE, SPRST_ACTIVE, SPRST_INACTIVE_WITH_PURGE,
            SpInprocRecognizer, SpMMAudioIn, SpObjectToken, SpObjectTokenCategory,
        },
        System::Com::{
            CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance,
            CoInitializeEx, CoTaskMemFree, CoUninitialize,
        },
    },
    core::{HSTRING, IUnknown, Interface, PCWSTR, PWSTR},
};

const SPERR_SPEECH_PRIVACY_POLICY_NOT_ACCEPTED: i32 = 0x8004_5509_u32 as i32;
const SP_GETWHOLEPHRASE: u32 = u32::MAX;

struct ComGuard(bool);
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

fn join_parts(committed: &str, piece: &str) -> String {
    let base = committed.trim();
    let tail = piece.trim();
    match (base.is_empty(), tail.is_empty()) {
        (true, true) => String::new(),
        (true, false) => tail.to_owned(),
        (false, true) => base.to_owned(),
        (false, false) => format!("{base} {tail}"),
    }
}

/// Runs Windows speech recognition on a dedicated COM thread until stopped, cancelled, or failed.
pub fn spawn<F>(ctrl_rx: mpsc::Receiver<Ctrl>, cancelled: Arc<AtomicBool>, emit: F) -> Result<()>
where
    F: Fn(VoiceEvent) + Send + Sync + 'static,
{
    let emit = Arc::new(emit);
    let level_emit = emit.clone();
    let level_cancelled = cancelled.clone();
    let mic_dead = Arc::new(AtomicBool::new(false));
    let mic_error = Arc::new(Mutex::new(None::<String>));
    let err_dead = mic_dead.clone();
    let err_slot = mic_error.clone();
    let err_cancelled = cancelled.clone();

    // Shared WASAPI stream supplies real-time 30 Hz RMS levels while WinRT or SAPI recognizes.
    let audio = AudioCapture::start(None, move |message| {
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
        .name("screenask-win-speech".into())
        .spawn(move || {
            let meter_stop = Arc::new(AtomicBool::new(false));
            let meter_flag = meter_stop.clone();
            let meter_dead = mic_dead.clone();
            let meter_audio = Arc::new(audio);
            let meter_ref = meter_audio.clone();
            let meter = thread::Builder::new()
                .name("screenask-win-meter".into())
                .spawn(move || {
                    while !meter_flag.load(Ordering::Relaxed)
                        && !meter_dead.load(Ordering::SeqCst)
                        && !level_cancelled.load(Ordering::SeqCst)
                    {
                        level_emit(VoiceEvent::Level {
                            rms: meter_ref.level(),
                        });
                        thread::sleep(Duration::from_millis(33));
                    }
                })
                .ok();

            let outcome = run_com_thread(&ctrl_rx, &cancelled, &mic_dead, &emit);
            meter_stop.store(true, Ordering::Relaxed);
            if let Some(handle) = meter {
                let _ = handle.join();
            }
            drop(meter_audio);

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
        .context("Couldn’t start Windows speech thread.")?;

    Ok(())
}

fn run_com_thread<F>(
    ctrl_rx: &mpsc::Receiver<Ctrl>,
    cancelled: &Arc<AtomicBool>,
    mic_dead: &Arc<AtomicBool>,
    emit: &Arc<F>,
) -> Result<()>
where
    F: Fn(VoiceEvent) + Send + Sync + 'static,
{
    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let _guard = ComGuard(com_ok);

    match try_winrt(ctrl_rx, cancelled, mic_dead, emit) {
        Ok(WinRtStart::Completed) => Ok(()),
        Ok(WinRtStart::Fallback) => {
            if mic_dead.load(Ordering::SeqCst) || cancelled.load(Ordering::SeqCst) {
                return Ok(());
            }
            run_sapi_inproc(ctrl_rx, cancelled, mic_dead, emit)
        }
        Err(err) => {
            if cancelled.load(Ordering::SeqCst) || mic_dead.load(Ordering::SeqCst) {
                return Ok(());
            }
            run_sapi_inproc(ctrl_rx, cancelled, mic_dead, emit).or(Err(err))
        }
    }
}

enum WinRtStart {
    Completed,
    Fallback,
}

fn try_winrt<F>(
    ctrl_rx: &mpsc::Receiver<Ctrl>,
    cancelled: &Arc<AtomicBool>,
    mic_dead: &Arc<AtomicBool>,
    emit: &Arc<F>,
) -> Result<WinRtStart>
where
    F: Fn(VoiceEvent) + Send + Sync + 'static,
{
    let recognizer = match SpeechRecognizer::new() {
        Ok(r) => r,
        Err(_) => return Ok(WinRtStart::Fallback),
    };
    let topic = SpeechRecognitionTopicConstraint::Create(
        SpeechRecognitionScenario::Dictation,
        &HSTRING::from("dictation"),
    );
    let Ok(topic) = topic else {
        let _ = recognizer.Close();
        return Ok(WinRtStart::Fallback);
    };
    let Ok(constraint) = topic.cast::<ISpeechRecognitionConstraint>() else {
        let _ = recognizer.Close();
        return Ok(WinRtStart::Fallback);
    };
    if recognizer
        .Constraints()
        .and_then(|list| list.Append(&constraint))
        .is_err()
    {
        let _ = recognizer.Close();
        return Ok(WinRtStart::Fallback);
    }

    let compiled = recognizer
        .CompileConstraintsAsync()
        .and_then(|op| op.join());
    match compiled {
        Ok(res) if res.Status().ok() == Some(SpeechRecognitionResultStatus::Success) => {}
        Ok(_) => {
            let _ = recognizer.Close();
            return Ok(WinRtStart::Fallback);
        }
        Err(err) => {
            let _ = recognizer.Close();
            if err.code().0 == SPERR_SPEECH_PRIVACY_POLICY_NOT_ACCEPTED {
                return Ok(WinRtStart::Fallback);
            }
            return Ok(WinRtStart::Fallback);
        }
    }

    let session = match recognizer.ContinuousRecognitionSession() {
        Ok(s) => s,
        Err(_) => {
            let _ = recognizer.Close();
            return Ok(WinRtStart::Fallback);
        }
    };

    let committed = Arc::new(Mutex::new(String::new()));
    let (done_tx, done_rx) = mpsc::channel::<SpeechRecognitionResultStatus>();

    let hyp_committed = committed.clone();
    let hyp_cancelled = cancelled.clone();
    let hyp_emit = emit.clone();
    let _hyp_token = recognizer.HypothesisGenerated(&TypedEventHandler::<
        SpeechRecognizer,
        SpeechRecognitionHypothesisGeneratedEventArgs,
    >::new(move |_, args| {
        if hyp_cancelled.load(Ordering::SeqCst) {
            return Ok(());
        }
        if let Some(args) = args.as_ref()
            && let Ok(hyp) = args.Hypothesis()
            && let Ok(text) = hyp.Text()
        {
            let full = join_parts(&hyp_committed.lock().unwrap(), &text.to_string_lossy());
            if !full.is_empty() {
                hyp_emit(VoiceEvent::Transcript {
                    text: full,
                    is_final: false,
                });
            }
        }
        Ok(())
    }));

    let res_committed = committed.clone();
    let res_cancelled = cancelled.clone();
    let res_emit = emit.clone();
    let _res_token = session.ResultGenerated(&TypedEventHandler::<
        SpeechContinuousRecognitionSession,
        SpeechContinuousRecognitionResultGeneratedEventArgs,
    >::new(move |_, args| {
        if res_cancelled.load(Ordering::SeqCst) {
            return Ok(());
        }
        if let Some(args) = args.as_ref()
            && let Ok(result) = args.Result()
            && let Ok(text) = result.Text()
        {
            let piece = text.to_string_lossy();
            if !piece.trim().is_empty() {
                let mut guard = res_committed.lock().unwrap();
                *guard = join_parts(&guard, &piece);
                let out = guard.clone();
                drop(guard);
                res_emit(VoiceEvent::Transcript {
                    text: out,
                    is_final: true,
                });
            }
        }
        Ok(())
    }));

    let _done_token = session.Completed(&TypedEventHandler::<
        SpeechContinuousRecognitionSession,
        SpeechContinuousRecognitionCompletedEventArgs,
    >::new(move |_, args| {
        if let Some(args) = args.as_ref()
            && let Ok(status) = args.Status()
        {
            let _ = done_tx.send(status);
        }
        Ok(())
    }));

    if let Err(err) = session.StartAsync().and_then(|op| op.join()) {
        let _ = recognizer.Close();
        if err.code().0 == SPERR_SPEECH_PRIVACY_POLICY_NOT_ACCEPTED {
            return Ok(WinRtStart::Fallback);
        }
        return Ok(WinRtStart::Fallback);
    }

    loop {
        if cancelled.load(Ordering::SeqCst) || mic_dead.load(Ordering::SeqCst) {
            let _ = session.CancelAsync().and_then(|op| op.join());
            let _ = recognizer.Close();
            return Ok(WinRtStart::Completed);
        }
        match ctrl_rx.recv_timeout(Duration::from_millis(40)) {
            Ok(Ctrl::Finish) => {
                let _ = session.StopAsync().and_then(|op| op.join());
                let _ = recognizer.Close();
                return Ok(WinRtStart::Completed);
            }
            Ok(Ctrl::Cancel) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                let _ = session.CancelAsync().and_then(|op| op.join());
                let _ = recognizer.Close();
                return Ok(WinRtStart::Completed);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if let Ok(status) = done_rx.try_recv() {
            let _ = recognizer.Close();
            if status == SpeechRecognitionResultStatus::MicrophoneUnavailable {
                bail!("Microphone unavailable for Windows Speech.");
            }
            if status == SpeechRecognitionResultStatus::NetworkFailure
                && committed.lock().unwrap().is_empty()
            {
                return Ok(WinRtStart::Fallback);
            }
            return Ok(WinRtStart::Completed);
        }
    }
}

fn spfei(event: SPEVENTENUM) -> u64 {
    (1_u64 << (event.0 as u32))
        | (1_u64 << (SPEI_RESERVED1.0 as u32))
        | (1_u64 << (SPEI_RESERVED2.0 as u32))
}

unsafe fn attach_default_audio(recognizer: &ISpRecognizer) -> Result<()> {
    // Prefer the default SAPI audio input token (which binds SpMMAudioIn to the user's mic),
    // falling back to direct SpMMAudioIn activation if no default token is configured.
    let token_attached = unsafe {
        CoCreateInstance::<_, ISpObjectTokenCategory>(&SpObjectTokenCategory, None, CLSCTX_ALL)
            .and_then(|category| {
                category.SetId(SPCAT_AUDIOIN, false)?;
                let id = category.GetDefaultTokenId()?;
                let token: ISpObjectToken = CoCreateInstance(&SpObjectToken, None, CLSCTX_ALL)?;
                let set = token.SetId(PCWSTR::null(), PCWSTR(id.0), false);
                CoTaskMemFree(Some(id.0.cast()));
                set?;
                recognizer.SetInput(&token, true)
            })
            .is_ok()
    };
    if token_attached {
        return Ok(());
    }
    let audio: ISpAudio = unsafe { CoCreateInstance(&SpMMAudioIn, None, CLSCTX_INPROC_SERVER) }
        .context("Couldn’t open SAPI microphone input.")?;
    unsafe { recognizer.SetInput(&audio, true) }
        .context("Couldn’t attach microphone to offline Windows Speech.")
}

unsafe fn extract_phrase_text(ev: &SPEVENT) -> Option<String> {
    let lparam_type = (ev._bitfield >> 16) & 0xFFFF;
    let raw = ev.lParam.0 as *mut c_void;
    if raw.is_null() {
        return None;
    }
    if lparam_type == SPET_LPARAM_IS_OBJECT.0 {
        let unk = unsafe { IUnknown::from_raw(raw) };
        let Ok(result) = unk.cast::<ISpRecoResult>() else {
            return None;
        };
        let mut pwstr = PWSTR::null();
        if unsafe { result.GetText(SP_GETWHOLEPHRASE, SP_GETWHOLEPHRASE, true, &mut pwstr, None) }
            .is_ok()
            && !pwstr.is_null()
        {
            let text = unsafe { pwstr.to_string() }.ok();
            unsafe { CoTaskMemFree(Some(pwstr.0.cast())) };
            return text;
        }
        return None;
    }
    if lparam_type == SPET_LPARAM_IS_STRING.0 || lparam_type == SPET_LPARAM_IS_POINTER.0 {
        unsafe { CoTaskMemFree(Some(raw)) };
    }
    None
}

unsafe fn release_event_payload(ev: &SPEVENT) {
    let lparam_type = (ev._bitfield >> 16) & 0xFFFF;
    let raw = ev.lParam.0 as *mut c_void;
    if raw.is_null() {
        return;
    }
    if lparam_type == SPET_LPARAM_IS_OBJECT.0 {
        let _ = unsafe { IUnknown::from_raw(raw) };
    } else if lparam_type == SPET_LPARAM_IS_STRING.0 || lparam_type == SPET_LPARAM_IS_POINTER.0 {
        unsafe { CoTaskMemFree(Some(raw)) };
    }
}

/// Offline SAPI 5.4 in-process recognizer (`SpInprocRecognizer` + `SpMMAudioIn`).
/// Never uses `SpSharedRecognizer`, so Windows' legacy speech floating bar never appears.
fn run_sapi_inproc<F>(
    ctrl_rx: &mpsc::Receiver<Ctrl>,
    cancelled: &Arc<AtomicBool>,
    mic_dead: &Arc<AtomicBool>,
    emit: &Arc<F>,
) -> Result<()>
where
    F: Fn(VoiceEvent) + Send + Sync + 'static,
{
    let recognizer: ISpRecognizer =
        unsafe { CoCreateInstance(&SpInprocRecognizer, None, CLSCTX_INPROC_SERVER) }.context(
            "Windows Speech isn’t available. Add a Gemini API key in Settings or enable Windows Speech.",
        )?;
    unsafe { attach_default_audio(&recognizer)? };
    let ctx: ISpRecoContext =
        unsafe { recognizer.CreateRecoContext() }.context("Couldn’t start SAPI context.")?;
    let interest = spfei(SPEI_HYPOTHESIS) | spfei(SPEI_RECOGNITION) | spfei(SPEI_END_SR_STREAM);
    unsafe {
        ctx.SetInterest(interest, interest)
            .context("Couldn’t subscribe to SAPI events.")?;
        ctx.SetNotifyWin32Event()
            .context("Couldn’t configure SAPI notifications.")?;
    }
    let grammar: ISpRecoGrammar =
        unsafe { ctx.CreateGrammar(1) }.context("Couldn’t create SAPI grammar.")?;
    unsafe {
        grammar
            .LoadDictation(PCWSTR::null(), SPLO_STATIC)
            .context("Offline Windows dictation isn’t installed for this language.")?;
        grammar
            .SetDictationState(SPRS_ACTIVE)
            .context("Couldn’t activate SAPI dictation.")?;
        recognizer
            .SetRecoState(SPRST_ACTIVE)
            .context("Couldn’t start SAPI recognizer.")?;
    }

    let mut committed = String::new();
    let mut finishing_since: Option<Instant> = None;

    loop {
        if cancelled.load(Ordering::SeqCst) || mic_dead.load(Ordering::SeqCst) {
            break;
        }
        match ctrl_rx.try_recv() {
            Ok(Ctrl::Finish) => {
                if finishing_since.is_none() {
                    finishing_since = Some(Instant::now());
                    let _ = unsafe { grammar.SetDictationState(SPRS_INACTIVE) };
                }
            }
            Ok(Ctrl::Cancel) | Err(mpsc::TryRecvError::Disconnected) => break,
            Err(mpsc::TryRecvError::Empty) => {}
        }

        let _ = unsafe { ctx.WaitForNotifyEvent(40) };
        let mut events = [SPEVENT::default(); 16];
        let mut fetched = 0_u32;
        if unsafe { ctx.GetEvents(events.len() as u32, events.as_mut_ptr(), &mut fetched) }.is_ok()
        {
            for ev in &events[..fetched as usize] {
                let id = ev._bitfield & 0xFFFF;
                if id == SPEI_HYPOTHESIS.0 {
                    if let Some(piece) = unsafe { extract_phrase_text(ev) }
                        && !cancelled.load(Ordering::SeqCst)
                    {
                        let full = join_parts(&committed, &piece);
                        if !full.is_empty() {
                            emit(VoiceEvent::Transcript {
                                text: full,
                                is_final: false,
                            });
                        }
                    }
                } else if id == SPEI_RECOGNITION.0 {
                    if let Some(piece) = unsafe { extract_phrase_text(ev) }
                        && !cancelled.load(Ordering::SeqCst)
                        && !piece.trim().is_empty()
                    {
                        committed = join_parts(&committed, &piece);
                        emit(VoiceEvent::Transcript {
                            text: committed.clone(),
                            is_final: true,
                        });
                    }
                } else {
                    unsafe { release_event_payload(ev) };
                    if id == SPEI_END_SR_STREAM.0 {
                        finishing_since = Some(Instant::now() - Duration::from_secs(1));
                    }
                }
            }
        }

        if let Some(since) = finishing_since
            && since.elapsed() >= Duration::from_millis(250)
        {
            break;
        }
    }

    let _ = unsafe { grammar.SetDictationState(SPRS_INACTIVE) };
    let _ = unsafe { recognizer.SetRecoState(SPRST_INACTIVE_WITH_PURGE) };
    let _ = unsafe { recognizer.SetInput(None, false) };
    Ok(())
}

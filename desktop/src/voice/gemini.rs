//! Gemini Transcribe Live 1 WebSocket streaming for real-time voice dictation,
//! plus API key validation.

use crate::voice::{Ctrl, VoiceEvent, audio::RATE};
use anyhow::{Result, anyhow, bail};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{future::Future, time::Duration};
use tokio::{
    net::TcpStream,
    sync::mpsc::UnboundedReceiver,
    time::{Instant, sleep_until},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest, http::HeaderValue, protocol::CloseFrame},
};
use ureq::tls::{TlsConfig, TlsProvider};

pub type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

const WS_URL: &str = "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
const LIVE_MODEL: &str = "models/gemini-transcribe-live-1";
const CHECK_URL: &str = "https://generativelanguage.googleapis.com/v1beta/models?pageSize=1";

const MAX_SAMPLES_PER_MESSAGE: usize = 16_000;
const SEND_THRESHOLD: usize = 1_600;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(6);
const FINAL_TIMEOUT_MIN: Duration = Duration::from_secs(10);
const FINAL_TIMEOUT_MAX: Duration = Duration::from_secs(45);
const NO_SPEECH_GRACE: Duration = Duration::from_millis(500);

fn http_agent(timeout: Duration) -> ureq::Agent {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .max_redirects(0)
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .build()
        .into()
}

/// Omits `languageCodes` so Gemini auto-detects the spoken language.
fn setup_message() -> Value {
    json!({
        "setup": {
            "model": LIVE_MODEL,
            "generationConfig": { "responseModalities": ["TEXT"] },
            "inputAudioTranscription": { "mode": "SMART" },
            "realtimeInputConfig": { "automaticActivityDetection": { "disabled": true } },
        }
    })
}

pub(crate) fn sanitize_error(message: &str, key: &str) -> String {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        message.to_owned()
    } else {
        message.replace(trimmed, "[redacted]")
    }
}

fn mentions_api_key(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("api key")
        || lower.contains("api_key")
        || lower.contains("api-key")
        || text.contains("API_KEY_INVALID")
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct LiveMessage {
    pub setup_complete: bool,
    pub error: Option<String>,
    pub interim: Option<String>,
    pub final_text: Option<String>,
    pub activity_end: bool,
    pub turn_complete: bool,
}

/// Gemini Live sends JSON in both text and binary WebSocket frames.
pub(crate) fn json_of(msg: &Message) -> Option<Value> {
    match msg {
        Message::Text(t) => serde_json::from_str(t.as_str()).ok(),
        Message::Binary(b) => serde_json::from_slice(b).ok(),
        _ => None,
    }
}

pub(crate) fn parse_live_message(v: &Value) -> LiveMessage {
    let content = &v["serverContent"];
    let error = v.get("error").map(|err| {
        err["message"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| err.to_string())
    });
    LiveMessage {
        setup_complete: v.get("setupComplete").is_some(),
        error,
        interim: content["interimInputTranscription"]["text"]
            .as_str()
            .map(str::to_owned),
        final_text: content["inputTranscription"]["text"]
            .as_str()
            .map(str::to_owned),
        activity_end: v["voiceActivity"]["type"].as_str() == Some("ACTIVITY_END"),
        turn_complete: content["turnComplete"].as_bool().unwrap_or(false)
            || content["generationComplete"].as_bool().unwrap_or(false),
    }
}

fn close_reason(frame: Option<CloseFrame>, key: &str) -> String {
    match frame {
        Some(f) if mentions_api_key(&f.reason) => "Gemini rejected the API key.".into(),
        Some(f) if !f.reason.is_empty() => format!(
            "Gemini closed the connection: {}",
            sanitize_error(&f.reason, key)
        ),
        _ => "Gemini closed the connection.".into(),
    }
}

fn audio_message(samples: &[i16]) -> Message {
    let mut bytes = Vec::with_capacity(samples.len() * 2);
    for s in samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    let msg = json!({
        "realtimeInput": {
            "audio": {
                "data": STANDARD.encode(bytes),
                "mimeType": "audio/pcm;rate=16000"
            }
        }
    });
    Message::text(msg.to_string())
}

fn final_timeout(sent_samples: usize) -> Duration {
    let audio_secs = sent_samples as u64 / u64::from(RATE);
    let extra = audio_secs.saturating_sub(30) / 8;
    FINAL_TIMEOUT_MIN
        .saturating_add(Duration::from_secs(extra))
        .min(FINAL_TIMEOUT_MAX)
}

async fn connect(key: String) -> Result<Ws> {
    match tokio::time::timeout(CONNECT_TIMEOUT, open(&key)).await {
        Ok(ws) => ws,
        Err(_) => bail!("Gemini took too long to connect."),
    }
}

async fn open(key: &str) -> Result<Ws> {
    let mut req = WS_URL.into_client_request()?;
    req.headers_mut()
        .insert("x-goog-api-key", HeaderValue::from_str(key)?);
    let (mut ws, _) = connect_async(req).await?;
    ws.send(Message::text(setup_message().to_string())).await?;
    while let Some(msg) = ws.next().await {
        let msg = msg?;
        if let Message::Close(frame) = msg {
            bail!(close_reason(frame, key));
        }
        if let Some(v) = json_of(&msg) {
            let parsed = parse_live_message(&v);
            if parsed.setup_complete {
                return Ok(ws);
            }
            if let Some(err) = parsed.error {
                if mentions_api_key(&err) {
                    bail!("Gemini rejected the API key.");
                }
                bail!("Gemini setup failed: {}", sanitize_error(&err, key));
            }
        }
    }
    bail!("Gemini closed the connection during setup.")
}

/// Runs one live Gemini Transcribe session, streaming interim and final transcripts as they arrive.
/// Calls `on_finish` immediately when `Ctrl::Finish` is handled so the microphone is released
/// before waiting for Gemini's final transcript.
pub async fn run_live<F, G>(
    key: String,
    audio: UnboundedReceiver<Vec<i16>>,
    ctrl: UnboundedReceiver<Ctrl>,
    on_finish: G,
    on_event: F,
) -> Result<()>
where
    F: FnMut(VoiceEvent),
    G: FnOnce(),
{
    let key_for_sanitize = key.clone();
    run_live_session(
        connect(key),
        &key_for_sanitize,
        audio,
        ctrl,
        final_timeout,
        on_finish,
        on_event,
    )
    .await
    .map_err(|err| anyhow!(sanitize_error(&format!("{err:#}"), &key_for_sanitize)))
}

pub(crate) async fn run_live_session<F, G>(
    conn: impl Future<Output = Result<Ws>>,
    key: &str,
    mut audio: UnboundedReceiver<Vec<i16>>,
    mut ctrl: UnboundedReceiver<Ctrl>,
    timeout_for: impl Fn(usize) -> Duration,
    on_finish: G,
    mut on_event: F,
) -> Result<()>
where
    F: FnMut(VoiceEvent),
    G: FnOnce(),
{
    let mut on_finish = Some(on_finish);
    let mut finish_requested = false;
    let mut conn = std::pin::pin!(conn);
    let ws = loop {
        tokio::select! {
            ws = &mut conn => break ws?,
            c = ctrl.recv(), if !finish_requested => match c {
                Some(Ctrl::Finish) => {
                    if let Some(release_mic) = on_finish.take() {
                        release_mic();
                    }
                    finish_requested = true;
                }
                _ => return Ok(()),
            },
        }
    };

    let (mut tx, mut rx) = ws.split();
    tx.send(Message::text(
        json!({"realtimeInput": {"activityStart": {}}}).to_string(),
    ))
    .await?;

    let mut pending: Vec<i16> = Vec::with_capacity(MAX_SAMPLES_PER_MESSAGE);
    let mut sent_samples: usize = 0;
    let mut finished = false;
    let mut deadline = Instant::now() + Duration::from_secs(3600);
    let mut latest_final = String::new();
    let mut heard_words = false;
    let mut no_speech = false;
    let mut final_after_end = false;

    macro_rules! flush {
        () => {
            for chunk in pending.chunks(MAX_SAMPLES_PER_MESSAGE) {
                tx.send(audio_message(chunk)).await?;
                sent_samples += chunk.len();
            }
            pending.clear();
        };
    }
    macro_rules! finish {
        () => {
            if let Some(release_mic) = on_finish.take() {
                release_mic();
            }
            while let Ok(chunk) = audio.try_recv() {
                pending.extend(chunk);
            }
            flush!();
            tx.send(Message::text(
                json!({"realtimeInput": {"activityEnd": {}}}).to_string(),
            ))
            .await?;
            finished = true;
            deadline = Instant::now() + timeout_for(sent_samples);
        };
    }

    if finish_requested {
        finish!();
    }

    loop {
        tokio::select! {
            chunk = audio.recv(), if !finished => match chunk {
                Some(chunk) => {
                    pending.extend(chunk);
                    while let Ok(more) = audio.try_recv() {
                        pending.extend(more);
                    }
                    if pending.len() >= SEND_THRESHOLD {
                        flush!();
                    }
                }
                None => {
                    // Audio sender dropped unexpectedly before Finish (e.g. mic disconnected).
                    let _ = tx.close().await;
                    bail!("Microphone disconnected.");
                }
            },
            c = ctrl.recv() => match c {
                Some(Ctrl::Finish) if !finished => { finish!(); }
                Some(Ctrl::Finish) => {}
                _ => {
                    let _ = tx.close().await;
                    return Ok(());
                }
            },
            msg = rx.next() => match msg {
                Some(Ok(Message::Close(frame))) => bail!(close_reason(frame, key)),
                Some(Ok(msg)) => {
                    let Some(v) = json_of(&msg) else { continue };
                    let parsed = parse_live_message(&v);
                    if let Some(err) = parsed.error {
                        if mentions_api_key(&err) {
                            bail!("Gemini rejected the API key.");
                        }
                        bail!("Gemini error: {}", sanitize_error(&err, key));
                    }
                    if let Some(text) = parsed.interim {
                        heard_words = true;
                        let cleaned = text.trim();
                        if !cleaned.is_empty() {
                            on_event(VoiceEvent::Transcript {
                                text: cleaned.to_owned(),
                                is_final: false,
                            });
                        }
                    }
                    if finished && !heard_words && parsed.activity_end {
                        no_speech = true;
                        deadline = deadline.min(Instant::now() + NO_SPEECH_GRACE);
                    }
                    if let Some(text) = parsed.final_text {
                        heard_words = true;
                        latest_final = text.trim().to_owned();
                        if !latest_final.is_empty() {
                            on_event(VoiceEvent::Transcript {
                                text: latest_final.clone(),
                                is_final: true,
                            });
                        }
                        if finished {
                            final_after_end = true;
                            deadline = deadline.max(Instant::now() + timeout_for(0));
                        }
                    }
                    if parsed.turn_complete && finished {
                        break;
                    }
                }
                Some(Err(e)) => return Err(anyhow!(sanitize_error(&e.to_string(), key))),
                None => {
                    if finished && (!latest_final.is_empty() || !heard_words) {
                        break;
                    }
                    bail!("Gemini closed the connection.");
                }
            },
            _ = sleep_until(deadline), if finished => {
                let _ = tx.close().await;
                if no_speech && !heard_words {
                    return Ok(());
                }
                if final_after_end && !latest_final.is_empty() {
                    return Ok(());
                }
                bail!("Gemini took too long to finish transcribing.");
            }
        }
    }
    let _ = tx.close().await;
    Ok(())
}

/// Validates a Gemini API key without consuming generation tokens.
pub fn check_key(key: &str) -> Result<()> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        bail!("Paste your Gemini API key.");
    }
    if crate::smoke_test() {
        if trimmed == "bad-key" {
            bail!("Gemini rejected the API key.");
        }
        return Ok(());
    }
    let agent = http_agent(Duration::from_secs(8));
    let mut resp = agent
        .get(CHECK_URL)
        .header("x-goog-api-key", trimmed)
        .call()
        .map_err(|e| map_ureq_error(e, trimmed))?;
    let status = resp.status().as_u16();
    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| map_ureq_error(e, trimmed))?;
    if status >= 400 {
        return Err(parse_http_error(status, &body, trimmed));
    }
    if (300..400).contains(&status) {
        bail!("Unexpected redirect while verifying Gemini API key.");
    }
    Ok(())
}

fn map_ureq_error(e: ureq::Error, key: &str) -> anyhow::Error {
    match e {
        ureq::Error::Timeout(_) => anyhow!("Gemini took too long to respond."),
        other => anyhow!(
            "Couldn’t reach Gemini: {}",
            sanitize_error(&other.to_string(), key)
        ),
    }
}

fn parse_http_error(status: u16, body: &str, key: &str) -> anyhow::Error {
    let raw_message = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(str::to_owned))
        .unwrap_or_else(|| body.chars().take(200).collect());
    let message = sanitize_error(&raw_message, key);
    if matches!(status, 400 | 401 | 403) && (mentions_api_key(&message) || mentions_api_key(body)) {
        return anyhow!("Gemini rejected the API key.");
    }
    if status == 429 {
        return anyhow!("Gemini rate limited the request: {message}");
    }
    if status >= 500 {
        return anyhow!("Gemini service error ({status}): {message}");
    }
    anyhow!("Gemini error ({status}): {message}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    #[test]
    fn setup_message_uses_smart_mode_without_hardcoded_language() {
        let setup = setup_message();
        let cfg = &setup["setup"]["inputAudioTranscription"];
        assert_eq!(cfg["mode"], "SMART");
        assert!(cfg.get("languageCodes").is_none());
    }

    #[test]
    fn error_sanitization_redacts_api_key_and_detects_key_errors_case_insensitively() {
        let secret = "AIzaSy-secret-token-123";
        let scrubbed = sanitize_error("Bad request for key AIzaSy-secret-token-123", secret);
        assert!(!scrubbed.contains(secret));
        assert!(scrubbed.contains("[redacted]"));

        let close = CloseFrame {
            code: tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode::Policy,
            reason: "invalid api key AIzaSy-secret-token-123".into(),
        };
        assert_eq!(
            close_reason(Some(close), secret),
            "Gemini rejected the API key."
        );

        let generic_close = CloseFrame {
            code: tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode::Abnormal,
            reason: "rejected AIzaSy-secret-token-123".into(),
        };
        let reason = close_reason(Some(generic_close), secret);
        assert!(!reason.contains(secret));
        assert!(reason.contains("[redacted]"));
    }

    #[test]
    fn live_message_parser_handles_setup_interim_final_and_errors() {
        assert_eq!(
            parse_live_message(&json!({"setupComplete": {}})),
            LiveMessage {
                setup_complete: true,
                ..Default::default()
            }
        );
        assert_eq!(
            parse_live_message(&json!({
                "serverContent": {
                    "interimInputTranscription": { "text": "Check " }
                }
            })),
            LiveMessage {
                interim: Some("Check ".into()),
                ..Default::default()
            }
        );
        assert_eq!(
            parse_live_message(&json!({
                "serverContent": {
                    "inputTranscription": { "text": "Check build." },
                    "turnComplete": true
                }
            })),
            LiveMessage {
                final_text: Some("Check build.".into()),
                turn_complete: true,
                ..Default::default()
            }
        );
        assert_eq!(
            parse_live_message(&json!({
                "voiceActivity": { "type": "ACTIVITY_END" }
            })),
            LiveMessage {
                activity_end: true,
                ..Default::default()
            }
        );
        assert_eq!(
            parse_live_message(&json!({
                "error": { "code": 400, "message": "API key invalid" }
            })),
            LiveMessage {
                error: Some("API key invalid".into()),
                ..Default::default()
            }
        );
        // Binary JSON frames decode identically to text frames.
        let bin = Message::Binary(br#"{"setupComplete":{}}"#.to_vec().into());
        assert!(parse_live_message(&json_of(&bin).unwrap()).setup_complete);
    }

    async fn mock_live_ws(streaming_frames: Vec<Value>, finish_frames: Vec<Value>) -> Result<Ws> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        tokio::spawn(async move {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
                return;
            };
            let mut streamed = false;
            while let Some(Ok(msg)) = ws.next().await {
                if let Message::Text(t) = msg {
                    if t.contains("audio") && !streamed {
                        streamed = true;
                        for frame in &streaming_frames {
                            let _ = ws.send(Message::Binary(frame.to_string().into())).await;
                        }
                    }
                    if t.contains("activityEnd") {
                        for frame in &finish_frames {
                            let _ = ws.send(Message::Binary(frame.to_string().into())).await;
                        }
                        break;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        });
        let (ws, _) = connect_async(format!("ws://{addr}")).await?;
        Ok(ws)
    }

    #[tokio::test]
    async fn live_ws_streams_interim_then_final_and_releases_mic_on_finish() {
        let (audio_tx, audio_rx) = tokio::sync::mpsc::unbounded_channel();
        let (ctrl_tx, ctrl_rx) = tokio::sync::mpsc::unbounded_channel();
        let _ = audio_tx.send(vec![200_i16; 1600]);
        let streaming = vec![json!({
            "serverContent": {
                "interimInputTranscription": { "text": "Check " }
            }
        })];
        let finishing = vec![json!({
            "serverContent": {
                "inputTranscription": { "text": "Check build." },
                "turnComplete": true
            }
        })];
        let mic_released = Arc::new(AtomicBool::new(false));
        let mic_released_cb = mic_released.clone();
        let mut events = Vec::new();
        let ctrl_send = ctrl_tx.clone();
        run_live_session(
            mock_live_ws(streaming, finishing),
            "test-key",
            audio_rx,
            ctrl_rx,
            |_| Duration::from_secs(2),
            move || {
                mic_released_cb.store(true, Ordering::SeqCst);
            },
            |ev| {
                if matches!(
                    &ev,
                    VoiceEvent::Transcript {
                        is_final: false,
                        ..
                    }
                ) {
                    let _ = ctrl_send.send(Ctrl::Finish);
                }
                events.push(ev);
            },
        )
        .await
        .unwrap();
        assert!(mic_released.load(Ordering::SeqCst));
        assert_eq!(
            events,
            vec![
                VoiceEvent::Transcript {
                    text: "Check".into(),
                    is_final: false,
                },
                VoiceEvent::Transcript {
                    text: "Check build.".into(),
                    is_final: true,
                },
            ]
        );
    }

    #[tokio::test]
    async fn live_ws_cancel_exits_without_waiting() {
        let (_audio_tx, audio_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<i16>>();
        let (ctrl_tx, ctrl_rx) = tokio::sync::mpsc::unbounded_channel();
        let _ = ctrl_tx.send(Ctrl::Cancel);
        let mut events = Vec::new();
        run_live_session(
            mock_live_ws(Vec::new(), Vec::new()),
            "test-key",
            audio_rx,
            ctrl_rx,
            |_| Duration::from_secs(2),
            || {},
            |ev| events.push(ev),
        )
        .await
        .unwrap();
        assert!(events.is_empty());
    }

    #[tokio::test]
    async fn live_ws_fails_when_audio_channel_drops_unexpectedly() {
        let (audio_tx, audio_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<i16>>();
        let (_ctrl_tx, ctrl_rx) = tokio::sync::mpsc::unbounded_channel();
        drop(audio_tx);
        let err = run_live_session(
            mock_live_ws(Vec::new(), Vec::new()),
            "test-key",
            audio_rx,
            ctrl_rx,
            |_| Duration::from_secs(2),
            || {},
            |_| {},
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("Microphone disconnected"));
    }
}

//! Gemini Transcribe Live 1 WebSocket streaming for real-time voice dictation,
//! plus Gemini Transcribe 1 batch WAV transcription and API key verification.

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
const BATCH_URL: &str =
    "https://generativelanguage.googleapis.com/v1beta/models/gemini-transcribe-1:generateContent";
const UPLOAD_URL: &str =
    "https://generativelanguage.googleapis.com/upload/v1beta/files?uploadType=media";
const FILES_BASE: &str = "https://generativelanguage.googleapis.com/v1beta/";
const CHECK_URL: &str = "https://generativelanguage.googleapis.com/v1beta/models?pageSize=1";

/// Above ~46 s of 16 kHz mono WAV, upload raw bytes via the Files API.
const INLINE_WAV_MAX: usize = 1_500_000;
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
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .build()
        .into()
}

fn transcription_config() -> Value {
    json!({
        "languageCodes": ["en-US"],
        "mode": "SMART",
    })
}

fn setup_message() -> Value {
    json!({
        "setup": {
            "model": LIVE_MODEL,
            "generationConfig": { "responseModalities": ["TEXT"] },
            "inputAudioTranscription": transcription_config(),
            "realtimeInputConfig": { "automaticActivityDetection": { "disabled": true } },
        }
    })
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

fn close_reason(frame: Option<CloseFrame>) -> String {
    match frame {
        Some(f) if f.reason.contains("API key") => "Gemini rejected the API key.".into(),
        Some(f) if !f.reason.is_empty() => format!("Gemini closed the connection: {}", f.reason),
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

#[allow(dead_code)]
fn batch_timeout(wav_bytes: usize) -> Duration {
    let audio_secs = wav_bytes.saturating_sub(44) as u64 / (u64::from(RATE) * 2);
    Duration::from_secs(20 + audio_secs / 3).min(Duration::from_secs(180))
}

async fn connect(key: String) -> Result<Ws> {
    match tokio::time::timeout(CONNECT_TIMEOUT, open(key)).await {
        Ok(ws) => ws,
        Err(_) => bail!("Gemini took too long to connect."),
    }
}

async fn open(key: String) -> Result<Ws> {
    let mut req = WS_URL.into_client_request()?;
    req.headers_mut()
        .insert("x-goog-api-key", HeaderValue::from_str(&key)?);
    let (mut ws, _) = connect_async(req).await?;
    ws.send(Message::text(setup_message().to_string())).await?;
    while let Some(msg) = ws.next().await {
        let msg = msg?;
        if let Message::Close(frame) = msg {
            bail!(close_reason(frame));
        }
        if let Some(v) = json_of(&msg) {
            let parsed = parse_live_message(&v);
            if parsed.setup_complete {
                return Ok(ws);
            }
            if let Some(err) = parsed.error {
                bail!("Gemini setup failed: {err}");
            }
        }
    }
    bail!("Gemini closed the connection during setup.")
}

/// Runs one live Gemini Transcribe session, streaming interim and final transcripts as they arrive.
pub async fn run_live<F>(
    key: String,
    audio: UnboundedReceiver<Vec<i16>>,
    ctrl: UnboundedReceiver<Ctrl>,
    on_event: F,
) -> Result<()>
where
    F: FnMut(VoiceEvent),
{
    run_live_session(connect(key), audio, ctrl, final_timeout, on_event).await
}

pub(crate) async fn run_live_session<F>(
    conn: impl Future<Output = Result<Ws>>,
    mut audio: UnboundedReceiver<Vec<i16>>,
    mut ctrl: UnboundedReceiver<Ctrl>,
    timeout_for: impl Fn(usize) -> Duration,
    mut on_event: F,
) -> Result<()>
where
    F: FnMut(VoiceEvent),
{
    let mut finish_requested = false;
    let mut conn = std::pin::pin!(conn);
    let ws = loop {
        tokio::select! {
            ws = &mut conn => break ws?,
            c = ctrl.recv(), if !finish_requested => match c {
                Some(Ctrl::Finish) => finish_requested = true,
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
    let mut audio_open = true;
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
            chunk = audio.recv(), if audio_open && !finished => match chunk {
                Some(chunk) => {
                    pending.extend(chunk);
                    while let Ok(more) = audio.try_recv() {
                        pending.extend(more);
                    }
                    if pending.len() >= SEND_THRESHOLD {
                        flush!();
                    }
                }
                None => audio_open = false,
            },
            c = ctrl.recv(), if !finished => match c {
                Some(Ctrl::Finish) => { finish!(); }
                _ => {
                    let _ = tx.close().await;
                    return Ok(());
                }
            },
            msg = rx.next() => match msg {
                Some(Ok(Message::Close(frame))) => bail!(close_reason(frame)),
                Some(Ok(msg)) => {
                    let Some(v) = json_of(&msg) else { continue };
                    let parsed = parse_live_message(&v);
                    if let Some(err) = parsed.error {
                        bail!("Gemini error: {err}");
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
                Some(Err(e)) => return Err(anyhow!(e)),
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
        .map_err(map_ureq_error)?;
    let status = resp.status().as_u16();
    let body = resp.body_mut().read_to_string().map_err(map_ureq_error)?;
    if status >= 400 {
        return Err(parse_http_error(status, &body));
    }
    Ok(())
}

/// Transcribes a complete WAV recording via Gemini Transcribe 1 (`generateContent`).
/// Uses inline data up to ~1.5 MB and falls back to the Files API for longer recordings.
#[allow(dead_code)]
pub async fn transcribe_wav(key: String, wav: Vec<u8>) -> Result<String> {
    tokio::task::spawn_blocking(move || transcribe_wav_blocking(&key, &wav))
        .await
        .map_err(|e| anyhow!("Batch transcription task failed: {e}"))?
}

#[allow(dead_code)]
fn transcribe_wav_blocking(key: &str, wav: &[u8]) -> Result<String> {
    if wav.len() <= 44 {
        return Ok(String::new());
    }
    let agent = http_agent(batch_timeout(wav.len()));
    if wav.len() <= INLINE_WAV_MAX {
        let part = json!({
            "inlineData": {
                "mimeType": "audio/wav",
                "data": STANDARD.encode(wav),
            }
        });
        return generate_content(&agent, key, part);
    }

    let uploaded = upload_wav(&agent, key, wav)?;
    struct FileCleanup {
        key: String,
        name: String,
    }
    impl Drop for FileCleanup {
        fn drop(&mut self) {
            let key = std::mem::take(&mut self.key);
            let name = std::mem::take(&mut self.name);
            std::thread::spawn(move || delete_uploaded_file(&key, &name));
        }
    }
    let _cleanup = FileCleanup {
        key: key.to_owned(),
        name: uploaded.name.clone(),
    };
    wait_until_active(&agent, key, &uploaded.name, uploaded.state.as_deref())?;
    let part = json!({
        "fileData": {
            "mimeType": "audio/wav",
            "fileUri": uploaded.uri,
        }
    });
    generate_content(&agent, key, part)
}

#[allow(dead_code)]
struct UploadedFile {
    name: String,
    uri: String,
    state: Option<String>,
}

#[allow(dead_code)]
fn upload_wav(agent: &ureq::Agent, key: &str, wav: &[u8]) -> Result<UploadedFile> {
    let mut resp = agent
        .post(UPLOAD_URL)
        .header("x-goog-api-key", key)
        .header("Content-Type", "audio/wav")
        .header("X-Goog-Upload-Protocol", "raw")
        .send(wav)
        .map_err(map_ureq_error)?;
    let status = resp.status().as_u16();
    let body = resp.body_mut().read_to_string().map_err(map_ureq_error)?;
    if status >= 400 {
        return Err(parse_http_error(status, &body));
    }
    let v: Value =
        serde_json::from_str(&body).map_err(|e| anyhow!("Invalid Gemini upload response: {e}"))?;
    let file = &v["file"];
    let name = file["name"]
        .as_str()
        .filter(|n| n.starts_with("files/"))
        .ok_or_else(|| anyhow!("Gemini upload returned no file name."))?
        .to_owned();
    let uri = file["uri"]
        .as_str()
        .ok_or_else(|| anyhow!("Gemini upload returned no file URI."))?
        .to_owned();
    let state = file["state"].as_str().map(str::to_owned);
    Ok(UploadedFile { name, uri, state })
}

#[allow(dead_code)]
fn wait_until_active(
    agent: &ureq::Agent,
    key: &str,
    name: &str,
    initial_state: Option<&str>,
) -> Result<()> {
    let mut state = initial_state.unwrap_or("ACTIVE").to_owned();
    for _ in 0..30 {
        match state.as_str() {
            "ACTIVE" => return Ok(()),
            "FAILED" => bail!("Gemini couldn’t process the uploaded audio."),
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(500));
        let mut resp = agent
            .get(&format!("{FILES_BASE}{name}"))
            .header("x-goog-api-key", key)
            .call()
            .map_err(map_ureq_error)?;
        let status = resp.status().as_u16();
        let body = resp.body_mut().read_to_string().map_err(map_ureq_error)?;
        if status >= 400 {
            return Err(parse_http_error(status, &body));
        }
        let v: Value =
            serde_json::from_str(&body).map_err(|e| anyhow!("Invalid Gemini file status: {e}"))?;
        state = v["state"].as_str().unwrap_or("ACTIVE").to_owned();
    }
    bail!("Gemini took too long to process the audio.")
}

#[allow(dead_code)]
fn delete_uploaded_file(key: &str, name: &str) {
    if !name.starts_with("files/") {
        return;
    }
    let agent = http_agent(Duration::from_secs(5));
    let _ = agent
        .delete(&format!("{FILES_BASE}{name}"))
        .header("x-goog-api-key", key)
        .call();
}

#[allow(dead_code)]
fn generate_content(agent: &ureq::Agent, key: &str, audio_part: Value) -> Result<String> {
    let payload = json!({
        "contents": [{
            "role": "user",
            "parts": [audio_part],
        }],
        "generationConfig": {
            "audioTranscriptionConfig": transcription_config(),
        }
    });
    let mut resp = agent
        .post(BATCH_URL)
        .header("x-goog-api-key", key)
        .header("Content-Type", "application/json")
        .send_json(&payload)
        .map_err(map_ureq_error)?;
    let status = resp.status().as_u16();
    let body = resp.body_mut().read_to_string().map_err(map_ureq_error)?;
    parse_batch_response(status, &body)
}

fn map_ureq_error(e: ureq::Error) -> anyhow::Error {
    match e {
        ureq::Error::Timeout(_) => anyhow!("Gemini took too long to respond."),
        other => anyhow!("Couldn’t reach Gemini: {other}"),
    }
}

fn parse_http_error(status: u16, body: &str) -> anyhow::Error {
    let message = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(str::to_owned))
        .unwrap_or_else(|| body.chars().take(200).collect());
    let lower = message.to_lowercase();
    if matches!(status, 400 | 401 | 403)
        && (lower.contains("api key")
            || lower.contains("api_key")
            || body.contains("API_KEY_INVALID"))
    {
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

#[allow(dead_code)]
fn parse_batch_response(status: u16, body: &str) -> Result<String> {
    if status >= 400 {
        return Err(parse_http_error(status, body));
    }
    let v: Value =
        serde_json::from_str(body).map_err(|e| anyhow!("Invalid Gemini response: {e}"))?;
    let Some(candidate) = v["candidates"].as_array().and_then(|c| c.first()) else {
        if let Some(reason) = v["promptFeedback"]["blockReason"].as_str() {
            bail!("Gemini blocked the audio: {reason}");
        }
        bail!("Gemini returned no transcript.");
    };
    let Some(parts) = candidate["content"]["parts"].as_array() else {
        if candidate["finishReason"].as_str() == Some("STOP") {
            return Ok(String::new());
        }
        bail!("Gemini returned no transcript.");
    };
    let mut text = String::new();
    for part in parts {
        if let Some(t) = part["text"].as_str() {
            text.push_str(t);
        }
    }
    Ok(text.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn batch_response_parser_handles_text_silence_and_errors() {
        let ok = r#"{"candidates":[{"content":{"parts":[{"text":"Hello "},{"text":"world."}]},"finishReason":"STOP"}]}"#;
        assert_eq!(parse_batch_response(200, ok).unwrap(), "Hello world.");

        let silent = r#"{"candidates":[{"finishReason":"STOP"}]}"#;
        assert_eq!(parse_batch_response(200, silent).unwrap(), "");

        let bad_key = r#"{"error":{"code":400,"message":"API key not valid."}}"#;
        let err = parse_batch_response(400, bad_key).unwrap_err().to_string();
        assert!(err.contains("API key"), "got: {err}");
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
    async fn live_ws_streams_interim_then_final_transcripts() {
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
                "inputTranscription": { "text": "Check build" },
                "turnComplete": true
            }
        })];
        let mut events = Vec::new();
        let ctrl_send = ctrl_tx.clone();
        run_live_session(
            mock_live_ws(streaming, finishing),
            audio_rx,
            ctrl_rx,
            |_| Duration::from_secs(2),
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
        assert_eq!(
            events,
            vec![
                VoiceEvent::Transcript {
                    text: "Check".into(),
                    is_final: false,
                },
                VoiceEvent::Transcript {
                    text: "Check build".into(),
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
            audio_rx,
            ctrl_rx,
            |_| Duration::from_secs(2),
            |ev| events.push(ev),
        )
        .await
        .unwrap();
        assert!(events.is_empty());
    }
}

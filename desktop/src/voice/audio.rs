//! Lazy-spawned microphone capture and 16 kHz mono i16 resampler.
//! Starts only for an active voice session and exits immediately when stopped so idle RAM
//! and audio hardware stay untouched.

use anyhow::{Result, anyhow, bail};
use cpal::{
    ErrorKind, Sample, SampleFormat,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};
use tokio::sync::mpsc::UnboundedSender;

pub const RATE: u32 = 16_000;
const WATCH: Duration = Duration::from_millis(100);
const MAX_REOPENS: u32 = 2;

type Died = Arc<Mutex<Option<String>>>;

pub struct AudioCapture {
    stop: Option<mpsc::Sender<()>>,
    level: Arc<AtomicU32>,
}

impl AudioCapture {
    /// Opens the default microphone on a dedicated thread. Pass `pcm = None` to measure
    /// live level bars only (used alongside Windows WinRT/SAPI shared WASAPI capture).
    pub fn start(
        pcm: Option<UnboundedSender<Vec<i16>>>,
        on_error: impl FnOnce(String) + Send + 'static,
    ) -> Result<Self> {
        let (stop_tx, stop_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<()>>(1);
        let level = Arc::new(AtomicU32::new(0));
        let level_thread = level.clone();
        thread::Builder::new()
            .name("screenask-audio".into())
            .spawn(move || run(stop_rx, ready_tx, pcm, level_thread, on_error))
            .map_err(|e| anyhow!("Couldn’t start microphone thread: {e}"))?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                stop: Some(stop_tx),
                level,
            }),
            Ok(Err(err)) => Err(err),
            Err(_) => bail!("Microphone stopped before starting."),
        }
    }

    /// RMS of the latest ~33 ms of input, 0.0 to 1.0.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }
}

impl Drop for AudioCapture {
    fn drop(&mut self) {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
    }
}

fn run(
    stop_rx: mpsc::Receiver<()>,
    ready_tx: mpsc::SyncSender<Result<()>>,
    pcm: Option<UnboundedSender<Vec<i16>>>,
    level: Arc<AtomicU32>,
    on_error: impl FnOnce(String),
) {
    let mut stream = match open(pcm.clone(), level.clone()) {
        Ok(opened) => {
            let _ = ready_tx.send(Ok(()));
            Some(opened)
        }
        Err(err) => {
            let _ = ready_tx.send(Err(err));
            return;
        }
    };
    let mut reopens = 0;
    loop {
        match stop_rx.recv_timeout(WATCH) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let died = stream
                    .as_ref()
                    .and_then(|(_, died)| died.lock().unwrap().clone());
                if let Some(cause) = died {
                    stream = None;
                    level.store(0, Ordering::Relaxed);
                    if reopens < MAX_REOPENS {
                        reopens += 1;
                        if let Ok(opened) = open(pcm.clone(), level.clone()) {
                            stream = Some(opened);
                            continue;
                        }
                    }
                    on_error(format!("Microphone disconnected ({cause})."));
                    break;
                }
            }
        }
    }
    drop(stream);
    level.store(0, Ordering::Relaxed);
}

fn open(
    pcm: Option<UnboundedSender<Vec<i16>>>,
    level: Arc<AtomicU32>,
) -> Result<(cpal::Stream, Died)> {
    let host = cpal::default_host();
    let default = host
        .default_input_device()
        .ok_or_else(|| anyhow!("No microphone found."))?;
    // On Windows, opening the default input device by its concrete id avoids virtual-device
    // RPC_E_CHANGED_MODE activation errors in WASAPI.
    match default.id().ok().and_then(|id| host.device_by_id(&id)) {
        Some(device) => open_device(&device, pcm.clone(), level.clone())
            .or_else(|first| open_device(&default, pcm, level).map_err(|_| first)),
        None => open_device(&default, pcm, level),
    }
}

fn open_device(
    device: &cpal::Device,
    pcm: Option<UnboundedSender<Vec<i16>>>,
    level: Arc<AtomicU32>,
) -> Result<(cpal::Stream, Died)> {
    let config = device.default_input_config()?;
    let died: Died = Arc::new(Mutex::new(None));
    let died_cb = died.clone();
    let err = move |e: cpal::Error| {
        if matches!(
            e.kind(),
            ErrorKind::Xrun | ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied
        ) {
            return;
        }
        died_cb.lock().unwrap().get_or_insert_with(|| e.to_string());
    };
    let mut proc = Processor::new(
        f64::from(config.sample_rate()),
        config.channels() as usize,
        pcm,
        level,
    );
    let stream = match config.sample_format() {
        SampleFormat::F32 => device.build_input_stream(
            config.into(),
            move |d: &[f32], _: &_| proc.push(d.iter().copied()),
            err,
            None,
        )?,
        SampleFormat::I16 => device.build_input_stream(
            config.into(),
            move |d: &[i16], _: &_| proc.push(d.iter().map(|&s| s.to_sample::<f32>())),
            err,
            None,
        )?,
        SampleFormat::I32 => device.build_input_stream(
            config.into(),
            move |d: &[i32], _: &_| proc.push(d.iter().map(|&s| s.to_sample::<f32>())),
            err,
            None,
        )?,
        SampleFormat::U16 => device.build_input_stream(
            config.into(),
            move |d: &[u16], _: &_| proc.push(d.iter().map(|&s| s.to_sample::<f32>())),
            err,
            None,
        )?,
        other => bail!("Unsupported microphone format {other}."),
    };
    stream.play()?;
    Ok((stream, died))
}

/// Downmixes multi-channel input, applies a 2-pole low-pass filter, linearly resamples to
/// 16 kHz mono i16, updates 30 Hz RMS level, and forwards PCM chunks when requested.
struct Processor {
    channels: usize,
    frame_sum: f32,
    frame_n: usize,
    step: f64,
    pos: f64,
    last: f32,
    alpha: f32,
    lp1: f32,
    lp2: f32,
    out: Vec<i16>,
    pcm: Option<UnboundedSender<Vec<i16>>>,
    level: Arc<AtomicU32>,
    energy: f64,
    energy_n: usize,
}

impl Processor {
    fn new(
        rate: f64,
        channels: usize,
        pcm: Option<UnboundedSender<Vec<i16>>>,
        level: Arc<AtomicU32>,
    ) -> Self {
        let cutoff = 7_000.0_f64.min(rate * 0.45);
        Self {
            channels: channels.max(1),
            frame_sum: 0.0,
            frame_n: 0,
            step: rate / f64::from(RATE),
            pos: 0.0,
            last: 0.0,
            alpha: (1.0 - (-2.0 * std::f64::consts::PI * cutoff / rate).exp()) as f32,
            lp1: 0.0,
            lp2: 0.0,
            out: Vec::with_capacity(2048),
            pcm,
            level,
            energy: 0.0,
            energy_n: 0,
        }
    }

    fn push(&mut self, data: impl Iterator<Item = f32>) {
        for s in data {
            self.frame_sum += s;
            self.frame_n += 1;
            if self.frame_n == self.channels {
                let mono = self.frame_sum / self.channels as f32;
                self.frame_sum = 0.0;
                self.frame_n = 0;
                self.resample(mono);
            }
        }
        if self.out.is_empty() {
            return;
        }
        for &s in &self.out {
            let v = f64::from(s) / 32768.0;
            self.energy += v * v;
        }
        self.energy_n += self.out.len();
        if self.energy_n >= RATE as usize / 30 {
            let rms = (self.energy / self.energy_n as f64).sqrt() as f32;
            self.level.store(rms.to_bits(), Ordering::Relaxed);
            self.energy = 0.0;
            self.energy_n = 0;
        }
        if let Some(tx) = &self.pcm {
            let _ = tx.send(std::mem::replace(&mut self.out, Vec::with_capacity(2048)));
        } else {
            self.out.clear();
        }
    }

    fn resample(&mut self, x: f32) {
        let y = if self.step > 1.0 {
            self.lp1 += self.alpha * (x - self.lp1);
            self.lp2 += self.alpha * (self.lp1 - self.lp2);
            self.lp2
        } else {
            x
        };
        while self.pos < 1.0 {
            let v = self.last + (y - self.last) * self.pos as f32;
            self.out.push((v.clamp(-1.0, 1.0) * 32767.0) as i16);
            self.pos += self.step;
        }
        self.pos -= 1.0;
        self.last = y;
    }
}

/// Encodes 16 kHz mono i16 PCM samples as a standard 44-byte header WAV file.
#[allow(dead_code)]
pub fn encode_wav(samples: &[i16]) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes()); // PCM chunk size
    out.extend_from_slice(&1_u16.to_le_bytes()); // PCM format
    out.extend_from_slice(&1_u16.to_le_bytes()); // mono
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes()); // byte rate
    out.extend_from_slice(&2_u16.to_le_bytes()); // block align
    out.extend_from_slice(&16_u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_downmixes_and_computes_rms() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let level = Arc::new(AtomicU32::new(0));
        let mut proc = Processor::new(48_000.0, 2, Some(tx), level.clone());
        // 48 kHz stereo constant 0.5 -> 16 kHz mono ~1600 samples (~100 ms)
        let input = vec![0.5_f32; 4_800 * 2];
        proc.push(input.into_iter());
        let out = rx.try_recv().unwrap();
        assert!((1590..=1610).contains(&out.len()), "got {}", out.len());
        let rms = f32::from_bits(level.load(Ordering::Relaxed));
        assert!(rms > 0.35 && rms < 0.65, "rms={rms}");
    }

    #[test]
    fn wav_header_matches_pcm_length() {
        let wav = encode_wav(&[100, -200, 300]);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + 6);
    }
}

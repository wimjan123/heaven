//! Stereo 48 kHz in-memory PCM playback for Regie, with variable speed and instant seek.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use heaven_game::sound::RATE;

struct SharedAudio {
    /// Stereo `[left, right]` f32 frames at `RATE` Hz.
    samples: Mutex<Arc<Vec<[f32; 2]>>>,
    /// Current playback frame position as f64 bits (in source frames at `RATE` Hz).
    cursor_bits: AtomicU64,
    /// Playback speed multiplier as f32 bits (`0.25..=2.0`).
    rate_bits: AtomicU32,
    playing: AtomicBool,
    muted: AtomicBool,
}

impl SharedAudio {
    fn cursor(&self) -> f64 {
        f64::from_bits(self.cursor_bits.load(Ordering::Relaxed))
    }

    fn set_cursor(&self, frame: f64) {
        self.cursor_bits.store(frame.max(0.0).to_bits(), Ordering::Relaxed);
    }
}

pub struct AudioPlayer {
    shared: Arc<SharedAudio>,
    _stream: Option<cpal::Stream>,
    available: bool,
    error: Option<String>,
}

impl AudioPlayer {
    pub fn open() -> Self {
        let shared = Arc::new(SharedAudio {
            samples: Mutex::new(Arc::new(Vec::new())),
            cursor_bits: AtomicU64::new(0.0_f64.to_bits()),
            rate_bits: AtomicU32::new(1.0_f32.to_bits()),
            playing: AtomicBool::new(false),
            muted: AtomicBool::new(false),
        });
        match start_stream(shared.clone()) {
            Ok(stream) => Self { shared, _stream: Some(stream), available: true, error: None },
            Err(why) => Self { shared, _stream: None, available: false, error: Some(why) },
        }
    }

    pub fn silent() -> Self {
        Self {
            shared: Arc::new(SharedAudio {
                samples: Mutex::new(Arc::new(Vec::new())),
                cursor_bits: AtomicU64::new(0.0_f64.to_bits()),
                rate_bits: AtomicU32::new(1.0_f32.to_bits()),
                playing: AtomicBool::new(false),
                muted: AtomicBool::new(false),
            }),
            _stream: None,
            available: false,
            error: Some("Geluid uitgeschakeld".into()),
        }
    }

    pub fn is_available(&self) -> bool {
        self.available
    }

    pub fn device_error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn set_track(&self, samples: Arc<Vec<[f32; 2]>>) {
        self.shared.playing.store(false, Ordering::Relaxed);
        self.shared.set_cursor(0.0);
        if let Ok(mut guard) = self.shared.samples.lock() {
            *guard = samples;
        }
    }

    pub fn clear(&self) {
        self.set_track(Arc::new(Vec::new()));
    }

    pub fn set_playing(&self, playing: bool) {
        self.shared.playing.store(playing && self.available, Ordering::Relaxed);
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.muted.store(muted, Ordering::Relaxed);
    }

    pub fn set_rate(&self, rate: f32) {
        self.shared.rate_bits.store(rate.clamp(0.1, 4.0).to_bits(), Ordering::Relaxed);
    }

    pub fn seek_seconds(&self, seconds: f64) {
        self.shared.set_cursor((seconds * f64::from(RATE)).max(0.0));
    }

    pub fn position_seconds(&self) -> Option<f64> {
        if !self.available || !self.shared.playing.load(Ordering::Relaxed) {
            return None;
        }
        Some(self.shared.cursor() / f64::from(RATE))
    }
}

fn start_stream(shared: Arc<SharedAudio>) -> Result<cpal::Stream, String> {
    let host = cpal::default_host();
    let device = host.default_output_device().ok_or_else(|| "Geen geluidsapparaat gevonden".to_string())?;
    let supported = device.default_output_config().map_err(|e| format!("Geluidsconfiguratie mislukt: {e}"))?;
    let channels = supported.channels().max(1) as usize;
    let out_rate = f64::from(supported.sample_rate());
    let config: cpal::StreamConfig = supported.into();
    let stream = device
        .build_output_stream(config, move |out: &mut [f32], _| fill_output(out, channels, out_rate, &shared), |_| {}, None)
        .map_err(|e| format!("Geluidsstroom kon niet starten: {e}"))?;
    stream.play().map_err(|e| format!("Geluidsstroom kon niet afspelen: {e}"))?;
    Ok(stream)
}

fn fill_output(out: &mut [f32], channels: usize, out_rate: f64, shared: &SharedAudio) {
    if !shared.playing.load(Ordering::Relaxed) {
        out.fill(0.0);
        return;
    }
    let muted = shared.muted.load(Ordering::Relaxed);
    let rate = f64::from(f32::from_bits(shared.rate_bits.load(Ordering::Relaxed)));
    let step = (f64::from(RATE) / out_rate) * rate;
    let track = match shared.samples.try_lock() {
        Ok(guard) => guard.clone(),
        Err(_) => {
            out.fill(0.0);
            return;
        }
    };
    let total_frames = track.len();
    let start_bits = shared.cursor_bits.load(Ordering::Relaxed);
    let mut pos = f64::from_bits(start_bits);
    for frame in out.chunks_exact_mut(channels) {
        let idx = pos.floor() as usize;
        if total_frames == 0 || idx >= total_frames {
            frame.fill(0.0);
            pos += step;
            continue;
        }
        if muted {
            frame.fill(0.0);
        } else {
            let frac = (pos - idx as f64) as f32;
            let next = (idx + 1).min(total_frames - 1);
            let l = track[idx][0] * (1.0 - frac) + track[next][0] * frac;
            let r = track[idx][1] * (1.0 - frac) + track[next][1] * frac;
            if channels == 1 {
                frame[0] = 0.5 * (l + r);
            } else {
                frame[0] = l;
                frame[1] = r;
                for ch in &mut frame[2..] {
                    *ch = 0.0;
                }
            }
        }
        pos += step;
    }
    let _ = shared.cursor_bits.compare_exchange(start_bits, pos.to_bits(), Ordering::Relaxed, Ordering::Relaxed);
}

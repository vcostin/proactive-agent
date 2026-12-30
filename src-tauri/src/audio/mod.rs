#![allow(dead_code, unused_imports)]
pub mod capture;
pub mod kept_loaded;
pub mod language;
pub mod output;
pub mod piper_catalog;
pub mod piper_download;
pub mod piper_engine;
pub mod piper_voice;
pub mod playable;
pub mod speaker;
pub mod speech_engine;
pub mod speech_queue;
pub mod stt;
pub mod supertonic;
pub mod voice_catalog;
pub mod voice_session;

pub use capture::{
    frame_rms, pick_input_config, quiet_backend_probe_noise, resolve_input_device,
    resolve_output_device, AudioCapture,
};
pub use piper_catalog::{list_curated_piper_voices, CuratedPiperVoice, VoiceKind};
pub use piper_download::{
    curated_voice_download_urls, download_curated_piper_voice, HttpVoiceFileFetcher,
    VoiceDownloadProgress, VoiceFileFetcher, PIPER_VOICES_HF_V1,
};
pub use output::{DefaultOutput, PlaybackGate};
pub use piper_engine::PiperEngine;
pub use piper_voice::piper_voice_pair_present;
pub use speaker::{EventSpeechLog, Speaker, SpeechLog};
pub use speech_engine::{Pcm, SpeechEngine, Voices};
pub use supertonic::SupertonicEngine;
pub use language::Language;
pub use speech_queue::{Pause, SpeechPiece};
pub use stt::SttClient;
pub use voice_session::{
    CaptureBackend, CpalCaptureBackend, DebugEventSessionLog, SessionLog, TranscriptionMode,
    VoiceSession, VoiceSessionStart,
};

use tauri::Emitter;
use tokio::sync::mpsc;

/// Shorter bursts are clicks and coughs, not speech.
const MIN_UTTERANCE_MS: usize = 400;
const MAX_UTTERANCE_MS: usize = 25_000;
const SILENCE_MS: u64 = 1000; // 1s silence before sending — captures complete sentences
/// Speech that began while the agent was speaking goes on until a gap of this length.
const SAME_SENTENCE: std::time::Duration = std::time::Duration::from_millis(400);
const MIC_GAIN: f32 = 1.5;   // kept for API compat, replaced by normalization in amplify()
/// Keep this much audio before/after the energy island (protects plosive onsets).
const TRIM_PAD_MS: u32 = 200;
/// Relative RMS floor vs peak when locating speech for trim.
const TRIM_REL_THR: f32 = 0.15;

/// Normalize audio to a target peak level regardless of mic volume.
/// Better than fixed gain — adapts to the actual signal level automatically.
fn amplify(samples: &[f32], _gain: f32) -> Vec<f32> {
    const TARGET_PEAK: f32 = 0.7; // -3 dBFS — good level for ASR models
    let peak = samples.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
    if peak < 0.001 { return samples.to_vec(); } // silence — nothing to boost
    let gain = (TARGET_PEAK / peak).min(20.0); // cap at 26dB to avoid noise amplification
    samples.iter().map(|&s| (s * gain).clamp(-1.0, 1.0)).collect()
}

/// Drop long leading/trailing quiet so greedy TDT is not dominated by silence
/// pads (isolated short words like "face" otherwise decode empty).
fn trim_silence(samples: &[f32], sample_rate: u32) -> Vec<f32> {
    if samples.is_empty() || sample_rate == 0 {
        return samples.to_vec();
    }
    let win = ((sample_rate as usize) / 50).max(1); // ~20 ms
    let energies: Vec<f32> = samples
        .chunks(win)
        .map(|c| (c.iter().map(|x| x * x).sum::<f32>() / c.len() as f32).sqrt())
        .collect();
    let peak = energies.iter().copied().fold(0.0f32, f32::max);
    if peak < 0.001 {
        return samples.to_vec();
    }
    let thr = (peak * TRIM_REL_THR).max(0.005);
    let active: Vec<usize> = energies
        .iter()
        .enumerate()
        .filter(|(_, e)| **e >= thr)
        .map(|(i, _)| i)
        .collect();
    let Some(&first) = active.first() else {
        return samples.to_vec();
    };
    let last = *active.last().unwrap_or(&first);
    let pad_wins = (sample_rate.saturating_mul(TRIM_PAD_MS) / 1000) as usize / win;
    let start = first.saturating_sub(pad_wins) * win;
    let end = ((last + 1 + pad_wins) * win).min(samples.len());
    if start == 0 && end == samples.len() {
        return samples.to_vec();
    }
    samples[start..end].to_vec()
}

/// Downmix stereo→mono then resample to STT_SAMPLE_RATE (16 kHz) using
/// rubato's sinc resampler — high quality, handles any device rate.
/// Returns (resampled_audio, true) on success or (raw_mono, false) on error.
fn prepare_for_stt(samples: &[f32], device_rate: u32, channels: u16) -> (Vec<f32>, bool) {
    use rubato::{SincFixedIn, SincInterpolationParameters, SincInterpolationType,
                  WindowFunction, Resampler};
    use crate::constants::STT_SAMPLE_RATE;

    // Step 1: downmix to mono — take the louder channel (not average).
    // Averaging near-duplicate stereo from a mono USB mic can still notch
    // high frequencies when channels are slightly out of phase.
    let mono: Vec<f32> = if channels <= 1 {
        samples.to_vec()
    } else {
        let ch = channels as usize;
        let mut left_e = 0.0f32;
        let mut right_e = 0.0f32;
        for frame in samples.chunks(ch) {
            if !frame.is_empty() {
                left_e += frame[0] * frame[0];
            }
            if frame.len() > 1 {
                right_e += frame[1] * frame[1];
            }
        }
        let take = if right_e > left_e { 1 } else { 0 };
        samples
            .chunks(ch)
            .filter_map(|frame| frame.get(take).copied())
            .collect()
    };

    // Step 2: resample to 16 kHz (no-op if device already runs at that rate)
    if device_rate == STT_SAMPLE_RATE || mono.is_empty() {
        return (mono, true);
    }

    let params = SincInterpolationParameters {
        sinc_len: 64,
        f_cutoff: 0.95,
        interpolation: SincInterpolationType::Linear,
        oversampling_factor: 64,
        window: WindowFunction::BlackmanHarris2,
    };

    let ratio = STT_SAMPLE_RATE as f64 / device_rate as f64;
    let mut resampler = match SincFixedIn::<f32>::new(
        ratio,
        2.0,    // max_relative_ratio
        params,
        mono.len(),
        1,      // mono
    ) {
        Ok(r) => r,
        Err(_e) => return (mono, false),
    };

    match resampler.process(&[mono.clone()], None) {
        Ok(out) => (out.into_iter().next().unwrap_or_default(), true),
        Err(_e) => (mono, false),
    }
}

/// Trim a transcript and drop ones that hold no words, such as "F." or "(music)".
fn clean_transcript(text: &str) -> String {
    let t = text.trim();
    let bracketed = [('(', ')'), ('[', ']'), ('*', '*')]
        .iter()
        .any(|&(open, close)| t.len() > 1 && t.starts_with(open) && t.ends_with(close));
    let letters = t.chars().filter(|c| c.is_alphanumeric()).count();
    if bracketed || letters < 2 {
        return String::new();
    }
    t.to_string()
}

/// Collects voiced frames into utterances. A pause ends one; so does the length
/// limit, because steady background noise may never pause.
struct UtteranceBuffer {
    samples: Vec<f32>,
    min_samples: usize,
    max_samples: usize,
}

impl UtteranceBuffer {
    fn new(sample_rate: u32, channels: u16) -> Self {
        let per_ms = sample_rate as usize * channels.max(1) as usize;
        Self {
            samples: Vec::new(),
            min_samples: per_ms * MIN_UTTERANCE_MS / 1000,
            max_samples: per_ms * MAX_UTTERANCE_MS / 1000,
        }
    }

    fn push(&mut self, frame: &[f32]) -> Option<Vec<f32>> {
        self.samples.extend_from_slice(frame);
        if self.samples.len() >= self.max_samples { self.take() } else { None }
    }

    /// The utterance so far, or `None` when it is too short to be speech.
    fn take(&mut self) -> Option<Vec<f32>> {
        let done = std::mem::take(&mut self.samples);
        (done.len() >= self.min_samples).then_some(done)
    }
}

/// Turn microphone frames into `voice_transcript` events until the capture channel
/// closes. While `agent_is_speaking` returns true, input is discarded: the microphone
/// would otherwise pick up the agent's own voice and it would answer itself. A sentence of
/// the user that began meanwhile is discarded to its end, because half of one misleads.
pub async fn run_stt_loop(
    mut audio_rx: mpsc::Receiver<Vec<f32>>,
    stt: std::sync::Arc<SttClient>,
    sample_rate: u32,
    channels: u16,
    agent_is_speaking: impl Fn() -> bool + Send + 'static,
    app_handle: tauri::AppHandle,
) {
    debug_event(&app_handle, format!("listening at {sample_rate} Hz, {channels} ch"));

    // Transcribe in a separate task, in order, so speech that arrives meanwhile is kept.
    let (utterance_tx, mut utterance_rx) = mpsc::unbounded_channel::<Vec<f32>>();
    let app = app_handle.clone();
    let transcriber = tokio::spawn(async move {
        while let Some(samples) = utterance_rx.recv().await {
            let engine = stt.clone();
            let result = tokio::task::spawn_blocking(move || {
                let (prepared, ok) = prepare_for_stt(&samples, sample_rate, channels);
                let rate = if ok { crate::constants::STT_SAMPLE_RATE } else { sample_rate };
                engine.transcribe(&amplify(&trim_silence(&prepared, rate), MIC_GAIN), rate, 1)
            })
            .await;
            match result {
                Ok(Ok(text)) => {
                    let text = clean_transcript(&text);
                    if !text.is_empty() {
                        let _ = app.emit("voice_transcript", text);
                    }
                }
                Ok(Err(e)) => report_voice_error(&app, format!("Could not transcribe speech: {e:#}")),
                Err(e) => report_voice_error(&app, format!("Speech recognition crashed: {e}")),
            }
        }
    });

    let mut buffer = UtteranceBuffer::new(sample_rate, channels);
    let pause = std::time::Duration::from_millis(SILENCE_MS);
    let mut discarded_at: Option<std::time::Instant> = None;
    loop {
        let finished = match tokio::time::timeout(pause, audio_rx.recv()).await {
            Ok(Some(_)) if agent_is_speaking() || discarded_at.is_some_and(|t| t.elapsed() < SAME_SENTENCE) => {
                buffer.samples.clear();
                discarded_at = Some(std::time::Instant::now());
                None
            }
            Ok(Some(frame)) => buffer.push(&frame),
            Ok(None) => break,
            Err(_) => buffer.take(),
        };
        if let Some(samples) = finished {
            let _ = utterance_tx.send(samples);
        }
    }
    drop(utterance_tx);
    let _ = transcriber.await;
    debug_event(&app_handle, "stopped listening".to_string());
}

fn report_voice_error(app: &tauri::AppHandle, message: String) {
    debug_event(app, message.clone());
    let _ = app.emit("voice_error", message);
}

/// Emit a debug event synchronously from async context.
fn debug_event(app: &tauri::AppHandle, message: String) {
    use tauri::Emitter;
    let _ = app.emit("debug_event", crate::monitor::DebugEvent {
        timestamp: chrono::Utc::now(),
        component: "[AUDIO]".to_string(),
        message,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_transcript_keeps_short_words() {
        assert_eq!(clean_transcript("ok"), "ok");
        assert_eq!(clean_transcript("no"), "no");
        assert_eq!(clean_transcript("Si"), "Si");
        assert_eq!(clean_transcript("Face."), "Face.");
        assert_eq!(clean_transcript(" Thank you. "), "Thank you.");
        assert_eq!(clean_transcript("Да."), "Да.");
    }

    #[test]
    fn clean_transcript_drops_near_empty_noise() {
        assert!(clean_transcript("F.").is_empty());
        assert!(clean_transcript(".").is_empty());
        assert!(clean_transcript("[music]").is_empty());
    }

    #[test]
    fn a_click_is_ignored_and_a_phrase_is_kept() {
        let mut b = UtteranceBuffer::new(16_000, 2);
        assert!(b.push(&vec![0.1; 3_200]).is_none()); // 100 ms
        assert!(b.take().is_none());
        assert!(b.push(&vec![0.1; 32_000]).is_none()); // 1 s
        assert_eq!(b.take().map(|v| v.len()), Some(32_000));
        assert!(b.take().is_none(), "an utterance is delivered once");
    }

    #[test]
    fn endless_noise_is_cut_into_utterances() {
        let mut b = UtteranceBuffer::new(16_000, 1);
        let cuts = (0..60).filter_map(|_| b.push(&vec![0.1; 16_000])).count(); // 60 s
        assert_eq!(cuts, 2);
    }

    #[test]
    fn trim_silence_removes_long_pads_keeps_speech() {
        let sr = 16_000u32;
        let pad = vec![0.0f32; sr as usize]; // 1s silence
        let mut speech = vec![0.0f32; sr as usize / 2]; // 0.5s
        for (i, s) in speech.iter_mut().enumerate() {
            // audible tone
            *s = 0.2 * (2.0 * std::f32::consts::PI * 440.0 * (i as f32) / sr as f32).sin();
        }
        let mut full = pad.clone();
        full.extend_from_slice(&speech);
        full.extend_from_slice(&pad);

        let trimmed = trim_silence(&full, sr);
        assert!(
            trimmed.len() < full.len(),
            "expected trim to shorten {} → {}",
            full.len(),
            trimmed.len()
        );
        // ~0.5s speech + 200ms pad each side ≈ 0.9s; allow slack
        let secs = trimmed.len() as f32 / sr as f32;
        assert!(
            (0.7..1.3).contains(&secs),
            "trimmed duration {secs}s out of expected band"
        );
        let peak = trimmed.iter().copied().map(f32::abs).fold(0.0f32, f32::max);
        assert!(peak > 0.1, "speech peak must survive trim");
    }
}

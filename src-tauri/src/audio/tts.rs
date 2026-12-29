//! Piper binary spawn + cpal playback — the production [`SpeakEngine`].
//!
//! Path join, voice resolve, and PlaybackGate begin live in [`super::piper_speak`].

use anyhow::Result;
use async_trait::async_trait;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

use super::piper_speak::SpeakEngine;

/// Generation counter so a new speak/preview cancels in-flight PCM playback.
#[derive(Debug, Default)]
pub struct PlaybackGate {
    generation: AtomicU64,
    audible: std::sync::Mutex<Audible>,
}

#[derive(Debug, Default)]
struct Audible {
    playing: usize,
    last_end: Option<std::time::Instant>,
}

/// Room echo and output buffering outlast the last sample by about this much.
const ECHO_TAIL: std::time::Duration = std::time::Duration::from_millis(400);

/// Marks playback as audible until dropped.
struct AudibleGuard<'a>(&'a PlaybackGate);

impl Drop for AudibleGuard<'_> {
    fn drop(&mut self) {
        let mut a = self.0.audible.lock().unwrap_or_else(|e| e.into_inner());
        a.playing -= 1;
        a.last_end = Some(std::time::Instant::now());
    }
}

/// Token issued by [`PlaybackGate::begin`]. Stale when a newer begin has run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackToken(u64);

impl PlaybackGate {
    pub fn new() -> Self {
        Self::default()
    }

    /// True while speech is coming out of the speakers, or has only just stopped.
    pub fn is_audible(&self) -> bool {
        let a = self.audible.lock().unwrap_or_else(|e| e.into_inner());
        a.playing > 0 || a.last_end.is_some_and(|t| t.elapsed() < ECHO_TAIL)
    }

    fn mark_audible(&self) -> AudibleGuard<'_> {
        self.audible.lock().unwrap_or_else(|e| e.into_inner()).playing += 1;
        AudibleGuard(self)
    }

    /// Invalidate any prior token and return the new current generation.
    pub fn begin(&self) -> PlaybackToken {
        let gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        PlaybackToken(gen)
    }

    pub fn is_current(&self, token: PlaybackToken) -> bool {
        self.generation.load(Ordering::SeqCst) == token.0
    }
}

/// Production engine: Piper stdin→WAV→PCM→cpal, honouring the playback gate.
#[derive(Debug, Default, Clone, Copy)]
pub struct PiperPlayEngine;

#[async_trait]
impl SpeakEngine for PiperPlayEngine {
    async fn speak_resolved(
        &self,
        text: &str,
        onnx_path: &Path,
        gate: Arc<PlaybackGate>,
        token: PlaybackToken,
    ) -> Result<()> {
        let binary = find_piper()?;
        let tmp = std::env::temp_dir().join(format!(
            "proactive_tts-{}.wav",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));

        // Piper reads text from stdin, writes WAV to --output_file.
        // Run from piper/ so relative libs (and espeak-ng-data) resolve on all OSes.
        let piper_dir = binary
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| binary.clone());
        let mut cmd = tokio::process::Command::new(&binary);
        cmd.args([
            "--model",
            onnx_path.to_str().unwrap_or(""),
            "--output_file",
            tmp.to_str().unwrap_or(""),
            "--sentence_silence",
            "0.1",
        ])
        .current_dir(&piper_dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
        #[cfg(target_os = "windows")]
        {
            let current = std::env::var("PATH").unwrap_or_default();
            cmd.env("PATH", format!("{};{}", piper_dir.display(), current));
        }
        #[cfg(target_os = "linux")]
        {
            let current = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
            let path = if current.is_empty() {
                piper_dir.display().to_string()
            } else {
                format!("{}:{}", piper_dir.display(), current)
            };
            cmd.env("LD_LIBRARY_PATH", path);
        }
        #[cfg(target_os = "macos")]
        {
            let current = std::env::var("DYLD_LIBRARY_PATH").unwrap_or_default();
            let path = if current.is_empty() {
                piper_dir.display().to_string()
            } else {
                format!("{}:{}", piper_dir.display(), current)
            };
            cmd.env("DYLD_LIBRARY_PATH", path);
        }
        let mut child = cmd.spawn()?;

        if let Some(mut stdin) = child.stdin.take() {
            use tokio::io::AsyncWriteExt;
            stdin.write_all(text.as_bytes()).await?;
        }

        let status = child.wait().await?;
        if !status.success() {
            return Err(anyhow::anyhow!("piper exited {:?}", status.code()));
        }

        let wav = tokio::fs::read(&tmp).await?;
        let _ = tokio::fs::remove_file(&tmp).await;
        let (pcm, wav_rate, wav_channels) = wav_to_f32(&wav);
        if !gate.is_current(token) {
            return Ok(());
        }

        tokio::task::spawn_blocking(move || {
            play_pcm_blocking(&pcm, wav_rate, wav_channels, gate, token)
        })
        .await
        .map_err(|e| anyhow::anyhow!("playback: {e}"))??;

        Ok(())
    }
}

fn find_piper() -> Result<std::path::PathBuf> {
    if let Some(p) = crate::find_sidecar("piper") {
        return Ok(p);
    }

    let bin_dir = crate::binaries_dir().join("piper");
    for name in &["piper.exe", "piper"] {
        let p = bin_dir.join(name);
        if p.exists() && p.metadata().map(|m| m.len() > 1024).unwrap_or(false) {
            return Ok(p);
        }
    }

    Err(anyhow::anyhow!(
        "piper not found. Tried binaries/piper/. Open Setup repair to restore app-managed artifacts."
    ))
}

/// Parse WAV header and return (samples, sample_rate, channels).
fn wav_to_f32(wav: &[u8]) -> (Vec<f32>, u32, u16) {
    if wav.len() < 44 {
        return (vec![], 44100, 1);
    }
    let channels = u16::from_le_bytes([wav[22], wav[23]]);
    let sample_rate = u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]);
    let samples = wav[44..]
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
        .collect();
    (samples, sample_rate.max(8000), channels.max(1))
}

/// Resample from `src_rate` to `dst_rate` using linear interpolation.
fn resample(samples: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if src_rate == dst_rate {
        return samples.to_vec();
    }
    let last = samples.last().copied().unwrap_or(0.0);
    let ratio = src_rate as f64 / dst_rate as f64;
    let out_len = (samples.len() as f64 / ratio) as usize;
    (0..out_len)
        .map(|i| {
            let pos = i as f64 * ratio;
            let idx = pos as usize;
            let frac = (pos - idx as f64) as f32;
            let s0 = samples.get(idx).copied().unwrap_or(last);
            let s1 = samples.get(idx + 1).copied().unwrap_or(last);
            s0 + (s1 - s0) * frac
        })
        .collect()
}

fn play_pcm_blocking(
    samples: &[f32],
    src_rate: u32,
    src_channels: u16,
    gate: Arc<PlaybackGate>,
    token: PlaybackToken,
) -> Result<()> {
    if samples.is_empty() {
        return Ok(());
    }
    if !gate.is_current(token) {
        return Ok(());
    }
    let host = cpal::default_host();
    let device = crate::audio::resolve_output_device(&host)?;
    let config: cpal::StreamConfig = device.default_output_config()?.into();
    let dst_rate = config.sample_rate.0;
    let dst_channels = config.channels as usize;

    let resampled = resample(samples, src_rate, dst_rate);

    let samples = Arc::new(if src_channels as usize == dst_channels {
        resampled
    } else {
        resampled
            .iter()
            .flat_map(|&s| std::iter::repeat(s).take(dst_channels))
            .collect()
    });
    let pos = Arc::new(AtomicUsize::new(0));
    let (tx, rx) = std::sync::mpsc::sync_channel::<()>(1);
    let sc = samples.clone();
    let pc = pos.clone();
    let gate_cb = gate.clone();
    let stream = device.build_output_stream::<f32, _, _>(
        &config,
        move |out: &mut [f32], _| {
            if !gate_cb.is_current(token) {
                for s in out.iter_mut() {
                    *s = 0.0;
                }
                let _ = tx.try_send(());
                return;
            }
            let p = pc.load(Ordering::Relaxed);
            let copy = sc.len().saturating_sub(p).min(out.len());
            out[..copy].copy_from_slice(&sc[p..p + copy]);
            for s in &mut out[copy..] {
                *s = 0.0;
            }
            pc.fetch_add(copy, Ordering::Relaxed);
            if copy == 0 {
                let _ = tx.try_send(());
            }
        },
        |e| eprintln!("[TTS] playback error: {e}"),
        None,
    )?;
    let _audible = gate.mark_audible();
    stream.play()?;
    // A device that disappears mid-playback stops calling back, so never wait forever.
    let length = samples.len() as f64 / (dst_rate as f64 * dst_channels.max(1) as f64);
    let _ = rx.recv_timeout(std::time::Duration::from_secs_f64(length + 3.0));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::piper_speak::clean_for_speech;

    // ── PlaybackGate ─────────────────────────────────────────────────────────

    #[test]
    fn begin_invalidates_prior_token() {
        let gate = PlaybackGate::new();
        let first = gate.begin();
        assert!(gate.is_current(first));
        let second = gate.begin();
        assert!(!gate.is_current(first), "first token must be stale after begin");
        assert!(gate.is_current(second));
    }

    #[test]
    fn only_latest_token_is_current_after_multiple_begins() {
        let gate = PlaybackGate::new();
        let t1 = gate.begin();
        let t2 = gate.begin();
        let t3 = gate.begin();
        assert!(!gate.is_current(t1));
        assert!(!gate.is_current(t2));
        assert!(gate.is_current(t3));
    }

    // ── clean_for_speech ─────────────────────────────────────────────────────

    #[test]
    fn strips_fenced_code_block() {
        let input = "Here is some code:\n```rust\nlet x = 1;\n```\nThat's it.";
        let out = clean_for_speech(input);
        assert!(!out.contains("```"), "backtick fences should be removed");
        assert!(!out.contains("let x"), "code content should be removed");
        assert!(out.contains("Here is some code"), "surrounding text preserved");
        assert!(out.contains("That's it"), "trailing text preserved");
    }

    #[test]
    fn strips_inline_bold_italic() {
        let out = clean_for_speech("**Bold** and *italic* and __under__ and _em_");
        assert!(!out.contains("**"), "double-star removed");
        assert!(!out.contains("__"), "double-under removed");
        assert!(out.contains("Bold"), "bold text preserved");
        assert!(out.contains("italic"), "italic text preserved");
    }

    #[test]
    fn strips_url() {
        let out = clean_for_speech("Check https://example.com/foo?bar=1 for details");
        assert!(!out.contains("https://"), "URL removed");
        assert!(out.contains("Check"), "surrounding text preserved");
        assert!(out.contains("for details"), "trailing text preserved");
    }


    #[test]
    fn empty_or_whitespace_only_is_empty() {
        assert!(clean_for_speech("   ").trim().is_empty());
        assert!(clean_for_speech("```rust\ncode\n```").trim().is_empty());
    }

    // ── wav_to_f32 ───────────────────────────────────────────────────────────

    fn make_wav(sample_rate: u32, channels: u16, samples_i16: &[i16]) -> Vec<u8> {
        let data_bytes = (samples_i16.len() * 2) as u32;
        let mut w = Vec::new();
        w.extend_from_slice(b"RIFF");
        w.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        w.extend_from_slice(b"WAVE");
        w.extend_from_slice(b"fmt ");
        w.extend_from_slice(&16u32.to_le_bytes());
        w.extend_from_slice(&1u16.to_le_bytes());
        w.extend_from_slice(&channels.to_le_bytes());
        w.extend_from_slice(&sample_rate.to_le_bytes());
        let byte_rate = sample_rate * channels as u32 * 2;
        w.extend_from_slice(&byte_rate.to_le_bytes());
        w.extend_from_slice(&(channels * 2).to_le_bytes());
        w.extend_from_slice(&16u16.to_le_bytes());
        w.extend_from_slice(b"data");
        w.extend_from_slice(&data_bytes.to_le_bytes());
        for &s in samples_i16 {
            w.extend_from_slice(&s.to_le_bytes());
        }
        w
    }

    #[test]
    fn wav_to_f32_reads_sample_rate_and_channels() {
        let wav = make_wav(22050, 1, &[0i16, 16384, -16384, 32767]);
        let (samples, rate, channels) = wav_to_f32(&wav);
        assert_eq!(rate, 22050, "sample rate from WAV header");
        assert_eq!(channels, 1, "mono channel count");
        assert_eq!(samples.len(), 4);
        assert!((samples[3] - 1.0f32).abs() < 0.001, "max positive sample");
        assert!((samples[2] + 0.5f32).abs() < 0.001, "-16384 / 32768 = -0.5");
    }

    #[test]
    fn wav_too_short_returns_defaults() {
        let (samples, rate, channels) = wav_to_f32(&[0u8; 10]);
        assert!(samples.is_empty());
        assert_eq!(rate, 44100);
        assert_eq!(channels, 1);
    }

    #[test]
    fn wav_stereo_is_detected() {
        let wav = make_wav(48000, 2, &[100i16, 200]);
        let (_s, rate, channels) = wav_to_f32(&wav);
        assert_eq!(rate, 48000);
        assert_eq!(channels, 2);
    }

    // ── resample ─────────────────────────────────────────────────────────────

    #[test]
    fn resample_identity_same_rate() {
        let samples: Vec<f32> = (0..100).map(|i| i as f32 / 100.0).collect();
        let out = resample(&samples, 44100, 44100);
        assert_eq!(out.len(), samples.len(), "no-op when rates equal");
        for (a, b) in samples.iter().zip(out.iter()) {
            assert!((a - b).abs() < 1e-6, "values unchanged");
        }
    }

    #[test]
    fn resample_upsample_doubles_length() {
        let samples = vec![0.0f32, 0.5, 1.0, 0.5, 0.0];
        let out = resample(&samples, 22050, 44100);
        let expected = samples.len() * 2 - 1;
        assert!(
            (out.len() as i64 - expected as i64).abs() <= 1,
            "upsampled len {} ≈ expected {}",
            out.len(),
            expected
        );
    }

    #[test]
    fn resample_downsample_halves_length() {
        let samples: Vec<f32> = (0..100).map(|i| i as f32 / 100.0).collect();
        let out = resample(&samples, 44100, 22050);
        assert!(
            (out.len() as i64 - 50i64).abs() <= 1,
            "downsampled len {} ≈ 50",
            out.len()
        );
    }

    #[test]
    fn resample_empty_input_returns_empty() {
        let out = resample(&[], 22050, 44100);
        assert!(out.is_empty());
    }

    #[test]
    fn resample_piper_to_device_doubles_correctly() {
        let samples = vec![0.5f32; 441];
        let out = resample(&samples, 22050, 44100);
        for (i, &v) in out.iter().enumerate() {
            assert!(
                (v - 0.5f32).abs() < 1e-4,
                "sample {i}: expected 0.5, got {v}"
            );
        }
    }
}

#[cfg(test)]
mod audible_tests {
    use super::*;

    #[test]
    fn the_microphone_stays_muted_through_playback_and_its_echo() {
        let gate = PlaybackGate::new();
        assert!(!gate.is_audible());
        let playing = gate.mark_audible();
        assert!(gate.is_audible());
        drop(playing);
        assert!(gate.is_audible(), "echo tail");
        gate.audible.lock().unwrap().last_end = Some(std::time::Instant::now() - ECHO_TAIL * 2);
        assert!(!gate.is_audible());
    }
}

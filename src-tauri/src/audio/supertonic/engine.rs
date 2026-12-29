//! Loading the model and turning one piece of text into samples.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{anyhow, bail, ensure, Context, Result};
use ort::session::Session;
use ort::value::TensorRef;

use super::script::{self, Alphabet};
use super::voices::Voice;
use super::{files, spoken};
use crate::audio::kept_loaded::Cancelled;
use crate::audio::language::Language;
use crate::audio::stt::{init_ort_once, resolve_ort_dylib};

/// Mono samples per second.
pub const SAMPLE_RATE: u32 = 44_100;

/// How often the sound is refined. Each step is about a tenth of the time a sentence takes. Five
/// steps save a third, and English stays the same, but Romanian and Russian get worse.
const STEPS: usize = 8;

/// With the default, all cores wait for each other whenever something else is running.
const THREADS: usize = 4;

/// The pace the makers of the model use.
const SPEED: f32 = 1.05;

/// The sound is made in blocks of this many samples, each described by `LATENT_DIM` numbers.
const BLOCK: usize = 3072;
const LATENT_DIM: usize = 144;

/// The model's description of a voice: how it sounds, and how fast it speaks.
struct Style {
    sound: Vec<f32>,
    pace: Vec<f32>,
}

const SOUND_SHAPE: [usize; 3] = [1, 50, 256];
const PACE_SHAPE: [usize; 3] = [1, 8, 16];

/// The loaded model. [`super::speech::SupertonicEngine`] shares one between threads.
pub struct Supertonic {
    dir: PathBuf,
    alphabet: Alphabet,
    styles: HashMap<&'static str, Arc<Style>>,
    duration: Session,
    encoder: Session,
    estimator: Session,
    vocoder: Session,
    /// Has to be the last field, because they are dropped in this order.
    _give_back: GiveBackMemory,
}

/// glibc would keep nearly all the memory of a dropped model for itself.
struct GiveBackMemory;

impl Drop for GiveBackMemory {
    fn drop(&mut self) {
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        // SAFETY: takes no pointers, and may be called at any time from any thread.
        unsafe {
            libc::malloc_trim(0);
        }
    }
}

impl Supertonic {
    /// Load from `dir` (see [`files::dir`]) with the ONNX Runtime in `ort_lib_dir`. Blocks for
    /// about half a second and takes about 500 MB until dropped.
    pub fn load(dir: &Path, ort_lib_dir: &Path) -> Result<Self> {
        let library = resolve_ort_dylib(ort_lib_dir)
            .context("The ONNX Runtime library is missing. Open Setup repair to install it")?;
        init_ort_once(&library)?;
        let session = |name: &str| -> Result<Session> {
            let path = dir.join("onnx").join(name);
            session(&path).map_err(|e| anyhow!("could not load {}: {e}", path.display()))
        };
        Ok(Self {
            alphabet: Alphabet::load(&dir.join("onnx/unicode_indexer.json"))?,
            styles: HashMap::new(),
            duration: session("duration_predictor.onnx")?,
            encoder: session("text_encoder.onnx")?,
            estimator: session("vector_estimator.onnx")?,
            vocoder: session("vocoder.onnx")?,
            dir: dir.to_path_buf(),
            _give_back: GiveBackMemory,
        })
    }

    /// Speak `text`. Returns mono samples at [`SAMPLE_RATE`] without
    /// silence around them, and none if there is nothing to say. Blocks: for about a sixth of
    /// the length of the sound on a fast desktop. Give it one sentence at a time to hear it
    /// sooner. Fails if `cancelled` is set meanwhile.
    pub fn synthesize(
        &mut self,
        text: &str,
        language: Language,
        voice: &'static Voice,
        cancelled: &Cancelled,
    ) -> Result<Vec<f32>> {
        let mut sound = Vec::new();
        for piece in script::pieces(&spoken::write_out(&script::items_apart(text), language)) {
            let Some(ids) = self.alphabet.encode(&piece.text, language) else { continue };
            let part = self.run(&ids, voice, cancelled)?;
            let part = trim_silence(&part);
            if part.is_empty() {
                continue;
            }
            if !sound.is_empty() {
                let pause = SAMPLE_RATE as f32 * piece.pause_before.as_secs_f32();
                sound.resize(sound.len() + pause as usize, 0.0);
            }
            sound.extend_from_slice(part);
        }
        Ok(sound)
    }

    fn style(&mut self, voice: &'static Voice) -> Result<Arc<Style>> {
        if let Some(style) = self.styles.get(voice.id) {
            return Ok(style.clone());
        }
        let style = read_style(&files::path(&self.dir, &voice.pin))
            .map_err(|e| files::explain_failure(&self.dir, &[voice.pin], e))?;
        let style = Arc::new(style);
        self.styles.insert(voice.id, style.clone());
        Ok(style)
    }

    fn run(&mut self, ids: &[i64], voice: &'static Voice, cancelled: &Cancelled) -> Result<Vec<f32>> {
        let style = self.style(voice)?;
        let characters = ids.len();
        let text_mask = vec![1f32; characters];
        let ids = TensorRef::from_array_view(([1, characters], ids))?;
        let text_mask = TensorRef::from_array_view(([1, 1, characters], &text_mask[..]))?;
        let sound_style = TensorRef::from_array_view((SOUND_SHAPE, &style.sound[..]))?;
        let pace_style = TensorRef::from_array_view((PACE_SHAPE, &style.pace[..]))?;

        let seconds = {
            let out = self.duration.run(ort::inputs![
                "text_ids" => ids.clone(),
                "style_dp" => pace_style,
                "text_mask" => text_mask.clone(),
            ])?;
            let (_, seconds) = out["duration"].try_extract_tensor::<f32>()?;
            seconds.first().copied().unwrap_or(0.0) / SPEED
        };
        // Nothing takes a second per character to say; a number like that would fill the memory.
        ensure!(seconds.is_finite() && seconds <= characters as f32, "the voice model failed");
        let samples = (seconds * SAMPLE_RATE as f32) as usize;
        if samples == 0 {
            return Ok(Vec::new());
        }
        let blocks = samples.div_ceil(BLOCK);

        let encoded = self.encoder.run(ort::inputs![
            "text_ids" => ids,
            "style_ttl" => sound_style.clone(),
            "text_mask" => text_mask.clone(),
        ])?;
        let (shape, meaning) = encoded["text_emb"].try_extract_tensor::<f32>()?;
        let meaning = TensorRef::from_array_view((shape.to_vec(), meaning))?;

        let mut latent = noise(LATENT_DIM * blocks);
        let latent_mask = vec![1f32; blocks];
        let latent_mask = TensorRef::from_array_view(([1, 1, blocks], &latent_mask[..]))?;
        for step in 0..STEPS {
            ensure!(!cancelled.is_set(), "no longer needed");
            let (step, steps) = ([step as f32], [STEPS as f32]);
            let refined = {
                let out = self.estimator.run(ort::inputs![
                    "noisy_latent" => TensorRef::from_array_view(([1, LATENT_DIM, blocks], &latent[..]))?,
                    "text_emb" => meaning.clone(),
                    "style_ttl" => sound_style.clone(),
                    "latent_mask" => latent_mask.clone(),
                    "text_mask" => text_mask.clone(),
                    "current_step" => TensorRef::from_array_view(([1], &step[..]))?,
                    "total_step" => TensorRef::from_array_view(([1], &steps[..]))?,
                ])?;
                out["denoised_latent"].try_extract_tensor::<f32>()?.1.to_vec()
            };
            ensure!(refined.len() == latent.len(), "the voice model answered in an unknown form");
            latent = refined;
        }

        let out = self.vocoder.run(ort::inputs![
            "latent" => TensorRef::from_array_view(([1, LATENT_DIM, blocks], &latent[..]))?,
        ])?;
        let (_, sound) = out["wav_tts"].try_extract_tensor::<f32>()?;
        let sound = &sound[..samples.min(sound.len())];
        Ok(sound.iter().map(|s| if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 }).collect())
    }
}

fn session(path: &Path) -> Result<Session, ort::Error> {
    Session::builder()?.with_intra_threads(THREADS)?.with_inter_threads(1)?.commit_from_file(path)
}

fn read_style(path: &Path) -> Result<Style> {
    #[derive(serde::Deserialize)]
    struct Part {
        data: Vec<Vec<Vec<f32>>>,
    }
    #[derive(serde::Deserialize)]
    struct File {
        style_ttl: Part,
        style_dp: Part,
    }
    let text = std::fs::read(path).with_context(|| format!("could not read {}", path.display()))?;
    let file: File = serde_json::from_slice(&text)
        .with_context(|| format!("{} is not a voice", path.display()))?;
    let flat = |part: Part| part.data.into_iter().flatten().flatten().collect::<Vec<f32>>();
    let style = Style { sound: flat(file.style_ttl), pace: flat(file.style_dp) };
    if style.sound.len() != SOUND_SHAPE.iter().product::<usize>()
        || style.pace.len() != PACE_SHAPE.iter().product::<usize>()
    {
        bail!("{} is not a voice of this model", path.display());
    }
    Ok(style)
}

/// Normally distributed numbers to start from. Always the same ones, so that a sentence that
/// sounds right keeps sounding right.
fn noise(len: usize) -> Vec<f32> {
    let mut state = 0x5EED_u64;
    let mut uniform = move || {
        // SplitMix64
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    };
    // Box-Muller
    (0..len)
        .map(|_| {
            let (u, v) = (1.0 - uniform(), uniform());
            ((-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()) as f32
        })
        .collect()
}

/// Cut the silence at both ends. The level counts as sound from very low on, and some room is
/// left, because words can begin with a soft "h" or "f" and end in a breath.
fn trim_silence(sound: &[f32]) -> &[f32] {
    const WINDOW: usize = SAMPLE_RATE as usize / 200; // 5 ms
    const BEFORE: usize = SAMPLE_RATE as usize * 30 / 1000;
    const AFTER: usize = SAMPLE_RATE as usize * 60 / 1000;
    /// Below the loudest part by this factor (46 dB) it is silence.
    const QUIET: f32 = 0.005;

    let level = |w: &[f32]| (w.iter().map(|s| s * s).sum::<f32>() / w.len() as f32).sqrt();
    let levels: Vec<f32> = sound.chunks(WINDOW).map(level).collect();
    let limit = levels.iter().copied().fold(0.0, f32::max) * QUIET;
    let audible = |l: &f32| *l > limit;
    let (Some(first), Some(last)) = (levels.iter().position(audible), levels.iter().rposition(audible)) else {
        return &[];
    };
    let start = (first * WINDOW).saturating_sub(BEFORE);
    let end = ((last + 1) * WINDOW + AFTER).min(sound.len());
    &sound[start..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(ms: usize, level: f32) -> Vec<f32> {
        (0..SAMPLE_RATE as usize * ms / 1000).map(|i| level * (i as f32 * 0.1).sin()).collect()
    }

    #[test]
    fn silence_is_cut_but_a_soft_consonant_is_not() {
        let mut sound = vec![0.0; SAMPLE_RATE as usize / 2];
        sound.extend(tone(80, 0.01)); // a soft "h", 34 dB below the vowel
        sound.extend(tone(300, 0.5));
        sound.extend(tone(100, 0.005)); // a breath
        sound.extend(vec![0.0; SAMPLE_RATE as usize / 2]);
        let ms = trim_silence(&sound).len() * 1000 / SAMPLE_RATE as usize;
        assert!((480..=580).contains(&ms), "{ms} ms");
    }

    #[test]
    fn silence_alone_is_nothing() {
        assert!(trim_silence(&[]).is_empty());
        assert!(trim_silence(&[0.0; 5000]).is_empty());
    }

    #[test]
    fn noise_is_normally_distributed_and_repeatable() {
        let n = noise(100_000);
        let mean = n.iter().sum::<f32>() / n.len() as f32;
        let spread = (n.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / n.len() as f32).sqrt();
        assert!(mean.abs() < 0.02 && (spread - 1.0).abs() < 0.02, "{mean} {spread}");
        assert_eq!(n[..10], noise(10)[..]);
    }
}

//! Prepares the sound of one piece of speech for the output device.

use anyhow::Result;
use rubato::{Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction};

use super::speech_engine::Pcm;

/// Quieter than this at the beginning and end is silence (-50 dB).
const SILENCE: f32 = 0.003;
/// Kept around the speech, so that soft consonants survive.
const KEEP_MS: usize = 30;
/// Long enough that a sound does not start or end with a click.
const FADE_MS: usize = 4;

/// Mono at `rate`, without the silence around it: engines differ in how much they add, and
/// the pauses between sentences are up to the speaker.
pub fn playable(pcm: &Pcm, rate: u32) -> Result<Vec<f32>> {
    let channels = pcm.channels.max(1) as usize;
    let mono: Vec<f32> =
        pcm.samples.chunks_exact(channels).map(|frame| frame.iter().sum::<f32>() / channels as f32).collect();
    let mut samples = resample(trimmed(&mono, pcm.sample_rate), pcm.sample_rate, rate)?;
    // The filter overshoots a little at the loudest places.
    samples.iter_mut().for_each(|s| *s = s.clamp(-1.0, 1.0));
    fade_edges(&mut samples, rate as usize * FADE_MS / 1000);
    Ok(samples)
}

fn trimmed(samples: &[f32], rate: u32) -> &[f32] {
    let loud = |s: &f32| s.abs() > SILENCE;
    let (Some(first), Some(last)) = (samples.iter().position(loud), samples.iter().rposition(loud)) else {
        return &[];
    };
    let keep = rate as usize * KEEP_MS / 1000;
    &samples[first.saturating_sub(keep)..(last + 1 + keep).min(samples.len())]
}

fn fade_edges(samples: &mut [f32], length: usize) {
    let length = length.min(samples.len() / 2);
    let end = samples.len();
    for i in 0..length {
        let gain = i as f32 / length as f32;
        samples[i] *= gain;
        samples[end - 1 - i] *= gain;
    }
}

/// Speech at 22 or 24 kHz played at 48 kHz gets a metallic edge from simple interpolation,
/// and going down from 48 kHz folds hiss into it. A windowed sinc filter does neither.
fn resample(samples: &[f32], from: u32, to: u32) -> Result<Vec<f32>> {
    if from == to || samples.is_empty() {
        return Ok(samples.to_vec());
    }
    const CHUNK: usize = 1024;
    let parameters = SincInterpolationParameters {
        sinc_len: 128,
        f_cutoff: 0.95,
        interpolation: SincInterpolationType::Linear,
        oversampling_factor: 256,
        window: WindowFunction::BlackmanHarris2,
    };
    let ratio = to as f64 / from as f64;
    let mut resampler = SincFixedIn::<f32>::new(ratio, 1.0, parameters, CHUNK, 1)?;
    let wanted = (samples.len() as f64 * ratio).round() as usize;
    // The first sample it gives belongs to the second moment. (Its `output_delay` describes
    // when samples come out, not where they belong.)
    let mut out = Vec::with_capacity(wanted + 2 * CHUNK);
    out.push(samples[0]);
    let mut chunks = samples.chunks(CHUNK);
    let mut chunk = vec![0.0; CHUNK];
    // The end comes out only when there is something after it, so go on with silence.
    while out.len() < wanted {
        let next = chunks.next().unwrap_or_default();
        chunk[..next.len()].copy_from_slice(next);
        chunk[next.len()..].fill(0.0);
        out.extend_from_slice(&resampler.process(&[&chunk], None)?[0]);
    }
    out.truncate(wanted);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, rate: u32, seconds: f32) -> Vec<f32> {
        (0..(rate as f32 * seconds) as usize)
            .map(|i| 0.5 * (std::f32::consts::TAU * hz * i as f32 / rate as f32).sin())
            .collect()
    }

    /// Strength of one frequency.
    fn level(samples: &[f32], hz: f32, rate: u32) -> f32 {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, s) in samples.iter().enumerate() {
            let angle = std::f32::consts::TAU * hz * i as f32 / rate as f32;
            re += s * angle.cos();
            im += s * angle.sin();
        }
        2.0 * (re * re + im * im).sqrt() / samples.len() as f32
    }

    #[test]
    fn a_tone_keeps_its_pitch_length_and_place() {
        for (from, to) in [(22_050, 48_000), (24_000, 48_000), (44_100, 48_000), (44_100, 16_000), (22_050, 44_100)] {
            let out = resample(&tone(1000.0, from, 0.5), from, to).unwrap();
            assert_eq!(out.len(), to as usize / 2, "{from} to {to}");
            let same = tone(1000.0, to, 0.5);
            let edge = to as usize / 50;
            // It comes out up to one sample of the source off, which nobody hears.
            let off_by = |shift: usize| {
                (edge..out.len() - edge).map(|i| (out[i + shift] - same[i]).abs()).fold(0.0, f32::max)
            };
            let worst = (0..4).map(off_by).fold(1.0, f32::min);
            assert!(worst < 0.1, "{from} to {to}: off by {worst}");
        }
    }

    #[test]
    fn no_tone_is_added_in_either_direction() {
        // 9 kHz at 22.05 kHz has its mirror image at 13.05 kHz.
        let up = resample(&tone(9000.0, 22_050, 0.5), 22_050, 48_000).unwrap();
        assert!(level(&up, 9000.0, 48_000) > 0.45);
        assert!(level(&up, 13_050.0, 48_000) < 0.002);
        // 15 kHz does not fit into 16 kHz and would come back as 1 kHz.
        let down = resample(&tone(15_000.0, 44_100, 0.5), 44_100, 16_000).unwrap();
        assert!(level(&down, 1000.0, 16_000) < 0.002);
    }

    #[test]
    fn stereo_is_mixed_and_silence_around_it_removed() {
        let mut samples = vec![0.0; 2 * 24_000];
        samples.extend(tone(500.0, 24_000, 1.0).iter().flat_map(|s| [*s, *s]));
        samples.extend(vec![0.0; 2 * 24_000]);
        let out = playable(&Pcm { samples, sample_rate: 24_000, channels: 2 }, 48_000).unwrap();
        let seconds = out.len() as f32 / 48_000.0;
        assert!((1.05..1.07).contains(&seconds), "{seconds}");
        assert_eq!((out[0], out[out.len() - 1]), (0.0, 0.0));
        assert!(level(&out, 500.0, 48_000) > 0.4);
    }

    #[test]
    fn nothing_audible_gives_nothing() {
        for samples in [vec![], vec![0.001; 5000]] {
            assert!(playable(&Pcm { samples, sample_rate: 22_050, channels: 1 }, 48_000).unwrap().is_empty());
        }
    }
}

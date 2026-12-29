//! Lets the app's own speech recognition listen to a natural voice, and shows what it heard
//! differently. Nothing is played.
//!
//!   cargo run --example speech_check -- ro supertonic-3-F1 tests/fixtures/speech/ro.txt
//!
//! The recogniser makes mistakes of its own, so what counts is a word that goes wrong with
//! several voices.

use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use proactive_agent_lib::audio::kept_loaded::Cancelled;
use proactive_agent_lib::audio::playable::playable;
use proactive_agent_lib::audio::supertonic::{files, spoken, voices, Supertonic, SAMPLE_RATE};
use proactive_agent_lib::audio::{Language, Pcm, SttClient};

/// Numbers that the recogniser writes as digits are compared as words.
fn words(text: &str, language: Language) -> Vec<String> {
    spoken::write_out(text, language)
        .to_lowercase()
        .replace('ё', "е")
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

/// How many words are missing, added or different.
fn distance(a: &[String], b: &[String]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let next = (diagonal + usize::from(x != y)).min(row[j] + 1).min(row[j + 1] + 1);
            diagonal = std::mem::replace(&mut row[j + 1], next);
        }
    }
    row[b.len()]
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [code, voice, file] = &args[..] else { anyhow::bail!("usage: speech_check LANGUAGE VOICE FILE") };
    let language = Language::from_code(code).context("unknown language")?;
    let voice = voices::find(voice).context("unknown voice")?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");

    let mut model = Supertonic::load(&files::dir(&root.join("models/tts")), &root.join("binaries/ort"))?;
    let ears = SttClient::new(&root.join("binaries/parakeet/models"), &root.join("binaries/ort"))?;
    let (mut wrong, mut total, mut took, mut length) = (0, 0, 0.0, 0.0);
    for text in std::fs::read_to_string(file)?.lines().filter(|l| !l.is_empty()) {
        let start = Instant::now();
        let samples = model.synthesize(text, language, voice, &Cancelled::default())?;
        took += start.elapsed().as_secs_f32();
        length += samples.len() as f32 / SAMPLE_RATE as f32;
        let mut heard = playable(&Pcm { samples, sample_rate: SAMPLE_RATE, channels: 1 }, 16_000)?;
        // The recogniser needs a little silence around the words.
        heard.splice(0..0, vec![0.0; 3_200]);
        heard.extend([0.0; 4_800]);
        let heard = ears.transcribe(&heard, 16_000, 1)?;
        let wanted = spoken::write_out(text, language);
        let (a, b) = (words(&wanted, language), words(&heard, language));
        let errors = distance(&a, &b);
        wrong += errors;
        total += a.len();
        if errors > 0 {
            println!("{} | {errors} | {wanted}\n{:>width$} | {heard}", voice.id, "heard", width = voice.id.len() + 4);
        }
    }
    println!(
        "== {code} {}: {wrong} of {total} words ({:.1}%), {took:.1} s for {length:.1} s of sound",
        voice.id,
        100.0 * wrong as f32 / total as f32
    );
    Ok(())
}

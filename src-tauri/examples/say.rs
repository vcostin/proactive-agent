//! Writes what a natural voice says to a WAV file, without playing it.
//!
//!   cargo run --release --example say -- OUT.wav ro supertonic-3-F1 "Au fost 3,5 km."
//!   cargo run --release --example say -- --words ro "Au fost 3,5 km."
//!
//! The second form only shows how numbers and abbreviations are written out. The files of the
//! voice are looked for in `models/tts/`, where the app puts them.

use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use proactive_agent_lib::audio::kept_loaded::Cancelled;
use proactive_agent_lib::audio::supertonic::{files, spoken, voices, Supertonic, SAMPLE_RATE};
use proactive_agent_lib::audio::{stt::pcm_to_wav, Language};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let language = |code| Language::from_code(code).with_context(|| format!("unknown language: {code}"));
    let (out, code, voice, text) = match args[..] {
        ["--words", code, text] => {
            println!("{}", spoken::write_out(text, language(code)?));
            return Ok(());
        }
        [out, code, voice, text] => (out, code, voice, text),
        _ => anyhow::bail!("usage: say OUT.wav LANGUAGE VOICE TEXT, or say --words LANGUAGE TEXT"),
    };
    let voice = voices::find(voice).with_context(|| {
        format!("unknown voice. There are: {}", voices::VOICES.iter().map(|v| v.id).collect::<Vec<_>>().join(", "))
    })?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");

    let start = Instant::now();
    let mut model = Supertonic::load(&files::dir(&root.join("models/tts")), &root.join("binaries/ort"))?;
    println!("loaded in {:?}", start.elapsed());
    let start = Instant::now();
    let sound = model.synthesize(text, language(code)?, voice, &Cancelled::default())?;
    println!("{:.2} s of sound in {:?}", sound.len() as f32 / SAMPLE_RATE as f32, start.elapsed());
    std::fs::write(out, pcm_to_wav(&sound, SAMPLE_RATE, 1))?;
    Ok(())
}

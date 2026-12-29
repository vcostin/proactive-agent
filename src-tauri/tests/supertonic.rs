//! With the real model, where it is installed: `models/tts/supertonic-3` is not in git, and
//! without it these tests say so and pass.

use std::path::PathBuf;
use std::time::Duration;

use proactive_agent_lib::audio::kept_loaded::Cancelled;
use proactive_agent_lib::audio::playable::playable;
use proactive_agent_lib::audio::supertonic::{files, voices, Supertonic, SAMPLE_RATE};
use proactive_agent_lib::audio::{Language, Pcm, SpeechEngine, SttClient, SupertonicEngine};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn load() -> Option<Supertonic> {
    let dir = files::dir(&root().join("models/tts"));
    if !files::installed(&dir, voices::find("supertonic-3-F1").unwrap()) || !root().join("binaries/ort").exists() {
        eprintln!("skipped: the voice model or the ONNX Runtime is not installed");
        return None;
    }
    Some(Supertonic::load(&dir, &root().join("binaries/ort")).unwrap())
}

fn say(model: &mut Supertonic, text: &str, language: Language) -> Vec<f32> {
    model.synthesize(text, language, voices::find("supertonic-3-F1").unwrap(), &Cancelled::default()).unwrap()
}

fn seconds(sound: &[f32]) -> f32 {
    sound.len() as f32 / SAMPLE_RATE as f32
}

#[test]
fn any_text_is_survived() {
    let Some(mut model) = load() else { return };
    for nothing in ["", "  \n", "🙂🎉", "…", "***"] {
        assert!(say(&mut model, nothing, Language::English).is_empty(), "{nothing:?}");
    }
    for text in ["你好 hello", "Привет, my friend, ce mai faci?", "a", "7", "ﷺ yes \u{0}\u{202e}", "x_y::z<T>()"] {
        let length = seconds(&say(&mut model, text, Language::Romanian));
        assert!((0.1..15.0).contains(&length), "{text:?}: {length} s");
    }
    let long = "This sentence goes on without any end in sight ".repeat(14);
    let length = seconds(&say(&mut model, &long, Language::English));
    assert!((20.0..70.0).contains(&length), "{length} s");
}

#[tokio::test]
async fn a_text_nobody_waits_for_does_not_hold_up_the_next() {
    if load().is_none() {
        return;
    }
    let engine = SupertonicEngine::new(&root().join("models/tts"), root().join("binaries/ort"));
    engine.prepare().await.unwrap();
    let long = "This sentence goes on without any end in sight ".repeat(60);
    let given_up = engine.synthesize(&long, Language::English, "supertonic-3-F1");
    assert!(tokio::time::timeout(Duration::from_millis(300), given_up).await.is_err());
    // The long one takes ten times as long as this.
    let next = engine.synthesize("Hello.", Language::English, "supertonic-3-F1");
    let sound = tokio::time::timeout(Duration::from_secs(5), next).await.expect("still busy").unwrap();
    assert!(!sound.samples.is_empty());
}

#[test]
fn without_the_runtime_there_is_an_error_that_helps() {
    let nothing = root().join("src");
    let Err(e) = Supertonic::load(&nothing, &nothing) else { panic!("loaded from nothing") };
    assert!(e.to_string().contains("Open Setup repair"), "{e:#}");
}

/// Both share one ONNX Runtime in the process.
#[test]
fn it_works_next_to_the_recogniser_and_after_loading_again() {
    let models = root().join("binaries/parakeet/models");
    let Ok(ears) = SttClient::new(&models, &root().join("binaries/ort")) else { return eprintln!("skipped: the recogniser is not installed") };
    let Some(mut model) = load() else { return };
    let hear = |model: &mut Supertonic, text: &str| {
        let samples = say(model, text, Language::English);
        let pcm = playable(&Pcm { samples, sample_rate: SAMPLE_RATE, channels: 1 }, 16_000).unwrap();
        ears.transcribe(&pcm, 16_000, 1).unwrap().to_lowercase()
    };
    assert!(hear(&mut model, "I was thinking about the garden.").contains("thinking about the garden"));
    drop(model);
    let mut again = load().unwrap();
    assert!(hear(&mut again, "The weather is lovely today.").contains("weather is lovely"));
}

#[cfg(target_os = "linux")]
fn memory_mb() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|l| l.starts_with("VmRSS")).unwrap();
    line.split_whitespace().nth(1).unwrap().parse::<usize>().unwrap() / 1024
}

/// Alone in its process, because the other tests load models too: `cargo test -- --ignored`.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "measures the memory of the whole process"]
fn its_memory_is_given_back() {
    let Some(mut model) = load() else { return };
    say(&mut model, "I was thinking about the garden.", Language::English);
    let loaded = memory_mb();
    drop(model);
    assert!(memory_mb() + 300 < loaded, "{} of {loaded} MB left", memory_mb());
}

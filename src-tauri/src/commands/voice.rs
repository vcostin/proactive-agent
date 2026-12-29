use super::*;
use crate::audio::supertonic::{files, voices};
use crate::audio::{voice_catalog, Speaker, SpeechPiece};
use crate::memory::Role;

/// Download a voice into `models/tts/`. Emits `download_progress` meanwhile. Does not change
/// which voice speaks. `accept_license` is what the user has just agreed to, if the voice asks
/// for it; without, such a voice is refused.
#[tauri::command]
pub async fn download_curated_voice(
    voice_id: String,
    accept_license: bool,
    config: State<'_, SharedConfig>,
    app_handle: tauri::AppHandle,
) -> CmdResult<()> {
    let tts_dir = config.read().await.models_dir.join("tts");
    download_voice(&voice_id, accept_license, &tts_dir, &app_handle).await
}

async fn download_voice(
    voice_id: &str,
    accept_license: bool,
    tts_dir: &std::path::Path,
    app_handle: &tauri::AppHandle,
) -> CmdResult<()> {
    match voices::find(voice_id) {
        Some(voice) => download_natural(voice, accept_license, tts_dir, app_handle).await,
        None => download_simple(voice_id, tts_dir, app_handle).await,
    }
}

async fn download_natural(
    voice: &'static voices::Voice,
    accept_license: bool,
    tts_dir: &std::path::Path,
    app_handle: &tauri::AppHandle,
) -> CmdResult<()> {
    let dir = files::dir(tts_dir);
    if accept_license {
        files::accept_license(&dir).map_err(|e| format!("Could not write to disk: {e}"))?;
    } else if !files::license_accepted(&dir) {
        return Err("Agree to the terms of use of this voice first.".into());
    }
    let mut progress = |downloaded, total| {
        let _ = app_handle.emit(
            "download_progress",
            DownloadProgress {
                filename: voice.label.to_string(),
                downloaded,
                total,
                done: downloaded >= total,
                voice_id: Some(voice.id.to_string()),
            },
        );
    };
    let client = crate::setup::download::client().map_err(to_cmd_err)?;
    files::download(&client, &dir, voice, &mut progress).await.map_err(to_cmd_err)
}

async fn download_simple(
    voice_id: &str,
    tts_dir: &std::path::Path,
    app_handle: &tauri::AppHandle,
) -> CmdResult<()> {
    let handle = app_handle.clone();
    let id = voice_id.to_string();
    let dir = tts_dir.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let fetcher = crate::audio::HttpVoiceFileFetcher::new()?;
        crate::audio::download_curated_piper_voice(&id, &dir, &fetcher, |p| {
            let _ = handle.emit(
                "download_progress",
                DownloadProgress {
                    filename: p.filename,
                    downloaded: p.downloaded,
                    total: p.total,
                    done: p.done,
                    voice_id: Some(p.voice_id),
                },
            );
        })
    })
    .await
    .map_err(|e| format!("download task join: {e}"))?
}

/// The license of the natural voices, with its notices.
#[tauri::command]
pub fn get_voice_license() -> String {
    format!("{}\n\n{}", files::NOTICE, files::LICENSE)
}

/// The voices the app offers, with what is installed, for Settings.
#[tauri::command]
pub async fn list_curated_voices(
    config: State<'_, SharedConfig>,
) -> CmdResult<Vec<crate::audio::CuratedPiperVoice>> {
    Ok(voice_catalog::list_voices(&config.read().await.models_dir.join("tts")))
}

/// The selected voice. If its files are missing, the default voice speaks.
#[tauri::command]
pub async fn get_tts_voice(config: State<'_, SharedConfig>) -> CmdResult<String> {
    let cfg = config.read().await;
    Ok(cfg.tts_voice_id.clone())
}

/// Persist an installed curated voice as the Voice output selection.
/// Does not change mute state — mute remains a frontend/speak gate.
#[tauri::command]
pub async fn set_tts_voice(
    voice_id: String,
    config: State<'_, SharedConfig>,
    app_handle: tauri::AppHandle,
) -> CmdResult<()> {
    let tts_dir = {
        let cfg = config.read().await;
        cfg.models_dir.join("tts")
    };
    voice_catalog::ensure_selectable(&tts_dir, &voice_id)?;

    let mut cfg = config.write().await;
    cfg.tts_voice_id = voice_id;
    let config_path = app_handle
        .path()
        .app_config_dir()
        .map_err(|e| format!("config dir: {e}"))?
        .join("config.json");
    cfg.save(&config_path).map_err(|e| format!("save config: {e}"))?;
    Ok(())
}

/// Speak a sample with a voice, downloading it first when needed. Returns when the sample has
/// been played. Does not change the selected voice. `locale` is that of the system.
#[tauri::command]
pub async fn preview_voice(
    voice_id: String,
    accept_license: bool,
    locale: Option<String>,
    config: State<'_, SharedConfig>,
    speaker: State<'_, Speaker>,
    agent: State<'_, SharedAgent>,
    app_handle: tauri::AppHandle,
) -> CmdResult<()> {
    let tts_dir = config.read().await.models_dir.join("tts");
    if voice_catalog::ensure_selectable(&tts_dir, &voice_id).is_err() {
        download_voice(&voice_id, accept_license, &tts_dir, &app_handle).await?;
    }
    let sample = match voices::find(&voice_id) {
        Some(_) => {
            let recent = get_agent(&agent).ok().and_then(|a| a.memory().recent_turns(20).ok()).unwrap_or_default();
            let written = recent.iter().rev().filter(|t| t.role == Role::User).map(|t| t.content.as_str());
            voices::sample(voices::sample_language(written, locale.as_deref()))
        }
        None => voices::SAMPLE_ENGLISH,
    };
    speaker.preview(&voice_id, sample).await.map_err(|e| format!("The voice could not be played: {e:#}"))
}

/// The answer to `message` will be read aloud: a voice that has to load first can begin now.
#[tauri::command]
pub async fn prepare_speech(message: String, config: State<'_, SharedConfig>, speaker: State<'_, Speaker>) -> CmdResult<()> {
    let voice_id = config.read().await.tts_voice_id.clone();
    speaker.prepare(&voice_id, &message);
    Ok(())
}

/// A reply is about to be read aloud. Ends the reading of the one before it, and returns the
/// number that its pieces are sent with.
#[tauri::command]
pub async fn begin_reply_speech(config: State<'_, SharedConfig>, speaker: State<'_, Speaker>) -> CmdResult<u64> {
    let voice_id = config.read().await.tts_voice_id.clone();
    speaker.begin_reply(&voice_id).map_err(|e| format!("{e:#}"))
}

/// The next pieces of a reply, in the order in which they are to be heard. Returns at once.
/// Pieces of a reply that is no longer read aloud are ignored.
#[tauri::command]
pub async fn add_reply_speech(
    reply: u64,
    pieces: Vec<SpeechPiece>,
    last: bool,
    speaker: State<'_, Speaker>,
) -> CmdResult<()> {
    speaker.add(reply, pieces, last).map_err(|e| format!("{e:#}"))
}

/// Speak a message of its own. If a reply is being read, it comes after the current sentence.
#[tauri::command]
pub async fn speak_next(
    pieces: Vec<SpeechPiece>,
    config: State<'_, SharedConfig>,
    speaker: State<'_, Speaker>,
) -> CmdResult<()> {
    let voice_id = config.read().await.tts_voice_id.clone();
    speaker.say_next(&voice_id, pieces).map_err(|e| format!("{e:#}"))
}

/// Start microphone capture and STT loop.
/// Capture lifecycle (thread, channel, stop flag) lives in VoiceSession.
/// Transcripts arrive as `voice_transcript` Tauri events.
#[tauri::command]
pub async fn start_voice_input(
    voice_session: State<'_, SharedVoiceSession>,
    audio_energy: State<'_, SharedAudioEnergy>,
    stt_engine: State<'_, SharedSttEngine>,
    speaker: State<'_, Speaker>,
    app_handle: tauri::AppHandle,
) -> CmdResult<()> {
    let stt = stt_engine
        .inner()
        .lock()
        .map_err(|_| "STT engine lock poisoned".to_string())?
        .clone()
        .ok_or("Voice input is not set up yet. Open Setup repair to install speech recognition.")?;

    // Stop any existing session (remount / restart safe).
    if let Ok(mut g) = voice_session.inner().lock() {
        if let Some(mut prev) = g.take() {
            prev.stop();
        }
    }

    // Soft-fail diagnostics use [STT]; capture lifecycle uses [AUDIO]
    // (see DebugEventSessionLog).
    let log: Arc<dyn crate::audio::SessionLog> =
        Arc::new(crate::audio::DebugEventSessionLog::new(app_handle.clone()));

    let energy_arc = audio_energy.inner().clone();
    let (session, started) = crate::audio::VoiceSession::start(
        Box::new(crate::audio::CpalCaptureBackend),
        energy_arc,
        log,
        Some(stt.clone()),
    )
    .map_err(|e| format!("Could not start voice input: {e}"))?;

    if let Ok(mut g) = voice_session.inner().lock() {
        *g = Some(session);
    }

    tauri::async_runtime::spawn(crate::audio::run_stt_loop(
        started.audio_rx,
        stt,
        started.sample_rate,
        started.channels,
        {
            let playback = speaker.gate();
            move || playback.is_audible()
        },
        app_handle,
    ));

    Ok(())
}

/// Current mic energy level (0.0–1.0) for the waveform visualiser.
#[tauri::command]
pub fn get_audio_energy(energy: State<'_, SharedAudioEnergy>) -> f32 {
    use std::sync::atomic::Ordering;
    f32::from_bits(energy.load(Ordering::Relaxed))
}

#[tauri::command]
pub async fn stop_voice_input(
    voice_session: State<'_, SharedVoiceSession>,
) -> CmdResult<()> {
    if let Ok(mut g) = voice_session.inner().lock() {
        if let Some(mut session) = g.take() {
            session.stop();
        }
    }
    Ok(())
}

/// Stop reading the reply aloud, or with `everything` also a reminder being spoken, for example
/// when voice output is switched off.
#[tauri::command]
pub fn stop_speaking(everything: bool, speaker: State<'_, Speaker>) {
    if everything {
        speaker.stop();
    } else {
        speaker.stop_reply();
    }
}

use super::*;
use crate::audio::{Speaker, SpeechPiece};

/// Download a curated Piper voice (onnx + json) into `models/tts/`.
/// Emits `download_progress` while fetching. Does not change `tts_voice_id`.
#[tauri::command]
pub async fn download_curated_voice(
    voice_id: String,
    config: State<'_, SharedConfig>,
    app_handle: tauri::AppHandle,
) -> CmdResult<()> {
    let tts_dir = {
        let cfg = config.read().await;
        cfg.models_dir.join("tts")
    };
    download_curated_voice_emitting(&voice_id, &tts_dir, &app_handle).await
}

async fn download_curated_voice_emitting(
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

/// Curated Piper shortlist with installed vs available state for Settings/Voice.
#[tauri::command]
pub async fn list_curated_voices(
    config: State<'_, SharedConfig>,
) -> CmdResult<Vec<crate::audio::CuratedPiperVoice>> {
    let tts_dir = {
        let cfg = config.read().await;
        cfg.models_dir.join("tts")
    };
    Ok(crate::audio::list_curated_piper_voices(&tts_dir))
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
    crate::audio::ensure_selectable_piper_voice(&tts_dir, &voice_id)?;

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

/// Speak a sample with a curated voice, downloading it first when needed. Returns when the
/// sample has been played. Does not change the selected voice.
#[tauri::command]
pub async fn preview_voice(
    voice_id: String,
    config: State<'_, SharedConfig>,
    speaker: State<'_, Speaker>,
    app_handle: tauri::AppHandle,
) -> CmdResult<()> {
    let tts_dir = config.read().await.models_dir.join("tts");
    if !crate::audio::piper_voice_pair_present(&tts_dir, &voice_id) {
        download_curated_voice_emitting(&voice_id, &tts_dir, &app_handle).await?;
    }
    speaker.preview(&voice_id).await.map_err(|e| format!("The voice could not be played: {e:#}"))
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

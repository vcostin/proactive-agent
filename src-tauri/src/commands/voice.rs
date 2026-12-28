use super::*;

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

/// Currently selected Piper voice id (may fall back at speak time if files missing).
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

/// Preview a curated Piper voice with the fixed sample sentence.
/// Downloads the voice first when not installed. Does not change `tts_voice_id`.
/// Replaces any in-flight Piper playback.
#[tauri::command]
pub async fn preview_voice(
    voice_id: String,
    piper_speak: State<'_, SharedPiperSpeak>,
    app_handle: tauri::AppHandle,
) -> CmdResult<()> {
    let speak = piper_speak.inner().clone();
    let handle = app_handle.clone();
    tauri::async_runtime::spawn(async move {
        let fetcher = match crate::audio::HttpVoiceFileFetcher::new() {
            Ok(f) => f,
            Err(e) => {
                crate::monitor::emit_debug_event(
                    &handle,
                    &crate::monitor::new_event_log(),
                    "[AUDIO]",
                    format!("TTS preview fetcher failed: {e}"),
                )
                .await;
                return;
            }
        };
        let progress_handle = handle.clone();
        match speak
            .preview(&voice_id, &fetcher, |p| {
                let _ = progress_handle.emit(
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
            .await
        {
            Ok(()) => {
                crate::monitor::emit_debug_event(
                    &handle,
                    &crate::monitor::new_event_log(),
                    "[AUDIO]",
                    "TTS preview done",
                )
                .await;
            }
            Err(e) => {
                crate::monitor::emit_debug_event(
                    &handle,
                    &crate::monitor::new_event_log(),
                    "[AUDIO]",
                    format!("TTS preview failed: {e}"),
                )
                .await;
            }
        }
    });
    Ok(())
}

/// Speak `text` through the default audio output using Piper TTS.
/// Fire-and-forget — returns immediately, audio plays in the background.
/// Uses the configured Piper voice id (falls back to the default when files are missing).
/// Starting speak replaces any in-flight Piper playback.
#[tauri::command]
pub async fn speak_text(
    text: String,
    config: State<'_, SharedConfig>,
    piper_speak: State<'_, SharedPiperSpeak>,
) -> CmdResult<()> {
    // Guard against unbounded piper stdin input
    const MAX_TTS_BYTES: usize = 4 * 1024;
    if text.len() > MAX_TTS_BYTES {
        return Err(format!(
            "text too long for TTS ({} bytes, max {MAX_TTS_BYTES})",
            text.len()
        ));
    }

    let voice_id = {
        let cfg = config.read().await;
        cfg.tts_voice_id.clone()
    };

    let speak = piper_speak.inner().clone();
    tauri::async_runtime::spawn(async move {
        let _ = speak.speak(&text, &voice_id).await;
    });
    Ok(())
}

/// Start microphone capture and STT loop.
/// Capture lifecycle (thread, channel, stop flag) lives in VoiceSession.
/// Transcripts arrive as `voice_transcript` Tauri events.
#[tauri::command]
pub async fn start_voice_input(
    voice_session: State<'_, SharedVoiceSession>,
    audio_energy: State<'_, SharedAudioEnergy>,
    stt_engine: State<'_, SharedSttEngine>,
    piper_speak: State<'_, SharedPiperSpeak>,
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
            let playback = piper_speak.gate();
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

/// Stop speaking immediately, for example when voice output is switched off.
#[tauri::command]
pub fn stop_speaking(piper_speak: State<'_, SharedPiperSpeak>) {
    piper_speak.stop();
}

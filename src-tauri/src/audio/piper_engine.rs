//! Piper: one process per piece of text, which writes a WAV file.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use tokio::io::AsyncWriteExt;

use super::language::Language;
use super::piper_voice::piper_voice_pair_present;
use super::speech_engine::{Pcm, SpeechEngine};

pub struct PiperEngine {
    tts_dir: PathBuf,
    /// Set in tests. Otherwise looked up each time, because Setup can install it at any moment.
    binary: Option<PathBuf>,
}

impl PiperEngine {
    /// `tts_dir` holds a `.onnx` and a `.onnx.json` file for each voice.
    pub fn new(tts_dir: PathBuf) -> Self {
        Self { tts_dir, binary: None }
    }
}

/// Removed however the work ends.
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[async_trait]
impl SpeechEngine for PiperEngine {
    fn has_voice(&self, voice_id: &str) -> bool {
        piper_voice_pair_present(&self.tts_dir, voice_id)
    }

    async fn synthesize(&self, text: &str, _: Language, voice_id: &str) -> Result<Pcm> {
        let binary = match &self.binary {
            Some(path) => path.clone(),
            None => find_piper()?,
        };
        // Before the process, so that it is removed after the process has been ended.
        let wav = TempFile(std::env::temp_dir().join(format!("proactive_tts-{}.wav", uuid::Uuid::new_v4())));
        let mut child = command(&binary)
            .arg("--model")
            .arg(self.tts_dir.join(format!("{voice_id}.onnx")))
            .arg("--output_file")
            .arg(&wav.0)
            .args(["--sentence_silence", "0.2"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context("Piper could not be started")?;

        // Each line would be a recording of its own, and only the last one would be kept.
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ") + "\n";
        if let Some(mut stdin) = child.stdin.take() {
            // If it ended early, its exit status says more than the broken pipe.
            let _ = stdin.write_all(line.as_bytes()).await;
        }
        let output = child.wait_with_output().await?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            bail!("Piper failed ({}): {}", output.status, said.lines().last().unwrap_or("no message"));
        }
        read_wav(&tokio::fs::read(&wav.0).await.context("Piper wrote no sound")?)
    }
}

fn command(binary: &Path) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(binary);
    // Run from its own folder, so that its libraries and espeak-ng-data are found.
    let Some(dir) = binary.parent() else { return cmd };
    cmd.current_dir(dir);
    let variable = if cfg!(target_os = "windows") {
        "PATH"
    } else if cfg!(target_os = "macos") {
        "DYLD_LIBRARY_PATH"
    } else {
        "LD_LIBRARY_PATH"
    };
    let current = std::env::var_os(variable).unwrap_or_default();
    let others = std::env::split_paths(&current).filter(|p| !p.as_os_str().is_empty());
    if let Ok(joined) = std::env::join_paths(std::iter::once(dir.to_path_buf()).chain(others)) {
        cmd.env(variable, joined);
    }
    cmd
}

fn find_piper() -> Result<PathBuf> {
    if let Some(p) = crate::find_sidecar("piper") {
        return Ok(p);
    }
    let bin_dir = crate::binaries_dir().join("piper");
    ["piper.exe", "piper"]
        .iter()
        .map(|name| bin_dir.join(name))
        .find(|p| p.metadata().is_ok_and(|m| m.len() > 1024))
        .context("Piper is not installed. Open Setup repair to install it.")
}

/// 16-bit PCM, with the rate and channels from the header.
fn read_wav(wav: &[u8]) -> Result<Pcm> {
    let mut format = None;
    let mut rest = wav.get(12..).unwrap_or_default();
    while rest.len() >= 8 {
        let (header, body) = rest.split_at(8);
        let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        let chunk = &body[..size.min(body.len())];
        match &header[..4] {
            b"fmt " if chunk.len() >= 16 => {
                let channels = u16::from_le_bytes([chunk[2], chunk[3]]);
                let rate = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
                format = Some((rate, channels));
            }
            b"data" => {
                let Some((sample_rate, channels)) = format.filter(|&(r, c)| r > 0 && c > 0) else { break };
                let samples =
                    chunk.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
                return Ok(Pcm { samples, sample_rate, channels });
            }
            _ => {}
        }
        // Chunks are padded to an even length.
        rest = body.get(size + size % 2..).unwrap_or_default();
    }
    bail!("Piper wrote a file without sound")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(sample_rate: u32, channels: u16, extra_chunk: bool, samples: &[i16]) -> Vec<u8> {
        let mut w = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        w.extend(16u32.to_le_bytes());
        w.extend(1u16.to_le_bytes());
        w.extend(channels.to_le_bytes());
        w.extend(sample_rate.to_le_bytes());
        w.extend((sample_rate * channels as u32 * 2).to_le_bytes());
        w.extend((channels * 2).to_le_bytes());
        w.extend(16u16.to_le_bytes());
        if extra_chunk {
            w.extend(b"LIST\x03\0\0\0abc\0");
        }
        w.extend(b"data");
        w.extend((samples.len() as u32 * 2).to_le_bytes());
        w.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
        w
    }

    #[test]
    fn the_wav_header_gives_rate_and_channels() {
        for (rate, channels, extra) in [(22_050, 1, false), (48_000, 2, true)] {
            let pcm = read_wav(&wav(rate, channels, extra, &[0, 16_384, -16_384, 32_767])).unwrap();
            assert_eq!((pcm.sample_rate, pcm.channels), (rate, channels));
            assert_eq!(pcm.samples[..3], [0.0, 0.5, -0.5]);
        }
    }

    #[test]
    fn a_damaged_file_is_an_error() {
        let good = wav(22_050, 1, false, &[1; 100]);
        assert!(read_wav(&[]).is_err());
        assert!(read_wav(&good[..40]).is_err());
        assert_eq!(read_wav(&good[..64]).unwrap().samples.len(), 10, "cut short");
    }

    /// A script in place of Piper. `$out` is the file it should write.
    #[cfg(unix)]
    fn scripted(body: &str) -> (PiperEngine, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("pa-piper-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        // Written beside and renamed: a file still open for writing cannot be run.
        let binary = dir.join("piper");
        std::fs::write(dir.join("new"), format!("#!/bin/sh\nout=$4\necho \"$out\" > out\necho $$ > pid\n{body}\n")).unwrap();
        std::fs::set_permissions(dir.join("new"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(dir.join("new"), &binary).unwrap();
        (PiperEngine { tts_dir: dir.clone(), binary: Some(binary) }, dir)
    }

    #[cfg(unix)]
    fn left_behind(dir: &Path) -> bool {
        Path::new(std::fs::read_to_string(dir.join("out")).unwrap().trim()).exists()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_temporary_file_is_removed_on_success_and_on_failure() {
        let (engine, dir) = scripted("cat > said; cp sound.wav \"$out\"");
        std::fs::write(dir.join("sound.wav"), wav(16_000, 1, false, &[5; 8])).unwrap();
        let pcm = engine.synthesize("One line.\nAnd  another.", Language::English, "v").await.unwrap();
        assert_eq!((pcm.sample_rate, pcm.samples.len()), (16_000, 8));
        assert_eq!(std::fs::read_to_string(dir.join("said")).unwrap(), "One line. And another.\n");
        assert!(!left_behind(&dir));
        std::fs::remove_dir_all(&dir).unwrap();

        let (engine, dir) = scripted("echo x > \"$out\"; echo 'bad model' >&2; exit 3");
        let error = engine.synthesize("Hello.", Language::English, "v").await.unwrap_err().to_string();
        assert!(error.contains("bad model"), "{error}");
        assert!(!left_behind(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn cancelling_ends_the_process_and_removes_the_file() {
        let (engine, dir) = scripted("echo x > \"$out\"; touch ready; exec sleep 60");
        let work = tokio::spawn(async move { engine.synthesize("Hello.", Language::English, "v").await });
        while !dir.join("ready").exists() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert!(left_behind(&dir));
        work.abort();
        assert!(work.await.unwrap_err().is_cancelled());
        assert!(!left_behind(&dir));

        let pid = std::fs::read_to_string(dir.join("pid")).unwrap();
        let running = || {
            std::fs::read_to_string(format!("/proc/{}/stat", pid.trim())).is_ok_and(|s| !s.contains(") Z"))
        };
        for _ in 0..200 {
            if !running() { break }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert!(!running());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

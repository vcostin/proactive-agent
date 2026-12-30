//! The files of Supertonic 3 on disk: about 398 MB that all its voices share, and 0.3 MB for
//! each voice. They are kept in `models/tts/supertonic-3/`, arranged as in the repository.

use std::path::{Path, PathBuf};

use reqwest::Client;

use super::voices::Voice;
use crate::platform::pins::{self, Pin};
use crate::setup::download::{self, sha256_file, DownloadError, Job};

/// Used by every voice.
pub const MODEL: [Pin; 5] = [
    pins::SUPERTONIC_UNICODE_INDEXER,
    pins::SUPERTONIC_DURATION_PREDICTOR,
    pins::SUPERTONIC_TEXT_ENCODER,
    pins::SUPERTONIC_VOCODER,
    pins::SUPERTONIC_VECTOR_ESTIMATOR,
];

/// The model may only be passed on together with these, and its users have to agree to the
/// restrictions on use.
pub const LICENSE: &str = include_str!("../../../licenses/supertonic-3/LICENSE.txt");
pub const NOTICE: &str = include_str!("../../../licenses/supertonic-3/NOTICE.txt");

pub fn dir(tts_dir: &Path) -> PathBuf {
    tts_dir.join("supertonic-3")
}

/// `dir/onnx/vocoder.onnx` for `https://.../onnx/vocoder.onnx`.
pub fn path(dir: &Path, pin: &Pin) -> PathBuf {
    let mut parts = pin.url.rsplit('/');
    let (file, folder) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    dir.join(folder).join(file)
}

/// A file gets its name only once its contents have been checked, so the size is enough here.
fn present(dir: &Path, pin: &Pin) -> bool {
    std::fs::metadata(path(dir, pin)).is_ok_and(|m| m.is_file() && m.len() == pin.size)
}

fn needed(voice: &Voice) -> impl Iterator<Item = Pin> {
    MODEL.into_iter().chain([voice.pin])
}

/// How much is still to be downloaded before `voice` can speak. 0 when it is installed.
pub fn missing_bytes(dir: &Path, voice: &Voice) -> u64 {
    needed(voice).filter(|pin| !present(dir, pin)).map(|pin| pin.size).sum()
}

pub fn installed(dir: &Path, voice: &Voice) -> bool {
    missing_bytes(dir, voice) == 0
}

fn license_path(dir: &Path) -> PathBuf {
    dir.join("LICENSE.txt")
}

/// The license is put next to the model when the user agrees to it, not before.
pub fn license_accepted(dir: &Path) -> bool {
    license_path(dir).is_file()
}

pub fn accept_license(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("NOTICE.txt"), NOTICE)?;
    std::fs::write(license_path(dir), LICENSE)
}

/// The name under which [`download`] can be cancelled.
pub const JOB: &str = "supertonic-3";

/// Download what `voice` lacks. One progress for all of it: (bytes there, bytes needed). After
/// an interruption it goes on where it stopped, and until the last file is there the voice
/// does not count as installed.
pub async fn download(
    client: &Client,
    dir: &Path,
    voice: &Voice,
    progress: &mut (dyn FnMut(u64, u64) + Send),
) -> Result<(), DownloadError> {
    fetch_all(client, dir, &needed(voice).collect::<Vec<_>>(), JOB, progress).await
}

async fn fetch_all(
    client: &Client,
    dir: &Path,
    pins: &[Pin],
    job: &str,
    progress: &mut (dyn FnMut(u64, u64) + Send),
) -> Result<(), DownloadError> {
    let job = Job::start(job)?;
    let missing: Vec<&Pin> = pins.iter().filter(|pin| !present(dir, pin)).collect();
    let total: u64 = missing.iter().map(|pin| pin.size).sum();
    let partly: u64 = missing.iter().map(|pin| download::partial_bytes(&path(dir, pin), pin)).sum();
    // Rather than after 300 MB.
    download::check_space(dir, total.saturating_sub(partly))?;
    let mut done = 0;
    for pin in missing {
        download::fetch(client, pin, &path(dir, pin), &job, &mut |now, _| progress(done + now, total)).await?;
        done += pin.size;
    }
    Ok(())
}

/// Loading has failed with `error`. Files whose contents are not what was downloaded are
/// deleted, so that the voice no longer counts as installed and can be downloaded again.
pub fn explain_failure(dir: &Path, pins: &[Pin], error: anyhow::Error) -> anyhow::Error {
    let mut damaged = false;
    for pin in pins {
        let path = path(dir, pin);
        // Gone since it was looked up, most likely deleted here for the sentence before.
        damaged |= !path.exists();
        if path.is_file() && sha256_file(&path).is_ok_and(|hash| hash != pin.sha256) {
            damaged |= std::fs::remove_file(&path).is_ok();
        }
    }
    if damaged {
        eprintln!("[SPEECH] damaged voice files: {error:#}");
        return anyhow::anyhow!("The files of this voice are damaged. Download it again in Settings.");
    }
    error
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::supertonic::voices::VOICES;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("pa-supertonic-{}", uuid::Uuid::new_v4())))
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Serves `contents` for each path, and answers 503 for those without.
    async fn serve(files: Vec<(&'static str, Option<&'static str>)>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut request = [0u8; 2048];
                let n = socket.read(&mut request).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..n]).into_owned();
                let asked = request.split_whitespace().nth(1).unwrap_or_default();
                let answer = match files.iter().find(|(path, _)| *path == asked) {
                    Some((_, Some(body))) => format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()),
                    _ => "HTTP/1.1 503 Busy\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
                };
                let _ = socket.write_all(answer.as_bytes()).await;
            }
        });
        url
    }

    fn pin(server: &str, path: &str, body: &str) -> Pin {
        use sha2::{Digest, Sha256};
        let hash: String = Sha256::digest(body).iter().map(|b| format!("{b:02x}")).collect();
        Pin {
            version: "1",
            url: Box::leak(format!("{server}{path}").into_boxed_str()),
            sha256: Box::leak(hash.into_boxed_str()),
            size: body.len() as u64,
        }
    }

    #[tokio::test]
    async fn an_interrupted_download_goes_on_with_one_progress_for_everything() {
        let temp = Temp::new();
        let (a, b, c) = ("model one", "model two!", "a voice");
        let broken = serve(vec![("/onnx/a", Some(a)), ("/onnx/b", None)]).await;
        let pins = |server: &str| [pin(server, "/onnx/a", a), pin(server, "/onnx/b", b), pin(server, "/voice_styles/c", c)];
        let client = download::client().unwrap();

        let failed = fetch_all(&client, &temp.0, &pins(&broken), "supertonic-test-1", &mut |_, _| {}).await;
        assert!(matches!(failed, Err(DownloadError::Network(_))));
        assert!(temp.0.join("onnx/a").is_file() && !temp.0.join("onnx/b").exists());

        // The first file is not asked for again: this server does not have it.
        let working = serve(vec![("/onnx/b", Some(b)), ("/voice_styles/c", Some(c))]).await;
        let mut seen = Vec::new();
        fetch_all(&client, &temp.0, &pins(&working), "supertonic-test-1", &mut |now, total| seen.push((now, total))).await.unwrap();
        assert_eq!(std::fs::read_to_string(temp.0.join("voice_styles/c")).unwrap(), c);
        assert!(seen.is_sorted() && seen.iter().all(|(_, total)| *total == 17), "{seen:?}");
        assert_eq!(seen.last(), Some(&(17, 17)));
    }

    #[test]
    fn a_voice_is_installed_only_with_every_file() {
        let temp = Temp::new();
        let voice = &VOICES[0];
        let all: Vec<Pin> = needed(voice).collect();
        assert_eq!(missing_bytes(&temp.0, voice), all.iter().map(|p| p.size).sum::<u64>());
        for pin in &all {
            assert!(!installed(&temp.0, voice));
            let path = path(&temp.0, pin);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            // Takes no space on disk.
            std::fs::File::create(path).unwrap().set_len(pin.size).unwrap();
        }
        assert!(installed(&temp.0, voice));
        // Another one only lacks its own file.
        assert_eq!(missing_bytes(&temp.0, &VOICES[1]), VOICES[1].pin.size);
    }

    #[test]
    fn damaged_files_are_removed_and_can_be_downloaded_again() {
        let temp = Temp::new();
        let damaged = path(&temp.0, &VOICES[0].pin);
        std::fs::create_dir_all(damaged.parent().unwrap()).unwrap();
        std::fs::write(&damaged, "not a voice").unwrap();
        let explain = || explain_failure(&temp.0, &[VOICES[0].pin], anyhow::anyhow!("bad file")).to_string();
        assert!(explain().contains("Download it again"));
        assert!(!damaged.exists());
        assert!(explain().contains("Download it again"), "the next sentence finds it gone");
        assert_eq!(explain_failure(&temp.0, &[], anyhow::anyhow!("no memory")).to_string(), "no memory");
    }

    #[test]
    fn agreeing_puts_the_license_next_to_the_model() {
        let temp = Temp::new();
        assert!(!license_accepted(&temp.0));
        accept_license(&temp.0).unwrap();
        assert!(license_accepted(&temp.0));
        assert!(LICENSE.contains("Attachment A") && NOTICE.contains("Copyright (c) 2026 Supertone Inc."));
    }
}

//! Downloads and installs against a local HTTP server standing in for GitHub
//! and Hugging Face.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::download::{self, fetch, partial_path, DownloadError, Job};
use super::install::{install, install_state, InstallState};
use crate::platform::pins::Pin;
use crate::platform::{
    ArchiveLayout, ArtifactDef, ArtifactRoot, ArtifactSource, LayoutRoots, VerifyRule,
};

// ── Fake server ──────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum Behaviour {
    Serve,
    /// Ignore `Range` and send the whole file.
    IgnoreRange,
    /// Send this many bytes of the response, then drop the connection.
    CutAfter(usize),
    /// Send this many bytes, then nothing more, keeping the connection open.
    StallAfter(usize),
}

struct Server {
    url: String,
    behaviour: Arc<Mutex<Behaviour>>,
    /// The `Range` header of every request, "" when absent.
    ranges: Arc<Mutex<Vec<String>>>,
}

impl Server {
    async fn start(body: Vec<u8>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let behaviour = Arc::new(Mutex::new(Behaviour::Serve));
        let ranges = Arc::new(Mutex::new(Vec::new()));
        let (b, r, body) = (behaviour.clone(), ranges.clone(), Arc::new(body));
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let (b, r, body) = (b.clone(), r.clone(), body.clone());
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let mut buf = [0u8; 1024];
                    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                        match socket.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => request.extend_from_slice(&buf[..n]),
                        }
                    }
                    let range = String::from_utf8_lossy(&request)
                        .lines()
                        .find_map(|l| {
                            let (name, value) = l.split_once(':')?;
                            name.eq_ignore_ascii_case("range")
                                .then(|| value.trim().to_string())
                        })
                        .unwrap_or_default();
                    r.lock().unwrap().push(range.clone());
                    let behaviour = *b.lock().unwrap();
                    let start: usize = range
                        .strip_prefix("bytes=")
                        .and_then(|v| v.trim_end_matches('-').parse().ok())
                        .filter(|_| behaviour != Behaviour::IgnoreRange)
                        .unwrap_or(0);
                    let rest = &body[start.min(body.len())..];
                    let head = if start > 0 {
                        format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{}/{}\r\n",
                            body.len() - 1,
                            body.len()
                        )
                    } else {
                        "HTTP/1.1 200 OK\r\n".to_string()
                    };
                    let head = format!(
                        "{head}Content-Length: {}\r\nConnection: close\r\n\r\n",
                        rest.len()
                    );
                    let _ = socket.write_all(head.as_bytes()).await;
                    match behaviour {
                        Behaviour::CutAfter(n) => {
                            let _ = socket.write_all(&rest[..n.min(rest.len())]).await;
                        }
                        Behaviour::StallAfter(n) => {
                            let _ = socket.write_all(&rest[..n.min(rest.len())]).await;
                            let _ = socket.flush().await;
                            // Hold the connection until the client gives up.
                            let _ = socket.read(&mut buf).await;
                        }
                        _ => {
                            let _ = socket.write_all(rest).await;
                        }
                    }
                    let _ = socket.shutdown().await;
                });
            }
        });
        Self {
            url,
            behaviour,
            ranges,
        }
    }

    fn set(&self, behaviour: Behaviour) {
        *self.behaviour.lock().unwrap() = behaviour;
    }

    fn requests(&self) -> Vec<String> {
        self.ranges.lock().unwrap().clone()
    }
}

// ── Helpers ──────────────────────────────────────────────────────────────────

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("pa-install-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn roots(&self) -> LayoutRoots {
        LayoutRoots {
            binaries: self.0.join("binaries"),
            models: self.0.join("models"),
        }
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn pin(server: &Server, name: &str, version: &'static str, body: &[u8]) -> Pin {
    Pin {
        version,
        url: leak(format!("{}/{name}", server.url)),
        sha256: leak(
            Sha256::digest(body)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        ),
        size: body.len() as u64,
    }
}

fn payload() -> Vec<u8> {
    (0..3_000_000u32).map(|i| (i % 251) as u8).collect()
}

fn job() -> Job {
    Job::start(&uuid::Uuid::new_v4().to_string()).unwrap()
}

async fn get(pin: &Pin, dest: &Path) -> Result<(), DownloadError> {
    fetch(&download::client().unwrap(), pin, dest, &job(), &mut |_, _| {}).await
}

fn file_def(pin: Pin) -> ArtifactDef {
    ArtifactDef {
        id: "a-file",
        root: ArtifactRoot::Models,
        relative_dir: "",
        filename: "file.bin",
        sidecar_name: false,
        source: ArtifactSource::File(pin),
        verify: VerifyRule::Exists,
        required_for_core: false,
        required_for_stt: false,
    }
}

async fn put(def: &ArtifactDef, roots: &LayoutRoots) -> Result<(), DownloadError> {
    install(&download::client().unwrap(), def, roots, &job(), &mut |_, _| {}).await
}

// ── Download ─────────────────────────────────────────────────────────────────

#[tokio::test]
async fn downloads_verifies_and_renames() {
    let body = payload();
    let server = Server::start(body.clone()).await;
    let pin = pin(&server, "f", "1", &body);
    let temp = Temp::new();
    let dest = temp.0.join("f.bin");

    let mut seen = Vec::new();
    fetch(&download::client().unwrap(), &pin, &dest, &job(), &mut |d, t| seen.push((d, t)))
        .await
        .unwrap();

    assert_eq!(fs::read(&dest).unwrap(), body);
    assert!(!partial_path(&dest, &pin).exists());
    assert_eq!(seen.last(), Some(&(pin.size, pin.size)));
}

#[tokio::test]
async fn a_bad_hash_is_not_installed_and_the_partial_is_deleted() {
    let body = payload();
    let mut tampered = body.clone();
    tampered[1000] ^= 1;
    let server = Server::start(tampered).await;
    let pin = pin(&server, "f", "1", &body);
    let temp = Temp::new();
    let dest = temp.0.join("f.bin");

    assert!(matches!(get(&pin, &dest).await, Err(DownloadError::Corrupt)));
    assert!(!dest.exists());
    assert!(!partial_path(&dest, &pin).exists());
}

#[tokio::test]
async fn an_interrupted_download_resumes_where_it_stopped() {
    let body = payload();
    let server = Server::start(body.clone()).await;
    let pin = pin(&server, "f", "1", &body);
    let temp = Temp::new();
    let dest = temp.0.join("f.bin");

    server.set(Behaviour::CutAfter(1_000_000));
    assert!(matches!(get(&pin, &dest).await, Err(DownloadError::Network(_))));
    assert!(!dest.exists(), "an interrupted download never counts as installed");
    let kept = download::partial_bytes(&dest, &pin);
    assert!(kept > 0 && kept <= 1_000_000, "kept {kept}");

    server.set(Behaviour::Serve);
    get(&pin, &dest).await.unwrap();
    assert_eq!(fs::read(&dest).unwrap(), body);
    assert_eq!(server.requests(), ["".to_string(), format!("bytes={kept}-")]);
}

#[tokio::test]
async fn a_server_that_ignores_the_range_starts_over() {
    let body = payload();
    let server = Server::start(body.clone()).await;
    let pin = pin(&server, "f", "1", &body);
    let temp = Temp::new();
    let dest = temp.0.join("f.bin");

    server.set(Behaviour::CutAfter(1_000_000));
    assert!(get(&pin, &dest).await.is_err());
    server.set(Behaviour::IgnoreRange);
    get(&pin, &dest).await.unwrap();
    assert_eq!(fs::read(&dest).unwrap(), body);
}

#[tokio::test]
async fn cancel_stops_a_stalled_download_and_keeps_the_partial() {
    let body = payload();
    let server = Server::start(body.clone()).await;
    let pin = pin(&server, "f", "1", &body);
    let temp = Temp::new();
    let dest = temp.0.join("f.bin");

    server.set(Behaviour::StallAfter(1_000_000));
    let name = uuid::Uuid::new_v4().to_string();
    let job = Job::start(&name).unwrap();
    assert!(matches!(Job::start(&name), Err(DownloadError::AlreadyRunning)));
    let part = partial_path(&dest, &pin);
    let canceller = tokio::spawn({
        let name = name.clone();
        async move {
            while fs::metadata(&part).map(|m| m.len()).unwrap_or(0) < 1_000_000 {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            Job::cancel(&name);
        }
    });
    let result = fetch(&download::client().unwrap(), &pin, &dest, &job, &mut |_, _| {}).await;
    canceller.await.unwrap();

    assert!(matches!(result, Err(DownloadError::Cancelled)), "{result:?}");
    assert!(!dest.exists());
    assert_eq!(download::partial_bytes(&dest, &pin), 1_000_000);
    drop(job);
    assert!(Job::start(&name).is_ok(), "the name is free again");
}

#[tokio::test]
async fn a_download_that_cannot_fit_is_refused_before_it_starts() {
    let server = Server::start(b"x".to_vec()).await;
    let mut huge = pin(&server, "f", "1", b"x");
    huge.size = u64::MAX / 2;
    let temp = Temp::new();

    let result = get(&huge, &temp.0.join("f.bin")).await;
    assert!(matches!(result, Err(DownloadError::NoSpace { .. })), "{result:?}");
    assert!(server.requests().is_empty());
}

/// `/dev/full` fails every write with "no space left on device".
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_disk_that_fills_up_is_reported_and_nothing_is_installed() {
    let body = payload();
    let server = Server::start(body.clone()).await;
    let pin = pin(&server, "f", "1", &body);
    let temp = Temp::new();
    let dest = temp.0.join("f.bin");
    std::os::unix::fs::symlink("/dev/full", partial_path(&dest, &pin)).unwrap();

    let result = get(&pin, &dest).await;
    assert!(matches!(result, Err(DownloadError::Disk(_))), "{result:?}");
    assert!(!dest.exists());
}

// ── Install records ──────────────────────────────────────────────────────────

#[tokio::test]
async fn a_new_pin_makes_an_installed_file_outdated_until_updated() {
    let (old, new) = (b"old contents".to_vec(), b"new contents!".to_vec());
    let old_server = Server::start(old.clone()).await;
    let new_server = Server::start(new.clone()).await;
    let temp = Temp::new();
    let roots = temp.roots();

    let v1 = file_def(pin(&old_server, "f", "1", &old));
    assert_eq!(install_state(&v1, &roots), InstallState::Missing);
    put(&v1, &roots).await.unwrap();
    assert_eq!(install_state(&v1, &roots), InstallState::Ready);
    put(&v1, &roots).await.unwrap();
    assert_eq!(old_server.requests().len(), 1, "repeating is free");

    let v2 = file_def(pin(&new_server, "f", "2", &new));
    assert_eq!(install_state(&v2, &roots), InstallState::Outdated);
    put(&v2, &roots).await.unwrap();
    assert_eq!(install_state(&v2, &roots), InstallState::Ready);
    assert_eq!(fs::read(roots.resolve(&v2)).unwrap(), new);
}

#[tokio::test]
async fn a_correct_file_without_a_record_is_adopted_without_downloading() {
    let body = payload();
    let server = Server::start(body.clone()).await;
    let def = file_def(pin(&server, "f", "1", &body));
    let temp = Temp::new();
    let roots = temp.roots();
    fs::create_dir_all(&roots.models).unwrap();
    fs::write(roots.resolve(&def), &body).unwrap();

    assert_eq!(install_state(&def, &roots), InstallState::Ready);
    put(&def, &roots).await.unwrap();
    assert!(server.requests().is_empty());

    fs::write(roots.resolve(&def), b"truncated").unwrap();
    assert_eq!(install_state(&def, &roots), InstallState::Outdated);
}

// ── Archives ─────────────────────────────────────────────────────────────────

fn tar_gz(files: &[(&str, &[u8])], links: &[(&str, &str)]) -> Vec<u8> {
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    for (path, data) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o755);
        // Written raw so that a test can use paths the builder would refuse.
        header.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
        header.set_cksum();
        builder.append(&header, *data).unwrap();
    }
    for (path, target) in links {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        builder.append_link(&mut header, path, target).unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

fn llama_def(pin: Pin) -> ArtifactDef {
    ArtifactDef {
        id: "llama-server",
        root: ArtifactRoot::Binaries,
        relative_dir: "",
        filename: "llama-server",
        sidecar_name: true,
        source: ArtifactSource::Archive(pin, ArchiveLayout::Llama),
        verify: VerifyRule::SidecarUsable,
        required_for_core: true,
        required_for_stt: false,
    }
}

fn llama_release(version: &str, lib: &str) -> Vec<u8> {
    let program = format!("#!/bin/sh\necho {version}\n{}", "#".repeat(64));
    tar_gz(
        &[
            ("llama-x/llama-server", program.as_bytes()),
            ("llama-x/llama-bench", b"another tool"),
            (&format!("llama-x/{lib}"), b"library"),
        ],
        &[("llama-x/libllama.so", lib)],
    )
}

#[cfg(unix)]
#[tokio::test]
async fn updating_a_release_replaces_the_whole_directory() {
    use std::os::unix::fs::PermissionsExt;
    let old = llama_release("1", "libllama.so.1");
    let new = llama_release("2", "libllama.so.2");
    let old_server = Server::start(old.clone()).await;
    let new_server = Server::start(new.clone()).await;
    let temp = Temp::new();
    let roots = temp.roots();
    let dir = roots.binaries.join("llama");

    let v1 = llama_def(pin(&old_server, "llama.tar.gz", "1", &old));
    put(&v1, &roots).await.unwrap();
    let server = roots.resolve(&v1);
    assert!(fs::metadata(&server).unwrap().permissions().mode() & 0o111 != 0);
    assert_eq!(fs::read(dir.join("libllama.so")).unwrap(), b"library");
    assert!(!dir.join("llama-bench").exists());
    assert_eq!(install_state(&v1, &roots), InstallState::Ready);

    let v2 = llama_def(pin(&new_server, "llama.tar.gz", "2", &new));
    assert_eq!(install_state(&v2, &roots), InstallState::Outdated);
    put(&v2, &roots).await.unwrap();
    assert_eq!(install_state(&v2, &roots), InstallState::Ready);
    assert!(dir.join("libllama.so.2").exists());
    assert!(!dir.join("libllama.so.1").exists(), "no mixed libraries");
    let leftovers: Vec<_> = fs::read_dir(&roots.binaries)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(leftovers, ["llama"]);
}

#[cfg(unix)]
#[tokio::test]
async fn a_bad_package_leaves_the_previous_install_alone() {
    let good = llama_release("1", "libllama.so.1");
    let empty = tar_gz(&[("llama-x/README", b"nothing here")], &[]);
    let good_server = Server::start(good.clone()).await;
    let bad_server = Server::start(empty.clone()).await;
    let temp = Temp::new();
    let roots = temp.roots();

    let v1 = llama_def(pin(&good_server, "llama.tar.gz", "1", &good));
    put(&v1, &roots).await.unwrap();
    let v2 = llama_def(pin(&bad_server, "llama.tar.gz", "2", &empty));
    assert!(matches!(put(&v2, &roots).await, Err(DownloadError::Archive(_))));
    assert_eq!(install_state(&v1, &roots), InstallState::Ready);
}

#[tokio::test]
async fn paths_that_leave_the_install_directory_are_refused() {
    let evil = tar_gz(&[("piper/../../escaped", b"x")], &[]);
    let server = Server::start(evil.clone()).await;
    let def = ArtifactDef {
        source: ArtifactSource::Archive(
            pin(&server, "p.tar.gz", "1", &evil),
            ArchiveLayout::Piper,
        ),
        ..llama_def(pin(&server, "p.tar.gz", "1", &evil))
    };
    let temp = Temp::new();
    assert!(matches!(put(&def, &temp.roots()).await, Err(DownloadError::Archive(_))));
    assert!(!temp.0.join("escaped").exists());
}

#[tokio::test]
async fn a_windows_style_zip_unpacks_the_onnx_runtime_libraries() {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for name in ["ort-1/lib/onnxruntime.dll", "ort-1/include/api.h"] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"data").unwrap();
    }
    let body = zip.finish().unwrap().into_inner();
    let server = Server::start(body.clone()).await;
    let def = ArtifactDef {
        id: "onnxruntime",
        root: ArtifactRoot::Binaries,
        relative_dir: "ort",
        filename: "onnxruntime.dll",
        sidecar_name: false,
        source: ArtifactSource::Archive(
            pin(&server, "ort.zip", "1", &body),
            ArchiveLayout::OnnxRuntime,
        ),
        verify: VerifyRule::SharedLibPresent,
        required_for_core: false,
        required_for_stt: true,
    };
    let temp = Temp::new();
    let roots = temp.roots();
    put(&def, &roots).await.unwrap();
    assert!(roots.binaries.join("ort/onnxruntime.dll").is_file());
    assert!(!roots.binaries.join("ort/api.h").exists());
    assert_eq!(install_state(&def, &roots), InstallState::Ready);
}

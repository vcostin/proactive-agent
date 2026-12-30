//! Pinned downloads: resumable, cancellable, verified by SHA-256.
//!
//! Bytes go to `<dest>.partial-<hash prefix>` and are renamed to `<dest>` only
//! after the size and hash match, so an interrupted download never counts as
//! installed. The partial file is kept to resume from.

use std::collections::HashMap;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use futures::StreamExt;
use reqwest::{header, Client, StatusCode};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;

use crate::platform::pins::Pin;

/// Free space left over after a download, so the disk is never filled to the last byte.
const SPACE_MARGIN: u64 = 256 * 1024 * 1024;

/// A server that sends nothing for this long counts as a lost connection.
const STALL_TIMEOUT: Duration = Duration::from_secs(60);

/// Errors are shown to the user as they are, so they are written in plain words.
#[derive(Debug)]
pub enum DownloadError {
    Cancelled,
    AlreadyRunning,
    NoSpace { needed: u64, available: u64 },
    Network(String),
    Disk(String),
    Corrupt,
    Archive(String),
    Unsupported,
}

impl fmt::Display for DownloadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => write!(f, "Download stopped. What was downloaded is kept."),
            Self::AlreadyRunning => write!(f, "This download is already running."),
            Self::NoSpace { needed, available } => write!(
                f,
                "Not enough free disk space: {} needed, {} available.",
                human_bytes(*needed),
                human_bytes(*available)
            ),
            Self::Network(why) => write!(
                f,
                "The download was interrupted ({why}). Check the connection and try again; \
                 it continues where it stopped."
            ),
            Self::Disk(why) => write!(
                f,
                "Could not write to disk ({why}). Check free space and try again."
            ),
            Self::Corrupt => write!(
                f,
                "The downloaded file did not match the expected contents, so it was deleted. \
                 Try again."
            ),
            Self::Archive(why) => write!(f, "The downloaded package could not be unpacked ({why})."),
            Self::Unsupported => write!(f, "There is no download for this operating system."),
        }
    }
}

impl std::error::Error for DownloadError {}

pub(crate) fn disk_error(e: std::io::Error) -> DownloadError {
    DownloadError::Disk(e.to_string())
}

pub fn human_bytes(n: u64) -> String {
    let n = n as f64;
    if n >= 1e9 {
        format!("{:.1} GB", n / 1e9)
    } else {
        format!("{:.0} MB", (n / 1e6).ceil())
    }
}

// ── Cancellation ─────────────────────────────────────────────────────────────

static RUNNING: LazyLock<Mutex<HashMap<String, watch::Sender<bool>>>> =
    LazyLock::new(Default::default);

/// One running job, registered under a name so that another command can stop it.
/// Dropping it frees the name.
pub struct Job {
    name: String,
    cancel: watch::Receiver<bool>,
}

impl Job {
    pub fn start(name: &str) -> Result<Self, DownloadError> {
        let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        if running.contains_key(name) {
            return Err(DownloadError::AlreadyRunning);
        }
        let (tx, rx) = watch::channel(false);
        running.insert(name.to_string(), tx);
        Ok(Self {
            name: name.to_string(),
            cancel: rx,
        })
    }

    /// Ask the job registered as `name` to stop. No-op if there is none.
    pub fn cancel(name: &str) {
        let running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tx) = running.get(name) {
            let _ = tx.send(true);
        }
    }

    fn is_cancelled(&self) -> bool {
        *self.cancel.borrow()
    }

    /// Completes when the job is cancelled.
    async fn cancelled(&self) {
        let mut rx = self.cancel.clone();
        let _ = rx.wait_for(|stop| *stop).await;
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        RUNNING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.name);
    }
}

// ── Disk space ───────────────────────────────────────────────────────────────

/// Bytes available to this user on the disk that holds `path` (which need not
/// exist yet). `None` when the OS will not say.
pub fn free_space(path: &Path) -> Option<u64> {
    let existing = path.ancestors().find(|p| p.exists())?;
    free_space_of(existing)
}

#[cfg(unix)]
fn free_space_of(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `c_path` is NUL-terminated and `stat` is a valid out-pointer.
    if unsafe { libc::statvfs(c_path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: statvfs returned 0, so the struct is filled in.
    let stat = unsafe { stat.assume_init() };
    #[allow(clippy::unnecessary_cast)] // field widths differ between Unixes
    Some(stat.f_bavail as u64 * stat.f_frsize as u64)
}

#[cfg(windows)]
fn free_space_of(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(
            directory: *const u16,
            available_to_caller: *mut u64,
            total: *mut u64,
            total_free: *mut u64,
        ) -> i32;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut available = 0u64;
    // SAFETY: `wide` is NUL-terminated; unused out-pointers may be null.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(available)
}

/// Fail early when `needed` more bytes plus a margin will not fit on `path`'s disk.
pub fn check_space(path: &Path, needed: u64) -> Result<(), DownloadError> {
    match free_space(path) {
        Some(available) if available < needed.saturating_add(SPACE_MARGIN) => {
            Err(DownloadError::NoSpace { needed: needed.saturating_add(SPACE_MARGIN), available })
        }
        _ => Ok(()),
    }
}

// ── Download ─────────────────────────────────────────────────────────────────

pub fn partial_path(dest: &Path, pin: &Pin) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(".partial-");
    name.push(&pin.sha256[..pin.sha256.len().min(12)]);
    dest.with_file_name(name)
}

/// How much of `dest` is already downloaded and waiting to be resumed.
pub fn partial_bytes(dest: &Path, pin: &Pin) -> u64 {
    std::fs::metadata(partial_path(dest, pin))
        .map(|m| m.len())
        .unwrap_or(0)
}

pub fn client() -> Result<Client, DownloadError> {
    Client::builder()
        .user_agent("proactive-agent/1.0")
        .connect_timeout(Duration::from_secs(30))
        .read_timeout(STALL_TIMEOUT)
        .build()
        .map_err(|e| DownloadError::Network(e.to_string()))
}

/// Download `pin` to `dest`, resuming an earlier partial file if there is one.
/// `progress` receives (bytes on disk, total bytes).
pub async fn fetch(
    client: &Client,
    pin: &Pin,
    dest: &Path,
    job: &Job,
    progress: &mut (dyn FnMut(u64, u64) + Send),
) -> Result<(), DownloadError> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(disk_error)?;
    }
    let part = partial_path(dest, pin);
    let mut have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if have > pin.size {
        std::fs::remove_file(&part).map_err(disk_error)?;
        have = 0;
    }
    if job.is_cancelled() {
        return Err(DownloadError::Cancelled);
    }

    if have < pin.size {
        check_space(dest, pin.size - have)?;
        have = transfer(client, pin, &part, have, job, progress).await?;
        if have < pin.size {
            return Err(DownloadError::Network("the file ended early".into()));
        }
    }
    progress(have, pin.size);

    if have != pin.size || hash_of(&part).await? != pin.sha256 {
        let _ = std::fs::remove_file(&part);
        return Err(DownloadError::Corrupt);
    }
    std::fs::rename(&part, dest).map_err(disk_error)
}

/// Append the missing bytes to `part`; returns its new length.
async fn transfer(
    client: &Client,
    pin: &Pin,
    part: &Path,
    mut have: u64,
    job: &Job,
    progress: &mut (dyn FnMut(u64, u64) + Send),
) -> Result<u64, DownloadError> {
    let network = |e: reqwest::Error| DownloadError::Network(e.without_url().to_string());

    let mut request = client.get(pin.url);
    if have > 0 {
        request = request.header(header::RANGE, format!("bytes={have}-"));
    }
    let response = tokio::select! {
        response = request.send() => response.map_err(network)?,
        _ = job.cancelled() => return Err(DownloadError::Cancelled),
    };
    match response.status() {
        StatusCode::PARTIAL_CONTENT => {
            let resumes_here = response
                .headers()
                .get(header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.starts_with(&format!("bytes {have}-")));
            if !resumes_here {
                let _ = std::fs::remove_file(part);
                return Err(DownloadError::Network("the server resumed elsewhere".into()));
            }
        }
        // The server ignored the range: start over.
        StatusCode::OK => have = 0,
        status => return Err(DownloadError::Network(format!("server answered {status}"))),
    }

    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(have > 0)
        .truncate(have == 0)
        .open(part)
        .await
        .map_err(disk_error)?;
    let mut stream = response.bytes_stream();
    let step = (pin.size / 200).max(256 * 1024);
    let mut reported = have;
    progress(have, pin.size);

    let outcome = loop {
        let chunk = tokio::select! {
            chunk = stream.next() => chunk,
            _ = job.cancelled() => break Err(DownloadError::Cancelled),
        };
        match chunk {
            None => break Ok(()),
            Some(Err(e)) => break Err(network(e)),
            Some(Ok(bytes)) => {
                if let Err(e) = file.write_all(&bytes).await {
                    break Err(disk_error(e));
                }
                have += bytes.len() as u64;
                if have - reported >= step {
                    reported = have;
                    progress(have, pin.size);
                }
            }
        }
    };
    // Keep whatever arrived, whether or not the transfer finished.
    let flushed = file.flush().await.map_err(disk_error);
    outcome.and(flushed).map(|()| have)
}

/// SHA-256 of a file as lowercase hex.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

pub(crate) async fn hash_of(path: &Path) -> Result<String, DownloadError> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || sha256_file(&path))
        .await
        .map_err(|e| DownloadError::Disk(e.to_string()))?
        .map_err(disk_error)
}

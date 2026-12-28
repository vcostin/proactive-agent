//! The llama.cpp processes the app runs: one for chat, one for embeddings.
//!
//! Only processes started here are ever stopped here. If something else holds a port we
//! need, we say so instead of killing it.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::Manager;
use tokio::process::{Child, Command};
use tokio::sync::watch;

use crate::config::AppConfig;
use crate::monitor::{push_event, SharedEventLog};
use crate::orchestrator::server::ServerState;
use crate::{binaries_dir, constants, sidecar_file_usable, sidecar_filename, SIDECAR_HOST};

/// Smaller contexts cannot hold the instructions, the tools and a reply.
pub const MIN_CONTEXT: usize = 2048;
/// How long an old process may take to exit and free its port.
const STOP_LIMIT: Duration = Duration::from_secs(5);

/// What the chat server is started with. A change to any of these needs a restart.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatLaunch {
    pub model: PathBuf,
    pub port: u16,
    pub context: usize,
    /// `None` lets llama.cpp fit the model to the free GPU memory.
    pub gpu_layers: Option<u32>,
}

impl ChatLaunch {
    /// `None` when no chat model is chosen.
    pub fn from_config(cfg: &AppConfig) -> Option<Self> {
        (!cfg.chat_model.is_empty()).then(|| Self {
            model: PathBuf::from(&cfg.chat_model),
            port: cfg.llama_port,
            context: cfg.context_window_tokens.max(MIN_CONTEXT),
            gpu_layers: cfg.gpu_layers,
        })
    }

    pub fn args(&self) -> Vec<String> {
        let mut args: Vec<String> = [
            "--model", &self.model.to_string_lossy(),
            "--host", SIDECAR_HOST,
            "--port", &self.port.to_string(),
            "--ctx-size", &self.context.to_string(),
            // One conversation: more slots would only divide the context.
            "--parallel", "1",
            // Host memory for parked prompts, so that background work on the same slot
            // does not cost the chat its cache. The default is 8 GB.
            "--cache-ram", "2048",
            "--jinja",
            "--alias", "llama-chat",
        ]
        .map(String::from)
        .into();
        if let Some(n) = self.gpu_layers {
            args.extend(["--n-gpu-layers".into(), n.to_string()]);
        }
        args
    }
}

/// CPU only: the GPU belongs to the chat model.
fn embed_args(cfg: &AppConfig) -> Vec<String> {
    [
        "--model", &cfg.embed_model_path().to_string_lossy(),
        "--host", SIDECAR_HOST,
        "--port", &cfg.embed_port.to_string(),
        "--device", "none",
        "--threads", "4",
        "--ctx-size", "2048",
        // A text has to fit one physical batch to be embedded.
        "--batch-size", "2048",
        "--ubatch-size", "2048",
        "--parallel", "1",
        "--embedding",
        "--alias", constants::EMBED_MODEL_ALIAS,
    ]
    .map(String::from)
    .into()
}

/// Processes we started that have not exited.
#[derive(Default)]
struct Processes {
    pids: Vec<u32>,
    /// The app is quitting: nothing may be started any more.
    closing: bool,
}

pub struct Sidecars {
    log: SharedEventLog,
    processes: Arc<Mutex<Processes>>,
    chat: watch::Sender<ServerState>,
    /// Serialises stopping and starting the chat server.
    lifecycle: tokio::sync::Mutex<()>,
    /// Number of the latest start or stop request. Older ones give up.
    request: AtomicU64,
    /// The embedding server, if it was ever started. Held while starting it.
    embed: tokio::sync::Mutex<Option<u32>>,
}

impl Sidecars {
    pub fn new(log: SharedEventLog) -> Arc<Self> {
        Arc::new(Self {
            log,
            processes: Default::default(),
            chat: watch::Sender::new(ServerState::NotConfigured),
            lifecycle: Default::default(),
            request: Default::default(),
            embed: Default::default(),
        })
    }

    pub fn chat_state(&self) -> watch::Receiver<ServerState> {
        self.chat.subscribe()
    }

    pub fn chat_pid(&self) -> Option<u32> {
        match *self.chat.borrow() {
            ServerState::Running { pid } => Some(pid),
            _ => None,
        }
    }

    /// Start the servers the configuration asks for.
    pub async fn start_all(self: &Arc<Self>, cfg: &AppConfig) {
        self.start_chat(ChatLaunch::from_config(cfg)).await;
        self.ensure_embed(cfg).await;
    }

    /// (Re)start the chat server, or only stop it for `None`. Returns once the process
    /// runs, not once the model is loaded.
    pub async fn start_chat(self: &Arc<Self>, launch: Option<ChatLaunch>) {
        let request = self.request.fetch_add(1, Ordering::SeqCst) + 1;
        let _one_at_a_time = self.lifecycle.lock().await;
        if self.request.load(Ordering::SeqCst) != request {
            return;
        }
        let old = self.chat_pid();
        // Published before the old process goes, so that its exit is not taken for a crash.
        self.chat.send_replace(match launch {
            Some(_) => ServerState::Starting,
            None => ServerState::NotConfigured,
        });
        if let Some(pid) = old {
            self.stop_process(pid).await;
        }
        let Some(launch) = launch else { return };
        if let Err(why) = self.launch_chat(&launch).await {
            self.note(format!("llama (chat): {why}"));
            self.chat.send_replace(ServerState::Down(why));
        }
    }

    async fn launch_chat(self: &Arc<Self>, launch: &ChatLaunch) -> Result<(), String> {
        if !launch.model.is_file() {
            return Err(format!(
                "The chat model file {} is missing. Choose another model in the Models tab.",
                launch.model.display()
            ));
        }
        let child = self
            .spawn("llama (chat)", launch.port, launch.args())
            .await?;
        let pid = child.id().unwrap_or_default();
        self.chat.send_replace(ServerState::Running { pid });
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            let why = me.supervise(child, "llama (chat)").await;
            me.chat.send_if_modified(|state| {
                let ours = *state == ServerState::Running { pid };
                if ours {
                    *state = ServerState::Down(format!(
                        "The chat model server stopped ({why}). Select the model again in the Models tab to restart it."
                    ));
                }
                ours
            });
        });
        Ok(())
    }

    /// Start the embedding server unless it runs already or its model is not there yet.
    pub async fn ensure_embed(self: &Arc<Self>, cfg: &AppConfig) {
        let mut current = self.embed.lock().await;
        if current.is_some_and(|pid| self.is_running(pid)) {
            return;
        }
        if !cfg.embed_model_path().is_file() {
            self.note("llama (embed): model not installed — open Setup repair");
            return;
        }
        match self.spawn("llama (embed)", cfg.embed_port, embed_args(cfg)).await {
            Ok(child) => {
                *current = child.id();
                let me = self.clone();
                tauri::async_runtime::spawn(async move { me.supervise(child, "llama (embed)").await });
            }
            Err(why) => self.note(format!("llama (embed): {why}")),
        }
    }

    /// Start the embedding server from the files as they are now.
    pub async fn restart_embed(self: &Arc<Self>, cfg: &AppConfig) {
        let old = *self.embed.lock().await;
        if let Some(pid) = old {
            self.stop_process(pid).await;
        }
        self.ensure_embed(cfg).await;
    }

    async fn spawn(&self, name: &str, port: u16, args: Vec<String>) -> Result<Child, String> {
        let binary = find_sidecar("llama-server")
            .ok_or("llama-server is not installed. Open Setup repair to install it.")?;
        // The port of a process that just exited can take a moment to become free.
        let waiting = Instant::now();
        while tokio::net::TcpListener::bind((SIDECAR_HOST, port)).await.is_err() {
            if waiting.elapsed() > Duration::from_secs(2) {
                return Err(format!(
                    "Port {port} is in use by another program, so the model server cannot start. \
                     Close that program (it may be a llama-server from an earlier run), then select \
                     the model again in the Models tab."
                ));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        self.note(format!("{name} launching → {} {}", binary.display(), args.join(" ")));
        let mut cmd = make_cmd(&binary);
        cmd.args(args);
        let child = spawn_tied_to_app(cmd, self.processes.clone())
            .await
            .map_err(|e| format!("llama-server could not be started: {e}"))?;
        self.note(format!("{name} started (pid {})", child.id().unwrap_or_default()));
        Ok(child)
    }

    /// Log the output of `child` until it exits. Returns why it did.
    async fn supervise(&self, mut child: Child, name: &'static str) -> String {
        let pid = child.id().unwrap_or_default();
        let last_error = Mutex::new(None);
        let (out, err) = (child.stdout.take(), child.stderr.take());
        tokio::join!(self.log_lines(out, name, &last_error), self.log_lines(err, name, &last_error));
        let why = match child.wait().await {
            Ok(status) => match status.code() {
                Some(code) => exit_code_description(code),
                None => "it was terminated".into(),
            },
            Err(e) => e.to_string(),
        };
        self.processes().pids.retain(|p| *p != pid);
        self.note(format!("{name} exited: {why}"));
        match last_error.into_inner().unwrap_or_else(|e| e.into_inner()) {
            Some(line) => format!("{why}: {line}"),
            None => why,
        }
    }

    async fn log_lines<R>(&self, reader: Option<R>, name: &str, last_error: &Mutex<Option<String>>)
    where
        R: tokio::io::AsyncRead + Unpin,
    {
        use tokio::io::AsyncBufReadExt;
        let Some(reader) = reader else { return };
        let mut lines = tokio::io::BufReader::new(reader).split(b'\n');
        while let Ok(Some(line)) = lines.next_segment().await {
            let line = String::from_utf8_lossy(&line).trim().to_string();
            if line.is_empty() {
                continue;
            }
            let lower = line.to_lowercase();
            if lower.contains("error") || lower.contains("failed") {
                *last_error.lock().unwrap_or_else(|e| e.into_inner()) = Some(line.chars().take(300).collect());
            }
            self.note(format!("{name}: {line}"));
        }
    }

    async fn stop_process(&self, pid: u32) {
        let started = Instant::now();
        signal_group(pid, false);
        let mut forced = false;
        while self.is_running(pid) && started.elapsed() < STOP_LIMIT {
            if !forced && started.elapsed() > STOP_LIMIT / 2 {
                signal_group(pid, true);
                forced = true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Stop everything at once. Blocks briefly; meant for app exit and safe to call twice.
    pub fn kill_all(&self) {
        let pids = {
            let mut processes = self.processes();
            processes.closing = true;
            processes.pids.clone()
        };
        if pids.is_empty() {
            return;
        }
        for &pid in &pids {
            signal_group(pid, false);
        }
        std::thread::sleep(Duration::from_millis(150));
        for &pid in &pids {
            signal_group(pid, true);
        }
    }

    fn processes(&self) -> std::sync::MutexGuard<'_, Processes> {
        self.processes.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn is_running(&self, pid: u32) -> bool {
        self.processes().pids.contains(&pid)
    }

    fn note(&self, message: impl Into<String>) {
        push_event(&self.log, "[ADAPTER]", message);
    }
}

/// Stop every process the app started, so that ports and GPU memory are free. For app exit.
pub fn kill_all_sidecars(app_handle: &tauri::AppHandle) {
    if let Some(sidecars) = app_handle.try_state::<Arc<Sidecars>>() {
        sidecars.kill_all();
    }
}

/// Ask (or force) `pid` and everything it started to exit.
fn signal_group(pid: u32, force: bool) {
    if pid == 0 {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        let _ = force;
        let _ = std::process::Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(unix)]
    {
        // Each sidecar leads its own process group (see `make_cmd`).
        let signal = if force { libc::SIGKILL } else { libc::SIGTERM };
        unsafe {
            libc::kill(-(pid as i32), signal);
        }
    }
}

/// Spawn so that the process ends with the app, even if the app crashes: a leftover server
/// would hold the port and the GPU memory. Linux only; elsewhere a leftover is reported
/// when its port turns out to be taken.
async fn spawn_tied_to_app(mut cmd: Command, processes: Arc<Mutex<Processes>>) -> std::io::Result<Child> {
    // Spawned and registered in one step, so that it cannot slip past `kill_all`.
    let start = move |cmd: &mut Command| {
        let mut processes = processes.lock().unwrap_or_else(|e| e.into_inner());
        if processes.closing {
            return Err(std::io::Error::other("the app is quitting"));
        }
        let child = cmd.spawn()?;
        processes.pids.extend(child.id());
        Ok(child)
    };
    #[cfg(target_os = "linux")]
    {
        // The kernel watches the *thread* that spawned the process, so that has to be one
        // that never ends, which runtime threads do not promise.
        type Job = Box<dyn FnOnce() + Send>;
        static SPAWNER: std::sync::LazyLock<std::sync::mpsc::Sender<Job>> = std::sync::LazyLock::new(|| {
            let (tx, rx) = std::sync::mpsc::channel::<Job>();
            std::thread::Builder::new()
                .name("sidecar-spawner".into())
                .spawn(move || rx.into_iter().for_each(|job| job()))
                .expect("cannot start a thread");
            tx
        });
        unsafe {
            cmd.pre_exec(|| match libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            });
        }
        let runtime = tokio::runtime::Handle::current();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let job: Job = Box::new(move || {
            let _runtime = runtime.enter();
            let _ = tx.send(start(&mut cmd));
        });
        SPAWNER.send(job).map_err(|_| std::io::Error::other("the spawner thread is gone"))?;
        rx.await.map_err(std::io::Error::other)?
    }
    #[cfg(not(target_os = "linux"))]
    start(&mut cmd)
}

/// Locate a sidecar binary.
///
/// Search order (dev):
///   1. binaries/{short}/{filename}  ← npm run setup layout
///   2. binaries/{filename}          ← legacy flat
///
/// Search order (release):
///   1. AppData/com.proactive.agent/binaries/{short}/{filename}  ← wizard-downloaded
///   2. AppData/.../binaries/{filename}
///   3. {exe_dir}/{short}/{filename}  ← installer-bundled
///   4. {exe_dir}/{filename}
pub fn find_sidecar(name: &str) -> Option<PathBuf> {
    let filename = sidecar_filename(name);
    let short = name.split('-').next().unwrap_or(name);
    let mut roots = vec![binaries_dir()];
    // Release: also check the exe directory for installer-bundled binaries.
    if cfg!(not(debug_assertions)) {
        roots.extend(std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)));
    }
    roots
        .iter()
        .flat_map(|root| [root.join(short).join(&filename), root.join(name).join(&filename), root.join(&filename)])
        .find(|p| sidecar_file_usable(p))
}

/// A command that finds the native libraries bundled next to the binary.
fn make_cmd(binary: &Path) -> Command {
    let bin_dir = binary.parent().map(Path::to_path_buf).unwrap_or_else(binaries_dir);
    let mut cmd = Command::new(binary);
    cmd.current_dir(&bin_dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());

    // Own process group, so that everything it starts can be stopped with it.
    #[cfg(unix)]
    cmd.process_group(0);

    let search_path = if cfg!(target_os = "windows") {
        "PATH"
    } else if cfg!(target_os = "macos") {
        "DYLD_LIBRARY_PATH"
    } else {
        "LD_LIBRARY_PATH"
    };
    let current = std::env::var_os(search_path).unwrap_or_default();
    let paths = std::iter::once(bin_dir).chain(std::env::split_paths(&current).filter(|p| !p.as_os_str().is_empty()));
    if let Ok(joined) = std::env::join_paths(paths) {
        cmd.env(search_path, joined);
    }
    cmd
}

fn exit_code_description(code: i32) -> String {
    let known = match code as u32 {
        0xC0000135 => "a required DLL is missing from binaries/",
        0xC0000139 => "DLL version mismatch, try: winget install Microsoft.VCRedist.2015+.x64",
        0xC0000005 => "crash",
        0xC000007B => "wrong architecture, x64 is needed",
        _ => return format!("exit code {code}"),
    };
    format!("exit code {code}, {known}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(gpu_layers: Option<u32>) -> String {
        ChatLaunch { model: "/m/a.gguf".into(), port: 1, context: 8192, gpu_layers }.args().join(" ")
    }

    #[test]
    fn llama_cpp_decides_on_gpu_layers_unless_told() {
        assert!(!launch(None).contains("gpu-layers"));
        assert!(launch(Some(0)).contains("--n-gpu-layers 0"));
        assert!(launch(None).contains("--ctx-size 8192") && launch(None).contains("--parallel 1"));
    }

    #[tokio::test]
    async fn a_taken_port_is_reported_and_its_owner_left_alone() {
        if find_sidecar("llama-server").is_none() {
            return; // Nothing to launch on this machine.
        }
        let other = tokio::net::TcpListener::bind((SIDECAR_HOST, 0)).await.unwrap();
        let model = std::env::temp_dir().join(format!("pa-{}.gguf", uuid::Uuid::new_v4()));
        std::fs::write(&model, "x").unwrap();
        let sidecars = Sidecars::new(crate::monitor::new_event_log());
        let port = other.local_addr().unwrap().port();
        sidecars.start_chat(Some(ChatLaunch { model: model.clone(), port, context: 2048, gpu_layers: Some(0) })).await;
        let state = sidecars.chat_state().borrow().clone();
        assert!(matches!(&state, ServerState::Down(why) if why.contains(&format!("Port {port}"))), "{state:?}");
        assert!(tokio::net::TcpStream::connect((SIDECAR_HOST, port)).await.is_ok());
        let _ = std::fs::remove_file(model);
    }

    #[tokio::test]
    async fn nothing_starts_once_the_app_is_quitting() {
        let sidecars = Sidecars::new(crate::monitor::new_event_log());
        sidecars.kill_all();
        let started = spawn_tied_to_app(Command::new("true"), sidecars.processes.clone()).await;
        assert!(started.is_err() && sidecars.processes().pids.is_empty());
    }

    #[tokio::test]
    async fn a_server_that_exits_is_reported_with_its_reason() {
        if find_sidecar("llama-server").is_none() {
            return;
        }
        let model = std::env::temp_dir().join(format!("pa-{}.gguf", uuid::Uuid::new_v4()));
        std::fs::write(&model, "not a model").unwrap();
        let sidecars = Sidecars::new(crate::monitor::new_event_log());
        let port = std::net::TcpListener::bind((SIDECAR_HOST, 0)).unwrap().local_addr().unwrap().port();
        sidecars.start_chat(Some(ChatLaunch { model: model.clone(), port, context: 2048, gpu_layers: Some(0) })).await;
        let mut state = sidecars.chat_state();
        let down = tokio::time::timeout(Duration::from_secs(20), state.wait_for(|s| matches!(s, ServerState::Down(_))))
            .await
            .expect("the exit was not noticed")
            .unwrap()
            .clone();
        assert!(matches!(&down, ServerState::Down(why) if why.contains("stopped")), "{down:?}");
        assert!(sidecars.processes().pids.is_empty());
        let _ = std::fs::remove_file(model);
    }
}

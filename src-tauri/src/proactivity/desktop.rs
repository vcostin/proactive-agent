//! The engine's connection to the real app: window, notifications, tray, and living on
//! in the background after the window is closed.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use tauri::{AppHandle, CloseRequestApi, Emitter, Listener, Manager};

use super::book::Book;
use super::clock::{Clock, SystemClock};
use super::engine::{Notice, Proactivity, Surroundings};
use crate::memory::StoredTurn;
use crate::monitor::{push_event, SharedEventLog};
use crate::{SharedConfig, SharedProactivity, SharedVoiceSession};

const WINDOW: &str = "main";
const TAG: &str = "[PROACTIVITY]";
/// `proactive-agent --quit` stops an agent that runs without a window.
const QUIT_FLAG: &str = "--quit";

/// Create the engine, manage it as `SharedProactivity` and start everything around it.
pub fn start(app: &AppHandle, config_dir: &Path) -> SharedProactivity {
    #[cfg(not(target_os = "linux"))]
    if let Err(e) = app.plugin(tauri_plugin_notification::init()) {
        log(app, &format!("notifications are unavailable: {e}"));
    }
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let (book, trouble) = Book::open(config_dir, clock.clone());
    let replying = Arc::new(AtomicBool::new(false));
    let around = Arc::new(App { app: app.clone(), replying: replying.clone() });
    let proactivity =
        Proactivity::new(book, clock, app.state::<SharedConfig>().inner().clone(), around.clone());
    app.manage(proactivity.clone());

    let engine = proactivity.clone();
    app.listen_any("chat_state", move |event| {
        let state = serde_json::from_str::<serde_json::Value>(event.payload()).unwrap_or_default();
        let idle = state["state"] == "idle";
        replying.store(!idle, Ordering::SeqCst);
        if idle {
            engine.reconsider();
        }
    });
    if let Some(trouble) = trouble {
        around.log(&trouble);
        tauri::async_runtime::spawn(async move {
            around
                .notify(Notice {
                    title: "Some reminders may be lost".into(),
                    body: trouble,
                    keep: true,
                    offer_quit: false,
                })
                .await;
        });
    }
    if !add_tray(app) {
        log(app, "no tray icon on this system, open the app again to get the window back");
    }
    quit_on_signals(app.clone());
    tauri::async_runtime::spawn(proactivity.clone().run());
    proactivity
}

struct App {
    app: AppHandle,
    replying: Arc<AtomicBool>,
}

#[async_trait]
impl Surroundings for App {
    fn show_in_chat(&self, turn: &StoredTurn) -> bool {
        self.app.emit("proactive_message", turn).is_ok()
    }

    fn user_is_looking(&self) -> bool {
        self.app.get_webview_window(WINDOW).is_some_and(|w| {
            w.is_visible().unwrap_or(false)
                && !w.is_minimized().unwrap_or(false)
                && w.is_focused().unwrap_or(false)
        })
    }

    fn busy(&self) -> bool {
        self.replying.load(Ordering::SeqCst)
            || self
                .app
                .try_state::<SharedVoiceSession>()
                .is_some_and(|s| s.lock().map(|s| s.is_some()).unwrap_or(false))
    }

    async fn notify(&self, notice: Notice) -> bool {
        match notifications::send(&self.app, notice).await {
            Ok(()) => true,
            Err(e) => {
                self.log(&format!("notification failed: {e}"));
                false
            }
        }
    }

    fn followups_changed(&self) {
        let _ = self.app.emit("followups_changed", ());
    }

    fn log(&self, line: &str) {
        log(&self.app, line);
    }
}

fn log(app: &AppHandle, line: &str) {
    if let Some(log) = app.try_state::<SharedEventLog>() {
        push_event(&log, TAG, line);
    }
}

// ── Window and background life ───────────────────────────────────────────────

pub fn show_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(WINDOW) {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

pub fn on_second_launch(app: &AppHandle, args: &[String]) {
    if args.iter().any(|a| a == QUIT_FLAG) {
        app.exit(0);
    } else {
        show_window(app);
    }
}

/// `--quit` with nothing running. The single-instance plugin has already looked.
pub fn exit_if_only_asked_to_quit() {
    if std::env::args().any(|a| a == QUIT_FLAG) {
        std::process::exit(0);
    }
}

/// Hide instead of closing, if the user allows it. Otherwise the app exits as usual.
pub fn on_close_requested(app: &AppHandle, api: &CloseRequestApi) {
    let keep_running = app
        .state::<SharedConfig>()
        .try_read()
        .map_or(true, |cfg| cfg.proactivity.keep_running_in_background);
    let Some(window) = app.get_webview_window(WINDOW) else { return };
    if !keep_running || window.hide().is_err() {
        return;
    }
    api.prevent_close();

    let proactivity = app.state::<SharedProactivity>().inner().clone();
    if proactivity.book().background_notice_shown() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let notice = Notice {
            title: "Proactive Agent is still running".into(),
            body: "It stays in the background so that reminders can reach you. Open the app again \
                   to bring the window back, or quit it from the app's settings."
                .into(),
            keep: true,
            offer_quit: true,
        };
        let sent = tokio::time::timeout(std::time::Duration::from_secs(5), notifications::send(&app, notice));
        if matches!(sent.await, Ok(Ok(()))) {
            let _ = proactivity.book().set_background_notice_shown();
        } else {
            // Never leave a process behind that the user does not know about.
            eprintln!("{TAG} could not tell the user about running in the background, quitting");
            app.exit(0);
        }
    });
}

/// Logging out or `kill` must stop the model servers too.
fn quit_on_signals(app: AppHandle) {
    #[cfg(unix)]
    tauri::async_runtime::spawn(async move {
        use tokio::signal::unix::{signal, SignalKind};
        let (Ok(mut term), Ok(mut int), Ok(mut hup)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
            signal(SignalKind::hangup()),
        ) else {
            return;
        };
        tokio::select! {
            _ = term.recv() => {}
            _ = int.recv() => {}
            _ = hup.recv() => {}
        }
        app.exit(0);
    });
    #[cfg(not(unix))]
    let _ = app;
}

// ── Tray icon ────────────────────────────────────────────────────────────────

/// A convenience where available; nothing depends on it.
fn add_tray(app: &AppHandle) -> bool {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::TrayIconBuilder;

    if !tray_supported() {
        return false;
    }
    let build = || -> tauri::Result<()> {
        let open = MenuItem::with_id(app, "open", "Open", true, None::<&str>)?;
        let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
        let mut tray = TrayIconBuilder::with_id("main")
            .tooltip("Proactive Agent")
            .menu(&Menu::with_items(app, &[&open, &quit])?)
            .on_menu_event(|app, event| match event.id().as_ref() {
                "open" => show_window(app),
                "quit" => app.exit(0),
                _ => {}
            });
        if let Some(icon) = app.default_window_icon() {
            tray = tray.icon(icon.clone());
        }
        tray.build(app)?;
        Ok(())
    };
    build().is_ok()
}

/// Tauri's tray panics on Linux when neither of these libraries is installed.
#[cfg(target_os = "linux")]
fn tray_supported() -> bool {
    [c"libayatana-appindicator3.so.1", c"libappindicator3.so.1"]
        .iter()
        .any(|name| !unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_LAZY) }.is_null())
}

#[cfg(not(target_os = "linux"))]
fn tray_supported() -> bool {
    true
}

// ── Notifications ────────────────────────────────────────────────────────────

/// Clicks are not reported by the plugin, and on macOS they activate the app by themselves.
#[cfg(not(target_os = "linux"))]
mod notifications {
    use super::*;
    use tauri_plugin_notification::NotificationExt;

    pub async fn send(app: &AppHandle, notice: Notice) -> Result<(), String> {
        app.notification()
            .builder()
            .title(notice.title)
            .body(notice.body)
            .show()
            .map_err(|e| e.to_string())
    }
}

#[cfg(target_os = "linux")]
mod notifications {
    use super::*;
    use futures::StreamExt;
    use std::collections::HashMap;
    use zbus::zvariant::Value;

    #[zbus::proxy(
        interface = "org.freedesktop.Notifications",
        default_service = "org.freedesktop.Notifications",
        default_path = "/org/freedesktop/Notifications"
    )]
    trait Server {
        fn get_capabilities(&self) -> zbus::Result<Vec<String>>;
        #[allow(clippy::too_many_arguments)]
        fn notify(
            &self,
            app_name: &str,
            replaces_id: u32,
            app_icon: &str,
            summary: &str,
            body: &str,
            actions: &[&str],
            hints: HashMap<&str, Value<'_>>,
            expire_timeout: i32,
        ) -> zbus::Result<u32>;
    }

    /// Show it, and react to clicks for as long as it exists.
    pub async fn send(app: &AppHandle, notice: Notice) -> zbus::Result<()> {
        let bus = zbus::Connection::session().await?;
        let server = ServerProxy::new(&bus).await?;
        let can = server.get_capabilities().await?;
        let can = |what: &str| can.iter().any(|c| c == what);

        let mut actions = vec![];
        if can("actions") {
            actions.extend(["default", "Open"]);
            if notice.offer_quit {
                actions.extend(["quit", "Quit"]);
            }
        }
        let body = if can("body-markup") { escape(&notice.body) } else { notice.body.clone() };
        let mut signals = server.inner().receive_all_signals().await?;
        let id = server
            .notify(
                "Proactive Agent",
                0,
                "proactive-agent",
                &notice.title,
                &body,
                &actions,
                HashMap::from([("urgency", Value::U8(1))]),
                match notice {
                    // Long enough to read, but it must not outlive the app for long.
                    Notice { offer_quit: true, .. } => 20_000,
                    Notice { keep: true, .. } => 0,
                    _ => -1,
                },
            )
            .await?;
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            while let Some(signal) = signals.next().await {
                let header = signal.header();
                let member = header.member().map(|m| m.as_str().to_string()).unwrap_or_default();
                let body = signal.body();
                match member.as_str() {
                    "ActionInvoked" => match body.deserialize::<(u32, String)>() {
                        Ok((of, action)) if of == id => {
                            if action == "quit" {
                                app.exit(0);
                            } else {
                                show_window(&app);
                            }
                            break;
                        }
                        _ => {}
                    },
                    // Expired ones (1) may still be clicked in the desktop's history.
                    "NotificationClosed" => match body.deserialize::<(u32, u32)>() {
                        Ok((of, reason)) if of == id && reason != 1 => break,
                        _ => {}
                    },
                    _ => {}
                }
            }
        });
        Ok(())
    }

    fn escape(text: &str) -> String {
        text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
    }
}

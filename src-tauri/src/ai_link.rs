//! Tauri adapter. Token-bearing configuration never goes from Rust to a webview.
use crate::{config, reminder};
use serde::Serialize;
use sevenpaws_ai_link::{
    queue::{Alerts, BubbleTiming, Change},
    Config, Connection,
};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::{
        mpsc::{self, Receiver, SyncSender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

#[derive(Serialize, Clone)]
pub(crate) struct Status {
    state: &'static str,
    enabled: bool,
    configured: bool,
}
struct Link {
    configure: SyncSender<Configure>,
    status: Arc<Mutex<Status>>,
    queue: Arc<Mutex<Alerts>>,
    writer: Mutex<()>,
}

// One worker owns both authentication and the active stream. The settings
// command waits off the UI thread, without holding the local preferences lock.
struct Configure {
    profile: Option<Config>,
    enabled: bool,
    reply: SyncSender<Result<(), &'static str>>,
}

/// Opt-in companion mode needs no global input access or login registration.
pub(crate) fn notifications_only() -> bool {
    std::env::args_os().any(|arg| arg == "--notifications-only")
}

fn path() -> PathBuf {
    config::app_data_dir().join("ai-link.json")
}
pub(crate) fn start(app: AppHandle) {
    let (tx, rx) = mpsc::sync_channel(1);
    let status = Arc::new(Mutex::new(Status {
        state: "disabled",
        enabled: false,
        configured: false,
    }));
    let mut alerts = Alerts::default();
    if let Ok(bytes) = fs::read(timing_path()) {
        if let Ok(timing) = serde_json::from_slice::<BubbleTiming>(&bytes) {
            alerts.set_timing(timing);
        }
    }
    let queue = Arc::new(Mutex::new(alerts));
    app.manage(Link {
        configure: tx,
        status: status.clone(),
        queue: queue.clone(),
        writer: Mutex::new(()),
    });
    thread::spawn(move || run(app, rx, status, queue));
}

fn run(
    app: AppHandle,
    rx: Receiver<Configure>,
    status: Arc<Mutex<Status>>,
    queue: Arc<Mutex<Alerts>>,
) {
    let set = |state, enabled, configured| {
        if let Ok(mut value) = status.lock() {
            *value = Status {
                state,
                enabled,
                configured,
            };
            let update = value.clone();
            drop(value);
            let _ = app.emit_to("settings", "ai-link-status", update);
        }
    };
    let pump = |clear: bool, event| {
        let change = if let Ok(mut q) = queue.lock() {
            if clear {
                q.clear();
            }
            if let Some(e) = event {
                q.observe(e);
            }
            q.advance(Instant::now())
        } else {
            return;
        };
        match change {
            Change::Show(event) => reminder::present(&app, event.bubble(), None),
            Change::Hide => reminder::close_reminder_bubble(app.clone()),
            Change::None => {}
        }
    };
    let mut current = Config::load(&path());
    let mut live: Option<Connection> = None;
    let mut delay = 1;
    loop {
        let command = if let Some(stream) = live.as_mut() {
            match stream.next_event() {
                Ok(event) => pump(false, event),
                Err(error) => {
                    live = None;
                    pump(true, None);
                    set(error, true, true);
                }
            }
            match rx.try_recv() {
                Ok(command) => command,
                Err(mpsc::TryRecvError::Empty) => continue,
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        } else if let Some(profile) = current.as_ref().ok().filter(|c| c.enabled) {
            set("connecting", true, true);
            match Connection::open(profile) {
                Ok(connection) => {
                    delay = 1;
                    live = Some(connection);
                    set("ready", true, true);
                    continue;
                }
                Err(error) => {
                    set(error, true, true);
                    if matches!(
                        error,
                        "auth" | "ca_invalid" | "ca_expired" | "pinned_handshake"
                    ) {
                        delay = 30;
                    }
                }
            }
            match rx.recv_timeout(Duration::from_secs(delay)) {
                Ok(command) => command,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    delay = (delay * 2).min(30);
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match &current {
                Err("missing") => set("disabled", false, false),
                Err(error) => set(*error, false, false),
                Ok(_) => set("disabled", false, true),
            }
            let Ok(command) = rx.recv() else { return };
            command
        };

        let result = (|| {
            if let Some(candidate) = command.profile {
                let connected = current.as_ref().ok().filter(|_| live.is_some());
                let Some(stream) = candidate.pair(connected, Connection::open, |bytes| {
                    save_local(path(), bytes)
                })?
                else {
                    return Ok(());
                };
                pump(true, None);
                current = Ok(candidate);
                live = Some(stream);
                set("ready", true, true);
            } else {
                // Toggling a saved profile must remain possible while the host is offline.
                let mut saved = Config::load(&path())?;
                saved.enabled = command.enabled;
                if current.as_ref().ok() == Some(&saved) {
                    return Ok(());
                }
                save_local(path(), &saved.bytes()?)?;
                pump(true, None);
                current = Ok(saved);
                live = None;
                set(
                    if command.enabled {
                        "connecting"
                    } else {
                        "disabled"
                    },
                    command.enabled,
                    true,
                );
            }
            delay = 1;
            Ok(())
        })();
        let _ = command.reply.send(result);
    }
}

// The scheduled text reminder owns the window until its own deadline.
pub(crate) fn local_reminder(app: &AppHandle) -> u64 {
    if let Some(link) = app.try_state::<Link>() {
        if let Ok(mut q) = link.queue.lock() {
            q.local_reminder(Instant::now());
            return q.timing().reminder;
        }
    }
    BubbleTiming::default().reminder
}

fn timing_path() -> PathBuf {
    config::app_data_dir().join("bubble-timing.json")
}

#[tauri::command]
pub(crate) fn bubble_timing(
    window: WebviewWindow,
    value: Option<BubbleTiming>,
) -> Result<BubbleTiming, &'static str> {
    if window.label() != "settings" {
        return Err("forbidden");
    }
    let link = window.state::<Link>();
    let _guard = link.writer.lock().map_err(|_| "busy")?;
    if let Some(timing) = value {
        if !timing.valid() {
            return Err("invalid");
        }
        save_local(
            timing_path(),
            &serde_json::to_vec(&timing).map_err(|_| "save")?,
        )?;
        link.queue.lock().map_err(|_| "busy")?.set_timing(timing);
    }
    let result = link.queue.lock().map_err(|_| "busy")?.timing();
    Ok(result)
}

#[tauri::command]
pub(crate) fn ai_link_status(window: WebviewWindow) -> Result<Status, &'static str> {
    if window.label() != "settings" {
        return Err("forbidden");
    }
    let link = window.state::<Link>();
    let value = link.status.lock().map_err(|_| "busy")?.clone();
    Ok(value)
}

#[tauri::command]
pub(crate) async fn ai_link_configure(
    window: WebviewWindow,
    profile: Option<String>,
    enabled: bool,
) -> Result<(), &'static str> {
    if window.label() != "settings" {
        return Err("forbidden");
    }
    let profile = match profile {
        Some(raw) if raw.len() <= 8192 && enabled => {
            let mut candidate = serde_json::from_str::<Config>(&raw).map_err(|_| "invalid")?;
            candidate.enabled = true;
            candidate.endpoint()?;
            Some(candidate)
        }
        Some(_) => return Err("invalid"),
        None => None,
    };
    let (reply, result) = mpsc::sync_channel(1);
    window
        .state::<Link>()
        .configure
        .try_send(Configure {
            profile,
            enabled,
            reply,
        })
        .map_err(|_| "busy")?;
    tauri::async_runtime::spawn_blocking(move || result.recv().unwrap_or(Err("busy")))
        .await
        .map_err(|_| "busy")?
}

fn save_local(path: PathBuf, bytes: &[u8]) -> Result<(), &'static str> {
    fs::create_dir_all(config::app_data_dir()).map_err(|_| "save")?;
    // Write a fresh private file; a symlink at the destination is never followed.
    let staging = path.with_extension(format!(
        "{}.{}.pending",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| "save")?
            .as_nanos()
    ));
    let mut opts = OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&staging).map_err(|_| "save")?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|_| "save")?;
    drop(file);
    fs::rename(staging, path).map_err(|_| "save")?;
    Ok(())
}

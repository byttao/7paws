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
    wake: SyncSender<()>,
    status: Arc<Mutex<Status>>,
    queue: Arc<Mutex<Alerts>>,
    writer: Mutex<()>,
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
        wake: tx,
        status: status.clone(),
        queue: queue.clone(),
        writer: Mutex::new(()),
    });
    thread::spawn(move || run(app, rx, status, queue));
}

fn run(app: AppHandle, rx: Receiver<()>, status: Arc<Mutex<Status>>, queue: Arc<Mutex<Alerts>>) {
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
    'reload: loop {
        pump(true, None);
        let config = match Config::load(&path()) {
            Ok(c) if c.enabled && c.endpoint().is_ok() => c,
            other => {
                match other {
                    Err("missing") => set("disabled", false, false),
                    Err(error) => set(error, false, false),
                    Ok(c) if !c.enabled => set("disabled", false, true),
                    _ => set("invalid", false, false),
                }
                if rx.recv().is_err() {
                    return;
                }
                continue;
            }
        };
        let mut delay = 1;
        loop {
            set("connecting", true, true);
            let error = match Connection::open(&config) {
                Ok(mut connection) => {
                    if rx.try_recv().is_ok() {
                        continue 'reload;
                    }
                    set("ready", true, true);
                    delay = 1;
                    loop {
                        let result = connection.next_event();
                        if rx.try_recv().is_ok() {
                            continue 'reload;
                        }
                        match result {
                            Ok(event) => pump(false, event),
                            Err(e) => break e,
                        }
                    }
                }
                Err(e) => e,
            };
            // Never keep old sticky alerts on a lost or revoked connection.
            pump(true, None);
            set(error, true, true);
            if error == "auth" {
                delay = 30;
            }
            if rx.recv_timeout(Duration::from_secs(delay)).is_ok() {
                continue 'reload;
            }
            delay = (delay * 2).min(30);
        }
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
pub(crate) fn ai_link_configure(
    window: WebviewWindow,
    profile: Option<String>,
    enabled: bool,
) -> Result<(), &'static str> {
    if window.label() != "settings" {
        return Err("forbidden");
    }
    let link = window.state::<Link>();
    let _guard = link.writer.lock().map_err(|_| "busy")?;
    let path = path();
    let mut config = match profile {
        Some(raw) if raw.len() <= 8192 => {
            serde_json::from_str::<Config>(&raw).map_err(|_| "invalid")?
        }
        Some(_) => return Err("invalid"),
        None => Config::load(&path)?,
    };
    config.enabled = enabled;
    config.endpoint()?;
    let bytes = serde_json::to_vec_pretty(&config).map_err(|_| "invalid")?;
    save_local(path, &bytes)?;
    let _ = link.wake.try_send(());
    Ok(())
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

//! Tauri adapter. Token-bearing configuration never goes from Rust to a webview.
use crate::{config, reminder};
use serde::{Deserialize, Serialize};
use sevenpaws_ai_link::{
    pairing,
    queue::{Alerts, BubbleTiming, Change},
    Config, Connection, Event,
};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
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
    address: String,
}
struct Link {
    configure: SyncSender<Configure>,
    status: Arc<Mutex<Status>>,
    queue: Arc<Mutex<Alerts>>,
    writer: Mutex<()>,
    changing: Arc<Mutex<()>>,
}

// One worker owns both authentication and the active stream. The settings
// command waits off the UI thread, without holding the local preferences lock.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Operation {
    Pair { address: String, code: String },
    Move { address: String },
    Toggle { enabled: bool },
}
struct Configure {
    operation: Operation,
    reply: SyncSender<Result<(), &'static str>>,
}

/// Opt-in companion mode needs no global input access or login registration.
pub(crate) fn notifications_only() -> bool {
    std::env::args_os().any(|arg| arg == "--notifications-only")
}

fn path() -> PathBuf {
    config::app_data_dir().join("ai-connection.json")
}
pub(crate) fn start(app: AppHandle) {
    let (tx, rx) = mpsc::sync_channel(1);
    let status = Arc::new(Mutex::new(Status {
        state: "disabled",
        enabled: false,
        configured: false,
        address: String::new(),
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
        changing: Arc::new(Mutex::new(())),
    });
    crate::logging::info("ai-link: worker starting");
    thread::spawn(move || run(app, rx, status, queue));
}

fn run(
    app: AppHandle,
    rx: Receiver<Configure>,
    status: Arc<Mutex<Status>>,
    queue: Arc<Mutex<Alerts>>,
) {
    let set = |state, config: Option<&Config>| {
        if let Ok(mut value) = status.lock() {
            let changed = value.state != state;
            let enabled = config.is_some_and(|c| c.enabled);
            let configured = config.is_some();
            *value = Status {
                state,
                enabled,
                configured,
                address: config.map(|c| c.address().to_string()).unwrap_or_default(),
            };
            let update = value.clone();
            drop(value);
            if changed {
                crate::logging::info(format!(
                    "ai-link: state={state} enabled={enabled} configured={configured}"
                ));
            }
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
        display(&app, change);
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
                    if let Ok(mut alerts) = queue.lock() {
                        alerts.disconnected();
                    }
                    pump(false, None);
                    set(error, current.as_ref().ok());
                }
            }
            match rx.try_recv() {
                Ok(command) => command,
                Err(mpsc::TryRecvError::Empty) => continue,
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        } else if let Some(profile) = current.as_ref().ok().filter(|c| c.enabled) {
            set("connecting", current.as_ref().ok());
            match Connection::open(profile) {
                Ok(connection) => {
                    delay = 1;
                    live = Some(connection);
                    set("ready", current.as_ref().ok());
                    continue;
                }
                Err(error) => {
                    set(error, current.as_ref().ok());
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
                Err("missing") => set("disabled", None),
                Err(error) => set(error, None),
                Ok(_) => set("disabled", current.as_ref().ok()),
            }
            let Ok(command) = rx.recv() else { return };
            command
        };

        let result = (|| {
            let candidate = match command.operation {
                Operation::Pair { address, code } => pairing::pair(&address, &code)?,
                Operation::Move { address } => current
                    .as_ref()
                    .map_err(|_| "missing")?
                    .relocated(&address)?,
                Operation::Toggle { enabled } => {
                    // The user may disconnect even when the host is unavailable.
                    let mut saved = current.as_ref().map_err(|_| "missing")?.clone();
                    if saved.enabled == enabled {
                        return Ok(());
                    }
                    saved.enabled = enabled;
                    save_local(path(), &saved.bytes()?)?;
                    pump(true, None);
                    live = None;
                    current = Ok(saved);
                    delay = 1;
                    set(
                        if enabled { "connecting" } else { "disabled" },
                        current.as_ref().ok(),
                    );
                    return Ok(());
                }
            };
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
            set("ready", current.as_ref().ok());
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

fn display_attention(app: &AppHandle, events: Vec<Event>) {
    let cards = events.into_iter().map(|event| (event.bubble(), event.id)).collect();
    reminder::present_attention(app, cards);
}

fn display(app: &AppHandle, change: Change) {
    match change {
        Change::Show(event) => reminder::present(app, event.bubble(), None),
        Change::ShowAttention(events) => display_attention(app, events),
        Change::Hide => reminder::close_reminder_bubble(app.clone()),
        Change::None => {}
    }
}

pub(crate) fn acknowledge(app: &AppHandle, event_id: &str) -> bool {
    let Some(link) = app.try_state::<Link>() else { return false };
    let Ok(mut queue) = link.queue.lock() else { return false };
    if !queue.acknowledge(event_id) {
        return false;
    }
    let change = queue.advance(Instant::now());
    drop(queue);
    display(app, change);
    true
}

pub(crate) fn restore_attention(app: &AppHandle) {
    let events = app.try_state::<Link>().and_then(|link| {
        Some(link.queue.lock().ok()?.attention().to_vec())
    });
    if let Some(events) = events.filter(|events| !events.is_empty()) {
        display_attention(app, events);
    }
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
pub(crate) async fn ai_link_change(
    window: WebviewWindow,
    operation: Operation,
) -> Result<(), &'static str> {
    if window.label() != "settings" {
        return Err("forbidden");
    }
    let link = window.state::<Link>();
    let tx = link.configure.clone();
    let changing = link.changing.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = changing.try_lock().map_err(|_| "busy")?;
        let (reply, result) = mpsc::sync_channel(1);
        tx.try_send(Configure { operation, reply })
            .map_err(|_| "busy")?;
        result.recv().unwrap_or(Err("busy"))
    })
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

#[cfg(unix)]
fn piped_stdin() -> bool {
    use std::os::{fd::AsFd, unix::fs::FileTypeExt};
    std::io::stdin()
        .as_fd()
        .try_clone_to_owned()
        .map(fs::File::from)
        .and_then(|file| file.metadata())
        .is_ok_and(|m| m.file_type().is_fifo())
}

#[cfg(windows)]
fn piped_stdin() -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{GetFileType, FILE_TYPE_PIPE};
    // SAFETY: the borrowed standard handle is only queried, never closed.
    let input = std::io::stdin();
    unsafe { GetFileType(input.as_raw_handle()) == FILE_TYPE_PIPE }
}

#[cfg(not(any(unix, windows)))]
fn piped_stdin() -> bool {
    false
}

fn manage_once(address: &str, initial: bool) -> Result<(), &'static str> {
    pairing::address(address)?;
    let candidate = if initial {
        if !piped_stdin() {
            return Err("stdin");
        }
        let mut code = String::new();
        std::io::stdin()
            .take(33)
            .read_to_string(&mut code)
            .map_err(|_| "stdin")?;
        if code.len() > 32 {
            return Err("code");
        }
        pairing::pair(address, code.trim_end_matches(['\n', '\r']))?
    } else {
        Config::load(&path())?.relocated(address)?
    };
    // Test the event channel first. A failed exchange leaves the existing
    // configuration untouched. Nothing is printed, including on failure.
    let _connection = candidate.pair(None, Connection::open, |bytes| save_local(path(), bytes))?;
    Ok(())
}

/// Headless management. Exposes only a stable process exit code.
pub fn manage_connection(address: &str, initial: bool) -> i32 {
    match manage_once(address, initial) {
        Ok(()) => 0,
        Err("address") => 2,
        Err("stdin" | "code") => 3,
        Err("wrong_code" | "expired" | "locked" | "used" | "unavailable") => 4,
        Err("offline") => 5,
        Err("handshake" | "pinned_handshake" | "ca_invalid" | "ca_expired" | "tls_required") => 6,
        Err("auth") => 7,
        Err("missing" | "invalid" | "permissions") => 8,
        Err("save") => 9,
        Err(_) => 10,
    }
}

use crate::main_window_rect;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};

const BUBBLE_WIDTH: f64 = 248.0;
const BUBBLE_HEIGHT: f64 = 240.0;
const CARD_TOP: f64 = 12.0;

#[derive(Clone, serde::Serialize)]
pub(crate) struct Bubble {
    text: String,
    // None means the Rust AI queue alone decides when to advance or dismiss.
    timeout_ms: Option<u64>,
    id: u64,
    needs_attention: bool,
    #[serde(skip)]
    attention_id: Option<String>,
}
static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
static LATEST_BUBBLES: Mutex<Vec<Bubble>> = Mutex::new(Vec::new());
static CREATE_LOCK: Mutex<()> = Mutex::new(());

#[tauri::command]
pub(crate) fn show_reminder_bubble(app: AppHandle, text: String) {
    if text.trim().is_empty() || !crate::main_window_is_visible(&app) {
        return;
    }
    let seconds = crate::ai_link::local_reminder(&app);
    let mut bubbles = get_reminder_text();
    bubbles.retain(|item| item.needs_attention);
    bubbles.push(bubble(text, Some(seconds * 1000), None));
    present_bubbles(&app, bubbles);
}

fn bubble(text: String, timeout_ms: Option<u64>, attention_id: Option<String>) -> Bubble {
    Bubble {
        text: text.trim().chars().take(if attention_id.is_some() { 132 } else { 120 }).collect(),
        timeout_ms,
        id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        needs_attention: attention_id.is_some(),
        attention_id,
    }
}

pub(crate) fn present(app: &AppHandle, text: String, timeout_ms: Option<u64>) {
    present_bubbles(app, vec![bubble(text, timeout_ms, None)]);
}

pub(crate) fn present_attention(app: &AppHandle, cards: Vec<(String, String)>) {
    let Ok(latest) = LATEST_BUBBLES.lock() else { return };
    let mut cards: Vec<_> = cards.into_iter().map(|(text, id)| {
        latest.iter().find(|card| card.attention_id.as_ref() == Some(&id)).cloned()
            .unwrap_or_else(|| bubble(text, None, Some(id)))
    }).collect();
    cards.extend(latest.iter().filter(|card| card.timeout_ms.is_some()).cloned());
    drop(latest);
    present_bubbles(app, cards);
}

fn present_bubbles(app: &AppHandle, bubbles: Vec<Bubble>) {
    if bubbles.is_empty() || !crate::main_window_is_visible(app) {
        return;
    }
    if let Ok(mut latest) = LATEST_BUBBLES.lock() {
        *latest = bubbles.clone();
    }
    if let Some(win) = app.get_webview_window("reminder") {
        let _ = app.emit_to("reminder", "reminder-bubble", bubbles);
        let _ = win.show();
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let Ok(_guard) = CREATE_LOCK.try_lock() else {
            return;
        };
        build_bubble(&app);
    });
}

#[tauri::command]
pub(crate) fn get_reminder_text() -> Vec<Bubble> {
    LATEST_BUBBLES.lock().map(|bubbles| bubbles.clone()).unwrap_or_default()
}

#[tauri::command]
pub(crate) fn show_reminder_bubble_ready(app: AppHandle, height: f64) {
    if !crate::main_window_is_visible(&app)
        || LATEST_BUBBLES.lock().map_or(true, |bubbles| bubbles.is_empty())
    {
        close_reminder_bubble(app);
        return;
    }
    let Some(win) = app.get_webview_window("reminder") else {
        return;
    };
    let interactive = LATEST_BUBBLES.lock().ok()
        .is_some_and(|bubbles| bubbles.iter().any(|bubble| bubble.needs_attention));
    let card_height = if height.is_finite() {
        height.max(40.0)
    } else {
        60.0
    };
    let sf = app
        .get_webview_window("main")
        .and_then(|pet| pet.scale_factor().ok())
        .unwrap_or(1.0);
    let desired_height = if interactive { card_height } else { card_height.min(208.0) };
    if let Some((x, y, fitted_height)) = bubble_position(&app, desired_height, sf) {
        let window_height = if interactive { fitted_height + 32.0 } else { BUBBLE_HEIGHT };
        let _ = win.set_size(LogicalSize::new(BUBBLE_WIDTH, window_height.ceil()));
        // Screen points avoid applying another display's scale.
        #[cfg(target_os = "macos")]
        let position = PhysicalPosition::new(x, y).to_logical::<f64>(sf);
        #[cfg(not(target_os = "macos"))]
        let position = PhysicalPosition::new(x, y);
        let _ = win.set_position(position);
        #[cfg(all(windows, feature = "win7"))]
        crate::win7::set_window_position(&win, x, y);
    }
    let _ = win.set_focusable(interactive);
    let _ = win.set_ignore_cursor_events(!interactive);
    let _ = win.show();
}

#[tauri::command]
pub(crate) fn acknowledge_attention(app: AppHandle, window: tauri::WebviewWindow, id: u64) -> bool {
    if window.label() != "reminder" {
        return false;
    }
    let event_id = LATEST_BUBBLES.lock().ok().and_then(|bubbles| {
        bubbles.iter().find(|value| value.id == id)?.attention_id.clone()
    });
    event_id.is_some_and(|id| crate::ai_link::acknowledge(&app, &id))
}

#[tauri::command]
pub(crate) fn expire_local_reminder(app: AppHandle, id: u64) {
    let bubbles = if let Ok(mut latest) = LATEST_BUBBLES.lock() {
        if !latest.iter().any(|b| b.id == id && b.timeout_ms.is_some())
        {
            return;
        }
        latest.retain(|b| b.id != id);
        latest.clone()
    } else {
        return;
    };
    if bubbles.is_empty() {
        close_reminder_bubble(app);
    } else {
        present_bubbles(&app, bubbles);
    }
}

#[tauri::command]
pub(crate) fn close_reminder_bubble(app: AppHandle) {
    if let Ok(mut latest) = LATEST_BUBBLES.lock() {
        latest.clear();
    }
    if let Some(win) = app.get_webview_window("reminder") {
        let _ = win.destroy();
    }
}

fn build_bubble(app: &AppHandle) {
    if app.get_webview_window("reminder").is_some() {
        return;
    }
    let built = WebviewWindowBuilder::new(app, "reminder", WebviewUrl::App("reminder.html".into()))
        .title("7paws")
        .inner_size(BUBBLE_WIDTH, BUBBLE_HEIGHT)
        .resizable(false)
        .decorations(false)
        .transparent(cfg!(not(all(windows, feature = "win7"))))
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .focusable(false)
        .accept_first_mouse(true)
        .visible(false)
        // Must match the main window: WebView2 shares one browser environment.
        .additional_browser_args(crate::BROWSER_ARGS)
        .build();
    match built {
        Ok(win) => {
            #[cfg(target_os = "macos")]
            let _ = crate::macos_window::configure_spaces(&win);
            #[cfg(not(target_os = "macos"))]
            let _ = win;
        }
        Err(error) => {
            crate::logging::error(format!("failed to open reminder bubble: {error}"));
            eprintln!("failed to open reminder bubble: {error}");
        }
    }
}

fn bubble_position(app: &AppHandle, card_height: f64, sf: f64) -> Option<(i32, i32, f64)> {
    let (pet_x, pet_y, pet_w, pet_h) = main_window_rect(app)?;
    let bubble_w = (BUBBLE_WIDTH * sf).round() as i32;
    let mut card_h = (card_height * sf).round() as i32;
    let gap = (8.0 * sf).round() as i32;
    let card_top_pad = (CARD_TOP * sf).round() as i32;
    let mut x = pet_x + (pet_w - bubble_w) / 2;
    let mut card_top = pet_y - gap - card_h;
    let monitor = app
        .get_webview_window("main")
        .and_then(|pet| pet.current_monitor().ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    if let Some(monitor) = monitor {
        let area = monitor.work_area();
        let (ax, ay, aw, ah) = (
            area.position.x,
            area.position.y,
            area.size.width as i32,
            area.size.height as i32,
        );
        let above = pet_y - gap - ay;
        let below = ay + ah - pet_y - pet_h - gap;
        let min_height = card_h.min((140.0 * sf).round() as i32);
        if above >= min_height {
            card_h = card_h.min(above);
            card_top = pet_y - gap - card_h;
        } else if below >= min_height {
            card_h = card_h.min(below);
            card_top = pet_y + pet_h + gap;
        } else {
            card_h = card_h.min((ah - 2 * card_top_pad).max(min_height));
            card_top = pet_y - gap - card_h;
        }
        x = x.clamp(ax, (ax + aw - bubble_w).max(ax));
        card_top = card_top.clamp(ay, (ay + ah - card_h).max(ay));
    }
    Some((x, card_top - card_top_pad, f64::from(card_h) / sf))
}

// Only the pet and its settings window may request these two fixed privacy panes.
use tauri::WebviewWindow;

#[tauri::command]
pub(crate) fn input_permissions(window: WebviewWindow) -> Option<[bool; 3]> {
    if !matches!(window.label(), "main" | "settings") || crate::ai_link::notifications_only() {
        return None;
    }
    #[cfg(target_os = "macos")]
    return Some(crate::input_hook::permission_status());
    #[cfg(not(target_os = "macos"))]
    None
}

#[tauri::command]
pub(crate) async fn open_input_permission(window: WebviewWindow, pane: String) -> Result<(), String> {
    if !matches!(window.label(), "main" | "settings") || crate::ai_link::notifications_only() {
        return Err("disabled".into());
    }
    let target = match pane.as_str() {
        "accessibility" => "Privacy_Accessibility",
        "monitoring" => "Privacy_ListenEvent",
        _ => return Err("unknown pane".into()),
    };
    #[cfg(target_os = "macos")]
    {
        let target_url = format!("x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?{target}");
        let legacy = format!("x-apple.systempreferences:com.apple.preference.security?{target}");
        for url in [target_url, legacy] {
            if std::process::Command::new("/usr/bin/open")
                .arg(url)
                .status()
                .is_ok_and(|result| result.success())
            {
                return Ok(());
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = target;
    Err("settings unavailable".into())
}

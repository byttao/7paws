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
pub(crate) async fn open_input_permission(
    window: WebviewWindow,
    pane: String,
) -> Result<(), String> {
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
        let monitoring = pane == "monitoring";
        let _ =
            window.run_on_main_thread(move || crate::input_hook::accessibility::prompt(monitoring));
        let target_url = format!(
            "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?{target}"
        );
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

#[tauri::command]
pub(crate) fn restart_for_input(
    window: WebviewWindow,
    app: tauri::AppHandle,
) -> Result<(), String> {
    if !cfg!(target_os = "macos") || window.label() != "settings" {
        return Err("unavailable".into());
    }
    app.request_restart();
    Ok(())
}

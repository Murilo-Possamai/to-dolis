//! Notificação nativa. Falhar em avisar nunca pode derrubar o app.

#[cfg(windows)]
const APP_ID: &str = "to-dolis";

/// O Windows só mostra o toast com nome e ícone próprios se o ID estiver no registro do usuário.
#[cfg(windows)]
pub fn setup(data_dir: &std::path::Path) {
    use std::os::windows::process::CommandExt;
    let icon = data_dir.join("icon.png");
    let _ = std::fs::create_dir_all(data_dir);
    let _ = std::fs::write(&icon, include_bytes!("../ui/icons/tray.png"));
    let key = format!(r"HKCU\Software\Classes\AppUserModelId\{APP_ID}");
    let icon = icon.display().to_string();
    std::thread::spawn(move || {
        for (name, value) in [("DisplayName", APP_ID), ("IconUri", &icon)] {
            let _ = std::process::Command::new("reg")
                .args(["add", &key, "/v", name, "/t", "REG_SZ", "/d", value, "/f"])
                .creation_flags(0x0800_0000)
                .output();
        }
    });
}

#[cfg(not(windows))]
pub fn setup(_: &std::path::Path) {}

#[cfg(windows)]
pub fn show(title: &str, body: &str, on_click: impl Fn() + Send + 'static) -> Result<(), String> {
    use tauri_winrt_notification::{Duration, Sound, Toast};
    Toast::new(APP_ID)
        .title(title)
        .text1(body)
        .sound(Some(Sound::Reminder))
        .duration(Duration::Long)
        .on_activated(move |_| {
            on_click();
            Ok(())
        })
        .show()
        .map_err(|e| e.to_string())
}

#[cfg(not(windows))]
pub fn show(title: &str, body: &str, on_click: impl Fn() + Send + 'static) -> Result<(), String> {
    let handle = notify_rust::Notification::new()
        .appname("to-dolis")
        .summary(title)
        .body(body)
        .action("default", "default")
        .show()
        .map_err(|e| e.to_string())?;
    #[cfg(target_os = "linux")]
    std::thread::spawn(move || {
        handle.wait_for_action(|action| {
            if action == "default" {
                on_click();
            }
        })
    });
    #[cfg(not(target_os = "linux"))]
    let _ = (handle, on_click);
    Ok(())
}

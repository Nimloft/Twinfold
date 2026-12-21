//! Windows toast notifications, from the app and from headless scheduled runs.
//!
//! Toasts need an AppUserModelID that Windows knows. The installer's Start-menu
//! shortcut provides one, but a copy run straight from a build folder has none, so the
//! ID is also registered under HKCU\Software\Classes\AppUserModelId, which is enough
//! for Windows to show (and name) toasts from an unpackaged app.

use std::path::PathBuf;
use tauri_winrt_notification::{IconCrop, Toast};

/// Same as the bundle identifier in tauri.conf.json.
pub const APP_ID: &str = if crate::PREVIEW { "app.twinfold.preview" } else { "app.twinfold.desktop" };

const ICON: &[u8] = include_bytes!("../icons/128x128.png");

fn icon_path() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(crate::APP_NAME);
    let path = dir.join("notification-icon.png");
    if std::fs::metadata(&path).map(|m| m.len() as usize) .ok() != Some(ICON.len()) {
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::write(&path, ICON).ok()?;
    }
    Some(path)
}

fn register(icon: Option<&PathBuf>) {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let Ok((key, _)) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(format!(r"Software\Classes\AppUserModelId\{APP_ID}"))
    else {
        return;
    };
    let _ = key.set_value("DisplayName", &crate::APP_NAME);
    if let Some(icon) = icon {
        let _ = key.set_value("IconUri", &icon.to_string_lossy().into_owned());
    }
}

/// Shows a notification. Failures are ignored: a missing toast must never break a sync.
pub fn show(title: &str, body: &str) {
    let icon = icon_path();
    register(icon.as_ref());
    let mut toast = Toast::new(APP_ID).title(title).text1(body);
    if let Some(icon) = &icon {
        toast = toast.icon(icon, IconCrop::Square, "");
    }
    let _ = toast.show();
}

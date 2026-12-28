//! Where a release build keeps what it downloads. Matches Tauri's
//! `app_data_dir`, including `XDG_DATA_HOME` on Linux.

use std::ffi::OsString;
use std::path::PathBuf;

/// The app identifier from `tauri.conf.json`.
pub const APP_IDENTIFIER: &str = "com.proactive.agent";

/// The XDG data home: `XDG_DATA_HOME` when it is an absolute path (the XDG
/// spec says to ignore relative ones), otherwise `$HOME/.local/share`.
pub fn xdg_data_home(xdg_data_home: Option<OsString>, home: Option<OsString>) -> PathBuf {
    xdg_data_home
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(home.unwrap_or_default()).join(".local/share"))
}

pub fn release_binaries_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default();
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME")
        .map(|h| PathBuf::from(h).join("Library/Application Support"))
        .unwrap_or_default();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base = xdg_data_home(std::env::var_os("XDG_DATA_HOME"), std::env::var_os("HOME"));
    base.join(APP_IDENTIFIER).join("binaries")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(s: &str) -> Option<OsString> {
        Some(s.into())
    }

    #[test]
    fn a_set_xdg_data_home_wins() {
        assert_eq!(xdg_data_home(os("/tmp/x"), os("/home/u")), PathBuf::from("/tmp/x"));
    }

    #[test]
    fn unset_empty_or_relative_falls_back_to_home() {
        for value in [None, os(""), os("relative/dir")] {
            assert_eq!(
                xdg_data_home(value, os("/home/u")),
                PathBuf::from("/home/u/.local/share")
            );
        }
    }

    #[test]
    fn identifier_matches_tauri_conf() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
        assert_eq!(conf["identifier"], APP_IDENTIFIER);
    }
}

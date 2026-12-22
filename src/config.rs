//! The app's names and where its files live.
//!
//! Debug builds run as a separate "textncode-dev" app with a data folder of
//! their own, so developing never touches the tabs of an installed copy.

use anyhow::{Context, Result};
use directories::ProjectDirs;
use std::path::{Path, PathBuf};

/// The name in full, wherever text is only shown (spec CV1).
pub const PRODUCT_NAME: &str = r"text\ncode";

/// The name where a backslash can't stand: folders, the log, identifiers.
pub const APP_NAME: &str = if cfg!(debug_assertions) {
    "textncode-dev"
} else {
    "textncode"
};

/// The single-instance guard's name. On macOS the guard locks a *file* at this
/// path, so it must be absolute: a bare name would land in the current
/// directory, which is the read-only `/` when Finder starts the app. Elsewhere
/// it names a mutex, where a plain id is required.
pub fn instance_id(data_dir: &Path) -> String {
    if cfg!(target_os = "macos") {
        let path = data_dir.join("textncode.instance");
        path.to_string_lossy().into_owned()
    } else {
        format!("net.burakov.{APP_NAME}.instance")
    }
}

/// The log of release builds (debug builds log to the console).
pub fn log_path(data_dir: &Path) -> PathBuf {
    data_dir.join("textncode.log")
}

/// The per-user data folder, created if missing.
pub fn data_dir() -> Result<PathBuf> {
    let dirs = ProjectDirs::from("net", "burakov", APP_NAME)
        .context("the system names no folder for the data of apps")?;
    let dir = dirs.data_dir();
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    Ok(dir.to_path_buf())
}

pub fn settings_path(data_dir: &Path) -> PathBuf {
    data_dir.join("settings.json")
}

/// The page of the guide on how git signs in to a server.
pub const SIGN_IN_GUIDE: &str = "https://docs.burakov.net/textncode/git-branches#signing-in";

/// The searches and the drafts of every folder.
pub fn folders_path(data_dir: &Path) -> PathBuf {
    data_dir.join("folders.json")
}

/// The notes on lines (spec 8.11).
pub fn notes_path(data_dir: &Path) -> PathBuf {
    data_dir.join("notes.json")
}

/// Where the window used last was.
pub fn window_path(data_dir: &Path) -> PathBuf {
    data_dir.join("window.json")
}

/// Open tabs and unsaved text (spec 3.6), one folder for each window.
pub fn sessions_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("sessions")
}

/// Copies of files that are not committed yet (spec 8.10).
pub fn versions_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("versions")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_keeps_its_backslash_and_the_folder_has_none() {
        assert_eq!(PRODUCT_NAME.chars().nth(4), Some('\\'));
        assert!(APP_NAME.starts_with("textncode") && !APP_NAME.contains('\\'));
        let data = Path::new("data");
        assert_eq!(settings_path(data).parent(), Some(data));
        assert_eq!(sessions_dir(data).parent(), Some(data));
        assert_eq!(folders_path(data).parent(), Some(data));
        assert_eq!(versions_dir(data).parent(), Some(data));
        assert_eq!(window_path(data).parent(), Some(data));
        assert_eq!(log_path(data).parent(), Some(data));
    }

    #[test]
    fn the_guard_never_depends_on_the_working_directory() {
        let id = instance_id(&std::env::temp_dir().join("data"));
        if cfg!(target_os = "macos") {
            assert!(Path::new(&id).is_absolute(), "{id}");
        } else {
            assert!(!id.contains(['/', '\\']), "{id}");
        }
    }
}

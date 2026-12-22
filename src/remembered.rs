//! What is remembered about a folder between two runs (spec 6.2 and 8.2): the
//! last searches in it, the message of a commit that was not made yet, and the
//! changed files that were viewed. One small file for all windows: a repository
//! can be open in two of them.

use crate::git::review::Viewed;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// So many searches of a folder are offered again.
pub const SEARCHES: usize = 20;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notes {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub draft: String,
    /// The last one first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub searches: Vec<String>,
    /// The changed files of a repository that were looked at (spec 8.8).
    #[serde(skip_serializing_if = "Viewed::is_empty")]
    pub viewed: Viewed,
    /// The same for a folder that is compared with others, by their paths.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub beside: BTreeMap<String, Viewed>,
}

impl Notes {
    /// Put a search on top; one that is there moves up.
    pub fn searched(&mut self, query: &str) {
        self.searches.retain(|known| known != query);
        self.searches.insert(0, query.to_string());
        self.searches.truncate(SEARCHES);
    }
}

type Folders = BTreeMap<PathBuf, Notes>;

fn read(file: &Path) -> Folders {
    let Ok(text) = std::fs::read_to_string(file) else {
        return Folders::new();
    };
    serde_json::from_str(&text)
        .inspect_err(|e| log::warn!("the notes about folders can't be read: {e}"))
        .unwrap_or_default()
}

pub fn of(data: &Path, folder: &Path) -> Notes {
    read(&crate::config::folders_path(data))
        .remove(folder)
        .unwrap_or_default()
}

/// Change the notes of a folder. The file is read again first: another window
/// may have written to it.
pub fn change(data: &Path, folder: &Path, change: impl FnOnce(&mut Notes)) {
    static WRITING: Mutex<()> = Mutex::new(());
    let _alone = WRITING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let file = crate::config::folders_path(data);
    let mut folders = read(&file);
    let mut notes = folders.remove(folder).unwrap_or_default();
    let before = notes.clone();
    change(&mut notes);
    if notes == before {
        return;
    }
    // Folders that are gone would stay in the file for ever. Those of a drive
    // that is not there now may come back.
    let drive_is_gone =
        |folder: &Path| folder.ancestors().last().is_some_and(|root| !root.exists());
    folders.retain(|folder, _| folder.is_dir() || drive_is_gone(folder));
    if notes != Notes::default() {
        folders.insert(folder.to_path_buf(), notes);
    }
    let written = serde_json::to_vec_pretty(&folders)
        .map_err(std::io::Error::from)
        .and_then(|bytes| crate::session::put(&file, &bytes));
    if let Err(e) = written {
        log::error!("the notes about folders can't be written: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn notes_of_a_folder_are_kept_until_they_are_empty() {
        let data = Folder::new("remembered");
        let (one, gone) = (data.0.join("one"), data.0.join("gone"));
        std::fs::create_dir_all(&one).unwrap();
        std::fs::create_dir_all(&gone).unwrap();
        change(&data.0, &gone, |notes| notes.draft = "x".into());
        std::fs::remove_dir(&gone).unwrap();
        change(&data.0, &one, |notes| notes.draft = "Half a message".into());
        assert_eq!(of(&data.0, &one).draft, "Half a message");
        assert_eq!(of(&data.0, &gone), Notes::default(), "the folder is gone");
        change(&data.0, &one, |notes| notes.draft.clear());
        assert_eq!(data.read("folders.json"), "{}");
        std::fs::write(data.0.join("folders.json"), "{").unwrap();
        assert_eq!(of(&data.0, &one), Notes::default());
    }

    #[test]
    fn a_repeated_search_moves_up_and_old_ones_go() {
        let mut notes = Notes::default();
        for number in 0..SEARCHES + 5 {
            notes.searched(&number.to_string());
        }
        notes.searched("7");
        assert_eq!(notes.searches.len(), SEARCHES);
        assert_eq!(notes.searches[..2], ["7", "24"]);
    }
}

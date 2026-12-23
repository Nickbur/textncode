//! Open tabs and unsaved text that outlive the program (spec 3.6 and 11). Each
//! window has a folder: `session.json` with the tabs, and the text of every
//! unsaved one in files of its own: "3.text" with "3.log", the journal of what
//! was changed since, or "3.pieces" for a large file, which has only the
//! journal.

use crate::journal::{self, Base, Entry};
use crate::text::encoding::LineEnding;
use crate::window_frame::Frame;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub frame: Option<Frame>,
    pub folder: Option<PathBuf>,
    pub open_folders: Vec<PathBuf>,
    /// The repositories whose changes are shown; empty for all of them.
    pub repositories: Vec<PathBuf>,
    pub section: usize,
    pub sidebar: bool,
    /// In the units of the interface at 100%; 0 in a session from before it
    /// was kept here.
    pub sidebar_width: f32,
    pub status_hidden: bool,
    pub groups: Vec<Vec<Tab>>,
    pub active: Vec<usize>,
    pub active_group: usize,
    /// The second group stands below the first and not beside it.
    pub stacked: bool,
    pub ratio: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tab {
    pub path: Option<PathBuf>,
    /// The preview of a Markdown file and not its text.
    pub preview: bool,
    /// A picture, or an SVG drawn as one.
    pub picture: bool,
    /// The name of a tab that has no file yet.
    pub name: String,
    /// The file beside `session.json` with its unsaved text.
    pub unsaved: Option<String>,
    /// The text of a comparison without a file, as it was taken: nobody has
    /// typed into it.
    pub copied: bool,
    /// The size and the time of the file when it was read, to tell whether it
    /// changed while the program was closed.
    pub size: u64,
    pub modified: Option<std::time::SystemTime>,
    pub selection: (usize, usize),
    pub scroll: f64,
    /// Where the window begins in a large file, in bytes.
    pub top: u64,
    /// The lines that are folded.
    pub folded: Vec<usize>,
    pub encoding: String,
    /// The encoding a large file is to be saved with, chosen but not saved
    /// yet. `encoding` is the one it was read with: the changes of its journal
    /// count the places of that reading.
    pub save_encoding: Option<String>,
    pub mark: bool,
    pub ending: LineEnding,
    pub language: Option<String>,
    /// The sides of a comparison of folders.
    pub compare: Vec<PathBuf>,
    /// The two texts of a comparison of files, each kept like a tab.
    pub sides: Vec<Tab>,
    /// A comparison of two branches.
    pub branches: Option<Branches>,
}

/// Which branches a tab compares, as it is written down for the next start.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Branches {
    pub root: PathBuf,
    /// The one that is compared with, "main" for most.
    pub from: String,
    /// The one that is looked at.
    pub to: String,
    /// Only what the second one did since the two parted.
    pub since: bool,
}

/// An unsaved text as it was kept.
pub enum Found {
    Whole(String),
    /// The changes of a large file, and what that was when they were made.
    Parts(Base, Vec<Entry>),
}

/// The folder of one window's session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Store {
    folder: PathBuf,
}

impl Store {
    /// The sessions left from the last run, the oldest window first.
    pub fn all(sessions: &Path) -> Vec<Store> {
        let mut folders: Vec<PathBuf> = std::fs::read_dir(sessions)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.join("session.json").is_file())
            .collect();
        folders.sort();
        folders.into_iter().map(|folder| Store { folder }).collect()
    }

    /// A new one for a new window.
    pub fn new(sessions: &Path) -> std::io::Result<Store> {
        let mut number = 1;
        loop {
            let folder = sessions.join(format!("window-{number}"));
            std::fs::create_dir_all(sessions)?;
            match std::fs::create_dir(&folder) {
                Ok(()) => return Ok(Store { folder }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => number += 1,
                Err(e) => return Err(e),
            }
        }
    }

    pub fn load(&self) -> Option<Session> {
        let path = self.folder.join("session.json");
        let text = std::fs::read_to_string(&path).ok()?;
        serde_json::from_str(&text)
            .inspect_err(|e| log::warn!("the tabs of a window can't be read: {e}"))
            .ok()
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.folder.join(name)
    }

    /// The highest number a text was kept under.
    pub fn last_number(&self) -> u64 {
        let files = std::fs::read_dir(&self.folder);
        let names = files.into_iter().flatten().flatten();
        names
            .filter_map(|file| number_of(&file.file_name().to_string_lossy()))
            .max()
            .unwrap_or_default()
    }

    /// Write the tabs, and drop the texts no tab has any more.
    pub fn save(&self, session: &Session) -> anyhow::Result<()> {
        put(
            &self.folder.join("session.json"),
            serde_json::to_string_pretty(session)?.as_bytes(),
        )?;
        // The sides of a comparison of two files keep texts of their own.
        let kept: Vec<u64> = session
            .groups
            .iter()
            .flatten()
            .flat_map(|tab| std::iter::once(tab).chain(&tab.sides))
            .filter_map(|tab| number_of(tab.unsaved.as_ref()?))
            .collect();
        for entry in std::fs::read_dir(&self.folder)?.flatten() {
            let number = number_of(&entry.file_name().to_string_lossy());
            if number.is_some_and(|number| !kept.contains(&number)) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        Ok(())
    }

    pub fn write_text<'a>(
        &self,
        name: &str,
        parts: impl Iterator<Item = &'a str>,
    ) -> std::io::Result<()> {
        put_parts(&self.path(name), parts.map(str::as_bytes))
    }

    pub fn read_unsaved(&self, name: &str) -> std::io::Result<Found> {
        let path = self.path(name);
        if name.ends_with(".pieces") {
            let read = journal::read(&path)?;
            let (base, entries) = read.ok_or(std::io::ErrorKind::InvalidData)?;
            return Ok(Found::Parts(base, entries));
        }
        let text = std::fs::read_to_string(&path)?;
        Ok(Found::Whole(
            match journal::read(&path.with_extension("log")) {
                Ok(Some((base, entries))) if base.size == text.len() as u64 => {
                    journal::replayed(text, &entries)
                }
                _ => text,
            },
        ))
    }

    /// A window closed by its user is not opened again.
    pub fn forget(&self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }

    /// Delete what no open window keeps: the folder of one that was killed
    /// before it wrote anything down. A session that can be read may belong to
    /// the same program started twice.
    pub fn clear(sessions: &Path, used: &[Store]) {
        for entry in std::fs::read_dir(sessions).into_iter().flatten().flatten() {
            let store = Store {
                folder: entry.path(),
            };
            if !used.contains(&store) && store.load().is_none() {
                store.forget();
            }
        }
    }

    /// How much the unsaved texts of all windows take.
    pub fn size(sessions: &Path) -> u64 {
        std::fs::read_dir(sessions)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|window| std::fs::read_dir(window.path()).ok())
            .flat_map(|files| files.flatten())
            .filter_map(|file| file.metadata().ok())
            .map(|meta| meta.len())
            .sum()
    }
}

/// The number of a kept text, from the name of one of its files.
fn number_of(name: &str) -> Option<u64> {
    let (number, kind) = name.split_once('.')?;
    ["text", "log", "pieces"]
        .contains(&kind)
        .then(|| number.parse().ok())?
}

pub fn put(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    put_parts(path, std::iter::once(bytes))
}

/// Write a file beside the old one and put it in its place when it is on the
/// disk.
fn put_parts<'a>(path: &Path, parts: impl Iterator<Item = &'a [u8]>) -> std::io::Result<()> {
    let temp = path.with_extension("tmp");
    let mut file = BufWriter::new(File::create(&temp)?);
    for part in parts {
        file.write_all(part)?;
    }
    file.into_inner()?.sync_all()?;
    std::fs::rename(&temp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn tabs_and_unsaved_text_come_back() {
        let folder = Folder::new("session");
        let store = Store::new(&folder.0).unwrap();
        let tab = Tab {
            name: "untitled-1".into(),
            unsaved: Some("1.text".into()),
            selection: (4, 9),
            ..Tab::default()
        };
        let side = |unsaved: &str| Tab {
            unsaved: Some(unsaved.into()),
            ..Tab::default()
        };
        let pair = Tab {
            name: "tide.rs - tide.rs".into(),
            sides: vec![side("4.text"), side("5.text")],
            ..Tab::default()
        };
        let session = Session {
            groups: vec![vec![tab, pair]],
            active: vec![0],
            ratio: 0.5,
            ..Session::default()
        };
        let write = |name: &str, text: &str| {
            store.write_text(name, std::iter::once(text)).unwrap();
        };
        write("1.text", "half a thought");
        write("2.text", "of a closed tab");
        write("4.text", "the left side");
        write("5.text", "the right side");
        store.save(&session).unwrap();
        let again = Store::all(&folder.0);
        assert_eq!(again, std::slice::from_ref(&store));
        assert_eq!(again[0].load(), Some(session));
        let Found::Whole(text) = again[0].read_unsaved("1.text").unwrap() else {
            panic!("it is a small text");
        };
        assert_eq!(text, "half a thought");
        assert!(again[0].read_unsaved("2.text").is_err());
        assert!(
            again[0].read_unsaved("5.text").is_ok(),
            "a side keeps its text"
        );
        write("3.pieces", "no journal");
        assert!(again[0].read_unsaved("3.pieces").is_err());
        assert_eq!(store.last_number(), 5);
        assert!(Store::size(&folder.0) > 14);
    }

    /// What version 1.0.0 wrote: every later version has to read it.
    const SESSION_1_0: &str = r#"{
  "frame": { "x": 10.0, "y": 20.0, "width": 1280.0, "height": 800.0, "fills": "Desktop" },
  "folder": "harbor",
  "open_folders": ["harbor/src"],
  "repositories": ["harbor"],
  "section": 2,
  "sidebar": true,
  "groups": [[{
    "path": "harbor/src/main.rs",
    "preview": false,
    "name": "",
    "unsaved": "1.text",
    "size": 14,
    "modified": { "secs_since_epoch": 1797638400, "nanos_since_epoch": 0 },
    "selection": [4, 9],
    "scroll": 3.5,
    "top": 0,
    "folded": [3],
    "encoding": "UTF-8",
    "mark": false,
    "ending": "lf",
    "language": "rust"
  }]],
  "active": [0],
  "active_group": 0,
  "stacked": false,
  "ratio": 0.5
}"#;
    const TEXT_1_0: &str = "half a thought";
    const JOURNAL_1_0: &[u8] =
        b"txtjrnl1\x1c\x00\x00\x00\x1b\x21\x15\x0bb{\"size\":14,\"modified\":null}\
        \x11\x00\x00\x00Sf:3r\x0e\x00, and the rest";

    #[test]
    fn the_tabs_and_the_texts_of_version_1_0_are_read() {
        let folder = Folder::new("session-1.0");
        let store = Store::new(&folder.0).unwrap();
        std::fs::write(store.path("session.json"), SESSION_1_0).unwrap();
        std::fs::write(store.path("1.text"), TEXT_1_0).unwrap();
        std::fs::write(store.path("1.log"), JOURNAL_1_0).unwrap();
        let session = store.load().unwrap();
        assert_eq!(
            session.frame.unwrap().fills,
            crate::window_frame::Fills::Desktop
        );
        assert_eq!(session.folder.as_deref(), Some(Path::new("harbor")));
        assert_eq!(session.section, 2);
        let tab = &session.groups[0][0];
        assert_eq!((tab.size, tab.selection), (14, (4, 9)));
        assert_eq!(tab.ending, LineEnding::Lf);
        let Found::Whole(text) = store.read_unsaved("1.text").unwrap() else {
            panic!("it is a small text");
        };
        assert_eq!(text, "half a thought, and the rest");
    }

    #[test]
    fn every_window_has_its_own_and_a_closed_one_is_forgotten() {
        let folder = Folder::new("session-windows");
        let first = Store::new(&folder.0).unwrap();
        let second = Store::new(&folder.0).unwrap();
        assert_ne!(first, second);
        assert!(Store::all(&folder.0).is_empty(), "nothing was saved yet");
        first.save(&Session::default()).unwrap();
        second.save(&Session::default()).unwrap();
        assert_eq!(Store::all(&folder.0).len(), 2);
        first.forget();
        assert_eq!(Store::all(&folder.0), std::slice::from_ref(&second));
        std::fs::write(second.folder.join("session.json"), "{").unwrap();
        assert_eq!(second.load(), None);
        let third = Store::new(&folder.0).unwrap();
        Store::clear(&folder.0, std::slice::from_ref(&third));
        assert!(third.folder.exists() && !second.folder.exists());
        third.save(&Session::default()).unwrap();
        Store::clear(&folder.0, &[]);
        assert!(third.folder.exists(), "another program may have it open");
    }
}

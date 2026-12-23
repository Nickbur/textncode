//! Earlier versions of files (spec 8.10): copies of what the files held that
//! nobody has committed yet, taken each time one of them was written. git has
//! nothing of that, and a program that rewrites a file twenty times leaves
//! only the last state of it.

use crate::files::disk::Stamp;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// Larger files are not kept.
const MOST: u64 = 2 * 1024 * 1024;
/// All copies together.
const ROOM: u64 = 200 * 1024 * 1024;
const COPIES: usize = 50;
const TWO_WEEKS: i64 = 14 * 24 * 60 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Earlier {
    /// The name of the copy.
    pub number: u64,
    /// When it was taken, in seconds.
    pub taken: i64,
    pub size: u64,
}

/// The copies of all files, the oldest of each first.
#[derive(Debug)]
pub struct Shelf {
    folder: PathBuf,
    files: BTreeMap<PathBuf, Vec<Earlier>>,
    /// The files as they were when they were looked at last.
    seen: HashMap<PathBuf, Stamp>,
    is_read: bool,
}

impl Shelf {
    /// Nothing is read before the first question.
    pub fn new(folder: PathBuf) -> Shelf {
        Shelf {
            folder,
            files: BTreeMap::new(),
            seen: HashMap::new(),
            is_read: false,
        }
    }

    fn index(&self) -> PathBuf {
        self.folder.join("index.json")
    }

    fn copy(&self, number: u64) -> PathBuf {
        self.folder.join(number.to_string())
    }

    /// Says whether the copies are known. A list that can't be read right now
    /// is no empty one: everything in the folder would be taken for a leftover.
    fn read_index(&mut self) -> bool {
        if self.is_read {
            return true;
        }
        match std::fs::read_to_string(self.index()) {
            Ok(text) => {
                self.files = serde_json::from_str(&text)
                    .inspect_err(|e| log::warn!("the list of earlier versions is broken: {e}"))
                    .unwrap_or_default();
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                log::warn!("the list of earlier versions can't be read: {e}");
                return false;
            }
        }
        self.is_read = true;
        // A copy without an entry is from a run that was cut off.
        let known: Vec<PathBuf> = self.all().map(|(_, copy)| self.copy(copy.number)).collect();
        for entry in std::fs::read_dir(&self.folder)
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = entry.path();
            if path != self.index() && !known.contains(&path) {
                let _ = std::fs::remove_file(path);
            }
        }
        true
    }

    fn write_index(&self) {
        let written = serde_json::to_vec(&self.files)
            .map_err(std::io::Error::from)
            .and_then(|bytes| crate::session::put(&self.index(), &bytes));
        if let Err(e) = written {
            log::warn!("the earlier versions can't be written: {e}");
        }
    }

    fn all(&self) -> impl Iterator<Item = (&PathBuf, Earlier)> {
        self.files
            .iter()
            .flat_map(|(path, copies)| copies.iter().map(move |copy| (path, *copy)))
    }

    /// Take a copy of every file that was written since it was looked at last.
    /// Says whether there is a new one.
    pub fn look(&mut self, paths: &[PathBuf], now: i64) -> bool {
        if !self.read_index() {
            return false;
        }
        let mut is_new = false;
        for path in paths {
            let Some(stamp) = Stamp::of(path) else {
                continue;
            };
            let is_known = self.seen.insert(path.clone(), stamp) == Some(stamp);
            if is_known || stamp.size > MOST {
                continue;
            }
            if let Ok(bytes) = std::fs::read(path) {
                is_new |= self.take(path, &bytes, now);
            }
        }
        self.settle(is_new, now)
    }

    /// Keep a text that is about to be written over.
    pub fn put(&mut self, path: &Path, bytes: &[u8], now: i64) -> bool {
        let is_new = self.read_index() && self.take(path, bytes, now);
        self.settle(is_new, now)
    }

    fn take(&mut self, path: &Path, bytes: &[u8], now: i64) -> bool {
        let size = bytes.len() as u64;
        let last = self.files.get(path).and_then(|copies| copies.last());
        let is_same = last.is_some_and(|last| {
            last.size == size && self.read(last.number).as_deref() == Some(bytes)
        });
        if is_same || size == 0 || size > MOST {
            return false;
        }
        let highest = self.all().map(|(_, copy)| copy.number).max();
        let number = highest.map_or(1, |highest| highest + 1);
        let written = std::fs::create_dir_all(&self.folder)
            .and_then(|()| std::fs::write(self.copy(number), bytes));
        if let Err(e) = written {
            log::warn!("an earlier version can't be kept: {e}");
            return false;
        }
        let copies = self.files.entry(path.to_path_buf()).or_default();
        copies.push(Earlier {
            number,
            taken: now,
            size,
        });
        if copies.len() > COPIES {
            let dropped = copies.remove(crowded(copies));
            self.drop_copy(dropped);
        }
        true
    }

    fn settle(&mut self, is_new: bool, now: i64) -> bool {
        self.expire(now);
        if is_new {
            self.write_index();
        }
        is_new
    }

    /// The two weeks end also while nothing new is written.
    fn expire(&mut self, now: i64) {
        let before = self.all().count();
        self.make_room(now, ROOM);
        if self.all().count() != before {
            self.write_index();
        }
    }

    /// Old copies go, and the oldest ones when there are too many.
    fn make_room(&mut self, now: i64, room: u64) {
        let mut all: Vec<Earlier> = self.all().map(|(_, copy)| copy).collect();
        all.sort_by_key(|copy| (copy.taken, copy.number));
        let mut size: u64 = all.iter().map(|copy| copy.size).sum();
        let mut gone = Vec::new();
        for copy in all {
            if now - copy.taken <= TWO_WEEKS && size <= room {
                break;
            }
            size -= copy.size;
            gone.push(copy.number);
            self.drop_copy(copy);
        }
        for copies in self.files.values_mut() {
            copies.retain(|copy| !gone.contains(&copy.number));
        }
        self.files.retain(|_, copies| !copies.is_empty());
    }

    fn drop_copy(&self, copy: Earlier) {
        let _ = std::fs::remove_file(self.copy(copy.number));
    }

    pub fn read(&self, number: u64) -> Option<Vec<u8>> {
        std::fs::read(self.copy(number)).ok()
    }

    /// The copies of a file, the newest first. One that is just what the file
    /// holds now is no earlier version.
    pub fn of(&mut self, path: &Path, now: i64) -> Vec<Earlier> {
        if self.read_index() {
            self.expire(now);
        }
        let mut copies = self.files.get(path).cloned().unwrap_or_default();
        let is_now = copies.last().is_some_and(|last| {
            Stamp::of(path).is_some_and(|stamp| stamp.size == last.size)
                && std::fs::read(path).ok() == self.read(last.number)
        });
        if is_now {
            copies.pop();
        }
        copies.reverse();
        copies
    }

    /// The copies go with a file, or with a folder, that gets another name.
    pub fn moved(&mut self, old: &Path, new: &Path) {
        if !self.read_index() {
            return;
        }
        let inside: Vec<PathBuf> = self
            .files
            .keys()
            .filter(|path| path.starts_with(old))
            .cloned()
            .collect();
        for path in &inside {
            let (Some(copies), Ok(rest)) = (self.files.remove(path), path.strip_prefix(old)) else {
                continue;
            };
            let target = if rest.as_os_str().is_empty() {
                new.to_path_buf()
            } else {
                new.join(rest)
            };
            self.files.insert(target, copies);
        }
        if !inside.is_empty() {
            self.write_index();
        }
    }

    pub fn clear(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.folder)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("the earlier versions can't be deleted: {e}");
        }
        self.files.clear();
        self.is_read = false;
    }

    /// How much all copies take.
    pub fn size(&mut self) -> u64 {
        self.read_index();
        self.all().map(|(_, copy)| copy.size).sum()
    }
}

/// The copy that is missed least: the one with the shortest time between its
/// neighbours. The first and the last one stay.
fn crowded(copies: &[Earlier]) -> usize {
    (1..copies.len() - 1)
        .min_by_key(|index| copies[index + 1].taken - copies[index - 1].taken)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    const NOON: i64 = 1_800_000_000;

    struct Place {
        folder: Folder,
        shelf: Shelf,
    }

    impl Place {
        fn new(name: &str) -> Place {
            let folder = Folder::new(name);
            let shelf = Shelf::new(folder.0.join("versions"));
            Place { folder, shelf }
        }

        fn file(&self) -> PathBuf {
            self.folder.0.join("tide.rs")
        }

        /// Write the file and let the shelf look at it.
        fn write(&mut self, text: &str, now: i64) -> bool {
            std::fs::write(self.file(), text).unwrap();
            self.shelf.seen.clear();
            self.shelf.look(&[self.file()], now)
        }

        fn texts(&mut self) -> Vec<String> {
            let copies = self.shelf.of(&self.file(), NOON);
            copies
                .iter()
                .map(|copy| String::from_utf8(self.shelf.read(copy.number).unwrap()).unwrap())
                .collect()
        }

        fn again(&mut self) {
            self.shelf = Shelf::new(self.shelf.folder.clone());
        }
    }

    #[test]
    fn every_state_of_a_file_is_kept_once() {
        let mut place = Place::new("earlier");
        assert!(place.write("one", NOON));
        assert_eq!(place.texts(), [""; 0], "that is what the file holds");
        assert!(!place.write("one", NOON + 1));
        assert!(place.write("two", NOON + 2));
        assert!(place.write("three", NOON + 3));
        assert_eq!(place.texts(), ["two", "one"]);
        assert!(!place.write("", NOON + 4), "nothing is nothing to keep");
        assert_eq!(place.texts(), ["three", "two", "one"]);
        assert_eq!(place.shelf.size(), 11);
        // They are there again in the next run, without what has no entry.
        std::fs::write(place.shelf.copy(99), "cut off").unwrap();
        place.again();
        assert_eq!(place.texts(), ["three", "two", "one"]);
        assert!(!place.shelf.copy(99).exists());
        let file = place.file();
        assert!(place.shelf.put(&file, b"typed", NOON + 5));
        assert_eq!(place.texts()[0], "typed");
        place.shelf.clear();
        assert_eq!(place.shelf.size(), 0);
        assert!(!place.shelf.folder.exists());
    }

    #[test]
    fn a_file_that_was_not_written_is_not_read() {
        let mut place = Place::new("earlier-seen");
        place.write("one", NOON);
        let file = place.file();
        let gone = place.folder.0.join("gone.rs");
        assert!(!place.shelf.look(&[file.clone(), gone], NOON + 1));
        let large = std::fs::File::create(&file).unwrap();
        large.set_len(MOST + 1).unwrap();
        assert!(!place.shelf.look(&[file], NOON + 2), "too large");
    }

    #[test]
    fn old_copies_go_first() {
        let mut place = Place::new("earlier-room");
        for (index, text) in ["one", "two", "six"].into_iter().enumerate() {
            place.write(text, NOON + index as i64);
        }
        place.shelf.make_room(NOON + 2, 6);
        assert_eq!(place.shelf.size(), 6);
        assert_eq!(place.texts(), ["two"]);
        place.write("ten", NOON + TWO_WEEKS + 2);
        assert_eq!(place.texts(), ["six"], "the ones before are too old");
        // Of many copies in a row the ones close to each other go.
        for index in 0..COPIES as i64 + 5 {
            let day = if index < 3 {
                index * 10_000
            } else {
                30_000 + index
            };
            place.write(&format!("many {index}"), NOON + TWO_WEEKS + 10 + day);
        }
        let texts = place.texts();
        assert_eq!(texts.len(), COPIES - 1);
        for index in 0..3 {
            assert!(texts.contains(&format!("many {index}")));
        }
    }

    #[test]
    fn two_weeks_end_without_a_new_copy() {
        let mut place = Place::new("earlier-expired");
        place.write("one", NOON);
        place.write("two", NOON + 100);
        let (file, later) = (place.file(), NOON + TWO_WEEKS + 50);
        assert!(place.shelf.of(&file, later).is_empty(), "one is too old");
        assert!(!place.shelf.copy(1).exists() && place.shelf.copy(2).exists());
        // Looking at a file that was not written ends them as well.
        place.again();
        assert!(!place.shelf.look(&[], later + 100));
        assert_eq!(place.shelf.size(), 0);
        assert!(!place.shelf.copy(2).exists());
    }

    #[test]
    fn copies_follow_a_file_that_moves() {
        let mut place = Place::new("earlier-moved");
        place.write("one", NOON);
        place.write("two", NOON + 1);
        let (old, new) = (place.folder.0.clone(), place.folder.0.join("harbor"));
        place.shelf.moved(&old.join("other"), &new);
        assert_eq!(place.texts(), ["one"]);
        place.shelf.moved(&old, &new);
        assert!(place.texts().is_empty());
        assert_eq!(place.shelf.of(&new.join("tide.rs"), NOON + 1).len(), 2);
        place
            .shelf
            .moved(&new.join("tide.rs"), &old.join("tide.rs"));
        place.again();
        assert_eq!(place.texts(), ["one"]);
    }

    #[test]
    fn an_index_nobody_can_read_starts_anew() {
        let mut place = Place::new("earlier-broken");
        place.write("one", NOON);
        std::fs::write(place.shelf.index(), "{").unwrap();
        place.again();
        assert!(place.texts().is_empty());
        assert!(place.write("two", NOON + 1));
        // A list that is there and can't be read: nothing is touched.
        let copy = place.shelf.copy(1);
        std::fs::remove_file(place.shelf.index()).unwrap();
        std::fs::create_dir(place.shelf.index()).unwrap();
        place.again();
        assert!(!place.write("three", NOON + 2) && copy.exists());
        // Nowhere to write to.
        place.shelf.clear();
        std::fs::write(&place.shelf.folder, "a file").unwrap();
        assert!(!place.write("three", NOON + 2));
    }
}

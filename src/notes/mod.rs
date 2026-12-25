//! Notes on lines of files (spec 8.11): what somebody wants changed there,
//! written in a comparison or in the editor, for an AI agent to take. One book
//! for all windows; it can be asked from any thread.

pub mod asks;
pub mod place;

use place::{Anchor, Place, locate};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Poll, Waker};
use std::time::{SystemTime, UNIX_EPOCH};

/// Closed notes can be brought back for so long.
const TWO_WEEKS: i64 = 14 * 24 * 60 * 60;

/// Lines that are not in the file any more, from the older version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Removed {
    /// From 0, in that version.
    pub first: usize,
    pub lines: Vec<String>,
}

/// Times are in seconds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    New,
    Given { to: String, at: i64 },
    Fixed { by: String, at: i64 },
    Closed { at: i64 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    /// `None` is the user of this computer.
    pub by: Option<String>,
    pub at: i64,
    pub text: String,
}

/// What a note is about, before it has words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subject {
    pub file: PathBuf,
    /// The version that was looked at: a commit, "index", or "kept copy" for one
    /// that git doesn't have (spec 8.10). `None` is the file as it was then.
    pub version: Option<String>,
    pub removed: Option<Removed>,
    /// Of removed lines, what stands in their place.
    pub lines: Anchor,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    /// Never given twice.
    pub id: u64,
    pub file: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<Removed>,
    origin: Anchor,
    /// The lines as they were seen last, when they are other ones by now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    seen: Option<Anchor>,
    pub text: String,
    /// `None` is the user of this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    pub written: i64,
    pub state: State,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<Answer>,
}

impl Note {
    /// The lines the note is about, as they were.
    pub fn quote(&self) -> &[String] {
        self.removed
            .as_ref()
            .map_or(&self.origin.lines, |removed| &removed.lines)
    }

    pub fn place(&self, text: &[&str]) -> Place {
        locate(&self.origin, self.seen.as_ref(), text)
    }

    /// The first line it had when it was seen last, from 0.
    pub fn last_line(&self) -> usize {
        self.seen.as_ref().unwrap_or(&self.origin).first
    }

    /// Whether an agent should get it. What another agent wrote is for the user
    /// to read, until the user answers.
    pub fn is_ready(&self) -> bool {
        let last = self.answers.last().map_or(&self.by, |answer| &answer.by);
        self.state == State::New && last.is_none()
    }

    pub fn is_open(&self) -> bool {
        !matches!(self.state, State::Closed { .. })
    }
}

/// An agent that waits until the notes are handed over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiter {
    pub id: u64,
    pub who: String,
    pub folder: PathBuf,
}

/// Why nothing was done, in words for a person.
pub type Refusal = String;

/// What a waiter hears: the numbers of the notes, or why there are none.
type Heard = Result<Vec<u64>, Refusal>;

#[derive(Default, Serialize, Deserialize)]
struct Kept {
    /// The number of the last note.
    last: u64,
    notes: Arc<Vec<Note>>,
}

#[derive(Default)]
struct Shelf {
    kept: Kept,
    /// Goes up with every change.
    version: u64,
    listening: Vec<Waker>,
    waiters: Vec<(Waiter, Sender<Heard>)>,
    /// The number of the last waiter.
    last_waiter: u64,
    /// The folders the windows show.
    shown: Vec<PathBuf>,
}

/// All notes. Copies of it are the same book.
#[derive(Clone)]
pub struct Book {
    file: PathBuf,
    shelf: Arc<Mutex<Shelf>>,
    /// The file there couldn't be read nor put aside, so nothing goes over it.
    is_locked: bool,
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs().cast_signed())
}

/// Whether one of two folders lies in the other, or both are the same.
pub fn is_related(one: &Path, other: &Path) -> bool {
    one.starts_with(other) || other.starts_with(one)
}

fn is_old(note: &Note, now: i64) -> bool {
    matches!(note.state, State::Closed { at } if at + TWO_WEEKS < now)
}

/// The notes of a file, and whether the file has to be left as it is.
fn read(file: &Path) -> (Kept, bool) {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Kept::default(), false),
        Err(e) => {
            log::warn!("the notes can't be read: {e}");
            String::new()
        }
    };
    match serde_json::from_str::<Kept>(&text) {
        Ok(mut kept) => {
            let now = now();
            Arc::make_mut(&mut kept.notes).retain(|note| !is_old(note, now));
            (kept, false)
        }
        Err(e) => {
            // Somebody wrote these; the next note must not write over them.
            let aside = file.with_extension(format!("broken-{}.json", now()));
            log::error!("the notes can't be read and are put aside: {e}");
            let moved = std::fs::rename(file, aside);
            if let Err(e) = &moved {
                log::error!("nor can they be put aside: {e}");
            }
            (Kept::default(), moved.is_err())
        }
    }
}

impl Book {
    pub fn open(file: PathBuf) -> Book {
        let (kept, is_locked) = read(&file);
        let shelf = Shelf {
            kept,
            ..Shelf::default()
        };
        Book {
            file,
            shelf: Arc::new(Mutex::new(shelf)),
            is_locked,
        }
    }

    fn shelf(&self) -> MutexGuard<'_, Shelf> {
        self.shelf.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Wait for the next change after the one with this number.
    pub async fn changed(&self, since: u64) -> u64 {
        std::future::poll_fn(|cx| {
            let mut shelf = self.shelf();
            if shelf.version != since {
                return Poll::Ready(shelf.version);
            }
            shelf.listening.push(cx.waker().clone());
            Poll::Pending
        })
        .await
    }

    pub fn version(&self) -> u64 {
        self.shelf().version
    }

    pub fn notes(&self) -> Arc<Vec<Note>> {
        self.shelf().kept.notes.clone()
    }

    /// Change something, write the notes down and tell the windows.
    fn change<R>(&self, change: impl FnOnce(&mut Kept) -> R) -> R {
        let mut shelf = self.shelf();
        let before = shelf.kept.notes.clone();
        let result = change(&mut shelf.kept);
        if *shelf.kept.notes == *before {
            return result;
        }
        if !self.is_locked {
            let written = serde_json::to_vec_pretty(&shelf.kept)
                .map_err(std::io::Error::from)
                .and_then(|bytes| crate::session::put(&self.file, &bytes));
            if let Err(e) = written {
                log::error!("the notes can't be written: {e}");
            }
        }
        Self::tell(&mut shelf);
        result
    }

    fn tell(shelf: &mut Shelf) {
        shelf.version += 1;
        for waker in shelf.listening.drain(..) {
            waker.wake();
        }
    }

    /// Change a note that is there, or say why not.
    fn with(
        &self,
        id: u64,
        change: impl FnOnce(&mut Note) -> Result<(), Refusal>,
    ) -> Result<(), Refusal> {
        self.change(|kept| {
            let notes = Arc::make_mut(&mut kept.notes);
            match notes.iter_mut().find(|note| note.id == id) {
                Some(note) => change(note),
                None => Err(format!("There is no note {id}")),
            }
        })
    }

    pub fn write(&self, subject: Subject, text: &str, by: Option<String>, now: i64) -> u64 {
        self.change(|kept| {
            kept.last += 1;
            let note = Note {
                id: kept.last,
                file: subject.file,
                version: subject.version,
                removed: subject.removed,
                origin: subject.lines,
                seen: None,
                text: text.trim().to_string(),
                by,
                written: now,
                state: State::New,
                answers: Vec::new(),
            };
            let notes = Arc::make_mut(&mut kept.notes);
            notes.retain(|note| !is_old(note, now));
            notes.push(note);
            kept.last
        })
    }

    /// Put other words into a note nobody has taken yet.
    pub fn reword(&self, id: u64, text: &str) -> Result<(), Refusal> {
        self.with(id, |note| {
            if note.state != State::New {
                return Err(format!("Note {id} was taken already"));
            }
            note.text = text.trim().to_string();
            Ok(())
        })
    }

    /// Write below a note. An answer of the user asks for more: the note is new
    /// again. One of an agent shows that it has the note.
    pub fn answer(&self, id: u64, by: Option<String>, text: &str, now: i64) -> Result<(), Refusal> {
        let text = text.trim().to_string();
        if text.is_empty() {
            return Err("The answer is empty".into());
        }
        self.with(id, |note| {
            if !note.is_open() {
                return Err(format!("Note {id} is closed"));
            }
            match &by {
                None => note.state = State::New,
                Some(who) if note.state == State::New => {
                    note.state = State::Given {
                        to: who.clone(),
                        at: now,
                    };
                }
                Some(_) => {}
            }
            note.answers.push(Answer { by, at: now, text });
            Ok(())
        })
    }

    pub fn fix(&self, id: u64, by: String, now: i64) -> Result<(), Refusal> {
        self.with(id, |note| {
            if !note.is_open() {
                return Err(format!("Note {id} is closed"));
            }
            note.state = State::Fixed { by, at: now };
            Ok(())
        })
    }

    pub fn close(&self, id: u64, now: i64) -> Result<(), Refusal> {
        self.with(id, |note| {
            if !note.is_open() {
                return Err(format!("Note {id} is closed already"));
            }
            note.state = State::Closed { at: now };
            Ok(())
        })
    }

    pub fn reopen(&self, id: u64) -> Result<(), Refusal> {
        self.with(id, |note| {
            if note.is_open() {
                return Err(format!("Note {id} is not closed"));
            }
            note.state = State::New;
            Ok(())
        })
    }

    /// The text of a file was read: remember where its notes stand in it now.
    /// `known` has those somebody watched while the text was typed into.
    pub fn follow(&self, file: &Path, text: &[&str], known: &[(u64, Range<usize>)]) {
        if !self.notes().iter().any(|note| note.file == file) {
            return;
        }
        self.change(|kept| {
            let is_meant = |note: &&mut Note| note.file == file && note.is_open();
            for note in Arc::make_mut(&mut kept.notes).iter_mut().filter(is_meant) {
                let watched = known.iter().find(|(id, _)| *id == note.id);
                let lines = match watched {
                    Some((_, lines)) => Some(lines.clone()),
                    None => note.place(text).lines(),
                };
                // Without a place the last one is the best there is.
                if let Some(lines) = lines {
                    let seen = Anchor::of(text, lines);
                    note.seen = (seen != note.origin).then_some(seen);
                }
            }
        });
    }

    /// Files or folders have other names now.
    pub fn moved(&self, moved: &[(PathBuf, PathBuf)]) {
        self.change(|kept| {
            for note in Arc::make_mut(&mut kept.notes) {
                let inside = moved
                    .iter()
                    .find_map(|(old, new)| Some((note.file.strip_prefix(old).ok()?, new)));
                if let Some((rest, new)) = inside {
                    note.file = if rest.as_os_str().is_empty() {
                        new.clone()
                    } else {
                        new.join(rest)
                    };
                }
            }
        });
    }

    // Handing over

    /// The new notes of a folder count as given from now on.
    pub fn take(&self, folder: &Path, who: &str, now: i64) -> Vec<u64> {
        self.change(|kept| {
            let mut taken = Vec::new();
            for note in Arc::make_mut(&mut kept.notes) {
                if note.is_ready() && note.file.starts_with(folder) {
                    note.state = State::Given {
                        to: who.to_string(),
                        at: now,
                    };
                    taken.push(note.id);
                }
            }
            taken
        })
    }

    pub fn waiters(&self) -> Vec<Waiter> {
        let shelf = self.shelf();
        shelf
            .waiters
            .iter()
            .map(|(waiter, _)| waiter.clone())
            .collect()
    }

    /// The new notes the agents that wait in this folder would get.
    pub fn ready(&self, folder: &Path) -> BTreeSet<u64> {
        let waiters = self.waiters();
        let asked: Vec<&PathBuf> = waiters
            .iter()
            .map(|waiter| &waiter.folder)
            .filter(|asked| is_related(asked, folder))
            .collect();
        self.notes()
            .iter()
            .filter(|note| note.is_ready())
            .filter(|note| asked.iter().any(|folder| note.file.starts_with(folder)))
            .map(|note| note.id)
            .collect()
    }

    /// Give the new notes to the agents that wait in this folder. With several,
    /// a note goes to the one that has waited longest. Says how many went.
    pub fn hand_over(&self, folder: &Path, now: i64) -> usize {
        let mut count = 0;
        for waiter in self.waiters() {
            if !is_related(&waiter.folder, folder) {
                continue;
            }
            let taken = self.take(&waiter.folder, &waiter.who, now);
            if !taken.is_empty() {
                count += taken.len();
                self.end_waiting(waiter.id, Ok(taken));
            }
        }
        count
    }

    /// `None` when no window shows the folder: nobody would see the button.
    fn begin_waiting(&self, who: String, folder: PathBuf, tell: Sender<Heard>) -> Option<u64> {
        let mut shelf = self.shelf();
        if !shelf.shown.iter().any(|shown| is_related(shown, &folder)) {
            return None;
        }
        shelf.last_waiter += 1;
        let id = shelf.last_waiter;
        shelf.waiters.push((Waiter { id, who, folder }, tell));
        Self::tell(&mut shelf);
        Some(id)
    }

    fn end_waiting(&self, id: u64, heard: Heard) {
        let mut shelf = self.shelf();
        let Some(at) = shelf.waiters.iter().position(|(waiter, _)| waiter.id == id) else {
            return;
        };
        let (_, tell) = shelf.waiters.remove(at);
        // Nobody listens when the caller has given up.
        let _ = tell.send(heard);
        Self::tell(&mut shelf);
    }

    /// The folders of all windows. Who waits for one that no window shows any
    /// more would wait for ever.
    pub fn show(&self, folders: Vec<PathBuf>) {
        let lost: Vec<u64> = self
            .waiters()
            .into_iter()
            .filter(|waiter| {
                let mut shown = folders.iter();
                !shown.any(|shown| is_related(shown, &waiter.folder))
            })
            .map(|waiter| waiter.id)
            .collect();
        self.shelf().shown = folders;
        for id in lost {
            self.end_waiting(id, Err("The window with this folder was closed".into()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    use std::sync::mpsc::channel;

    const TEXT: [&str; 5] = ["fn tide() {", "    let port = 2;", "    port", "}", ""];

    fn subject(folder: &Folder, file: &str, line: usize) -> Subject {
        Subject {
            file: folder.0.join(file),
            version: None,
            removed: None,
            lines: Anchor::of(&TEXT, line..line + 1),
        }
    }

    fn state(book: &Book, id: u64) -> State {
        let notes = book.notes();
        let note = notes.iter().find(|note| note.id == id);
        note.expect("it is there").state.clone()
    }

    #[test]
    fn notes_come_back_and_keep_their_numbers() {
        let folder = Folder::new("notes-kept");
        let file = folder.0.join("notes.json");
        let book = Book::open(file.clone());
        let one = book.write(subject(&folder, "a.rs", 1), " Why 2? \n", None, 100);
        let two = book.write(subject(&folder, "b.rs", 2), "Return it", None, 100);
        assert_eq!((one, two), (1, 2));
        book.close(one, 100).unwrap();
        assert_eq!(book.notes()[0].text, "Why 2?");
        assert_eq!(book.notes()[0].quote(), ["    let port = 2;"]);
        // Two weeks later a closed note is gone, and its number stays taken.
        let three = book.write(subject(&folder, "a.rs", 1), "x", None, 101 + TWO_WEEKS);
        assert_eq!(three, 3);
        let again = Book::open(file.clone());
        assert_eq!(again.notes(), book.notes());
        let ids: Vec<u64> = again.notes().iter().map(|note| note.id).collect();
        assert_eq!(ids, [2, 3]);
        assert_eq!(again.write(subject(&folder, "a.rs", 1), "y", None, 0), 4);
    }

    #[test]
    fn notes_that_cannot_be_read_are_put_aside() {
        let folder = Folder::new("notes-broken");
        let half = "{\"last\": 9, \"notes\"";
        let file = folder.write("notes.json", half);
        let book = Book::open(file.clone());
        assert!(book.notes().is_empty());
        book.write(subject(&folder, "a.rs", 1), "x", None, 1);
        let is_aside = |entry: &std::fs::DirEntry| entry.path() != file;
        let aside: Vec<_> = std::fs::read_dir(&folder.0)
            .unwrap()
            .flatten()
            .filter(is_aside)
            .collect();
        assert_eq!(aside.len(), 1);
        assert_eq!(std::fs::read_to_string(aside[0].path()).unwrap(), half);
    }

    #[test]
    fn closed_notes_are_gone_after_two_weeks_also_without_a_new_one() {
        let folder = Folder::new("notes-expired");
        let file = folder.0.join("notes.json");
        let book = Book::open(file.clone());
        let old = book.write(subject(&folder, "a.rs", 1), "x", None, now());
        let new = book.write(subject(&folder, "a.rs", 1), "y", None, now());
        book.close(old, now() - TWO_WEEKS - 10).unwrap();
        book.close(new, now() - 10).unwrap();
        let ids: Vec<u64> = Book::open(file)
            .notes()
            .iter()
            .map(|note| note.id)
            .collect();
        assert_eq!(ids, [new]);
    }

    #[test]
    fn notes_that_cannot_be_put_aside_are_not_written_over() {
        let folder = Folder::new("notes-locked");
        let file = folder.write("notes.json", "{");
        // A folder in every place the file could go to.
        let started = now();
        for second in started..started + 30 {
            std::fs::create_dir(file.with_extension(format!("broken-{second}.json"))).unwrap();
        }
        let book = Book::open(file.clone());
        let id = book.write(subject(&folder, "a.rs", 1), "x", None, 1);
        assert_eq!(book.notes()[0].id, id, "it is there for this run");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{");
    }

    #[test]
    fn a_note_goes_from_hand_to_hand() {
        let folder = Folder::new("notes-states");
        let book = Book::open(folder.0.join("notes.json"));
        let id = book.write(subject(&folder, "a.rs", 1), "Why 2?", None, 1);
        book.reword(id, "Why not 3?").unwrap();
        assert_eq!(book.take(&folder.0, "Claude", 5), [id]);
        assert!(book.take(&folder.0, "Codex", 6).is_empty(), "it is taken");
        let given = State::Given {
            to: "Claude".into(),
            at: 5,
        };
        assert_eq!(state(&book, id), given);
        assert!(book.reword(id, "x").unwrap_err().contains("taken already"));
        let claude = Some("Claude".to_string());
        book.answer(id, claude, "It is a port", 6).unwrap();
        assert_eq!(state(&book, id), given);
        book.fix(id, "Claude".into(), 7).unwrap();
        // The user isn't content: whoever comes next gets it again.
        book.answer(id, None, "Still 2", 8).unwrap();
        assert_eq!(state(&book, id), State::New);
        book.answer(id, Some("Codex".into()), "I see", 9).unwrap();
        assert!(matches!(state(&book, id), State::Given { to, .. } if to == "Codex"));
        assert!(book.answer(id, None, "  ", 9).is_err());
        book.close(id, 10).unwrap();
        assert!(book.close(id, 10).unwrap_err().contains("already"));
        assert!(book.fix(id, "x".into(), 10).is_err());
        assert!(book.answer(id, None, "x", 10).is_err());
        book.reopen(id).unwrap();
        assert!(book.reopen(id).unwrap_err().contains("not closed"));
        assert_eq!(state(&book, id), State::New);
        assert_eq!(book.close(77, 1).unwrap_err(), "There is no note 77");
        assert_eq!(book.notes()[0].answers.len(), 3);
        // A note of an agent is for the user, until there is an answer.
        let agent = Some("Claude".to_string());
        let theirs = book.write(subject(&folder, "a.rs", 1), "Two files now", agent, 1);
        assert!(!book.take(&folder.0, "Codex", 2).contains(&theirs));
        book.answer(theirs, None, "Make it one", 3).unwrap();
        assert!(book.take(&folder.0, "Codex", 4).contains(&theirs));
    }

    #[test]
    fn a_note_follows_its_file_and_its_lines() {
        let folder = Folder::new("notes-follow");
        let book = Book::open(folder.0.join("notes.json"));
        let id = book.write(subject(&folder, "src/a.rs", 1), "Why 2?", None, 1);
        let place = |text: &[&str]| book.notes()[0].place(text);
        let file = folder.0.join("src/a.rs");
        let later = [
            "// new",
            "fn tide() {",
            "    let quay = 5;",
            "    port",
            "}",
        ];
        book.follow(&file, &later, &[]);
        assert_eq!(place(&later), Place::Changed(2..3));
        assert_eq!(book.notes()[0].last_line(), 2);
        // Everything around it was rewritten while an editor watched the line.
        let last = ["a", "b", "    let quay = 6;", "c"];
        book.follow(&file, &last, &[(id, 2..3)]);
        assert_eq!(place(&last), Place::Changed(2..3));
        assert_eq!(place(&TEXT), Place::Same(1..2), "as it was at first");
        book.follow(&file, &["nothing"], &[]);
        assert_eq!(place(&last), Place::Changed(2..3), "it is not forgotten");
        book.moved(&[(folder.0.join("src"), folder.0.join("lib"))]);
        assert_eq!(book.notes()[0].file, folder.0.join("lib/a.rs"));
        book.moved(&[(folder.0.join("lib/a.rs"), folder.0.join("b.rs"))]);
        assert_eq!(book.notes()[0].file, folder.0.join("b.rs"));
    }

    #[test]
    fn notes_go_to_those_who_wait_in_the_folder() {
        let folder = Folder::new("notes-hand");
        let book = Book::open(folder.0.join("notes.json"));
        let (first, second) = (folder.0.join("one"), folder.0.join("two"));
        book.show(vec![first.clone()]);
        let (tell, heard) = channel();
        let elsewhere = book.begin_waiting("x".into(), second.clone(), tell.clone());
        assert_eq!(elsewhere, None);
        let id = book.begin_waiting("Claude".into(), first.clone(), tell);
        assert!(book.ready(&first).is_empty());
        assert_eq!(book.hand_over(&first, 1), 0, "it goes on waiting");
        let one = book.write(subject(&folder, "one/a.rs", 1), "Why?", None, 1);
        book.write(subject(&folder, "two/b.rs", 1), "Not yours", None, 1);
        assert_eq!(book.ready(&first), BTreeSet::from([one]));
        assert!(book.ready(&second).is_empty());
        assert_eq!(Some(book.waiters()[0].id), id);
        assert_eq!(book.hand_over(&second, 2), 0, "nobody waits there");
        assert_eq!(book.hand_over(&first, 2), 1);
        assert_eq!(heard.recv().unwrap(), Ok(vec![one]));
        assert!(book.waiters().is_empty());
        let (tell, heard) = channel();
        book.begin_waiting("Claude".into(), folder.0.clone(), tell);
        book.show(vec![second.clone()]);
        assert_eq!(book.waiters().len(), 1, "a window inside it is left");
        book.show(Vec::new());
        assert!(heard.recv().unwrap().unwrap_err().contains("closed"));
    }

    #[test]
    fn every_change_is_heard_once() {
        use std::future::Future as _;
        let folder = Folder::new("notes-heard");
        let book = Book::open(folder.0.join("notes.json"));
        let mut cx = std::task::Context::from_waker(Waker::noop());
        let mut next = std::pin::pin!(book.changed(0));
        assert!(next.as_mut().poll(&mut cx).is_pending());
        let id = book.write(subject(&folder, "a.rs", 1), "Why?", None, 1);
        assert_eq!(next.as_mut().poll(&mut cx), Poll::Ready(1));
        assert!(book.close(7, 1).is_err());
        book.reword(id, "Why?").unwrap();
        assert_eq!(book.version(), 1, "nothing is another one");
    }
}

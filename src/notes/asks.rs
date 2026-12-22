//! What an AI program can do with the notes (spec 8.11), without a window, a
//! protocol or names of commands: those belong to the entry all desktop apps
//! share. Every call has its question and its answer, and a refusal is an
//! answer in words that can be handed on to a person.

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the entry for AI programs calls it, a module of its own for all apps"
    )
)]

use super::place::{Anchor, Place};
use super::{Answer, Book, Heard, Note, Refusal, State, Subject, now};
use crate::files::disk;
use crate::text::encoding::Charset;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome<T> {
    Done(T),
    Refused { why: Refusal },
}

impl<T> From<Result<T, Refusal>> for Outcome<T> {
    fn from(result: Result<T, Refusal>) -> Outcome<T> {
        match result {
            Ok(done) => Outcome::Done(done),
            Err(why) => Outcome::Refused { why },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    New,
    Given,
    Fixed,
    Closed,
}

impl Kind {
    fn of(state: &State) -> Kind {
        match state {
            State::New => Kind::New,
            State::Given { .. } => Kind::Given,
            State::Fixed { .. } => Kind::Fixed,
            State::Closed { .. } => Kind::Closed,
        }
    }
}

/// The lines of a file, counted from 1.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lines {
    /// They are as they were when the note was written.
    Same { first: usize, last: usize },
    /// They were rewritten since.
    Changed { first: usize, last: usize },
    /// They are gone, or were removed before the note was written; with the line
    /// that stands there now, when that is known.
    Gone { near: Option<usize> },
    /// The file is there, and is no text or is too large to be read (32 MB).
    Unknown,
}

impl Lines {
    fn of(note: &Note, text: &str) -> Lines {
        let lines: Vec<&str> = text.lines().collect();
        match note.place(&lines) {
            // What stands in the place of removed lines is something else.
            Place::Same(lines) | Place::Changed(lines) if note.removed.is_some() => Lines::Gone {
                near: Some(lines.start + 1),
            },
            Place::Same(lines) => Lines::Same {
                first: lines.start + 1,
                last: lines.end,
            },
            Place::Changed(lines) => Lines::Changed {
                first: lines.start + 1,
                last: lines.end,
            },
            Place::Gone(near) => Lines::Gone {
                near: near.map(|line| line + 1),
            },
        }
    }
}

/// A note as an agent gets it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Told {
    pub id: u64,
    pub file: PathBuf,
    /// In the file as it is on the disk now.
    pub lines: Lines,
    /// The lines as they were.
    pub quote: Vec<String>,
    /// The quoted lines were removed by the change that was looked at.
    pub removed: bool,
    /// The version that was looked at: a commit, "index" or "kept copy"; `None`
    /// is the file itself.
    pub version: Option<String>,
    pub text: String,
    /// Who wrote it; `None` is the user.
    pub by: Option<String>,
    pub written: i64,
    pub state: State,
    pub answers: Vec<Answer>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct List {
    /// It and everything below it.
    pub folder: PathBuf,
    /// Nothing means all that are not closed.
    #[serde(default)]
    pub states: Vec<Kind>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listed {
    pub notes: Vec<Told>,
}

/// For taking the new notes, and for waiting until they are handed over.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Want {
    pub folder: PathBuf,
    /// The name of the agent, as the user knows it.
    pub who: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reply {
    pub id: u64,
    pub who: String,
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Fix {
    pub id: u64,
    pub who: String,
    /// What was done, written below the note.
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Add {
    pub file: PathBuf,
    /// From 1, both included.
    pub first: usize,
    pub last: usize,
    pub who: String,
    pub text: String,
}

/// The note that was written, answered or marked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changed {
    pub id: u64,
}

/// For closing notes and for opening them again.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Turn {
    pub ids: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turned {
    pub done: Vec<u64>,
    /// The others, each with the reason.
    pub left: Vec<(u64, Refusal)>,
}

/// A path as the book has it: whole, and in the letters of the disk.
fn on_disk(path: &Path) -> Result<PathBuf, Refusal> {
    path.canonicalize()
        .map(|path| crate::files::plain(&path))
        .map_err(|_| format!("{} is not there", path.display()))
}

/// A file as text; `None` when it is none, is not there, or is larger than the
/// editor reads whole: a log of gigabytes is read again with every change.
pub fn text_of(file: &Path) -> Option<String> {
    let size = std::fs::metadata(file).ok()?.len();
    if size > disk::WHOLE {
        return None;
    }
    let loaded = disk::read(file, None, Charset::UTF8, false).ok()?;
    Some(loaded.decoded.text)
}

/// The notes with the places they have now. Every file is read once.
fn told<'a>(notes: impl Iterator<Item = &'a Note>) -> Listed {
    let mut texts: HashMap<&Path, Option<String>> = HashMap::new();
    let tell = |note: &'a Note| {
        let text = texts
            .entry(&note.file)
            .or_insert_with(|| text_of(&note.file));
        Told {
            id: note.id,
            file: note.file.clone(),
            lines: match text {
                Some(text) => Lines::of(note, text),
                None if note.file.is_file() => Lines::Unknown,
                None => Lines::Gone { near: None },
            },
            quote: note.quote().to_vec(),
            removed: note.removed.is_some(),
            version: note.version.clone(),
            text: note.text.clone(),
            by: note.by.clone(),
            written: note.written,
            state: note.state.clone(),
            answers: note.answers.clone(),
        }
    };
    Listed {
        notes: notes.map(tell).collect(),
    }
}

impl Book {
    fn told(&self, ids: &[u64]) -> Listed {
        told(self.notes().iter().filter(|note| ids.contains(&note.id)))
    }

    pub fn ask_list(&self, ask: &List) -> Outcome<Listed> {
        let listed = on_disk(&ask.folder).map(|folder| {
            let is_meant = |note: &&Note| {
                let is_wanted = if ask.states.is_empty() {
                    note.is_open()
                } else {
                    ask.states.contains(&Kind::of(&note.state))
                };
                is_wanted && note.file.starts_with(&folder)
            };
            told(self.notes().iter().filter(is_meant))
        });
        listed.into()
    }

    pub fn ask_take(&self, ask: &Want) -> Outcome<Listed> {
        let taken =
            on_disk(&ask.folder).map(|folder| self.told(&self.take(&folder, &ask.who, now())));
        taken.into()
    }

    /// Returns at once. The one who asked hears of the notes, or of a refusal,
    /// from `Waiting::answer`.
    pub fn ask_wait(&self, ask: Want) -> Waiting {
        let (tell, heard) = channel();
        let begun = on_disk(&ask.folder).and_then(|folder| {
            let why = format!("No window has the folder {} open", folder.display());
            self.begin_waiting(ask.who, folder, tell).ok_or(why)
        });
        let (id, refused) = match begun {
            Ok(id) => (Some(id), None),
            Err(why) => (None, Some(why)),
        };
        Waiting {
            stop: Stop {
                book: self.clone(),
                id,
            },
            refused,
            heard,
        }
    }

    pub fn ask_answer(&self, ask: &Reply) -> Outcome<Changed> {
        self.answer(ask.id, Some(ask.who.clone()), &ask.text, now())
            .map(|()| Changed { id: ask.id })
            .into()
    }

    pub fn ask_fix(&self, ask: &Fix) -> Outcome<Changed> {
        let said = ask.text.as_deref().filter(|text| !text.trim().is_empty());
        let answered = said.map_or(Ok(()), |text| {
            self.answer(ask.id, Some(ask.who.clone()), text, now())
        });
        answered
            .and_then(|()| self.fix(ask.id, ask.who.clone(), now()))
            .map(|()| Changed { id: ask.id })
            .into()
    }

    fn turn(ids: &[u64], turn: impl Fn(u64) -> Result<(), Refusal>) -> Outcome<Turned> {
        let mut turned = Turned {
            done: Vec::new(),
            left: Vec::new(),
        };
        for id in ids {
            match turn(*id) {
                Ok(()) => turned.done.push(*id),
                Err(why) => turned.left.push((*id, why)),
            }
        }
        Outcome::Done(turned)
    }

    /// Only when the user has said so: whether something is fixed is the user's
    /// to judge.
    pub fn ask_close(&self, ask: &Turn) -> Outcome<Turned> {
        Self::turn(&ask.ids, |id| self.close(id, now()))
    }

    pub fn ask_reopen(&self, ask: &Turn) -> Outcome<Turned> {
        Self::turn(&ask.ids, |id| self.reopen(id))
    }

    pub fn ask_add(&self, ask: &Add) -> Outcome<Changed> {
        let added = on_disk(&ask.file).and_then(|file| {
            let shown = file.display();
            let text = text_of(&file)
                .ok_or_else(|| format!("{shown} is no text, or larger than 32 MB"))?;
            let lines: Vec<&str> = text.lines().collect();
            let (first, last, count) = (ask.first, ask.last, lines.len());
            if first == 0 || first > last || last > count {
                return Err(format!(
                    "{shown} has {count} lines, and not {first} to {last}"
                ));
            }
            if ask.text.trim().is_empty() {
                return Err("The note is empty".into());
            }
            let subject = Subject {
                lines: Anchor::of(&lines, first - 1..last),
                version: None,
                removed: None,
                file,
            };
            Ok(self.write(subject, &ask.text, Some(ask.who.clone()), now()))
        });
        added.map(|id| Changed { id }).into()
    }
}

/// Calls the waiting off, from any thread.
#[derive(Clone)]
pub struct Stop {
    book: Book,
    id: Option<u64>,
}

impl Stop {
    pub fn stop(&self) {
        if let Some(id) = self.id {
            self.book
                .end_waiting(id, Err("The waiting was called off".into()));
        }
    }
}

/// An agent that waits for the button. Once dropped it waits no more.
pub struct Waiting {
    stop: Stop,
    refused: Option<Refusal>,
    heard: Receiver<Heard>,
}

impl Waiting {
    pub fn stop(&self) -> Stop {
        self.stop.clone()
    }

    /// Holds the thread it is called on until there is an answer.
    pub fn answer(mut self) -> Outcome<Listed> {
        if let Some(why) = self.refused.take() {
            return Outcome::Refused { why };
        }
        let heard = self.heard.recv();
        heard
            .unwrap_or_else(|_| Err("text\\ncode has ended".into()))
            .map(|ids| self.stop.book.told(&ids))
            .into()
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    fn book(name: &str) -> (Folder, Book) {
        let folder = Folder::new(name);
        folder.write("src/a.rs", "fn tide() {\n    let port = 2;\n    port\n}\n");
        let book = Book::open(folder.0.join("notes.json"));
        (folder, book)
    }

    fn add(folder: &Folder, first: usize, last: usize, text: &str) -> Add {
        Add {
            file: folder.0.join("src/a.rs"),
            first,
            last,
            who: "Claude".into(),
            text: text.into(),
        }
    }

    fn want(folder: &Path, who: &str) -> Want {
        Want {
            folder: folder.to_path_buf(),
            who: who.into(),
        }
    }

    fn done<T: std::fmt::Debug>(outcome: Outcome<T>) -> T {
        match outcome {
            Outcome::Done(done) => done,
            Outcome::Refused { why } => panic!("refused: {why}"),
        }
    }

    fn why<T: std::fmt::Debug>(outcome: Outcome<T>) -> String {
        match outcome {
            Outcome::Refused { why } => why,
            Outcome::Done(done) => panic!("done: {done:?}"),
        }
    }

    #[test]
    fn a_folder_is_listed_with_the_places_of_now() {
        let (folder, book) = book("asks-list");
        let list = |states: &[Kind]| {
            let ask = List {
                folder: folder.0.clone(),
                states: states.to_vec(),
            };
            done(book.ask_list(&ask)).notes
        };
        let id = done(book.ask_add(&add(&folder, 2, 2, "Why 2?"))).id;
        assert_eq!(list(&[])[0].lines, Lines::Same { first: 2, last: 2 });
        folder.write(
            "src/a.rs",
            "\nfn tide() {\n    let port = 3;\n    port\n}\n",
        );
        let told = list(&[Kind::New]).remove(0);
        assert_eq!(told.lines, Lines::Changed { first: 3, last: 3 });
        assert_eq!(told.quote, ["    let port = 2;"]);
        assert_eq!((told.by.as_deref(), told.removed), (Some("Claude"), false));
        folder.write("src/a.rs", "fn tide() {\n    port\n}\n");
        assert_eq!(list(&[])[0].lines, Lines::Gone { near: Some(2) });
        std::fs::remove_file(folder.0.join("src/a.rs")).unwrap();
        assert_eq!(list(&[])[0].lines, Lines::Gone { near: None });
        assert!(list(&[Kind::Given, Kind::Fixed]).is_empty());
        let turned = done(book.ask_close(&Turn { ids: vec![id, 9] }));
        assert_eq!((turned.done, turned.left[0].0), (vec![id], 9));
        assert!(list(&[]).is_empty());
        assert_eq!(list(&[Kind::Closed]).len(), 1);
        done(book.ask_reopen(&Turn { ids: vec![id] }));
        assert_eq!(list(&[]).len(), 1);
        let gone = List {
            folder: folder.0.join("gone"),
            states: Vec::new(),
        };
        assert!(why(book.ask_list(&gone)).ends_with("is not there"));
    }

    #[test]
    fn removed_lines_are_told_as_such() {
        let (folder, book) = book("asks-removed");
        let text = ["fn tide() {", "    let port = 2;", "    port", "}"];
        let subject = Subject {
            file: folder.0.join("src/a.rs"),
            version: Some("index".into()),
            removed: Some(super::super::Removed {
                first: 1,
                lines: vec!["    let port = 1;".into()],
            }),
            lines: Anchor::of(&text, 1..2),
        };
        let id = book.write(subject, "Keep it", None, 1);
        let told = book.told(&[id]).notes.remove(0);
        assert_eq!(told.lines, Lines::Gone { near: Some(2) });
        assert_eq!(told.quote, ["    let port = 1;"]);
        assert!(told.removed && told.version.as_deref() == Some("index"));
    }

    #[test]
    fn notes_are_taken_answered_and_fixed() {
        let (folder, book) = book("asks-take");
        let id = done(book.ask_add(&add(&folder, 1, 3, "Shorter?"))).id;
        book.answer(id, None, "Yes", 1).unwrap();
        let src = folder.0.join("src");
        let taken = done(book.ask_take(&want(&src, "Claude"))).notes;
        assert_eq!((taken[0].id, taken[0].quote.len()), (id, 3));
        assert!(matches!(&taken[0].state, State::Given { to, .. } if to == "Claude"));
        assert!(done(book.ask_take(&want(&src, "Codex"))).notes.is_empty());
        let reply = Reply {
            id,
            who: "Claude".into(),
            text: "How short?".into(),
        };
        assert_eq!(done(book.ask_answer(&reply)), Changed { id });
        let fix = |id| Fix {
            id,
            who: "Claude".into(),
            text: Some("One line now".into()),
        };
        done(book.ask_fix(&fix(id)));
        let note = book.notes()[0].clone();
        assert!(matches!(note.state, State::Fixed { .. }));
        assert_eq!(note.answers.len(), 3);
        assert_eq!(why(book.ask_fix(&fix(5))), "There is no note 5");
    }

    #[test]
    fn a_note_needs_lines_and_words() {
        let (folder, book) = book("asks-add");
        let refused = |ask: Add| why(book.ask_add(&ask));
        assert!(refused(add(&folder, 0, 1, "x")).contains("has 4 lines"));
        assert!(refused(add(&folder, 3, 9, "x")).contains("3 to 9"));
        assert_eq!(refused(add(&folder, 1, 1, " ")), "The note is empty");
        std::fs::write(folder.0.join("src/a.rs"), [0, 1, 2, 0]).unwrap();
        assert!(refused(add(&folder, 1, 1, "x")).contains("no text"));
        assert!(book.notes().is_empty());
    }

    #[test]
    fn a_file_too_large_to_read_has_no_place() {
        let (folder, book) = book("asks-large");
        done(book.ask_add(&add(&folder, 2, 2, "Why 2?")));
        let large = "a\n".repeat(usize::try_from(disk::WHOLE).unwrap() / 2 + 1);
        folder.write("src/a.rs", &large);
        let ask = List {
            folder: folder.0.clone(),
            states: Vec::new(),
        };
        assert_eq!(done(book.ask_list(&ask)).notes[0].lines, Lines::Unknown);
    }

    #[test]
    fn an_agent_waits_on_a_thread_of_its_own() {
        let (folder, book) = book("asks-wait");
        let wait = || book.ask_wait(want(&folder.0, "Claude"));
        assert!(why(wait().answer()).starts_with("No window has"));
        book.show(vec![folder.0.join("src")]);
        let id = done(book.ask_add(&add(&folder, 2, 2, "Why 2?"))).id;
        book.answer(id, None, "Make it 3", 1).unwrap();
        let waiting = wait();
        assert_eq!(book.waiters().len(), 1);
        let agent = std::thread::spawn(move || waiting.answer());
        assert_eq!(book.hand_over(&folder.0, 1), 1);
        assert_eq!(done(agent.join().unwrap()).notes[0].text, "Why 2?");
        // Called off from outside, and by letting go.
        let waiting = wait();
        let stop = waiting.stop();
        let agent = std::thread::spawn(move || waiting.answer());
        stop.stop();
        assert_eq!(why(agent.join().unwrap()), "The waiting was called off");
        drop(wait());
        assert!(book.waiters().is_empty());
    }

    #[test]
    fn questions_and_answers_go_over_a_wire() {
        let (folder, book) = book("asks-wire");
        done(book.ask_add(&add(&folder, 2, 2, "Why 2?")));
        let path = serde_json::to_string(&folder.0).unwrap();
        let ask: List = serde_json::from_str(&format!("{{\"folder\":{path}}}")).unwrap();
        let answer = book.ask_list(&ask);
        let wire = serde_json::to_string(&answer).unwrap();
        assert!(
            wire.contains(r#""lines":{"Same":{"first":2,"last":2}}"#),
            "{wire}"
        );
        let back: Outcome<Listed> = serde_json::from_str(&wire).unwrap();
        assert_eq!(back, answer);
    }
}

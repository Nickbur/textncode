//! Writes the tabs of a window and their unsaved text down while the user goes
//! on typing (spec 3.6). A text is written whole once; after that only what
//! was changed is put behind it, so a letter costs the same in a text of any
//! size. The work is done in the background and in the order it came in.

use crate::huge::document::Text;
use crate::huge::pieces::Change;
use crate::huge::source::Original;
use crate::journal::{Base, Entry, Journal};
use crate::session::{Session, Store};
use gpui_kit::component::input::Rope;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard};

/// The text of a tab that isn't saved.
pub enum Unsaved {
    Whole(Rope),
    /// A large one, with what was changed since it was asked for last.
    Parts(Text, Vec<Vec<Change>>),
}

/// An unsaved text and the place of its tab in the session.
pub struct KeptText {
    pub group: usize,
    pub index: usize,
    /// The number of the tab in its window.
    pub tab: u64,
    /// One of the two texts of a comparison of files.
    pub side: Option<usize>,
    pub text: Unsaved,
}

struct Work {
    session: Session,
    texts: Vec<KeptText>,
}

/// Shared by the window and the threads that write.
#[derive(Clone)]
pub struct Keeper(Arc<Inner>);

struct Inner {
    store: Store,
    waiting: Mutex<VecDeque<Work>>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The name of the last text was made of it.
    number: u64,
    written: HashMap<u64, Written>,
    session: Option<Session>,
    /// The window was closed for good.
    is_over: bool,
}

/// A text as it is in the session folder.
struct Written {
    name: String,
    journal: Journal,
    of: Of,
}

enum Of {
    Whole(Rope),
    /// The file the pieces are of, and how much of the typed text is written.
    Parts(Arc<Original>, u64),
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Keeper {
    pub fn new(store: Store) -> Keeper {
        let state = State {
            number: store.last_number(),
            ..State::default()
        };
        Keeper(Arc::new(Inner {
            store,
            waiting: Mutex::default(),
            state: Mutex::new(state),
        }))
    }

    pub fn store(&self) -> &Store {
        &self.0.store
    }

    /// Hand over what is to be written. [`Keeper::write`] does it.
    pub fn keep(&self, session: Session, texts: Vec<KeptText>) {
        lock(&self.0.waiting).push_back(Work { session, texts });
    }

    /// Write everything that was handed over so far.
    pub fn write(&self) {
        let mut state = lock(&self.0.state);
        loop {
            let next = lock(&self.0.waiting).pop_front();
            let Some(work) = next else {
                return;
            };
            if state.is_over {
                continue;
            }
            if let Err(e) = state.write(&self.0.store, work) {
                log::error!("the open tabs can't be kept: {e}");
            }
        }
    }

    /// A window closed by its user is not opened again.
    pub fn forget(&self) {
        let mut state = lock(&self.0.state);
        state.is_over = true;
        // The files have to be closed before they can be deleted.
        state.written.clear();
        self.0.store.forget();
    }
}

impl State {
    fn write(&mut self, store: &Store, work: Work) -> anyhow::Result<()> {
        let mut session = work.session;
        let mut before = std::mem::take(&mut self.written);
        for kept in work.texts {
            let mut written = before.remove(&kept.tab);
            if let Err(e) = self.keep(store, &mut written, kept.text) {
                log::error!("unsaved text can't be kept: {e}");
            }
            let tab = session
                .groups
                .get_mut(kept.group)
                .and_then(|group| group.get_mut(kept.index));
            let tab = match kept.side {
                Some(side) => tab.and_then(|tab| tab.sides.get_mut(side)),
                None => tab,
            };
            if let (Some(written), Some(tab)) = (written, tab) {
                tab.unsaved = Some(written.name.clone());
                self.written.insert(kept.tab, written);
            }
        }
        drop(before);
        if self.session.as_ref() != Some(&session) {
            store.save(&session)?;
            self.session = Some(session);
        }
        Ok(())
    }

    /// Put what is new behind what is there, or begin again.
    fn keep(
        &mut self,
        store: &Store,
        written: &mut Option<Written>,
        text: Unsaved,
    ) -> anyhow::Result<()> {
        if let Some(known) = written
            && !known.journal.needs_new()
            && let Some((entries, typed)) = known.of.entries(&text)
        {
            if entries.is_empty() {
                return Ok(());
            }
            let mut bytes = Vec::new();
            entries.iter().for_each(|entry| entry.write(&mut bytes));
            match known.journal.append(&bytes) {
                Ok(()) => {
                    known.of.take(text, typed);
                    return Ok(());
                }
                // Something may be half written: what comes after it would
                // not be read.
                Err(e) => log::warn!("a journal can't be written: {e}"),
            }
        }
        self.number += 1;
        *written = Some(begin(store, self.number, text)?);
        Ok(())
    }
}

/// Write a text whole, with a journal for what comes.
fn begin(store: &Store, number: u64, text: Unsaved) -> anyhow::Result<Written> {
    Ok(match text {
        Unsaved::Whole(rope) => {
            let name = format!("{number}.text");
            store.write_text(&name, rope.chunks())?;
            let base = Base::of_text(rope.len() as u64);
            Written {
                journal: Journal::create(&store.path(&format!("{number}.log")), base)?,
                name,
                of: Of::Whole(rope),
            }
        }
        Unsaved::Parts(text, _) => {
            let name = format!("{number}.pieces");
            let original = text.original().clone();
            let mut journal = Journal::create(&store.path(&name), Base::of(original.stamp))?;
            let added = text.added().len();
            let mut bytes = Vec::new();
            let typed = text.added().read(0..added, str::to_string);
            Entry::Added(typed).write(&mut bytes);
            Entry::Changes(vec![text.as_change()]).write(&mut bytes);
            journal.append(&bytes)?;
            Written {
                name,
                journal,
                of: Of::Parts(original, added),
            }
        }
    })
}

impl Of {
    /// What makes the text that is written into `text`, with how much of the
    /// typed text that writes down; `None` when it has to be written whole.
    fn entries(&self, text: &Unsaved) -> Option<(Vec<Entry>, u64)> {
        match (self, text) {
            (Of::Whole(old), Unsaved::Whole(new)) => Some((
                difference(old, new)
                    .map(|(gone, came)| {
                        let text = new.slice(came).to_string();
                        Entry::Replaced(gone.start as u64..gone.end as u64, text)
                    })
                    .into_iter()
                    .collect(),
                0,
            )),
            (Of::Parts(original, added), Unsaved::Parts(text, news))
                if Arc::ptr_eq(original, text.original()) =>
            {
                // The window goes on typing meanwhile: what is written is
                // counted once, here.
                let end = text.added().len();
                let typed = text.added().read(*added..end, str::to_string);
                let typed = (!typed.is_empty()).then_some(Entry::Added(typed));
                let news = news.iter().cloned().map(Entry::Changes);
                Some((typed.into_iter().chain(news).collect(), end))
            }
            _ => None,
        }
    }

    /// The text is written now, of a large one the typed text up to `typed`.
    fn take(&mut self, text: Unsaved, typed: u64) {
        *self = match text {
            Unsaved::Whole(rope) => Of::Whole(rope),
            Unsaved::Parts(text, _) => Of::Parts(text.original().clone(), typed),
        };
    }
}

/// The part in which two texts differ, in the old one and in the new one.
fn difference(old: &Rope, new: &Rope) -> Option<(Range<usize>, Range<usize>)> {
    let start = same(old.chunks(), new.chunks(), false);
    if start == old.len() && start == new.len() {
        return None;
    }
    let start = old.floor_char_boundary(start);
    let (from_old, from_new) = (old.chunks_at(old.len()).0, new.chunks_at(new.len()).0);
    let end = same(from_old.reversed(), from_new.reversed(), true);
    // What is the same at both ends is not counted twice, and no letter is cut.
    let mut end = end.min(old.len().min(new.len()) - start);
    while !old.is_char_boundary(old.len() - end) {
        end -= 1;
    }
    Some((start..old.len() - end, start..new.len() - end))
}

/// How many bytes of two texts are the same, chunk by chunk from one end.
fn same<'a>(
    mut old: impl Iterator<Item = &'a str>,
    mut new: impl Iterator<Item = &'a str>,
    backwards: bool,
) -> usize {
    let (mut a, mut b): (&[u8], &[u8]) = (&[], &[]);
    let mut total = 0;
    loop {
        while a.is_empty() {
            let Some(next) = old.next() else {
                return total;
            };
            a = next.as_bytes();
        }
        while b.is_empty() {
            let Some(next) = new.next() else {
                return total;
            };
            b = next.as_bytes();
        }
        let length = a.len().min(b.len());
        let part = |bytes: &'a [u8]| {
            if backwards {
                let (rest, part) = bytes.split_at(bytes.len() - length);
                (part, rest)
            } else {
                bytes.split_at(length)
            }
        };
        let ((x, rest_a), (y, rest_b)) = (part(a), part(b));
        if x != y {
            let pairs = || x.iter().zip(y);
            return total
                + if backwards {
                    pairs().rev().take_while(|(a, b)| a == b).count()
                } else {
                    pairs().take_while(|(a, b)| a == b).count()
                };
        }
        total += length;
        (a, b) = (rest_a, rest_b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::huge::document::{Document, Edit};
    use crate::session::{Found, Tab};
    use crate::testing::Folder;
    use crate::text::encoding::Charset;

    fn session(tabs: usize) -> Session {
        Session {
            groups: vec![vec![Tab::default(); tabs]],
            ..Session::default()
        }
    }

    fn whole(tab: u64, index: usize, text: &str) -> KeptText {
        KeptText {
            group: 0,
            index,
            tab,
            side: None,
            text: Unsaved::Whole(Rope::from(text)),
        }
    }

    fn kept(keeper: &Keeper, texts: Vec<KeptText>) -> Vec<Option<String>> {
        keeper.keep(session(2), texts);
        keeper.write();
        let session = keeper.store().load().unwrap();
        let names = session.groups[0].iter().map(|tab| tab.unsaved.clone());
        names.collect()
    }

    fn text(keeper: &Keeper, name: &str) -> String {
        match keeper.store().read_unsaved(name) {
            Ok(Found::Whole(text)) => text,
            _ => panic!("{name} is no text"),
        }
    }

    #[test]
    fn only_what_changed_is_written() {
        let folder = Folder::new("keeping");
        let keeper = Keeper::new(Store::new(&folder.0).unwrap());
        let long = "a line of the text\n".repeat(50_000);
        let names = kept(&keeper, vec![whole(7, 0, &long)]);
        assert_eq!(names, [Some("1.text".into()), None]);
        let log = keeper.store().path("1.log");
        let size = || std::fs::metadata(&log).unwrap().len();
        let before = size();
        let mut now = long.clone();
        for (at, word) in [(500_000, "\u{456}"), (10, "new "), (now.len(), "end")] {
            now.insert_str(at, word);
            assert_eq!(kept(&keeper, vec![whole(7, 0, &now)]), names);
            assert_eq!(text(&keeper, "1.text"), now);
        }
        now.replace_range(300_000..400_000, "");
        kept(&keeper, vec![whole(7, 0, &now)]);
        kept(&keeper, vec![whole(7, 0, &now)]);
        assert_eq!(text(&keeper, "1.text"), now);
        assert!(size() - before < 200, "{}", size() - before);
        // Saved, and changed again later.
        assert_eq!(kept(&keeper, Vec::new()), [None, None]);
        assert!(!log.exists());
        let names = kept(&keeper, vec![whole(7, 1, "other")]);
        assert_eq!(names, [None, Some("2.text".into())]);
        // The next run goes on with other names.
        let next = Keeper::new(keeper.store().clone());
        let names = kept(&next, vec![whole(1, 0, "third")]);
        assert_eq!(names[0].as_deref(), Some("3.text"));
        next.forget();
        next.keep(session(1), Vec::new());
        next.write();
        assert!(next.store().load().is_none());
    }

    #[test]
    fn a_long_journal_begins_anew() {
        let folder = Folder::new("keeping-long");
        let keeper = Keeper::new(Store::new(&folder.0).unwrap());
        let half = "x".repeat(5 * 1024 * 1024);
        let texts = ["".into(), half.clone(), "y".into(), half, "end".into()];
        let names: Vec<_> = texts
            .iter()
            .map(|now: &String| kept(&keeper, vec![whole(1, 0, now)])[0].clone().unwrap())
            .collect();
        assert_eq!(names, ["1.text", "1.text", "1.text", "1.text", "2.text"]);
        assert_eq!(text(&keeper, "2.text"), "end");
        assert!(!keeper.store().path("1.log").exists());
    }

    #[test]
    fn a_large_text_is_kept_by_its_changes() {
        let folder = Folder::new("keeping-parts");
        let sessions = Folder::new("keeping-parts-sessions");
        let keeper = Keeper::new(Store::new(&sessions.0).unwrap());
        let path = folder.write("big.log", &"some line\n".repeat(30_000));
        let open = || {
            let original = Original::open(&path, None, Charset::UTF8).unwrap();
            Document::new(Arc::new(original))
        };
        let read = |document: &Document| document.text().read(0..document.text().len());
        let mut document = open();
        document.edit(&[Edit::new(100_000..100_005, "\u{456} first ")], &[], &[]);
        let mut name = String::new();
        for step in 0..4_u64 {
            let news = document.take_news();
            let part = KeptText {
                group: 0,
                index: 0,
                tab: 3,
                side: None,
                text: Unsaved::Parts(document.text().clone(), news),
            };
            name = kept(&keeper, vec![part])[0].clone().unwrap();
            let Ok(Found::Parts(base, entries)) = keeper.store().read_unsaved(&name) else {
                panic!("{name} has no changes");
            };
            assert_eq!(base, Base::of(document.text().original().stamp));
            let again = Document::brought_back(open().text().original().clone(), &entries);
            assert!(read(&again) == read(&document), "step {step}");
            assert!(again.is_dirty());
            let edits = [
                Edit::new(step * 7..step * 7 + 3, "more"),
                Edit::new(200_000..200_100, ""),
            ];
            document.edit(&edits, &[], &[]);
            if step == 2 {
                document.undo();
            }
        }
        assert_eq!(name, "1.pieces");
    }
}

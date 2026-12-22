//! Where the notes of a file stand in a comparison of it, and what lines of a
//! comparison are to a note that is written there (spec 8.11).

use crate::git::diff::Change;
use crate::notes::place::{Anchor, Place};
use crate::notes::{Note, Removed, Subject};
use gpui_kit::component::diff::DiffSide;
use std::cell::RefCell;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

/// A comparison as the notes see it.
pub(crate) struct Compared {
    /// The name the view knows the file by.
    pub name: String,
    pub file: PathBuf,
    /// What stands on the new side, when it is not the file as it is.
    pub version: Option<String>,
    /// What stands on the old side: a commit, "index", or "kept copy".
    pub older: String,
    pub old: Arc<String>,
    pub new: Arc<String>,
    /// How many lines the old and the new text have.
    pub counts: [usize; 2],
    /// The lines that differ, of the old and of the new side.
    pub changes: Vec<(Range<usize>, Range<usize>)>,
}

/// More lines than this get their `+` only near the screen and near the
/// changes: the list is made anew for every frame.
const ALL_UP_TO: usize = 20_000;
/// So far from the top of the screen, and from a change, around a fold that
/// was opened a few times.
const NEAR: usize = 300;

impl Compared {
    /// The lines of both sides that have a `+` beside them, counted from 1.
    /// `tops` are the first lines on the screen, of the old and the new side.
    pub fn lines_for_plus(&self, tops: [Option<usize>; 2]) -> Vec<(DiffSide, usize)> {
        let sides = [DiffSide::Original, DiffSide::Modified];
        let mut lines = Vec::new();
        for (index, side) in sides.into_iter().enumerate() {
            let count = self.counts[index];
            if count <= ALL_UP_TO {
                lines.extend((1..=count).map(|line| (side, line)));
                continue;
            }
            let near = |line: usize| line.saturating_sub(NEAR).max(1)..=(line + NEAR).min(count);
            let mut wanted: Vec<usize> = tops[index].into_iter().flat_map(near).collect();
            for change in &self.changes {
                let lines = if index == 0 { &change.0 } else { &change.1 };
                wanted.extend(near(lines.start + 1).chain(near(lines.end)));
            }
            wanted.sort_unstable();
            wanted.dedup();
            lines.extend(wanted.into_iter().map(|line| (side, line)));
        }
        lines
    }
}

/// How many lines a text has, as a comparison counts them.
pub(crate) fn line_count(text: &str) -> usize {
    text.lines().count()
}

/// The lines of the changes of a comparison.
pub(crate) fn spans(changes: &[Change]) -> Vec<(Range<usize>, Range<usize>)> {
    changes
        .iter()
        .map(|change| (change.old.clone(), change.new.clone()))
        .collect()
}

/// A note below a line, counted from 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Spot {
    pub id: u64,
    pub side: DiffSide,
    pub line: usize,
    pub place: Place,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Spots {
    pub shown: Vec<Spot>,
    /// Notes of this file whose lines are gone without a trace.
    pub lost: usize,
}

impl Compared {
    pub fn spots(&self, notes: &[Note]) -> Spots {
        let mut spots = Spots::default();
        let mut notes = notes
            .iter()
            .filter(|note| note.is_open() && note.file == self.file)
            .peekable();
        if notes.peek().is_none() {
            return spots;
        }
        let old: Vec<&str> = self.old.lines().collect();
        let new: Vec<&str> = self.new.lines().collect();
        for note in notes {
            let found = if let Some(spot) = self.removed(note, &old) {
                Some(spot)
            } else {
                let spot = below(note, &new);
                // In an older version only the very lines count.
                let is_same = |spot: &Spot| matches!(spot.place, Place::Same(_));
                if self.version.is_some() && !spot.as_ref().is_some_and(is_same) {
                    continue;
                }
                spot
            };
            match found {
                Some(spot) => spots.shown.push(spot),
                None => spots.lost += 1,
            }
        }
        spots
    }

    /// The place of a note on removed lines, as long as they are shown as such.
    fn removed(&self, note: &Note, old: &[&str]) -> Option<Spot> {
        let removed = note.removed.as_ref()?;
        let is_here = |at: &usize| {
            let there = old.get(*at..*at + removed.lines.len()).unwrap_or_default();
            there.len() == removed.lines.len()
                && removed
                    .lines
                    .iter()
                    .zip(there)
                    .all(|(kept, line)| line.trim().starts_with(kept.trim()))
        };
        let gone = self.changes.iter().flat_map(|(old, _)| old.clone());
        let at = gone
            .filter(is_here)
            .min_by_key(|at| at.abs_diff(removed.first))?;
        let lines = at..at + removed.lines.len();
        Some(Spot {
            id: note.id,
            side: DiffSide::Original,
            line: lines.end,
            place: Place::Same(lines),
        })
    }

    /// What a note on these lines, counted from 0, would be about.
    pub fn subject(&self, side: DiffSide, lines: Range<usize>) -> Subject {
        let new: Vec<&str> = self.new.lines().collect();
        let of_new = |lines: Range<usize>| Subject {
            file: self.file.clone(),
            version: self.version.clone(),
            removed: None,
            lines: Anchor::of(&new, lines),
        };
        if side == DiffSide::Modified {
            return of_new(lines);
        }
        let touched = |(old, _): &&(Range<usize>, Range<usize>)| {
            old.start < lines.end && lines.start < old.end
        };
        let Some((_, instead)) = self.changes.iter().find(touched) else {
            // The same lines stand on the new side, a little up or down.
            let shift = |line: usize| {
                let above = self.changes.iter().filter(|(old, _)| old.end <= line);
                above.fold(line, |line, (old, new)| line + new.len() - old.len())
            };
            let start = shift(lines.start);
            return of_new(start..start + lines.len());
        };
        let old: Vec<&str> = self.old.lines().collect();
        Subject {
            file: self.file.clone(),
            version: Some(self.older.clone()),
            removed: Some(Removed {
                first: lines.start,
                lines: Anchor::of(&old, lines).lines,
            }),
            lines: Anchor::of(&new, instead.clone()),
        }
    }
}

/// The place of a note below its last line; where its lines are gone, below the
/// one that stood above them.
fn below(note: &Note, text: &[&str]) -> Option<Spot> {
    let place = note.place(text);
    let lines = place.lines().filter(|_| !text.is_empty())?;
    let place = match place {
        Place::Same(lines) | Place::Changed(lines) if note.removed.is_some() => {
            Place::Gone(Some(lines.start))
        }
        place => place,
    };
    Some(Spot {
        id: note.id,
        side: DiffSide::Modified,
        line: lines.end.clamp(1, text.len()),
        place,
    })
}

/// A comparison with the notes in it, looked for again when one of the texts or
/// a note is another one.
#[derive(Default)]
pub(crate) struct Noted(RefCell<Option<Known>>);

struct Known {
    /// Of the notes.
    version: u64,
    compared: Rc<Compared>,
    spots: Rc<Spots>,
}

impl Noted {
    /// `version` is that of the notes. `make` is asked for the comparison with
    /// these texts.
    pub fn look(
        &self,
        version: u64,
        notes: &[Note],
        texts: [&Arc<String>; 2],
        make: impl FnOnce() -> Compared,
    ) -> (Rc<Compared>, Rc<Spots>) {
        let mut known = self.0.borrow_mut();
        let is_of_these = |known: &Known| {
            let of = &known.compared;
            Arc::ptr_eq(&of.old, texts[0]) && Arc::ptr_eq(&of.new, texts[1])
        };
        let before = known.take().filter(is_of_these);
        let compared = before
            .as_ref()
            .map_or_else(|| Rc::new(make()), |before| before.compared.clone());
        let spots = before
            .filter(|before| before.version == version)
            .map_or_else(|| Rc::new(compared.spots(notes)), |before| before.spots);
        *known = Some(Known {
            version,
            compared: compared.clone(),
            spots: spots.clone(),
        });
        (compared, spots)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::Book;
    use crate::testing::Folder;

    const OLD: &str = "one\ntwo\nthree\nfour\nfive\nsix\n";
    const NEW: &str = "zero\none\nTWO\nthree\nfive\nsix\n";

    fn compared(folder: &Folder, version: Option<&str>) -> Compared {
        Compared {
            name: "a.txt".into(),
            file: folder.0.join("a.txt"),
            version: version.map(String::from),
            older: "index".into(),
            old: Arc::new(OLD.into()),
            new: Arc::new(NEW.into()),
            counts: [6, 6],
            changes: vec![(0..0, 0..1), (1..2, 2..3), (3..4, 4..4)],
        }
    }

    #[test]
    fn a_note_stands_below_its_lines_on_the_side_it_was_written_on() {
        let folder = Folder::new("places-sides");
        let book = Book::open(folder.0.join("notes.json"));
        let here = compared(&folder, None);
        let write = |side, lines: Range<usize>| {
            let subject = here.subject(side, lines);
            let removed = subject.removed.is_some();
            (book.write(subject, "x", None, 1), removed)
        };
        let changed = write(DiffSide::Modified, 2..3);
        let gone = write(DiffSide::Original, 3..4);
        // An unchanged line of the old side is that of the new one.
        let kept = write(DiffSide::Original, 4..5);
        assert_eq!((changed.1, gone.1, kept.1), (false, true, false));
        let spots = here.spots(&book.notes());
        let at: Vec<_> = spots
            .shown
            .iter()
            .map(|spot| (spot.id, spot.side, spot.line))
            .collect();
        assert_eq!(
            at,
            [
                (changed.0, DiffSide::Modified, 3),
                (gone.0, DiffSide::Original, 4),
                (kept.0, DiffSide::Modified, 5),
            ]
        );
        assert_eq!(book.notes()[1].quote(), ["four"]);
        assert_eq!(book.notes()[1].version.as_deref(), Some("index"));
        // Once the removal is committed, the place is all that is left.
        let mut later = compared(&folder, None);
        later.old = Arc::new(NEW.into());
        later.changes.clear();
        let spots = later.spots(&book.notes());
        assert_eq!(spots.shown[1].side, DiffSide::Modified);
        assert_eq!(spots.shown[1].place, Place::Gone(Some(4)));
        assert_eq!(spots.shown[1].line, 4);
    }

    #[test]
    fn an_older_version_shows_only_notes_on_its_very_lines() {
        let folder = Folder::new("places-older");
        let book = Book::open(folder.0.join("notes.json"));
        let now = compared(&folder, None);
        book.write(now.subject(DiffSide::Modified, 2..3), "x", None, 1);
        let mut commit = compared(&folder, Some("abc"));
        assert_eq!(commit.spots(&book.notes()).shown.len(), 1);
        commit.new = Arc::new(NEW.replace("TWO", "2"));
        assert_eq!(commit.spots(&book.notes()), Spots::default());
        // In the file as it is now the note stays, or is counted.
        let mut later = compared(&folder, None);
        later.new = commit.new.clone();
        let spots = later.spots(&book.notes());
        assert_eq!(spots.shown[0].place, Place::Changed(2..3));
        later.new = Arc::new("else\n".into());
        assert_eq!(later.spots(&book.notes()).lost, 1);
        later.new = Arc::default();
        assert_eq!(later.spots(&book.notes()).lost, 1);
        book.close(1, 1).unwrap();
        assert_eq!(later.spots(&book.notes()), Spots::default());
    }

    #[test]
    fn every_line_has_a_plus_and_those_of_long_texts_near_what_is_seen() {
        let folder = Folder::new("places-plus");
        let short = compared(&folder, None);
        let lines = short.lines_for_plus([None, None]);
        assert_eq!(lines.len(), 12);
        assert_eq!(lines[6], (DiffSide::Modified, 1));
        let mut long = compared(&folder, None);
        long.counts = [ALL_UP_TO + 1, 50_000];
        long.changes = vec![(10_000..10_001, 10_000..10_002)];
        let lines = long.lines_for_plus([Some(1), Some(30_000)]);
        let of = |side| {
            lines
                .iter()
                .filter(move |(at, _)| *at == side)
                .map(|(_, line)| *line)
        };
        let old: Vec<usize> = of(DiffSide::Original).collect();
        assert_eq!(old.first(), Some(&1));
        assert!(old.contains(&(NEAR + 1)) && !old.contains(&(NEAR + 2)));
        assert!(old.contains(&10_001) && !old.contains(&(10_001 + NEAR + 1)));
        let new: Vec<usize> = of(DiffSide::Modified).collect();
        assert!(new.contains(&30_000) && new.contains(&10_002));
        assert_eq!(
            new.len(),
            new.iter().collect::<std::collections::HashSet<_>>().len()
        );
        assert_eq!(line_count("a\nb\n"), 2);
    }

    #[test]
    fn places_are_looked_for_again_only_when_something_changed() {
        let folder = Folder::new("places-known");
        let noted = Noted::default();
        let texts = [Arc::new(OLD.to_string()), Arc::new(NEW.to_string())];
        let made = std::cell::Cell::new(0);
        let look = |version: u64, texts: &[Arc<String>; 2]| {
            let make = || {
                made.set(made.get() + 1);
                let mut compared = compared(&folder, None);
                [compared.old, compared.new] = texts.clone();
                compared
            };
            noted.look(version, &[], [&texts[0], &texts[1]], make)
        };
        let first = look(1, &texts);
        assert!(Rc::ptr_eq(&first.1, &look(1, &texts).1));
        let second = look(2, &texts);
        assert!(Rc::ptr_eq(&first.0, &second.0) && !Rc::ptr_eq(&first.1, &second.1));
        look(2, &[texts[0].clone(), Arc::new(String::new())]);
        assert_eq!(made.get(), 2);
    }
}

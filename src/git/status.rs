//! What is changed, staged, untracked and in conflict (spec 8.2), from
//! `git status --porcelain=v2`.

use super::{Git, Operation, Result, Step};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
    Conflict,
}

impl Change {
    fn of(letter: char) -> Option<Change> {
        match letter {
            // T is a file that became a link, or the other way round.
            'M' | 'T' => Some(Change::Modified),
            'A' => Some(Change::Added),
            'D' => Some(Change::Deleted),
            'R' | 'C' => Some(Change::Renamed),
            _ => None,
        }
    }

    /// The letter the tree and the lists show.
    pub fn letter(self) -> &'static str {
        match self {
            Change::Modified => "M",
            Change::Added => "A",
            Change::Deleted => "D",
            Change::Renamed => "R",
            Change::Untracked => "U",
            Change::Conflict => "C",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Change::Modified => "Modified",
            Change::Added => "Added",
            Change::Deleted => "Deleted",
            Change::Renamed => "Renamed",
            Change::Untracked => "Untracked",
            Change::Conflict => "In conflict",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// From the root, with forward slashes.
    pub name: String,
    /// The name before a rename.
    pub old_name: Option<String>,
    pub change: Change,
}

/// How many files are new, gone, and changed otherwise. A file counts once,
/// in whatever lists it stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub added: usize,
    pub deleted: usize,
    pub changed: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// `None` when HEAD stands on a commit and not on a branch.
    pub branch: Option<String>,
    /// `None` before the first commit.
    pub commit: Option<String>,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub staged: Vec<Entry>,
    pub changed: Vec<Entry>,
    pub untracked: Vec<Entry>,
    pub conflicts: Vec<Entry>,
    /// What git calls a tracked file in the last commit and in the index.
    pub ids: HashMap<String, (String, String)>,
    pub operation: Option<Operation>,
    /// How far a waiting rebase is.
    pub step: Option<Step>,
}

impl Status {
    pub fn read(git: &Git) -> Result<Status> {
        let text = git.read(&[
            "status",
            "--porcelain=v2",
            "--branch",
            "--untracked-files=all",
            "-z",
        ])?;
        let mut status = parse(&text);
        status.operation = git.operation();
        status.step = git
            .step()
            .filter(|_| status.operation == Some(Operation::Rebase));
        Ok(status)
    }

    /// What git calls a file in the last commit; empty when it isn't there.
    pub fn committed(&self, name: &str) -> &str {
        self.ids.get(name).map_or("", |ids| ids.0.as_str())
    }

    /// The same for the index.
    pub fn staged_id(&self, name: &str) -> &str {
        self.ids.get(name).map_or("", |ids| ids.1.as_str())
    }

    pub fn is_clean(&self) -> bool {
        self.staged.is_empty()
            && self.changed.is_empty()
            && self.untracked.is_empty()
            && self.conflicts.is_empty()
    }

    /// How many files wait for a commit.
    pub fn count(&self) -> usize {
        self.staged.len() + self.changed.len() + self.untracked.len() + self.conflicts.len()
    }

    /// The files that differ from the last commit, by what happened to them.
    /// A new file stays new when it is changed again, and a changed one that
    /// is deleted then is gone.
    pub fn tally(&self) -> Tally {
        let rank = |change: Change| match change {
            Change::Added | Change::Untracked => 2,
            Change::Deleted => 1,
            Change::Modified | Change::Renamed | Change::Conflict => 0,
        };
        let mut files: HashMap<&str, u8> = HashMap::new();
        for entry in [
            &self.staged,
            &self.changed,
            &self.untracked,
            &self.conflicts,
        ]
        .into_iter()
        .flatten()
        {
            let known = files.entry(&entry.name).or_default();
            *known = (*known).max(rank(entry.change));
        }
        let mut tally = Tally::default();
        for rank in files.into_values() {
            match rank {
                2 => tally.added += 1,
                1 => tally.deleted += 1,
                _ => tally.changed += 1,
            }
        }
        tally
    }

    /// How the branch is called in the interface.
    pub fn head(&self) -> String {
        match (&self.branch, &self.commit) {
            (Some(branch), _) => branch.clone(),
            (None, Some(commit)) => commit.chars().take(7).collect(),
            (None, None) => "no commits".into(),
        }
    }

    /// One mark for each file and for the folders above it, for the tree. A
    /// folder shows the gravest one below it.
    pub fn marks(&self) -> HashMap<String, Change> {
        let grave = |change: Change| match change {
            Change::Conflict => 3,
            Change::Modified | Change::Deleted | Change::Renamed => 2,
            Change::Added => 1,
            Change::Untracked => 0,
        };
        let mut marks: HashMap<String, Change> = HashMap::new();
        let mut mark = |name: &str, change: Change| {
            marks
                .entry(name.to_string())
                .and_modify(|known| {
                    if grave(change) > grave(*known) {
                        *known = change;
                    }
                })
                .or_insert(change);
        };
        for entry in [
            &self.staged,
            &self.changed,
            &self.untracked,
            &self.conflicts,
        ]
        .into_iter()
        .flatten()
        {
            mark(&entry.name, entry.change);
            for (at, _) in entry.name.match_indices('/') {
                mark(&entry.name[..at], entry.change);
            }
        }
        marks
    }
}

pub fn parse(text: &str) -> Status {
    let mut status = Status::default();
    let mut records = text.split('\0');
    while let Some(record) = records.next() {
        let Some((kind, rest)) = record.split_once(' ') else {
            continue;
        };
        match kind {
            "#" => header(rest, &mut status),
            "?" => status.untracked.push(Entry {
                name: rest.to_string(),
                old_name: None,
                change: Change::Untracked,
            }),
            "1" => {
                if let (Some(states), Some(name)) = (rest.get(..2), rest.splitn(8, ' ').nth(7)) {
                    tracked(states, name, None, &mut status);
                    status.ids.insert(name.to_string(), ids(rest));
                }
            }
            "2" => {
                let old_name = records.next();
                if let (Some(states), Some(name)) = (rest.get(..2), rest.splitn(9, ' ').nth(8)) {
                    tracked(states, name, old_name, &mut status);
                    status.ids.insert(name.to_string(), ids(rest));
                }
            }
            "u" => {
                if let Some(name) = rest.splitn(10, ' ').nth(9) {
                    status.conflicts.push(Entry {
                        name: name.to_string(),
                        old_name: None,
                        change: Change::Conflict,
                    });
                }
            }
            _ => {}
        }
    }
    status
}

/// "XY sub mH mI mW hH hI name": the last two before the name.
fn ids(record: &str) -> (String, String) {
    let mut fields = record.split(' ').skip(5);
    let mut next = || fields.next().unwrap_or_default().to_string();
    (next(), next())
}

fn header(line: &str, status: &mut Status) {
    let Some((key, value)) = line.split_once(' ') else {
        return;
    };
    match key {
        "branch.oid" if value != "(initial)" => status.commit = Some(value.to_string()),
        "branch.head" if value != "(detached)" => status.branch = Some(value.to_string()),
        "branch.upstream" => status.upstream = Some(value.to_string()),
        "branch.ab" => {
            let mut counts = value
                .split(' ')
                .map(|count| count.trim_start_matches(['+', '-']).parse().unwrap_or(0));
            status.ahead = counts.next().unwrap_or(0);
            status.behind = counts.next().unwrap_or(0);
        }
        _ => {}
    }
}

/// The first letter is the index against HEAD, the second the files against
/// the index.
fn tracked(states: &str, name: &str, old_name: Option<&str>, status: &mut Status) {
    let mut letters = states.chars();
    let add = |list: &mut Vec<Entry>, letter: Option<char>| {
        if let Some(change) = letter.and_then(Change::of) {
            list.push(Entry {
                name: name.to_string(),
                old_name: old_name
                    .filter(|_| change == Change::Renamed)
                    .map(str::to_string),
                change,
            });
        }
    };
    add(&mut status.staged, letters.next());
    add(&mut status.changed, letters.next());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, git};

    fn names(entries: &[Entry]) -> Vec<String> {
        entries
            .iter()
            .map(|entry| format!("{} {}", entry.change.letter(), entry.name))
            .collect()
    }

    #[test]
    fn a_working_tree_is_read_into_its_lists() {
        let folder = Folder::repository("status");
        let long = "line\n".repeat(40);
        folder.commit(
            "First",
            &[
                ("a.txt", "a\n"),
                ("b b.txt", "b\n"),
                ("old.txt", &long),
                ("gone.txt", "g"),
            ],
        );
        folder.write("a.txt", "a2\n");
        git(&folder.0, &["add", "a.txt"]);
        folder.write("a.txt", "a3\n");
        folder.write("b b.txt", "b2\n");
        git(&folder.0, &["mv", "old.txt", "new name.txt"]);
        std::fs::remove_file(folder.0.join("gone.txt")).unwrap();
        folder.write("docs/new.md", "");
        let status = Status::read(&Git::discover(&folder.0).unwrap()).unwrap();
        assert_eq!(names(&status.staged), ["M a.txt", "R new name.txt"]);
        assert_eq!(status.staged[1].old_name.as_deref(), Some("old.txt"));
        assert_eq!(
            names(&status.changed),
            ["M a.txt", "M b b.txt", "D gone.txt"]
        );
        assert_eq!(names(&status.untracked), ["U docs/new.md"]);
        let ids = |name: &str| (status.committed(name).len(), status.staged_id(name).len());
        assert_eq!(ids("a.txt"), (40, 40));
        assert_ne!(status.committed("a.txt"), status.staged_id("a.txt"));
        assert_eq!(ids("new name.txt"), (40, 40));
        assert_eq!(ids("docs/new.md"), (0, 0));
        assert_eq!((status.head().as_str(), status.is_clean()), ("main", false));
        let marks = status.marks();
        assert_eq!(marks["docs"], Change::Untracked);
        assert_eq!(marks["a.txt"], Change::Modified);
        // a.txt is staged and changed again, and counts once.
        let tally = Tally {
            added: 1,
            deleted: 1,
            changed: 3,
        };
        assert_eq!(status.tally(), tally);
    }

    #[test]
    fn the_distance_to_the_upstream_is_known() {
        let origin = Folder::repository("status-origin");
        origin.commit("First", &[("a.txt", "a")]);
        let copy = Folder::new("status-copy");
        git(
            &copy.0,
            &["clone", "--quiet", &origin.0.to_string_lossy(), "."],
        );
        git(&copy.0, &["config", "user.email", "tom@example.com"]);
        git(&copy.0, &["config", "user.name", "Tom Hale"]);
        copy.commit("Mine", &[("b.txt", "b")]);
        copy.commit("Mine too", &[("c.txt", "c")]);
        origin.commit("Theirs", &[("d.txt", "d")]);
        git(&copy.0, &["fetch", "--quiet"]);
        let status = Status::read(&Git::discover(&copy.0).unwrap()).unwrap();
        assert_eq!((status.ahead, status.behind), (2, 1));
        assert_eq!(status.upstream.as_deref(), Some("origin/main"));
        assert!(status.is_clean());
    }

    #[test]
    fn a_file_counts_by_what_became_of_it() {
        let text = "1 MD N... 100644 100644 000000 a b gone.rs\0\
            1 AM N... 000000 100644 100644 a b fresh.rs\0\
            1 .M N... 100644 100644 100644 a b kept.rs\0? notes.txt\0";
        let tally = Tally {
            added: 2,
            deleted: 1,
            changed: 1,
        };
        assert_eq!(parse(text).tally(), tally);
    }

    #[test]
    fn conflicts_and_a_head_without_a_branch_have_their_place() {
        let text = "# branch.oid 9c1a44e0aa\0# branch.head (detached)\0\
            u UU N... 100644 100644 100644 100644 a b c src/both sides.rs\0\
            1 T. N... 120000 100644 100644 a b link\0nonsense\0";
        let status = parse(text);
        assert_eq!(status.head(), "9c1a44e");
        assert_eq!(names(&status.conflicts), ["C src/both sides.rs"]);
        assert_eq!(names(&status.staged), ["M link"]);
        assert_eq!(status.marks()["src"], Change::Conflict);
        assert_eq!(status.tally().changed, 2);
        assert_eq!(parse("# branch.oid (initial)\0").head(), "no commits");
        assert_eq!(parse("").tally(), Tally::default());
    }

    #[test]
    fn a_folder_shows_the_gravest_of_its_changes() {
        let entry = |name: &str, change| Entry {
            name: name.into(),
            old_name: None,
            change,
        };
        let status = Status {
            untracked: vec![entry("src/a", Change::Untracked)],
            changed: vec![entry("src/b", Change::Deleted)],
            staged: vec![entry("src/c", Change::Added)],
            ..Status::default()
        };
        assert_eq!(status.marks()["src"], Change::Deleted);
        for change in [Change::Added, Change::Renamed, Change::Conflict] {
            assert!(!change.word().is_empty());
        }
    }
}

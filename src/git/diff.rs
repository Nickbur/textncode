//! Differences of two texts (spec 8.2 and 8.3): the patch the diff view shows,
//! the marks beside the line numbers, and taking over a part of the changes,
//! for staging and reverting them one by one.

use similar::{Algorithm, DiffOp, TextDiff};
use std::ops::Range;
use std::time::Duration;

/// A pair of files nobody can compare in this time gets a coarser result.
const PATIENCE: Duration = Duration::from_secs(5);

/// Lines of one text that stand for lines of the other, from 0. One of the
/// two can be empty: lines were only added or only removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub old: Range<usize>,
    pub new: Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Old,
    New,
}

fn compare<'a>(old: &'a str, new: &'a str) -> TextDiff<'a, 'a, str> {
    TextDiff::configure()
        .algorithm(Algorithm::Patience)
        .timeout(PATIENCE)
        .diff_lines(old, new)
}

pub fn changes(old: &str, new: &str) -> Vec<Change> {
    let mut changes: Vec<Change> = Vec::new();
    for op in compare(old, new).ops() {
        if matches!(op, DiffOp::Equal { .. }) {
            continue;
        }
        let (old, new) = (op.old_range(), op.new_range());
        match changes.last_mut() {
            // A removal with an addition right after it is one change.
            Some(last) if last.old.end == old.start && last.new.end == new.start => {
                last.old.end = old.end;
                last.new.end = new.end;
            }
            _ => changes.push(Change { old, new }),
        }
    }
    changes
}

/// A patch from `old` to `new` with `context` lines around each change. A
/// missing side makes the file a new or a deleted one.
pub fn patch(name: &str, old: Option<&str>, new: Option<&str>, context: usize) -> String {
    let body = compare(old.unwrap_or_default(), new.unwrap_or_default())
        .unified_diff()
        .context_radius(context)
        .to_string();
    format!("{}{body}", head(name, old.is_some(), new.is_some()))
}

/// The lines a patch begins with.
pub fn head(name: &str, has_old: bool, has_new: bool) -> String {
    let side = |there: bool, prefix: &str| {
        if there {
            format!("{prefix}/{name}")
        } else {
            "/dev/null".to_string()
        }
    };
    let mode = match (has_old, has_new) {
        (false, _) => "new file mode 100644\n",
        (_, false) => "deleted file mode 100644\n",
        _ => "",
    };
    format!(
        "diff --git a/{name} b/{name}\n{mode}--- {}\n+++ {}\n",
        side(has_old, "a"),
        side(has_new, "b")
    )
}

/// `old` with only those changes taken over from `new` whose lines `picked`
/// agrees to.
pub fn take(old: &str, new: &str, picked: impl Fn(Side, usize) -> bool) -> String {
    let old_lines: Vec<&str> = old.split_inclusive('\n').collect();
    let new_lines: Vec<&str> = new.split_inclusive('\n').collect();
    let mut out: Vec<&str> = Vec::with_capacity(old_lines.len());
    let mut at = 0;
    for change in changes(old, new) {
        out.extend(&old_lines[at..change.old.start]);
        out.extend(
            change
                .old
                .clone()
                .filter(|line| !picked(Side::Old, *line))
                .map(|line| old_lines[line]),
        );
        out.extend(
            change
                .new
                .clone()
                .filter(|line| picked(Side::New, *line))
                .map(|line| new_lines[line]),
        );
        at = change.old.end;
    }
    out.extend(&old_lines[at..]);
    // The last line of a file can lack its ending; in the middle it needs one.
    let last = out.len().saturating_sub(1);
    let mut text = String::with_capacity(old.len().max(new.len()));
    for (index, line) in out.iter().enumerate() {
        text.push_str(line);
        if index < last && !line.ends_with('\n') {
            text.push('\n');
        }
    }
    text
}

/// What a line of the editor is against the last commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Added,
    Modified,
    /// Lines were removed before this one.
    Deleted,
    /// Lines that only moved, in a comparison of files (spec 18.4).
    Moved,
}

/// The marks of `new`, each with its lines from 0.
pub fn marks(old: &str, new: &str) -> Vec<(Range<usize>, Mark)> {
    changes(old, new)
        .into_iter()
        .map(|change| {
            let mark = if change.old.is_empty() {
                Mark::Added
            } else if change.new.is_empty() {
                Mark::Deleted
            } else {
                Mark::Modified
            };
            (change.new, mark)
        })
        .collect()
}

/// Files with other line endings than the index has (`core.autocrlf`) are
/// compared the way git does it: as if they had the same.
pub fn aligned(index: &str, file: String) -> String {
    if file.contains("\r\n") && !index.contains("\r\n") {
        file.replace("\r\n", "\n")
    } else {
        file
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::Git;
    use crate::testing::{Folder, git};

    const OLD: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\n";
    const NEW: &str = "one\n2\nthree\nfour\nfive\nsix\nseven\nnine\nten\n";

    #[test]
    fn changes_are_runs_of_lines() {
        let found = changes(OLD, NEW);
        assert_eq!(
            found,
            [
                Change {
                    old: 1..2,
                    new: 1..2
                },
                Change {
                    old: 7..8,
                    new: 7..7
                },
                Change {
                    old: 9..9,
                    new: 8..9
                },
            ]
        );
        assert!(changes(OLD, OLD).is_empty());
        let kinds: Vec<Mark> = marks(OLD, NEW).into_iter().map(|(_, mark)| mark).collect();
        assert_eq!(kinds, [Mark::Modified, Mark::Deleted, Mark::Added]);
    }

    #[test]
    fn one_change_of_several_is_taken_over() {
        let second = |side, line| side == Side::Old && line == 7;
        assert_eq!(take(OLD, NEW, second), OLD.replace("eight\n", ""));
        assert_eq!(take(OLD, NEW, |_, _| true), NEW);
        assert_eq!(take(OLD, NEW, |_, _| false), OLD);
        let added_only = |side, line| side == Side::New && line == 1;
        assert_eq!(take(OLD, NEW, added_only), OLD.replace("two\n", "two\n2\n"));
    }

    #[test]
    fn a_missing_last_line_ending_never_glues_lines() {
        assert_eq!(take("a", "a\nb", |_, _| true), "a\nb");
        assert_eq!(take("a", "b", |side, _| side == Side::New), "a\nb");
        assert_eq!(take("a\nb", "a\n", |_, _| true), "a\n");
    }

    /// git itself judges the patches: each one has to apply to the index.
    #[test]
    fn git_accepts_the_patches() {
        let folder = Folder::repository("patches");
        let cases = [
            ("plain.txt", OLD, NEW),
            ("no ending.txt", "a\nb", "a\nc"),
            ("gets ending.txt", "a\nb", "a\nb\n"),
            ("crlf.txt", "a\r\nb\r\n", "a\r\nc\r\nd\r\n"),
            ("кириця.txt", "а\nб\n", "а\nв\n"),
        ];
        let files: Vec<(&str, &str)> = cases.iter().map(|(name, old, _)| (*name, *old)).collect();
        folder.commit("First", &files);
        let repository = Git::discover(&folder.0).unwrap();
        for (name, old, new) in cases {
            let patch = patch(name, Some(old), Some(new), 3);
            repository
                .change_with(&["apply", "--cached", "-"], Some(patch.as_bytes()))
                .unwrap_or_else(|e| panic!("{name}: {e}\n{patch}"));
            assert_eq!(repository.file_at("", name).unwrap(), new.as_bytes());
        }
        let new = patch("new.txt", None, Some("a\n"), 3);
        repository
            .change_with(&["apply", "--cached", "-"], Some(new.as_bytes()))
            .unwrap();
        let gone = patch("plain.txt", Some(NEW), None, 3);
        repository
            .change_with(&["apply", "--cached", "-"], Some(gone.as_bytes()))
            .unwrap();
        let listed = git(&folder.0, &["ls-files"]);
        assert!(listed.contains("new.txt") && !listed.contains("plain.txt"));
    }

    #[test]
    fn other_line_endings_are_no_change() {
        assert_eq!(aligned("a\nb\n", "a\r\nb\r\n".into()), "a\nb\n");
        assert_eq!(aligned("a\r\n", "a\r\nb\r\n".into()), "a\r\nb\r\n");
    }
}

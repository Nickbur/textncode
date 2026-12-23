//! The versions of a file, a folder or some lines (spec 8.5): the commits that
//! changed them, what each of them did there, and the patch for lines.

use super::log::{Commit, parse};
use super::{Git, Result};
use std::ops::RangeInclusive;

/// How many are read at once.
pub const PAGE: usize = 200;

/// A commit, and what it did to the thing one looks at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub commit: Commit,
    /// The file as it was called then, and before this commit renamed it.
    pub name: String,
    pub old_name: Option<String>,
    /// Lines that came and went; nothing for a file that is not text.
    pub counts: Option<(usize, usize)>,
    /// The change of the lines, when only lines are looked at.
    pub patch: Option<String>,
}

/// Begins a commit, so that what follows it can't be taken for one.
const MARK: char = '\u{1}';
const FORMAT: &str = "--format=%x01%H%x00%P%x00%an%x00%ae%x00%at%x00%D%x00%s%x00";

/// The versions of a file through its renames, or of everything in a folder.
pub fn of_path(git: &Git, name: &str, is_folder: bool, skip: usize) -> Result<Vec<Version>> {
    // git loses a renamed file among the commits it is told to skip, so the
    // pages before are read again.
    let again = if is_folder { 0 } else { skip };
    let (over, count) = (
        format!("--skip={}", skip - again),
        format!("--max-count={}", PAGE + again),
    );
    let mut args = vec![
        "log",
        "--decorate=full",
        "--numstat",
        "-z",
        FORMAT,
        &over,
        &count,
    ];
    if !is_folder {
        args.push("--follow");
    }
    args.extend(["--", name]);
    let text = git.read_literal(&args)?;
    Ok(commits(&text)
        .skip(again)
        .map(|(commit, rest)| {
            let stat = Stat::parse(rest);
            Version {
                commit,
                name: stat.name.unwrap_or_else(|| name.to_string()),
                old_name: stat.old_name,
                counts: stat.counts,
                patch: None,
            }
        })
        .collect())
}

/// The versions of some lines, counted from 1 in the last commit.
pub fn of_lines(git: &Git, name: &str, lines: &RangeInclusive<usize>) -> Result<Vec<Version>> {
    let range = format!("-L{},{}:{name}", lines.start(), lines.end());
    let count = format!("--max-count={PAGE}");
    let text = git.read(&["log", "--decorate=full", FORMAT, &count, &range])?;
    Ok(commits(&text)
        .map(|(commit, rest)| {
            let patch = rest.trim_start_matches(['\0', '\n']).to_string();
            let (name, old_name) = names_of(&patch, name);
            Version {
                commit,
                name,
                old_name,
                counts: Some(count_lines(&patch)),
                patch: Some(patch),
            }
        })
        .collect())
}

/// Every commit of the output with what stands after it.
fn commits(text: &str) -> impl Iterator<Item = (Commit, &str)> {
    text.split(MARK).filter_map(|part| {
        let at = part.match_indices('\0').nth(6)?.0;
        let commit = parse(&part[..at]).pop()?;
        Some((commit, &part[at + 1..]))
    })
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Stat {
    name: Option<String>,
    old_name: Option<String>,
    counts: Option<(usize, usize)>,
}

impl Stat {
    /// "1\t2\tname\0", or "1\t2\t\0old\0new\0" after a rename. A folder has a
    /// record for each file: those are added up.
    fn parse(text: &str) -> Stat {
        let mut stat = Stat::default();
        let mut sum: Option<(usize, usize)> = None;
        let mut records = text
            .split('\0')
            .map(|record| record.trim_start_matches('\n'));
        let mut files = 0;
        while let Some(record) = records.next() {
            let mut fields = record.splitn(3, '\t');
            let (Some(added), Some(removed), Some(name)) =
                (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            files += 1;
            if name.is_empty() {
                stat.old_name = records.next().map(str::to_string);
                stat.name = records.next().map(str::to_string);
            } else {
                stat.name = Some(name.to_string());
            }
            if let (Ok(added), Ok(removed)) = (added.parse::<usize>(), removed.parse::<usize>()) {
                let known = sum.unwrap_or_default();
                sum = Some((known.0 + added, known.1 + removed));
            }
        }
        stat.counts = sum;
        if files == 1 {
            return stat;
        }
        Stat {
            counts: sum,
            ..Stat::default()
        }
    }
}

/// "--- a/old" and "+++ b/new" of a patch.
fn names_of(patch: &str, fallback: &str) -> (String, Option<String>) {
    let line = |mark: &str| {
        patch
            .lines()
            .find_map(|line| line.strip_prefix(mark))
            .map(|name| name.trim_end().to_string())
    };
    let new = line("+++ b/").unwrap_or_else(|| fallback.to_string());
    let old = line("--- a/").filter(|old| *old != new);
    (new, old)
}

fn count_lines(patch: &str) -> (usize, usize) {
    let inside = patch.lines().skip_while(|line| !line.starts_with("@@"));
    inside.fold((0, 0), |(added, removed), line| {
        match line.as_bytes().first() {
            Some(b'+') => (added + 1, removed),
            Some(b'-') => (added, removed + 1),
            _ => (added, removed),
        }
    })
}

/// Where a line of the text at hand stands in the committed one, both from 0.
/// A line that isn't committed has no place there.
pub fn committed_line(committed: &str, now: &str, line: usize) -> Option<usize> {
    let diff = similar::TextDiff::from_lines(committed, now);
    diff.iter_all_changes()
        .find(|change| change.new_index() == Some(line))
        .and_then(|change| change.old_index())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, git};

    fn told(versions: &[Version]) -> Vec<(String, Option<(usize, usize)>)> {
        versions
            .iter()
            .map(|version| (version.commit.subject.clone(), version.counts))
            .collect()
    }

    fn port(name: &str) -> (Folder, Git) {
        let folder = Folder::repository(name);
        folder.commit("First", &[("src/a.txt", "one\ntwo\nthree\n")]);
        folder.commit("Other", &[("src/b.txt", "b\n"), ("c.txt", "c\n")]);
        git(&folder.0, &["mv", "src/a.txt", "src/berth.txt"]);
        folder.commit("Rename", &[]);
        folder.commit("Change two", &[("src/berth.txt", "one\n2\nthree\nfour\n")]);
        let found = Git::discover(&folder.0).unwrap();
        (folder, found)
    }

    #[test]
    fn a_file_is_followed_through_its_renames() {
        let (_folder, git) = port("versions-file");
        let found = of_path(&git, "src/berth.txt", false, 0).unwrap();
        assert_eq!(
            told(&found),
            [
                ("Change two".to_string(), Some((2, 1))),
                ("Rename".to_string(), Some((0, 0))),
                ("First".to_string(), Some((3, 0)))
            ]
        );
        assert_eq!(found[1].old_name.as_deref(), Some("src/a.txt"));
        assert_eq!(found[2].name, "src/a.txt");
        assert_eq!(of_path(&git, "src/berth.txt", false, 2).unwrap().len(), 1);
    }

    #[test]
    fn a_name_with_brackets_has_only_its_own_versions() {
        let folder = Folder::repository("versions-brackets");
        folder.commit("Own", &[("pages/[id].vue", "a\n")]);
        folder.commit("Another file", &[("pages/d.vue", "b\n")]);
        let repository = Git::discover(&folder.0).unwrap();
        let found = of_path(&repository, "pages/[id].vue", false, 0).unwrap();
        assert_eq!(told(&found), [("Own".to_string(), Some((1, 0)))]);
    }

    #[test]
    fn a_folder_adds_its_files_up() {
        let (_folder, git) = port("versions-folder");
        let found = of_path(&git, "src", true, 0).unwrap();
        let told = told(&found);
        assert_eq!(told.len(), 4);
        assert_eq!(told[2], ("Other".to_string(), Some((1, 0))));
        assert_eq!(found[0].name, "src/berth.txt");
    }

    #[test]
    fn lines_show_only_the_commits_that_changed_them() {
        let (_folder, git) = port("versions-lines");
        let found = of_lines(&git, "src/berth.txt", &(2..=2)).unwrap();
        assert_eq!(
            told(&found),
            [
                ("Change two".to_string(), Some((1, 1))),
                ("First".to_string(), Some((1, 0)))
            ]
        );
        let patch = found[0].patch.as_deref().unwrap();
        assert!(patch.contains("-two\n+2\n") && !patch.contains("four"));
        assert_eq!(found[1].name, "src/a.txt");
        assert!(of_lines(&git, "src/none.txt", &(1..=1)).is_err());
    }

    #[test]
    fn a_picture_has_no_counts() {
        assert_eq!(Stat::parse("\n-\t-\tlogo.png\0").counts, None);
        assert_eq!(Stat::parse("").name, None);
    }

    #[test]
    fn a_line_at_hand_is_found_in_the_committed_text() {
        let (old, new) = ("a\nb\nc\n", "new\na\nB\nc\n");
        assert_eq!(committed_line(old, new, 1), Some(0));
        assert_eq!(committed_line(old, new, 3), Some(2));
        assert_eq!(committed_line(old, new, 0), None);
        assert_eq!(committed_line(old, new, 2), None);
        assert_eq!(committed_line(old, new, 9), None);
    }
}

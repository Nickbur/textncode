//! Which changed files somebody has looked at (spec 8.8). A file counts as
//! viewed while both sides of its comparison hold what they held then, so a
//! mark goes by itself when the file changes, and is there again when the
//! change is taken back.

use super::Git;
use super::status::Status;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// The oldest marks of a repository go when there are more.
const KEPT: usize = 4000;
/// So much of a name of git tells two contents of a file apart.
const LETTERS: usize = 12;

/// The contents on both sides of a comparison, by what git calls them; empty
/// where there is no file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contents {
    pub old: String,
    pub new: String,
}

impl Contents {
    pub fn new(old: &str, new: &str) -> Contents {
        let short = |id: &str| {
            let is_nothing = id.bytes().all(|digit| digit == b'0');
            if is_nothing {
                String::new()
            } else {
                id.chars().take(LETTERS).collect()
            }
        };
        Contents {
            old: short(old),
            new: short(new),
        }
    }
}

/// The marks: the name of a file with its contents, the newest at the end.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Viewed(Vec<(String, String, String)>);

impl Viewed {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn has(&self, name: &str, contents: &Contents) -> bool {
        self.0
            .iter()
            .any(|mark| mark.0 == name && mark.1 == contents.old && mark.2 == contents.new)
    }

    /// Whether some content of the file was viewed against this older one.
    pub fn knows(&self, name: &str, old: &str) -> bool {
        self.0.iter().any(|mark| mark.0 == name && mark.1 == old)
    }

    pub fn mark(&mut self, name: &str, contents: &Contents) {
        if !self.has(name, contents) {
            let mark = (name.into(), contents.old.clone(), contents.new.clone());
            self.0.push(mark);
            let over = self.0.len().saturating_sub(KEPT);
            self.0.drain(..over);
        }
    }

    pub fn forget(&mut self, name: &str, old: &str) {
        self.0.retain(|mark| mark.0 != name || mark.1 != old);
    }
}

/// A row of the lists of git: whether it is a staged one, and its file.
pub type Row = (bool, String);

/// The rows whose files are as they were viewed. `now` has what git would call
/// the files on the disk.
pub fn viewed_rows(
    status: &Status,
    viewed: &Viewed,
    now: &HashMap<String, String>,
) -> HashSet<Row> {
    let seen_now = |name: &str| {
        now.get(name)
            .is_some_and(|id| viewed.has(name, &Contents::new(status.committed(name), id)))
    };
    let changed = status.changed.iter().chain(&status.untracked);
    let mut rows: HashSet<Row> = changed
        .filter(|entry| seen_now(&entry.name))
        .map(|entry| (false, entry.name.clone()))
        .collect();
    for entry in &status.staged {
        let name = &entry.name;
        let staged = Contents::new(status.committed(name), status.staged_id(name));
        // A part that was staged was seen with the whole.
        if viewed.has(name, &staged) || rows.contains(&(false, name.clone())) {
            rows.insert((true, name.clone()));
        }
    }
    rows
}

/// What git would call files as they are on the disk now, with its own rules
/// for line endings. A file that is gone has an empty name, one that can't be
/// told, such as a submodule, none.
pub fn ids_on_disk(git: &Git, names: &[String]) -> HashMap<String, String> {
    let mut ids = HashMap::new();
    let mut files: Vec<&String> = Vec::new();
    for name in names {
        let path = name
            .split('/')
            .fold(git.root.clone(), |path, part| path.join(part));
        if path.is_file() {
            files.push(name);
        } else if !path.exists() {
            ids.insert(name.clone(), String::new());
        }
    }
    let ask = |files: &[&String]| {
        let list: String = files.iter().map(|name| format!("{name}\n")).collect();
        git.read_with(&["hash-object", "--stdin-paths"], list.as_bytes())
    };
    if files.is_empty() {
        return ids;
    }
    match ask(&files) {
        Ok(found) => {
            let pairs = files.iter().zip(found.lines());
            ids.extend(pairs.map(|(name, id)| ((*name).clone(), id.to_string())));
        }
        // git stops at the first file it can't read; the others are asked for
        // one by one.
        Err(_) => {
            for name in files {
                if let Ok(id) = ask(&[name]) {
                    ids.insert(name.clone(), id.trim_end().to_string());
                }
            }
        }
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, git};

    fn rows(git: &Git, viewed: &Viewed) -> Vec<Row> {
        let status = Status::read(git).unwrap();
        let names: Vec<String> = status
            .changed
            .iter()
            .chain(&status.untracked)
            .map(|entry| entry.name.clone())
            .collect();
        let mut rows: Vec<Row> = viewed_rows(&status, viewed, &ids_on_disk(git, &names))
            .into_iter()
            .collect();
        rows.sort();
        rows
    }

    fn view(git: &Git, viewed: &mut Viewed, name: &str) {
        let status = Status::read(git).unwrap();
        let id = ids_on_disk(git, &[name.to_string()]).remove(name).unwrap();
        viewed.mark(name, &Contents::new(status.committed(name), &id));
    }

    #[test]
    fn a_mark_goes_with_a_change_and_comes_back_with_the_old_text() {
        let folder = Folder::repository("review-marks");
        folder.write("a.txt", "one\n");
        folder.write("b.txt", "one\n");
        git(&folder.0, &["add", "."]);
        git(&folder.0, &["commit", "--quiet", "--message", "One"]);
        let repository = Git::discover(&folder.0).unwrap();
        folder.write("a.txt", "two\n");
        folder.write("new.txt", "new\n");
        std::fs::remove_file(folder.0.join("b.txt")).unwrap();
        let mut viewed = Viewed::default();
        for name in ["a.txt", "b.txt", "new.txt"] {
            view(&repository, &mut viewed, name);
        }
        let row = |staged: bool, name: &str| (staged, name.to_string());
        let all = [
            row(false, "a.txt"),
            row(false, "b.txt"),
            row(false, "new.txt"),
        ];
        assert_eq!(rows(&repository, &viewed), all);
        folder.write("a.txt", "three\n");
        assert_eq!(rows(&repository, &viewed), all[1..]);
        folder.write("a.txt", "two\n");
        assert_eq!(rows(&repository, &viewed), all);
        // Staging takes the marks along: it is the same text.
        git(&folder.0, &["add", "a.txt", "new.txt"]);
        assert_eq!(
            rows(&repository, &viewed),
            [
                row(false, "b.txt"),
                row(true, "a.txt"),
                row(true, "new.txt")
            ]
        );
        // One part of it is staged, and the rest was viewed as well.
        folder.write("a.txt", "two\nand more\n");
        assert_eq!(rows(&repository, &viewed).len(), 3);
        view(&repository, &mut viewed, "a.txt");
        assert!(rows(&repository, &viewed).contains(&row(false, "a.txt")));
        viewed.forget(
            "a.txt",
            &Contents::new(Status::read(&repository).unwrap().committed("a.txt"), "").old,
        );
        assert_eq!(
            rows(&repository, &viewed),
            [row(false, "b.txt"), row(true, "new.txt")]
        );
    }

    #[test]
    fn line_endings_of_the_disk_are_no_other_text() {
        let folder = Folder::repository("review-endings");
        folder.write(".gitattributes", "* text=auto eol=crlf\n");
        folder.write("a.txt", "one\n");
        git(&folder.0, &["add", "."]);
        git(&folder.0, &["commit", "--quiet", "--message", "One"]);
        let repository = Git::discover(&folder.0).unwrap();
        folder.write("a.txt", "two\r\n");
        let mut viewed = Viewed::default();
        view(&repository, &mut viewed, "a.txt");
        git(&folder.0, &["add", "a.txt"]);
        assert_eq!(rows(&repository, &viewed), [(true, "a.txt".to_string())]);
    }

    #[test]
    fn what_can_not_be_told_has_no_name() {
        let folder = Folder::repository("review-odd");
        folder.write("a.txt", "one\n");
        folder.write("inner/b.txt", "one\n");
        let repository = Git::discover(&folder.0).unwrap();
        let names = ["a.txt", "gone.txt", "inner"].map(String::from);
        let ids = ids_on_disk(&repository, &names);
        assert_eq!(ids["a.txt"].len(), 40);
        assert_eq!((ids["gone.txt"].as_str(), ids.get("inner")), ("", None));
        assert!(ids_on_disk(&repository, &[]).is_empty());
    }

    #[test]
    fn old_marks_make_room_for_new_ones() {
        let mut viewed = Viewed::default();
        assert!(viewed.is_empty());
        for number in 0..KEPT + 5 {
            viewed.mark(&number.to_string(), &Contents::new("a", "b"));
        }
        assert_eq!(viewed.0.len(), KEPT);
        assert!(!viewed.knows("4", "a") && viewed.knows("5", "a"));
        let kept = serde_json::to_string(&viewed).unwrap();
        assert!(kept.starts_with("[[\"5\",\"a\",\"b\"]"), "{}", &kept[..40]);
        assert_eq!(serde_json::from_str::<Viewed>(&kept).unwrap(), viewed);
        let long = Contents::new(&"0".repeat(40), &"ab".repeat(20));
        assert_eq!((long.old.as_str(), long.new.as_str()), ("", "abababababab"));
    }
}

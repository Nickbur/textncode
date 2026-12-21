//! The files and folders of the tree that are chosen together (spec 7.2).

use super::tree::Row;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// A row of a list that can be chosen: of the tree, or of a comparison of
/// folders.
pub trait Placed {
    fn place(&self) -> &Path;
}

impl Placed for Row {
    fn place(&self) -> &Path {
        &self.path
    }
}

impl Placed for PathBuf {
    fn place(&self) -> &Path {
        self
    }
}

#[derive(Debug, Default)]
pub struct Choice {
    chosen: HashSet<PathBuf>,
    /// The row clicked last, where a choice with Shift begins.
    last: Option<PathBuf>,
    /// The row the keys of the tree are about, framed on the screen. Shift
    /// moves it away from `last`; everything else moves both.
    current: Option<PathBuf>,
    /// The row clicked last is a file that the click opened, so it is marked
    /// and belongs to the choice that follows.
    begins: bool,
}

impl Choice {
    pub fn is_empty(&self) -> bool {
        self.chosen.is_empty()
    }

    pub fn len(&self) -> usize {
        self.chosen.len()
    }

    pub fn has(&self, path: &Path) -> bool {
        self.chosen.contains(path)
    }

    pub fn current(&self) -> Option<&Path> {
        self.current.as_deref()
    }

    fn stand_at(&mut self, path: &Path) {
        self.last = Some(path.to_path_buf());
        self.current = Some(path.to_path_buf());
    }

    /// A click without keys: nothing is chosen any more.
    pub fn click(&mut self, path: &Path, is_folder: bool) {
        self.chosen.clear();
        self.stand_at(path);
        self.begins = !is_folder;
    }

    /// An arrow without Shift goes to another row.
    pub fn go(&mut self, path: &Path) {
        self.end();
        self.stand_at(path);
    }

    /// Choose a row beside the others, or take it out again.
    pub fn add(&mut self, path: &Path) {
        if self.chosen.is_empty() {
            let first = self.last.take().filter(|_| self.begins);
            self.chosen.extend(first);
            self.chosen.insert(path.to_path_buf());
        } else if !self.chosen.remove(path) {
            self.chosen.insert(path.to_path_buf());
        }
        self.stand_at(path);
        self.begins = false;
    }

    /// Choose everything between the row clicked last and this one, with the
    /// mouse or with an arrow.
    pub fn reach<T: Placed>(&mut self, path: &Path, rows: &[T]) {
        let place = |path: &Path| rows.iter().position(|row| row.place() == path);
        let Some(to) = place(path) else {
            return;
        };
        let from = self.last.as_deref().and_then(place).unwrap_or(to);
        let between = &rows[from.min(to)..=from.max(to)];
        self.chosen = between
            .iter()
            .map(|row| row.place().to_path_buf())
            .collect();
        self.last = Some(rows[from].place().to_path_buf());
        self.current = Some(path.to_path_buf());
        self.begins = false;
    }

    /// Another file is the open one now, and the mark goes to it.
    pub fn came_to_front(&mut self, path: &Path) {
        let was_clicked = self.chosen.is_empty() && self.last.as_deref() == Some(path);
        if !was_clicked && !self.has(path) {
            self.go(path);
        }
    }

    /// Forget what is on no row any more: nothing may happen to a file that
    /// nobody sees marked.
    pub fn keep<T: Placed>(&mut self, rows: &[T]) {
        if !self.chosen.is_empty() {
            let shown: HashSet<&Path> = rows.iter().map(Placed::place).collect();
            self.chosen.retain(|path| shown.contains(path.as_path()));
        }
    }

    /// Files that went to another folder stay chosen there.
    pub fn moved(&mut self, from: &Path, to: &Path) {
        if self.chosen.remove(from) {
            self.chosen.insert(to.to_path_buf());
        }
        if self.current.as_deref() == Some(from) {
            self.current = Some(to.to_path_buf());
        }
    }

    pub fn end(&mut self) {
        self.chosen.clear();
        self.begins = false;
    }

    /// A click beside the rows: the keys are about the project itself.
    pub fn leave(&mut self) {
        self.end();
        self.last = None;
        self.current = None;
    }

    /// Mark what was just pasted, or every row. The current row stays, so that
    /// the next paste goes to the same folder.
    pub fn show(&mut self, paths: &[PathBuf]) {
        self.chosen = paths.iter().cloned().collect();
        self.begins = false;
    }
}

/// Without what lies in another one of them: it goes where its folder goes.
pub fn topmost(paths: &[PathBuf]) -> Vec<PathBuf> {
    let all: HashSet<&Path> = paths.iter().map(PathBuf::as_path).collect();
    let is_inside = |path: &PathBuf| path.ancestors().skip(1).any(|above| all.contains(above));
    paths
        .iter()
        .filter(|path| !is_inside(path))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::nesting::Nesting;
    use crate::files::tree::Tree;
    use crate::settings::TreeOrder;
    use crate::testing::Folder;

    /// "docs" with "map.md", then "a.rs", "b.rs" and "c.rs".
    fn tree(name: &str) -> (Folder, Tree) {
        let folder = Folder::new(name);
        for file in ["docs/map.md", "a.rs", "b.rs", "c.rs"] {
            folder.write(file, "");
        }
        let tree = Tree::new(folder.0.clone(), false, Nesting::default(), TreeOrder::Name);
        (folder, tree)
    }

    /// The names of the chosen rows from the top down.
    fn chosen(choice: &Choice, tree: &Tree) -> Vec<String> {
        let rows = tree.rows().into_iter();
        rows.filter(|row| choice.has(&row.path))
            .map(|row| row.name)
            .collect()
    }

    #[test]
    fn a_key_adds_rows_and_takes_them_out() {
        let (folder, tree) = tree("choice-add");
        let at = |name: &str| folder.0.join(name);
        let mut choice = Choice::default();
        for name in ["c.rs", "docs", "a.rs"] {
            choice.add(&at(name));
        }
        assert_eq!(chosen(&choice, &tree), ["docs", "a.rs", "c.rs"]);
        choice.add(&at("docs"));
        assert_eq!(chosen(&choice, &tree), ["a.rs", "c.rs"]);
        assert_eq!(choice.len(), 2);
        choice.click(&at("b.rs"), false);
        assert!(choice.is_empty());
    }

    #[test]
    fn only_a_file_opened_by_a_click_begins_a_choice() {
        let (folder, tree) = tree("choice-begins");
        let at = |name: &str| folder.0.join(name);
        let mut choice = Choice::default();
        choice.click(&at("a.rs"), false);
        // It opens a moment after the click.
        choice.came_to_front(&at("a.rs"));
        choice.add(&at("c.rs"));
        assert_eq!(chosen(&choice, &tree), ["a.rs", "c.rs"]);
        choice.click(&at("docs"), true);
        choice.add(&at("c.rs"));
        assert_eq!(chosen(&choice, &tree), ["c.rs"], "a folder was only opened");
        choice.click(&at("a.rs"), false);
        choice.came_to_front(&at("b.rs"));
        choice.add(&at("c.rs"));
        assert_eq!(chosen(&choice, &tree), ["c.rs"], "nobody clicked b.rs here");
        // The open file itself is chosen, not left out.
        choice.click(&at("a.rs"), false);
        choice.add(&at("a.rs"));
        assert_eq!(chosen(&choice, &tree), ["a.rs"]);
    }

    #[test]
    fn a_file_that_opens_late_does_not_end_the_choice_with_it() {
        let (folder, tree) = tree("choice-late");
        let at = |name: &str| folder.0.join(name);
        let mut choice = Choice::default();
        choice.click(&at("a.rs"), false);
        choice.add(&at("b.rs"));
        choice.came_to_front(&at("a.rs"));
        assert_eq!(chosen(&choice, &tree), ["a.rs", "b.rs"]);
        choice.came_to_front(&at("c.rs"));
        assert!(choice.is_empty());
    }

    #[test]
    fn shift_chooses_all_rows_on_the_way() {
        let (folder, mut tree) = tree("choice-reach");
        let at = |name: &str| folder.0.join(name);
        let mut choice = Choice::default();
        choice.reach(&at("b.rs"), &tree.rows());
        assert_eq!(chosen(&choice, &tree), ["b.rs"], "nothing was clicked yet");
        choice.reach(&at("c.rs"), &tree.rows());
        assert_eq!(chosen(&choice, &tree), ["b.rs", "c.rs"]);
        tree.toggle(&at("docs"));
        choice.reach(&at("docs"), &tree.rows());
        assert_eq!(
            chosen(&choice, &tree),
            ["docs", "map.md", "a.rs", "b.rs"],
            "it still begins at the first one"
        );
        choice.reach(&at("gone.rs"), &tree.rows());
        assert_eq!(choice.len(), 4);
    }

    #[test]
    fn what_is_out_of_sight_is_not_chosen() {
        let (folder, mut tree) = tree("choice-keep");
        let at = |name: &str| folder.0.join(name);
        tree.toggle(&at("docs"));
        let mut choice = Choice::default();
        let map = at("docs").join("map.md");
        choice.add(&map);
        choice.add(&at("a.rs"));
        choice.moved(&at("a.rs"), &at("b.rs"));
        choice.moved(&at("c.rs"), &at("a.rs"));
        choice.keep(&tree.rows());
        assert_eq!(chosen(&choice, &tree), ["map.md", "b.rs"]);
        tree.toggle(&at("docs"));
        choice.keep(&tree.rows());
        assert!(!choice.has(&map) && choice.has(&at("b.rs")));
        choice.end();
        choice.keep(&tree.rows());
        assert!(choice.is_empty());
        assert_eq!(choice.current(), Some(at("b.rs").as_path()), "it moved");
        choice.show(&[at("c.rs")]);
        assert_eq!(chosen(&choice, &tree), ["c.rs"]);
        assert_eq!(choice.current(), Some(at("b.rs").as_path()));
        choice.leave();
        assert!(choice.is_empty() && choice.current().is_none());
    }

    #[test]
    fn a_folder_takes_along_what_is_in_it() {
        let paths = ["docs", "docs/map.md", "docs/old/map.md", "docs-new/a.md"].map(PathBuf::from);
        assert_eq!(
            topmost(&paths),
            [PathBuf::from("docs"), PathBuf::from("docs-new/a.md")]
        );
        assert_eq!(topmost(&paths[1..]).len(), 3);
    }
}

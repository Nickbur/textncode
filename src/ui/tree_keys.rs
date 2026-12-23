//! What the keys do while the tree has them (spec 7.2): the clipboard,
//! deleting, renaming, choosing, going from row to row, and undoing what was
//! done to files.

use super::Workbench;
use super::act::{Act, going, trash_name};
use super::command::Cmd;
use super::dialogs::{Dialog, Question};
use crate::files::choice::topmost;
use crate::files::tree::Row;
use crate::files::{disk, listed, name_of};
use gpui_kit::*;
use std::path::{Path, PathBuf};

/// Where a key of the tree goes, or what it does to the framed row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TreeStep {
    Up,
    Down,
    /// The same with Shift: the rows on the way are chosen.
    ChooseUp,
    ChooseDown,
    /// Left: close a folder, or go to the one above.
    Close,
    /// Right: open a folder, or go into it.
    Open,
    First,
    Last,
    Enter,
}

/// Something done to files in the tree, kept so that `Ctrl+Z` can take it
/// back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Done {
    /// From where to where.
    Moved(Vec<(PathBuf, PathBuf)>),
    /// The copies that were made.
    Copied(Vec<PathBuf>),
}

/// Undoing goes back this far.
const KEPT: usize = 50;

/// Whether one name is the other in other letters, on a volume that reads both
/// as the same file.
fn is_only_recased(from: &Path, to: &Path) -> bool {
    let lower = |path: &Path| path.to_string_lossy().to_lowercase();
    lower(from) == lower(to) && same_file::is_same_file(from, to).unwrap_or(false)
}

/// The row a step goes to from `at`, in a list whose rows stand this deep:
/// the tree, and the other lists the same keys go through.
pub(super) fn next_row(depths: &[usize], at: Option<usize>, step: TreeStep) -> Option<usize> {
    let last = depths.len().checked_sub(1)?;
    let going_up = matches!(step, TreeStep::Up | TreeStep::ChooseUp);
    let going_down = matches!(step, TreeStep::Down | TreeStep::ChooseDown);
    match at {
        _ if step == TreeStep::First => Some(0),
        _ if step == TreeStep::Last => Some(last),
        None if going_down => Some(0),
        None if going_up => Some(last),
        Some(at) if going_up => Some(at.saturating_sub(1)),
        Some(at) if going_down => Some((at + 1).min(last)),
        Some(at) if step == TreeStep::Close => {
            let depth = depths[at];
            (0..at).rev().find(|above| depths[*above] < depth)
        }
        Some(at) if step == TreeStep::Open => {
            let inside = at < last && depths[at + 1] > depths[at];
            inside.then_some(at + 1)
        }
        _ => None,
    }
}

/// The row that takes the frame when these go: the first one below the first
/// of them that stays, or else the one above.
fn left_over(rows: &[Row], going: &[PathBuf]) -> Option<PathBuf> {
    let is_going = |row: &Row| going.iter().any(|path| row.path.starts_with(path));
    let first = rows.iter().position(is_going)?;
    let after = rows[first..].iter().find(|row| !is_going(row));
    let before = rows[..first].iter().rev().find(|row| !is_going(row));
    after.or(before).map(|row| row.path.clone())
}

impl Workbench {
    /// What the keys are about: the chosen rows, or the framed one. Never the
    /// project itself.
    pub(super) fn tree_targets(&self) -> Vec<PathBuf> {
        let chosen = self.chosen_paths();
        if !chosen.is_empty() {
            return chosen;
        }
        let root = self
            .project
            .as_ref()
            .map(|project| project.folder.as_path());
        let current = self
            .tree
            .choice
            .current()
            .filter(|path| Some(*path) != root);
        current.map(Path::to_path_buf).into_iter().collect()
    }

    /// A key of the tree, or a command that is about its files.
    pub(super) fn tree_command(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.project.as_ref().map(|project| project.folder.clone()) else {
            return;
        };
        match cmd {
            Cmd::Paste => {
                let place = self.tree.choice.current().map(Path::to_path_buf);
                self.paste_into(&place.unwrap_or(root), window, cx);
            }
            Cmd::Undo => self.undo_files(cx),
            Cmd::SelectAll => {
                let rows = self.project.as_ref().map(|project| project.tree.rows());
                let paths: Vec<PathBuf> = rows.into_iter().flatten().map(|row| row.path).collect();
                self.tree.choice.show(&paths);
                cx.notify();
            }
            Cmd::Tree(step) => self.step_in_tree(step, window, cx),
            Cmd::RenameInTree => {
                if let [path] = self.tree_targets().as_slice() {
                    self.act(Act::Rename(path.clone()), window, cx);
                } else if let Some(path) = self.tree.choice.current().filter(|path| *path != root) {
                    self.act(Act::Rename(path.to_path_buf()), window, cx);
                }
            }
            _ => self.on_targets(cmd, window, cx),
        }
    }

    /// Cut, copy and delete, which need something besides the project.
    fn on_targets(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        let targets = topmost(&self.tree_targets());
        if targets.is_empty() {
            return;
        }
        match cmd {
            Cmd::Cut | Cmd::Copy => {
                self.put_on_clipboard(targets, cmd == Cmd::Cut, window, cx);
            }
            Cmd::DeleteFiles => {
                let asks = super::config::settings(cx).confirm_delete;
                // Without a question they go at once, and so does the frame.
                if !asks && let Some(project) = &self.project {
                    let next = left_over(&project.tree.rows(), &targets);
                    match next {
                        Some(next) => self.tree.choice.go(&next),
                        None => self.tree.choice.leave(),
                    }
                }
                self.act(Act::Delete(targets), window, cx);
            }
            Cmd::DeleteFilesForGood => {
                let question = self.question_for_good(targets);
                self.show_dialog(Dialog::Ask(Box::new(question)), cx);
            }
            _ => {}
        }
    }

    /// `Shift+Delete` always asks, whatever the setting says.
    fn question_for_good(&self, paths: Vec<PathBuf>) -> Question {
        Question {
            title: "Delete for good".into(),
            text: format!(
                "{} for good, past the {}. What is deleted for good doesn't come back.",
                going(&paths),
                trash_name()
            ),
            items: self.several(&paths),
            accept: "Delete for good",
            typed: None,
            danger: true,
            tick: None,
            other: None,
            then: Act::DeleteForGood(paths),
        }
    }

    fn step_in_tree(&mut self, step: TreeStep, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &mut self.project else {
            return;
        };
        let rows = project.tree.rows();
        let current = self.tree.choice.current();
        let at = current.and_then(|path| rows.iter().position(|row| row.path == path));
        if let Some(row) = at.map(|at| &rows[at]) {
            let path = row.path.clone();
            if step == TreeStep::Enter && !row.folder {
                self.open(&path, false, window, cx);
                return;
            }
            let toggles = match step {
                TreeStep::Enter => true,
                TreeStep::Close => row.open,
                TreeStep::Open => !row.open,
                _ => false,
            };
            if row.opens && toggles {
                project.tree.toggle(&path);
                self.settle(window, cx);
                cx.notify();
                return;
            }
        }
        let depths: Vec<usize> = rows.iter().map(|row| row.depth).collect();
        let Some(to) = next_row(&depths, at, step) else {
            return;
        };
        let path = rows[to].path.clone();
        if matches!(step, TreeStep::ChooseUp | TreeStep::ChooseDown) {
            self.tree.choice.reach(&path, &rows);
        } else {
            self.tree.choice.go(&path);
        }
        self.tree.scroll.scroll_to_item(to, ScrollStrategy::Nearest);
        cx.notify();
    }

    // Undoing

    pub(super) fn remember_done(&mut self, done: Done) {
        if self.tree.undoing {
            return;
        }
        self.tree.done.push(done);
        if self.tree.done.len() > KEPT {
            self.tree.done.remove(0);
        }
    }

    pub(super) fn undo_files(&mut self, cx: &mut Context<Self>) {
        let Some(done) = self.tree.done.pop() else {
            self.notify("Nothing to undo in the tree", None, cx);
            return;
        };
        // What the undoing does is not undone again by the next Ctrl+Z.
        self.tree.undoing = true;
        match done {
            Done::Moved(moved) => self.move_back(moved, cx),
            Done::Copied(copies) => {
                let there: Vec<PathBuf> = copies
                    .into_iter()
                    .filter(|path| std::fs::symlink_metadata(path).is_ok())
                    .collect();
                if !there.is_empty() {
                    let said = format!("{} went to the {}", listed(&there), trash_name());
                    self.notify(said, None, cx);
                    self.delete(there, cx);
                }
            }
        }
        self.tree.undoing = false;
    }

    /// Back to where they were, unless something took that place meanwhile.
    fn move_back(&mut self, moved: Vec<(PathBuf, PathBuf)>, cx: &mut Context<Self>) {
        let (mut back, mut stays, mut refused) = (Vec::new(), Vec::new(), Vec::new());
        for (from, to) in moved.into_iter().rev() {
            let is_free = std::fs::symlink_metadata(&from).is_err() || is_only_recased(&from, &to);
            if !is_free || std::fs::symlink_metadata(&to).is_err() {
                stays.push(to);
                continue;
            }
            match std::fs::rename(&to, &from) {
                Ok(()) => back.push((to, from)),
                Err(e)
                    if e.kind() == std::io::ErrorKind::CrossesDevices
                        && name_of(&to) == name_of(&from) =>
                {
                    let folder = from.parent().map(Path::to_path_buf);
                    self.carry(vec![to], folder, true, cx);
                }
                Err(e) => refused.push((to, disk::reason(&e))),
            }
        }
        if !stays.is_empty() {
            let said = format!(
                "{} stays: its old place is taken, or it is gone",
                listed(&stays)
            );
            self.notify(said, None, cx);
        }
        self.tell_refused("move back", refused, cx);
        if !back.is_empty() {
            let places: Vec<PathBuf> = back.iter().map(|(_, from)| from.clone()).collect();
            self.notify(format!("Moved back: {}", listed(&places)), None, cx);
            self.after_renaming(&back, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::nesting::Nesting;
    use crate::files::tree::Tree;
    use crate::settings::TreeOrder;
    use crate::testing::Folder;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn the_arrows_go_from_row_to_row() {
        let folder = Folder::new("tree-steps");
        for file in ["docs/map.md", "docs/old/b.md", "a.rs"] {
            folder.write(file, "");
        }
        let mut tree = Tree::new(folder.0.clone(), false, Nesting::default(), TreeOrder::Name);
        tree.toggle(&folder.0.join("docs"));
        // docs, old, map.md, a.rs
        let rows = tree.rows();
        let depths: Vec<usize> = rows.iter().map(|row| row.depth).collect();
        let step = |at, step| next_row(&depths, at, step);
        assert_eq!(step(None, TreeStep::Down), Some(0));
        assert_eq!(step(None, TreeStep::ChooseUp), Some(3));
        assert_eq!(step(Some(0), TreeStep::Up), Some(0));
        assert_eq!(step(Some(3), TreeStep::Down), Some(3));
        assert_eq!(step(Some(1), TreeStep::ChooseDown), Some(2));
        assert_eq!(
            step(Some(2), TreeStep::Close),
            Some(0),
            "to the folder above"
        );
        assert_eq!(step(Some(0), TreeStep::Close), None, "nothing is above");
        assert_eq!(step(Some(0), TreeStep::Open), Some(1), "into the folder");
        assert_eq!(step(Some(1), TreeStep::Open), None, "old is closed");
        assert_eq!(step(Some(3), TreeStep::Open), None);
        assert_eq!(step(Some(2), TreeStep::First), Some(0));
        assert_eq!(step(None, TreeStep::Last), Some(3));
        assert_eq!(step(Some(1), TreeStep::Enter), None);
        assert_eq!(next_row(&[], None, TreeStep::Down), None);
        let at = |name: &str| folder.0.join(name);
        assert_eq!(left_over(&rows, &[at("docs/old")]), Some(at("docs/map.md")));
        assert_eq!(left_over(&rows, &[at("a.rs")]), Some(at("docs/map.md")));
        assert_eq!(left_over(&rows, &[at("docs"), at("a.rs")]), None);
        assert_eq!(left_over(&rows, &[at("gone.rs")]), None);
    }
}

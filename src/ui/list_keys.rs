//! What the keys do in the lists besides the tree (spec 7.2, 8.7, 18.2): the
//! repositories and the changes of the Git section, the rows of a comparison
//! of folders, and the commits of Git Graph. They go from row to row as in the
//! tree and as in VS Code: the arrows, Shift with them, `Home`, `End`, `Left`
//! and `Right` for folds, `Enter`, and `Ctrl+A` for every row.

use super::Workbench;
use super::changes::{Fold, List, Row};
use super::command::Cmd;
use super::tabs::Content;
use super::tree_keys::{TreeStep, next_row};
use gpui_kit::*;
use std::collections::HashSet;
use std::path::PathBuf;

/// The list that has the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Keys {
    Repositories,
    Changes,
    /// A comparison of folders, by its tab.
    Folders(u64),
    /// Git Graph, by its tab.
    Graph(u64),
}

/// A file of the changes that is chosen: its repository, its list, its name.
pub(super) type Chosen = (usize, List, String);

/// Whether the keys go through a row of the changes: not through the field of
/// the message, the button and what stands in for nothing.
pub(super) fn walks(row: &Row) -> bool {
    matches!(
        row,
        Row::Head(_) | Row::List(..) | Row::Folder { .. } | Row::File { .. }
    )
}

/// How deep a row of the changes stands, for `Left` and `Right`.
fn depth(row: &Row) -> usize {
    match row {
        Row::Head(_) => 0,
        Row::Folder { depth, .. } | Row::File { depth, .. } => depth + 2,
        _ => 1,
    }
}

/// The file a row of the changes is, as it is chosen.
fn file_of(row: &Row) -> Option<Chosen> {
    match row {
        Row::File {
            repository,
            list,
            name,
            ..
        } => Some((*repository, *list, name.clone())),
        _ => None,
    }
}

impl Workbench {
    pub(super) fn list_with_keys(&self, window: &Window) -> Option<Keys> {
        if self.repositories_keys.is_focused(window) {
            return Some(Keys::Repositories);
        }
        if self.changes_keys.is_focused(window) {
            return Some(Keys::Changes);
        }
        let tab = self.active_tab()?;
        match &tab.content {
            Content::Folders(folders) if folders.focus.is_focused(window) => {
                Some(Keys::Folders(tab.id))
            }
            Content::History(history) if history.focus.is_focused(window) => {
                Some(Keys::Graph(tab.id))
            }
            _ => None,
        }
    }

    pub(super) fn list_command(
        &mut self,
        keys: Keys,
        cmd: Cmd,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (keys, cmd) {
            (Keys::Repositories, Cmd::Tree(step)) => self.step_in_repositories(step, window, cx),
            (Keys::Repositories, Cmd::SelectAll) => {
                self.choose_all(cx);
                self.settle(window, cx);
            }
            (Keys::Changes, Cmd::Tree(step)) => self.step_in_changes(step, window, cx),
            (Keys::Changes, Cmd::SelectAll) => self.choose_every_change(cx),
            (Keys::Folders(id), Cmd::Tree(step)) => self.step_in_folders(id, step, window, cx),
            (Keys::Folders(id), Cmd::SelectAll) => self.choose_every_folder_row(id, cx),
            (Keys::Graph(id), Cmd::Tree(step)) => self.step_in_graph(id, step, cx),
            _ => {}
        }
    }

    // The repositories

    pub(super) fn give_keys_to_repositories(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.repositories_keys, cx);
    }

    fn step_in_repositories(
        &mut self,
        step: TreeStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.repositories().len();
        if step == TreeStep::Enter {
            self.give_keys_to_changes(window, cx);
            return;
        }
        if matches!(step, TreeStep::Close | TreeStep::Open) || count == 0 {
            return;
        }
        let at = self.changes.reached_repository.min(count - 1);
        let Some(to) = next_row(&vec![0; count], Some(at), step) else {
            return;
        };
        let with = if matches!(step, TreeStep::ChooseUp | TreeStep::ChooseDown) {
            Modifiers::shift()
        } else {
            Modifiers::none()
        };
        self.choose_repository(to, with, cx);
        self.changes.reveal_repository(to);
        self.settle(window, cx);
    }

    // The changes

    pub(super) fn give_keys_to_changes(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.changes_keys, cx);
    }

    /// The fold of a row of the changes, and whether it is open.
    fn fold_of(&self, row: &Row) -> Option<(Fold, bool)> {
        let root = self.repositories().get(row.repository())?.git.root.clone();
        let shown = |fold: Fold| {
            let open = !self.changes.is_folded(&fold);
            (fold, open)
        };
        match row {
            Row::Head(_) => Some(shown(Fold::Repository(root))),
            Row::List(_, list, _) => Some(shown(Fold::List(root, *list))),
            Row::Folder {
                list, path, open, ..
            } => Some((Fold::Folder(root, *list, path.clone()), *open)),
            Row::File {
                list,
                name,
                open: Some(open),
                ..
            } => Some((Fold::File(root, *list, name.clone()), *open)),
            _ => None,
        }
    }

    fn step_in_changes(&mut self, step: TreeStep, window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<Row> = self
            .changes
            .rows()
            .iter()
            .filter(|row| walks(row))
            .cloned()
            .collect();
        let reached = self.changes.reached;
        let at = reached.and_then(|key| rows.iter().position(|row| row.key() == key));
        if let Some(row) = at.map(|at| rows[at].clone()) {
            let fold = self.fold_of(&row);
            let toggles = match step {
                TreeStep::Enter => true,
                TreeStep::Close => fold.as_ref().is_some_and(|(_, open)| *open),
                TreeStep::Open => fold.as_ref().is_some_and(|(_, open)| !*open),
                _ => false,
            };
            if let (TreeStep::Enter, Some((index, list, name))) = (step, file_of(&row)) {
                self.open_change(index, list, &name, false, window, cx);
                return;
            }
            if let Some((fold, _)) = fold.filter(|_| toggles) {
                self.fold(fold, cx);
                return;
            }
        }
        let depths: Vec<usize> = rows.iter().map(depth).collect();
        let Some(to) = next_row(&depths, at, step) else {
            return;
        };
        let key = rows[to].key();
        if matches!(step, TreeStep::ChooseUp | TreeStep::ChooseDown) {
            let from = self.changes.from;
            let from = from.and_then(|key| rows.iter().position(|row| row.key() == key));
            let between = &rows[from.unwrap_or(to).min(to)..=from.unwrap_or(to).max(to)];
            self.changes.chosen = between.iter().filter_map(file_of).collect();
        } else {
            self.changes.chosen.clear();
            self.changes.from = Some(key);
        }
        self.changes.reached = Some(key);
        self.aim(rows[to].repository(), cx);
        if let Some(index) = self.changes.rows().iter().position(|row| row.key() == key) {
            self.changes.reveal(index);
        }
        cx.notify();
    }

    fn choose_every_change(&mut self, cx: &mut Context<Self>) {
        let every: HashSet<Chosen> = self.changes.rows().iter().filter_map(file_of).collect();
        self.changes.chosen = every;
        cx.notify();
    }

    /// A click on a row of the changes: it has the frame then, and with Shift
    /// or Ctrl the files are chosen.
    pub(super) fn press_change(
        &mut self,
        row: &Row,
        with: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = row.key();
        self.give_keys_to_changes(window, cx);
        self.changes.reached = Some(key);
        let file = file_of(row);
        if with.shift {
            let rows: Vec<Row> = self.changes.rows().to_vec();
            let from = self.changes.from;
            let from = from.and_then(|key| rows.iter().position(|row| row.key() == key));
            let to = rows.iter().position(|row| row.key() == key);
            if let Some(to) = to {
                let from = from.unwrap_or(to);
                let between = &rows[from.min(to)..=from.max(to)];
                self.changes.chosen = between.iter().filter_map(file_of).collect();
            }
            cx.notify();
            return true;
        }
        self.changes.from = Some(key);
        if with.secondary(cx)
            && let Some(file) = file
        {
            // The file clicked before belongs to the choice that begins.
            if self.changes.chosen.is_empty()
                && let Some(shown) = self.shown_change()
            {
                self.changes.chosen.insert(shown);
            }
            if !self.changes.chosen.remove(&file) {
                self.changes.chosen.insert(file);
            }
            cx.notify();
            return true;
        }
        // A file gives the choice up with its click, so that a button on a
        // chosen one still acts on all of them.
        if file.is_none() {
            self.changes.chosen.clear();
        }
        cx.notify();
        false
    }

    /// The file of the changes whose diff is the active tab.
    fn shown_change(&self) -> Option<Chosen> {
        let Some(Content::Diff(diff)) = self.active_tab().map(|tab| &tab.content) else {
            return None;
        };
        let rows = self.changes.rows();
        rows.iter().filter_map(file_of).find(|(index, list, name)| {
            self.repositories()
                .get(*index)
                .is_some_and(|repository| repository.git.root == diff.root)
                && diff.is_of(name, *list == List::Staged)
        })
    }

    /// The files a button or a menu of a file is about: the chosen ones of
    /// its repository and list when it is one of them, or it alone.
    pub(super) fn files_for(&self, index: usize, list: List, name: &str) -> Vec<String> {
        let file = (index, list, name.to_string());
        if !self.changes.chosen.contains(&file) {
            return vec![name.to_string()];
        }
        let mut names: Vec<String> = self
            .changes
            .chosen
            .iter()
            .filter(|(at, of, _)| *at == index && *of == list)
            .map(|(_, _, name)| name.clone())
            .collect();
        names.sort();
        names
    }

    // A comparison of folders

    fn step_in_folders(
        &mut self,
        id: u64,
        step: TreeStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.folders(id) else {
            return;
        };
        let rows = tab.rows();
        let paths: Vec<PathBuf> = rows
            .iter()
            .map(|row| PathBuf::from(&tab.compared.items[row.item].path))
            .collect();
        let current = tab.choice.current();
        let at = current.and_then(|path| paths.iter().position(|known| known == path));
        if let Some(at) = at {
            let row = &rows[at];
            if step == TreeStep::Enter && !row.opens {
                self.open_folders_row(id, window, cx);
                return;
            }
            let toggles = match step {
                TreeStep::Enter => true,
                TreeStep::Close => row.open,
                TreeStep::Open => !row.open,
                _ => false,
            };
            if row.opens && toggles {
                let name = paths[at].to_string_lossy().into_owned();
                if let Some(tab) = self.folders_mut(id)
                    && !tab.open.remove(&name)
                {
                    tab.open.insert(name);
                }
                cx.notify();
                return;
            }
        }
        let depths: Vec<usize> = rows.iter().map(|row| row.depth).collect();
        let Some(to) = next_row(&depths, at, step) else {
            return;
        };
        let Some(tab) = self.folders_mut(id) else {
            return;
        };
        if matches!(step, TreeStep::ChooseUp | TreeStep::ChooseDown) {
            tab.choice.reach(&paths[to], &paths);
        } else {
            tab.choice.go(&paths[to]);
        }
        tab.scroll_to(to);
        cx.notify();
    }

    fn choose_every_folder_row(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(tab) = self.folders_mut(id) else {
            return;
        };
        let paths: Vec<PathBuf> = tab
            .rows()
            .iter()
            .map(|row| PathBuf::from(&tab.compared.items[row.item].path))
            .collect();
        tab.choice.show(&paths);
        cx.notify();
    }

    // Git Graph

    fn step_in_graph(&mut self, id: u64, step: TreeStep, cx: &mut Context<Self>) {
        let Some(Content::History(history)) = self.tab(id).map(|tab| &tab.content) else {
            return;
        };
        let above = usize::from(self.waiting_above(history).is_some());
        let count = history.commits.len();
        let at = history.selected.as_ref().and_then(|hash| {
            history
                .commits
                .iter()
                .position(|commit| commit.hash == *hash)
        });
        let step = match step {
            TreeStep::ChooseUp => TreeStep::Up,
            TreeStep::ChooseDown => TreeStep::Down,
            TreeStep::Up | TreeStep::Down | TreeStep::First | TreeStep::Last => step,
            _ => return,
        };
        let Some(to) = next_row(&vec![0; count], at, step).filter(|to| Some(*to) != at) else {
            return;
        };
        let hash = history.commits[to].hash.clone();
        history.scroll_to(to + above);
        self.choose_commit(id, &hash, false, cx);
        cx.notify();
    }
}

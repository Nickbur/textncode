//! The keys in the lists of the Git section and of Git Graph (spec 8.7): from
//! row to row, Shift and `Ctrl+A` to choose, `Left` and `Right` to fold,
//! `Enter` to open.

use super::*;
use crate::ui::changes::Row;

impl Window {
    /// The names of the repositories whose changes are shown, in order.
    fn shown_repositories(&mut self) -> Vec<String> {
        self.read(|this| {
            let project = this.project.as_ref().unwrap();
            let mut names: Vec<String> = project
                .chosen
                .iter()
                .map(|root| crate::files::name_of(root))
                .collect();
            names.sort();
            names
        })
    }

    fn chosen_changes(&mut self) -> usize {
        self.read(|this| this.changes.chosen.len())
    }
}

/// A selector made at run time, as the rows of files have them.
fn named(selector: String) -> &'static str {
    Box::leak(selector.into_boxed_str())
}

#[test]
fn the_keys_go_through_the_repositories() {
    let mut window = Window::scenario("several");
    window.choose("repository.mail");
    window.keys("down");
    assert_eq!(window.shown_repositories(), ["pilots"]);
    window.keys("shift-down");
    assert_eq!(window.shown_repositories(), ["pilots", "tides"]);
    window.keys("ctrl-a");
    assert_eq!(window.shown_repositories().len(), 5);
    window.keys("home");
    assert_eq!(window.shown_repositories(), ["harbor"]);
    window.keys("end");
    assert_eq!(window.shown_repositories(), ["website"]);
    window.keys("shift-up shift-up");
    assert_eq!(window.shown_repositories(), ["pilots", "tides", "website"]);
    // The keys stay in the list: they are no text, and the file keeps its own.
    window.keys("left right");
    assert_eq!(window.shown_repositories(), ["pilots", "tides", "website"]);
    // Enter gives them to the changes below.
    window.keys("enter");
    let keys = window.update(|this, window, _| this.list_with_keys(window));
    assert_eq!(keys, Some(crate::ui::list_keys::Keys::Changes));
}

#[test]
fn files_of_the_changes_are_chosen_with_the_keys_and_staged_together() {
    let mut window = Window::project(STORE);
    window.set(|settings| settings.changes_tree = false);
    window.run(Cmd::ShowChanges);
    let changed = window.names(|status| &status.changed);
    assert!(changed.len() >= 2, "{changed:?}");
    let first = named(format!("Changes.{}", changed[0]));
    let second = named(format!("Changes.{}", changed[1]));
    window.choose(first);
    window.keys("shift-down");
    assert_eq!(window.chosen_changes(), 2);
    window.keys("ctrl-a");
    let files = window.read(|this| {
        let rows = this.changes.rows();
        rows.iter()
            .filter(|row| matches!(row, Row::File { .. }))
            .count()
    });
    assert_eq!(window.chosen_changes(), files);
    window.keys("escape");
    assert_eq!(window.chosen_changes(), 0);
    // With Ctrl, a click adds a file to the one the diff shows.
    window.choose(first);
    let at = window.place(second).center();
    let ctrl = if cfg!(target_os = "macos") {
        Modifiers::command()
    } else {
        Modifiers::control()
    };
    window.cx.simulate_click(at, ctrl);
    window.settle();
    assert_eq!(window.chosen_changes(), 2);
    // The button of one of them stages both.
    window.click(named(format!("stage.{}", changed[1])));
    let staged = window.names(|status| &status.staged);
    assert!(
        staged.contains(&changed[0]) && staged.contains(&changed[1]),
        "{staged:?}"
    );
}

#[test]
fn the_keys_fold_and_open_in_the_changes() {
    let mut window = Window::project(STORE);
    window.set(|settings| settings.changes_tree = false);
    window.run(Cmd::ShowChanges);
    let changed = window.names(|status| &status.changed);
    let first = named(format!("Changes.{}", changed[0]));
    let list = "list.harbor.Changes";
    window.choose(first);
    // Left goes up to the list, and closes it the second time.
    window.keys("left left");
    assert!(!window.is_drawn(first), "the list is folded");
    window.keys("right right");
    assert!(window.is_drawn(first) && window.is_drawn(list));
    window.keys("enter");
    let shown = window.read(|this| match &this.active_tab().unwrap().content {
        Content::Diff(diff) => diff.is_of(&changed[0], false),
        _ => false,
    });
    assert!(shown, "Enter opens the diff of the file");
}

#[test]
fn the_arrows_go_through_the_commits_of_the_graph() {
    let mut window = Window::scenario("history");
    let commits = history(&mut window, |history| {
        let commits = history.commits.iter();
        commits
            .map(|commit| (commit.hash.clone(), commit.subject.clone()))
            .collect::<Vec<_>>()
    });
    let selected = |window: &mut Window| history(window, |history| history.selected.clone());
    window.click(named(format!("commit.{}", commits[0].1)));
    assert_eq!(selected(&mut window), Some(commits[0].0.clone()));
    window.keys("down down");
    assert_eq!(selected(&mut window), Some(commits[2].0.clone()));
    window.keys("up");
    assert_eq!(selected(&mut window), Some(commits[1].0.clone()));
    window.keys("home");
    assert_eq!(selected(&mut window), Some(commits[0].0.clone()));
    window.keys("end");
    let last = history(&mut window, |history| {
        history.commits.last().map(|c| c.hash.clone())
    });
    assert_eq!(selected(&mut window), last);
}

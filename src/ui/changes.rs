//! The Git section of the sidebar (spec 8.7): the repositories of the folder,
//! and which rows of the chosen ones are shown. The rows themselves are drawn
//! in `change_rows`.

use super::change_rows::{ROW, arrow};
use super::command::{Cmd, Run};
use super::commit::{How, Offers, is_idle, offers};
use super::controls::{button, drawing, icon_button, text_button};
use super::project::Repository;
use super::theme::{hsla, palette, u};
use super::{Section, Workbench, config};
use crate::files::folders::{self, Node, Place};
use crate::files::nesting::Nesting;
use crate::git::status::{Entry, Status};
use crate::git::{OLDEST, Unfit};
use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// Repositories shown before their list scrolls.
const SHOWN: usize = 10;

/// The message field of a repository.
pub(crate) struct CommitForm {
    pub message: Entity<TextareaState>,
    /// The message git prepared for a merge was offered already.
    pub prepared: bool,
    branch: Option<String>,
    /// The message as it was written down for the next run.
    pub kept: String,
    _typed: Subscription,
}

impl CommitForm {
    /// `draft` is a message that was left unfinished.
    pub fn new(
        root: &Path,
        draft: String,
        window: &mut Window,
        cx: &mut Context<Workbench>,
    ) -> CommitForm {
        let message = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Message")
                .auto_grow(1, 8)
                .default_value(draft.clone())
        });
        let root = root.to_path_buf();
        let typed = cx.subscribe_in(
            &message,
            window,
            move |this, _, event, window, cx| match event {
                InputEvent::PressEnter {
                    secondary: true, ..
                } => {
                    this.aim_at(&root, cx);
                    this.commit(How::default(), cx);
                }
                InputEvent::Focus => this.aim_at(&root, cx),
                InputEvent::Change => {
                    this.settle(window, cx);
                    cx.notify();
                }
                _ => {}
            },
        );
        CommitForm {
            message,
            prepared: false,
            branch: None,
            kept: draft,
            _typed: typed,
        }
    }

    /// The empty field names the branch a commit goes to.
    pub fn name_branch(
        &mut self,
        branch: Option<String>,
        window: AnyWindowHandle,
        cx: &mut Context<Workbench>,
    ) {
        if self.branch == branch {
            return;
        }
        self.branch.clone_from(&branch);
        let keys = if cfg!(target_os = "macos") {
            "Cmd+Enter"
        } else {
            "Ctrl+Enter"
        };
        let text = match branch {
            Some(branch) => format!("Message ({keys} to commit on \"{branch}\")"),
            None => "Message".into(),
        };
        let message = self.message.clone();
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                message.update(cx, |message, cx| message.set_placeholder(text, window, cx));
            });
        });
    }
}

/// The lists of files of a repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum List {
    Conflicts,
    Staged,
    Changed,
    Untracked,
}

impl List {
    const ALL: [List; 4] = [
        List::Conflicts,
        List::Staged,
        List::Changed,
        List::Untracked,
    ];

    pub fn title(self) -> &'static str {
        match self {
            List::Conflicts => "Merge changes",
            List::Staged => "Staged changes",
            List::Changed => "Changes",
            List::Untracked => "Untracked",
        }
    }

    pub fn of(self, status: &Status) -> &[Entry] {
        match self {
            List::Conflicts => &status.conflicts,
            List::Staged => &status.staged,
            List::Changed => &status.changed,
            List::Untracked => &status.untracked,
        }
    }
}

/// A row of the section. Repositories are known by their place in the folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Row {
    Head(usize),
    Operation(usize),
    Message(usize),
    Button(usize),
    Nothing(usize),
    /// With the number of its files, so it is drawn again when that changes.
    List(usize, List, usize),
    Folder {
        repository: usize,
        list: List,
        path: String,
        label: String,
        depth: usize,
        open: bool,
    },
    File {
        repository: usize,
        list: List,
        name: String,
        depth: usize,
        /// Whether the files under it show; `None` when there are none.
        open: Option<bool>,
    },
}

impl Row {
    pub fn repository(&self) -> usize {
        match self {
            Row::Head(at)
            | Row::Operation(at)
            | Row::Message(at)
            | Row::Button(at)
            | Row::Nothing(at)
            | Row::List(at, ..) => *at,
            Row::Folder { repository, .. } | Row::File { repository, .. } => *repository,
        }
    }
}

/// What can be folded away, by the root of the repository.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Fold {
    Repositories,
    Repository(PathBuf),
    List(PathBuf, List),
    Folder(PathBuf, List, String),
    /// The files under another one, such as its tests.
    File(PathBuf, List, String),
}

impl Fold {
    /// What hides under a file does so from the start, the rest shows.
    fn starts_folded(&self) -> bool {
        matches!(self, Fold::File(..))
    }
}

pub(crate) struct ChangesView {
    rows: Vec<Row>,
    list: ListState,
    /// What is not as it was at the start.
    turned: HashSet<Fold>,
    repositories: UniformListScrollHandle,
    /// The repository chosen last, where a choice with Shift begins.
    anchor: usize,
}

impl ChangesView {
    pub fn new() -> ChangesView {
        ChangesView {
            rows: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(400.)),
            turned: HashSet::new(),
            repositories: UniformListScrollHandle::new(),
            anchor: 0,
        }
    }

    /// Take the new rows. The ones that stay keep their place on the screen.
    fn take(&mut self, rows: Vec<Row>) {
        let (range, count) = difference(&self.rows, &rows);
        if !range.is_empty() || count > 0 {
            self.list.splice(range, count);
        }
        self.rows = rows;
    }

    pub fn is_folded(&self, fold: &Fold) -> bool {
        self.turned.contains(fold) != fold.starts_folded()
    }

    fn toggle(&mut self, fold: Fold) {
        if !self.turned.remove(&fold) {
            self.turned.insert(fold);
        }
    }
}

/// The part of the old rows that is replaced, and by how many.
fn difference(old: &[Row], new: &[Row]) -> (Range<usize>, usize) {
    let front = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (old_rest, new_rest) = (&old[front..], &new[front..]);
    let back = old_rest
        .iter()
        .rev()
        .zip(new_rest.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    (front..old.len() - back, new.len() - back - front)
}

fn has_message(repository: &Repository) -> bool {
    let status = repository.status.as_ref();
    status.is_some_and(|status| !is_idle(status))
}

impl Workbench {
    fn rows_of_changes(&self, cx: &App) -> Vec<Row> {
        let Some(project) = &self.project else {
            return Vec::new();
        };
        let settings = config::settings(cx);
        let as_tree = settings.changes_tree;
        let nesting = super::project::nesting(settings);
        let several = project.repositories.len() > 1;
        let mut rows = Vec::new();
        for (index, repository) in project.repositories.iter().enumerate() {
            let root = &repository.git.root;
            if several && !project.chosen.contains(root) {
                continue;
            }
            rows.push(Row::Head(index));
            let Some(status) = &repository.status else {
                continue;
            };
            if self.changes.is_folded(&Fold::Repository(root.clone())) {
                continue;
            }
            if status.operation.is_some() {
                rows.push(Row::Operation(index));
            }
            if is_idle(status) {
                // There is nothing to write a message for. The button stays
                // while commits wait for their way to the server or back.
                let offer = offers(status, !repository.refs.remotes.is_empty());
                if !matches!(offer, Offers::Commit { .. }) {
                    rows.push(Row::Button(index));
                }
                if !several {
                    rows.push(Row::Nothing(index));
                }
            } else {
                rows.extend([Row::Message(index), Row::Button(index)]);
            }
            for list in List::ALL {
                let entries = list.of(status);
                self.add_list(index, root, list, entries, (as_tree, &nesting), &mut rows);
            }
        }
        rows
    }

    fn add_list(
        &self,
        index: usize,
        root: &Path,
        list: List,
        entries: &[Entry],
        (as_tree, nesting): (bool, &Nesting),
        rows: &mut Vec<Row>,
    ) {
        if entries.is_empty() {
            return;
        }
        rows.push(Row::List(index, list, entries.len()));
        if self
            .changes
            .is_folded(&Fold::List(root.to_path_buf(), list))
        {
            return;
        }
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        let is_open = |place: Place| {
            let root = root.to_path_buf();
            !self.changes.is_folded(&match place {
                Place::Folder(path) => Fold::Folder(root, list, path.to_string()),
                Place::File(name) => Fold::File(root, list, name.to_string()),
            })
        };
        // Each conflict waits for an answer, so none is out of sight.
        let nesting = if list == List::Conflicts {
            &Nesting::default()
        } else {
            nesting
        };
        let nodes = if as_tree {
            folders::tree(&names, nesting, is_open)
        } else {
            folders::list(&names, nesting, is_open)
        };
        rows.extend(nodes.into_iter().map(|node| match node {
            Node::File {
                index: at,
                depth,
                open,
            } => Row::File {
                repository: index,
                list,
                name: entries[at].name.clone(),
                depth,
                open,
            },
            Node::Folder {
                path,
                label,
                depth,
                open,
            } => Row::Folder {
                repository: index,
                list,
                path,
                label,
                depth,
                open,
            },
        }));
    }

    /// Put the keys into the message of the current repository, if it has one
    /// to write.
    pub(super) fn focus_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let message = self.here().filter(|here| has_message(here));
        if let Some(message) = message.map(|here| here.form.message.clone()) {
            message.update(cx, |message, cx| message.focus(window, cx));
        }
    }

    /// A commit takes the last change away, and the field it was written in
    /// goes with it. The keys must not go to a field that is not there.
    pub(super) fn leave_messages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_left = self.repositories().iter().any(|repository| {
            let message = repository.form.message.read(cx);
            !has_message(repository) && message.focus_handle(cx).is_focused(window)
        });
        if is_left {
            self.focus_active(window, cx);
        }
    }

    // Choosing repositories

    /// Show the changes of a repository: alone, with Ctrl beside the chosen
    /// ones, with Shift all up to it.
    fn choose_repository(&mut self, index: usize, with: Modifiers, cx: &mut Context<Self>) {
        let secondary = with.secondary(cx);
        let anchor = self.changes.anchor;
        self.review_order.take();
        let Some(project) = &mut self.project else {
            return;
        };
        let root = |index: usize| project.repositories[index].git.root.clone();
        if with.shift {
            let last = project.repositories.len() - 1;
            let range = anchor.min(index)..=anchor.max(index).min(last);
            project.chosen = range.map(root).collect();
        } else if secondary {
            let root = root(index);
            // The last one stays: an empty section says nothing.
            if !project.chosen.remove(&root) || project.chosen.is_empty() {
                project.chosen.insert(root);
            }
            self.changes.anchor = index;
        } else {
            project.chosen = std::iter::once(root(index)).collect();
            self.changes.anchor = index;
        }
        self.aim(index, cx);
        cx.notify();
    }

    fn choose_all(&mut self, cx: &mut Context<Self>) {
        self.review_order.take();
        if let Some(project) = &mut self.project {
            let repositories = project.repositories.iter();
            project.chosen = repositories.map(|known| known.git.root.clone()).collect();
            cx.notify();
        }
    }

    pub(super) fn fold(&mut self, fold: Fold, cx: &mut Context<Self>) {
        self.changes.toggle(fold);
        cx.notify();
    }

    // Drawing

    pub(super) fn changes_sidebar(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Div {
        let column = div().size_full().flex().flex_col();
        let count = self.repositories().len();
        if count == 0 {
            let searched = self.project.as_ref().is_none_or(|project| project.searched);
            let head = self.sidebar_head("Git".into(), cx);
            return column
                .child(head)
                .when(searched || self.git_unfit.is_some(), |column| {
                    column.child(self.no_repository(cx))
                });
        }
        let as_tree = config::settings(cx).changes_tree;
        let (icon, tip) = if as_tree {
            ("list", "Show as a list")
        } else {
            ("tree", "Show as folders")
        };
        let viewed = self.viewed_count(cx).map(|(viewed, count)| {
            div()
                .debug_selector(|| "git.viewed".into())
                .mr(u(4.))
                .text_size(u(11.))
                .text_color(hsla(palette(cx).muted))
                .child(format!("{viewed} of {count} viewed"))
        });
        let head = self
            .sidebar_head("Git".into(), cx)
            .children(viewed)
            .child(
                icon_button("git.layout", icon, tip, cx).on_click(move |_, _, cx| {
                    config::update(cx, |settings| settings.changes_tree = !as_tree);
                }),
            )
            .child(
                icon_button("git.refresh", "refresh", "Refresh", cx)
                    .on_click(cx.listener(|this, _, _, cx| this.look_all(cx))),
            );
        let rows = self.rows_of_changes(cx);
        self.changes.take(rows);
        let state = self.changes.list.clone();
        let rows = list(
            state.clone(),
            cx.processor(|this, index: usize, window, cx| {
                match this.changes.rows.get(index).cloned() {
                    Some(row) => this.change_row(row, window, cx),
                    None => div().into_any_element(),
                }
            }),
        )
        .size_full();
        column
            .child(head)
            .when(count > 1, |column| {
                let title = self
                    .fold_title("Changes", None, self.waiting(), cx)
                    .border_t_1()
                    .border_color(hsla(palette(cx).line));
                column.child(self.repository_list(cx)).child(title)
            })
            .child(
                div()
                    .id("changes-area")
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(rows)
                    .vertical_scrollbar(&state),
            )
    }

    /// The title of a part of the section, with a number, and with an arrow
    /// when it can be folded.
    fn fold_title(
        &self,
        title: &'static str,
        fold: Option<Fold>,
        count: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let folded = fold
            .as_ref()
            .is_some_and(|fold| self.changes.is_folded(fold));
        div()
            .id(title)
            .debug_selector(move || format!("git.title.{title}"))
            .h(u(ROW))
            .px(u(8.))
            .flex()
            .flex_none()
            .items_center()
            .gap(u(4.))
            .font_weight(FontWeight::MEDIUM)
            .when_some(fold, |row, fold| {
                row.cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.fold(fold.clone(), cx)))
                    .child(drawing(arrow(!folded), 14., hsla(p.muted)))
            })
            .child(title)
            .child(
                div()
                    .text_size(u(11.))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(hsla(p.muted))
                    .child(count.to_string()),
            )
    }

    fn repository_list(&self, cx: &mut Context<Self>) -> Div {
        let count = self.repositories().len();
        let chosen = self
            .project
            .as_ref()
            .map_or(0, |project| project.chosen.len());
        let title = self
            .fold_title("Repositories", Some(Fold::Repositories), count, cx)
            .when(chosen < count, |title| {
                title
                    .child(div().flex_1())
                    .child(text_button("Show all", cx).on_click(cx.listener(
                        |this, _, window, cx| {
                            cx.stop_propagation();
                            this.choose_all(cx);
                            this.settle(window, cx);
                        },
                    )))
            });
        let column = div().flex().flex_col().flex_none().child(title);
        if self.changes.is_folded(&Fold::Repositories) {
            return column;
        }
        let rows = uniform_list(
            "repositories",
            count,
            cx.processor(|this, range: Range<usize>, _, cx| {
                range
                    .map(|index| this.repository_row(index, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.changes.repositories)
        // Half a row more says that the list goes on.
        .h(u(ROW * (count as f32).min(SHOWN as f32 + 0.5)));
        column.child(
            div()
                .id("repositories-area")
                .relative()
                .pb(u(4.))
                .child(rows)
                .vertical_scrollbar(&self.changes.repositories),
        )
    }

    fn repository_row(&self, index: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let row = div().id(("repository", index));
        let Some(repository) = self.repositories().get(index) else {
            return row;
        };
        let chosen = self
            .project
            .as_ref()
            .is_some_and(|project| project.chosen.contains(&repository.git.root));
        let selector = format!("repository.{}", repository.name);
        row.debug_selector(move || selector)
            .h(u(ROW))
            .w_full()
            .pl(u(22.))
            .pr(u(8.))
            .flex()
            .items_center()
            .gap(u(6.))
            .when(chosen, |row| row.bg(p.chosen()))
            .when(!chosen, |row| row.hover(move |style| style.bg(p.hover())))
            .cursor_pointer()
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.choose_repository(index, event.modifiers(), cx);
                this.settle(window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.aim(index, cx);
                    this.repository_menu(event.position, window, cx);
                }),
            )
            .child(drawing("repository", 14., hsla(p.muted)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(repository.name.clone()),
            )
            .child(self.branch_button(index, repository, "list", cx))
            .children(self.sync_button(index, repository, "list", cx))
    }

    fn no_repository(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let column = div()
            .p(u(14.))
            .flex()
            .flex_col()
            .items_start()
            .gap(u(10.))
            .debug_selector(|| "git.none".into());
        if let Some(unfit) = &self.git_unfit {
            let (selector, why) = match unfit {
                Unfit::Missing => (
                    "git.missing",
                    "git is not installed, or it is not on the PATH. Changes, history and branches show here once it is.".to_string(),
                ),
                Unfit::Old(version) => (
                    "git.old",
                    format!(
                        "git {version} is too old: {}.{} or newer is needed. Changes, history and branches show here once it is there.",
                        OLDEST.0, OLDEST.1
                    ),
                ),
            };
            return column
                .child(
                    div()
                        .debug_selector(move || selector.into())
                        .text_color(hsla(p.muted))
                        .child(why),
                )
                .child(
                    button("Download git", cx)
                        .on_click(|_, _, cx| cx.open_url("https://git-scm.com/downloads")),
                );
        }
        let said = |text: &'static str| div().text_color(hsla(p.muted)).child(text);
        let clone = button("Clone a repository...", cx).on_click(|_, window, cx| {
            window.dispatch_action(Box::new(Run(Cmd::Clone)), cx);
        });
        if self.project.is_none() {
            return column
                .child(said("Open a folder to see its changes and history."))
                .child(button("Open folder...", cx).on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(Run(Cmd::OpenFolder)), cx);
                }))
                .child(clone);
        }
        column
            .child(said(
                "There is no git repository in this folder, nor directly inside it.",
            ))
            .child(
                button("Make it one", cx)
                    .on_click(cx.listener(|this, _, _, cx| this.start_repository(cx))),
            )
            .child(clone)
    }

    fn start_repository(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.project.as_ref().map(|project| project.folder.clone()) else {
            return;
        };
        let place = crate::git::Git {
            dir: folder.clone(),
            root: folder,
        };
        match place.change(&["init", "--quiet"]) {
            Ok(_) => self.find_repositories(cx),
            Err(error) => self.refused(error, cx),
        }
    }

    /// Show the section after something landed in it.
    pub(super) fn show_changes(&mut self, cx: &mut Context<Self>) {
        self.section = Section::Changes;
        self.sidebar = true;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn only_the_rows_that_differ_are_replaced() {
        let rows = |heads: &[usize]| heads.iter().map(|at| Row::Head(*at)).collect::<Vec<_>>();
        let old = rows(&[1, 2, 3, 4]);
        assert_eq!(difference(&old, &old), (4..4, 0));
        assert_eq!(difference(&old, &rows(&[1, 9, 9, 3, 4])), (1..2, 2));
        assert_eq!(difference(&old, &rows(&[1, 4])), (1..3, 0));
        assert_eq!(difference(&[], &old), (0..0, 4));
        assert_eq!(difference(&old, &[]), (0..4, 0));
        assert_eq!(difference(&rows(&[1, 1]), &rows(&[1, 1, 1])), (2..2, 1));
    }

    #[test]
    fn rows_that_stay_keep_their_place_in_the_list() {
        let mut view = ChangesView::new();
        view.take(vec![Row::Head(0), Row::Message(0)]);
        assert_eq!(view.list.item_count(), 2);
        view.take(vec![Row::Head(0), Row::Head(1)]);
        assert_eq!(view.list.item_count(), 2);
        view.take(Vec::new());
        assert_eq!(view.list.item_count(), 0);
        view.toggle(Fold::Repositories);
        assert!(view.is_folded(&Fold::Repositories));
        view.toggle(Fold::Repositories);
        assert!(view.turned.is_empty());
        let tests = Fold::File("project".into(), List::Changed, "app.ts".into());
        assert!(view.is_folded(&tests));
        view.toggle(tests.clone());
        assert!(!view.is_folded(&tests));
    }
}

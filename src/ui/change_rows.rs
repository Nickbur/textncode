//! The rows of the Git section (spec 8.7): the head of a repository, its
//! message and button, its files and their folders.

use super::act::Act;
use super::changes::{Fold, List, Row};
use super::command::{Cmd, Do};
use super::commit::{How, Offers, offers, sync_hint, too_long};
use super::controls::{
    button, change_letter, drawing, file_icon, folder_icon, hint, icon_button, inactive,
    text_button,
};
use super::files_view::{SEARCH_HERE, TERMINAL_HERE};
use super::project::{Repository, under};
use super::reviewing::{Stop, view_label, viewed_mark};
use super::tabs::{BESIDE_BRANCH, Content, reveal_label};
use super::theme::{CONTROL, hsla, palette, tabular_numbers, u};
use super::{Workbench, config};
use crate::files::name_of;
use crate::git::status::{Change, Entry, Status};
use crate::git::{Operation, Step};
use gpui_kit::component::input::Textarea;
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::Path;

pub(super) const ROW: f32 = 24.;
const INDENT: f32 = 12.;

/// A folder of changed files, with the files in it.
struct Folder<'a> {
    list: List,
    path: &'a str,
    label: &'a str,
    depth: usize,
    open: bool,
}

/// Where the row of a file stands, and whether what is under it shows.
#[derive(Clone, Copy)]
struct Stand {
    depth: usize,
    open: Option<bool>,
}

/// The commits to pull and to push, each with its arrow: "2 down / 1 up".
pub(super) fn distance(behind: usize, ahead: usize, ink: Hsla) -> Option<Div> {
    let way = |count: usize, icon: &'static str| {
        let row = div().flex().items_center().child(count.to_string());
        row.debug_selector(move || format!("way.{icon}"))
            .child(drawing(icon, 11., ink))
    };
    let down = (behind > 0).then(|| way(behind, "down"));
    let up = (ahead > 0).then(|| way(ahead, "up"));
    (behind + ahead > 0).then(|| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(3.))
            .font_features(tabular_numbers())
            .children(down)
            .when(behind > 0 && ahead > 0, |row| row.child("/"))
            .children(up)
    })
}

/// What the menu of a folder offers for the files of a list in it.
fn folder_acts(list: List, path: &str, names: &[String]) -> Vec<(&'static str, Act)> {
    let all = |act: fn(Vec<String>) -> Act| act(names.to_vec());
    match list {
        List::Conflicts => vec![
            ("Keep ours", all(Act::ResolveOurs)),
            ("Take theirs", all(Act::ResolveTheirs)),
            ("Mark as resolved", all(Act::Stage)),
        ],
        List::Staged => vec![("Unstage", all(Act::Unstage))],
        List::Changed => vec![("Stage", all(Act::Stage)), ("Discard", all(Act::Discard))],
        List::Untracked => vec![
            ("Stage", all(Act::Stage)),
            ("Delete", all(Act::Discard)),
            ("Add to .gitignore", Act::Ignore(format!("{path}/"))),
        ],
    }
}

/// The files of a list that lie in a folder.
fn names_in(list: List, path: &str, status: &Status) -> Vec<String> {
    let inside = format!("{path}/");
    let entries = list.of(status).iter();
    entries
        .filter(|entry| entry.name.starts_with(&inside))
        .map(|entry| entry.name.clone())
        .collect()
}

pub(super) fn arrow(open: bool) -> &'static str {
    if open {
        "chevron-down"
    } else {
        "chevron-right"
    }
}

/// The place in front of a file or a folder, with an arrow when something
/// hangs under it.
pub(super) fn arrow_place(open: Option<bool>, selector: String, cx: &App) -> Stateful<Div> {
    let place = div().id("arrow").size(u(14.)).flex_none();
    match open {
        Some(open) => place.debug_selector(move || selector).child(drawing(
            arrow(open),
            14.,
            hsla(palette(cx).muted),
        )),
        None => place,
    }
}

impl Workbench {
    pub(super) fn change_row(
        &mut self,
        row: Row,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Between two frames a repository may have gone.
        let Some(repository) = self.repositories().get(row.repository()) else {
            return div().into_any_element();
        };
        let status = repository.status.clone().unwrap_or_default();
        match row {
            Row::Head(at) => self.head_row(at, repository, cx).into_any_element(),
            Row::Operation(at) => match status.operation {
                Some(operation) => {
                    let view = self.operation_view(at, operation, &status, cx);
                    view.into_any_element()
                }
                None => div().into_any_element(),
            },
            Row::Message(_) => message_row(repository, window, cx).into_any_element(),
            Row::Button(at) => self
                .button_row(at, repository, &status, cx)
                .into_any_element(),
            Row::Nothing(_) => div()
                .px(u(12.))
                .py(u(8.))
                .text_color(hsla(palette(cx).muted))
                .child("Nothing is changed since the last commit.")
                .into_any_element(),
            Row::List(at, list, _) => self
                .list_row(at, repository, list, &status, cx)
                .into_any_element(),
            Row::Folder {
                repository: at,
                list,
                path,
                label,
                depth,
                open,
            } => {
                let folder = Folder {
                    list,
                    path: &path,
                    label: &label,
                    depth,
                    open,
                };
                self.folder_row(at, repository, &folder, &status, cx)
                    .into_any_element()
            }
            Row::File {
                repository: at,
                list,
                name,
                depth,
                open,
            } => {
                let stand = Stand { depth, open };
                let entry = list.of(&status).iter().find(|entry| entry.name == name);
                match entry {
                    Some(entry) => self
                        .file_row(at, repository, list, entry, stand, cx)
                        .into_any_element(),
                    None => div().h(u(ROW)).into_any_element(),
                }
            }
        }
    }

    /// The branch of a repository, with a star when something is changed.
    pub(super) fn branch_button(
        &self,
        index: usize,
        repository: &Repository,
        place: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let status = repository.status.as_ref();
        let star = status.is_some_and(|status| !status.is_clean());
        let mut name = status.map(Status::head).unwrap_or_default();
        if star {
            name.push('*');
        }
        let selector = format!("branch.{place}.{}", repository.name);
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            // Only the drawing where a narrow panel has no room for the name.
            .min_w(u(20.))
            .max_w(u(110.))
            .px(u(4.))
            .h(u(20.))
            .flex()
            .overflow_hidden()
            .items_center()
            .gap(u(4.))
            .rounded(CONTROL)
            .text_size(u(11.))
            .hover(move |style| style.bg(p.hover()))
            .tooltip(hint("Switch branch"))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.aim(index, cx);
                this.run(Cmd::SwitchBranch, window, cx);
            }))
            .child(drawing("branch", 12., hsla(p.muted)))
            .child(div().min_w_0().truncate().child(name))
    }

    pub(super) fn sync_button(
        &self,
        index: usize,
        repository: &Repository,
        place: &'static str,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let status = repository.status.as_ref()?;
        if repository.refs.remotes.is_empty() {
            return None;
        }
        let icon = if status.upstream.is_some() {
            "sync"
        } else {
            "cloud"
        };
        let p = palette(cx);
        let selector = format!("sync.{place}.{}", repository.name);
        Some(
            div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector)
                .h(u(20.))
                .px(u(3.))
                .flex()
                .flex_none()
                .items_center()
                .gap(u(3.))
                .rounded(CONTROL)
                .text_size(u(11.))
                .text_color(hsla(p.muted))
                .hover(move |style| style.bg(p.hover()))
                .tooltip(hint(sync_hint(status)))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.aim(index, cx);
                    this.act(Act::Sync, window, cx);
                }))
                .child(drawing(icon, 14., hsla(p.muted)))
                .children(distance(status.behind, status.ahead, hsla(p.muted))),
        )
    }

    fn head_row(
        &self,
        index: usize,
        repository: &Repository,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let fold = Fold::Repository(repository.git.root.clone());
        let open = !self.changes.is_folded(&fold);
        let name = repository.name.clone();
        let current = self
            .project
            .as_ref()
            .is_some_and(|project| project.current == index);
        let several = self.repositories().len() > 1;
        let small = |id: String, icon: &'static str, tip: &'static str| {
            icon_button(id, icon, tip, cx).size(u(20.))
        };
        let commit = small(format!("git.commit.{name}"), "check", "Commit");
        let graph = small(format!("git.graph.{name}"), "graph", "Git Graph");
        let more = small(format!("git.more.{name}"), "more", "More");
        let selector = format!("git.head.{name}");
        div()
            .id(("git-head", index))
            .debug_selector(move || selector)
            .h(u(26.))
            .w_full()
            .pl(u(8.))
            .pr(u(6.))
            .flex()
            .items_center()
            .gap(u(3.))
            .when(several && current, |row| row.bg(p.hover()))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.aim(index, cx);
                this.fold(fold.clone(), cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.aim(index, cx);
                    this.repository_menu(event.position, window, cx);
                }),
            )
            .child(drawing(arrow(open), 14., hsla(p.muted)))
            .child(drawing("repository", 14., hsla(p.muted)))
            .child(
                div()
                    .flex_1()
                    .min_w(u(34.))
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(name),
            )
            .child(self.branch_button(index, repository, "head", cx))
            .children(self.sync_button(index, repository, "head", cx))
            .child(commit.on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.aim(index, cx);
                this.commit(How::default(), cx);
            })))
            .child(graph.on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.aim(index, cx);
                this.run(Cmd::History, window, cx);
            })))
            .child(
                more.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.aim(index, cx);
                    this.repository_menu(event.position(), window, cx);
                })),
            )
    }

    /// The commit button with the arrow of its menu, or what else comes next.
    fn button_row(
        &self,
        index: usize,
        repository: &Repository,
        status: &Status,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let offer = offers(status, !repository.refs.remotes.is_empty());
        let (label, icon, ready) = match &offer {
            Offers::Commit { ready } => ("Commit", "check", *ready),
            Offers::Sync => ("Sync changes", "sync", true),
            Offers::Publish => ("Publish branch", "cloud", true),
        };
        let is_sync = offer == Offers::Sync;
        let name = repository.name.clone();
        let ink = hsla(if ready { p.button_fg } else { p.muted });
        let selector = format!("git.button.{name}");
        let main = div()
            .id("git-button")
            .debug_selector(move || selector)
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(u(6.))
            .when(ready, |button| {
                button
                    .cursor_pointer()
                    .hover(move |style| style.bg(p.hover()))
                    .active(|style| style.opacity(0.8))
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.aim(index, cx);
                match offer {
                    Offers::Commit { .. } => this.commit(How::default(), cx),
                    Offers::Sync | Offers::Publish => this.act(Act::Sync, window, cx),
                }
            }))
            .child(drawing(icon, 14., ink))
            .child(label)
            .when(is_sync, |button| {
                button.children(distance(status.behind, status.ahead, ink))
            });
        let selector = format!("git.ways.{name}");
        let more = div()
            .id("git-ways")
            .debug_selector(move || selector)
            .w(u(26.))
            .h_full()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .border_l_1()
            .border_color(hsla(p.panel))
            .hover(move |style| style.bg(p.hover()))
            .tooltip(hint("Other ways to commit"))
            .cursor_pointer()
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.aim(index, cx);
                super::git_menu::commit_ways().show(event.position(), window, cx);
            }))
            .child(drawing("chevron-down", 14., ink));
        div().px(u(12.)).pb(u(8.)).child(
            div()
                .h(u(26.))
                .w_full()
                .flex()
                .items_center()
                .rounded(CONTROL)
                .overflow_hidden()
                .text_color(ink)
                .when(ready, |row| row.bg(hsla(p.button)))
                .when(!ready, |row| row.bg(hsla(p.button).opacity(0.35)))
                .child(main)
                .child(more),
        )
    }

    /// A merge or a rebase that waits for the user.
    fn operation_view(
        &self,
        index: usize,
        operation: Operation,
        status: &Status,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let waiting = self
            .repositories()
            .get(index)
            .and_then(|repository| self.waiting_tab(&repository.git.root));
        if let Some(tab) = waiting {
            return div()
                .debug_selector(|| "git.operation".into())
                .px(u(12.))
                .py(u(8.))
                .flex()
                .flex_col()
                .items_start()
                .gap(u(8.))
                .child("The rebase waits for what you decide in its tab.")
                .child(button("Show the tab", cx).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.show_tab(tab, window, cx);
                    },
                )));
        }
        let name = operation.name();
        let left = status.conflicts.len();
        let stands = match &status.step {
            Some(step) => format!("A {name} is at commit {} of {}", step.at, step.of),
            None => format!("A {name} is in progress"),
        };
        let text = match left {
            0 if status.step.as_ref().is_some_and(Step::is_to_edit) => {
                format!("{stands}, which can be changed now.")
            }
            0 => format!("{stands}, every conflict is resolved."),
            1 => format!("{stands}, 1 file is in conflict."),
            _ => format!("{stands}, {left} files are in conflict."),
        };
        let has_list = status.step.as_ref().is_some_and(|step| step.has_list);
        let runs = |cmd: Cmd| {
            cx.listener(
                move |this: &mut Self, _: &ClickEvent, window: &mut Window, cx| {
                    this.aim(index, cx);
                    this.run(cmd, window, cx);
                },
            )
        };
        div()
            .debug_selector(|| "git.operation".into())
            .px(u(12.))
            .py(u(8.))
            .flex()
            .flex_col()
            .gap(u(8.))
            .child(text)
            .child(
                div()
                    .flex()
                    .gap(u(8.))
                    // A merge ends with its commit, below.
                    .when(operation != Operation::Merge, |row| {
                        row.child(
                            button("Continue", cx)
                                .when(left > 0, |button| inactive(button, cx))
                                .on_click(runs(Cmd::ContinueOperation)),
                        )
                        .child(
                            button("Skip", cx)
                                .tooltip(hint("Leave this commit out"))
                                .on_click(runs(Cmd::SkipOperation)),
                        )
                    })
                    .when(has_list, |row| {
                        row.child(
                            button("List", cx)
                                .tooltip(hint("Edit the commits that are still to come"))
                                .on_click(runs(Cmd::EditRebase)),
                        )
                    })
                    .child(
                        button("Abort", cx)
                            .border_color(hsla(p.remove))
                            .text_color(hsla(p.remove))
                            .on_click(runs(Cmd::AbortOperation)),
                    ),
            )
    }

    /// The buttons of a row; they act on `names`.
    fn row_buttons(
        &self,
        index: usize,
        list: List,
        key: &str,
        names: Vec<String>,
        cx: &mut Context<Self>,
    ) -> Div {
        let act = |act: Act| {
            cx.listener(
                move |this: &mut Self, _: &ClickEvent, window: &mut Window, cx| {
                    cx.stop_propagation();
                    this.aim(index, cx);
                    this.act(act.clone(), window, cx);
                },
            )
        };
        let one = |id: &str, icon: &'static str, tip: &'static str| {
            icon_button(format!("{id}.{key}"), icon, tip, cx).size(u(20.))
        };
        let row = div().flex().flex_none();
        match list {
            List::Staged => {
                row.child(one("unstage", "minus", "Unstage").on_click(act(Act::Unstage(names))))
            }
            List::Conflicts => row
                .child(
                    text_button("Ours", cx)
                        .tooltip(hint("Keep it as it is on this branch"))
                        .on_click(act(Act::ResolveOurs(names.clone()))),
                )
                .child(
                    text_button("Theirs", cx)
                        .tooltip(hint("Take it as it is on the other side"))
                        .on_click(act(Act::ResolveTheirs(names))),
                ),
            List::Changed | List::Untracked => {
                let tip = if list == List::Untracked {
                    "Delete"
                } else {
                    "Discard"
                };
                row.child(one("discard", "undo", tip).on_click(act(Act::Discard(names.clone()))))
                    .child(one("stage", "plus", "Stage").on_click(act(Act::Stage(names))))
            }
        }
    }

    fn list_row(
        &self,
        index: usize,
        repository: &Repository,
        list: List,
        status: &Status,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let fold = Fold::List(repository.git.root.clone(), list);
        let open = !self.changes.is_folded(&fold);
        let entries = list.of(status);
        let names = entries.iter().map(|entry| entry.name.clone()).collect();
        let group = SharedString::from(format!("list.{}.{}", repository.name, list.title()));
        let selector = group.to_string();
        let buttons = (list != List::Conflicts).then(|| {
            self.row_buttons(index, list, list.title(), names, cx)
                .opacity(0.)
                .group_hover(group.clone(), |style| style.opacity(1.))
        });
        div()
            .id(group.clone())
            .debug_selector(move || selector)
            .group(group)
            .h(u(ROW))
            .w_full()
            .pl(u(18.))
            .pr(u(10.))
            .flex()
            .items_center()
            .gap(u(4.))
            .hover(move |style| style.bg(p.hover()))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.fold(fold.clone(), cx)))
            .child(drawing(arrow(open), 14., hsla(p.muted)))
            .child(div().flex_1().min_w_0().truncate().child(list.title()))
            .children(buttons)
            .child(
                div()
                    .px(u(6.))
                    .rounded_full()
                    .bg(p.hover())
                    .text_size(u(11.))
                    .font_features(tabular_numbers())
                    .text_color(hsla(p.muted))
                    .child(entries.len().to_string()),
            )
    }

    fn folder_row(
        &self,
        index: usize,
        repository: &Repository,
        folder: &Folder,
        status: &Status,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let Folder {
            list, path, open, ..
        } = *folder;
        let names = names_in(list, path, status);
        let key = format!("{}.{path}", list.title());
        let group = SharedString::from(format!("folder.{}.{key}", repository.name));
        let selector = format!("folder.{key}");
        let buttons = self
            .row_buttons(index, list, &key, names, cx)
            .opacity(0.)
            .group_hover(group.clone(), |style| style.opacity(1.));
        let fold = Fold::Folder(repository.git.root.clone(), list, path.to_string());
        div()
            .id(group.clone())
            .debug_selector(move || selector)
            .group(group)
            .h(u(ROW))
            .w_full()
            .pl(u(30. + INDENT * folder.depth as f32))
            .pr(u(10.))
            .flex()
            .items_center()
            .gap(u(4.))
            .hover(move |style| style.bg(p.hover()))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.fold(fold.clone(), cx)))
            .on_mouse_down(MouseButton::Right, {
                let path = path.to_string();
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.aim(index, cx);
                    this.changed_folder_menu(list, &path, event.position, window, cx);
                })
            })
            .child(drawing(arrow(open), 14., hsla(p.muted)))
            .child(folder_icon(&name_of(Path::new(path)), open, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(folder.label.to_string()),
            )
            .child(buttons)
    }

    fn file_row(
        &self,
        index: usize,
        repository: &Repository,
        list: List,
        entry: &Entry,
        stand: Stand,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let as_tree = config::settings(cx).changes_tree;
        let (folder, file) = entry.name.rsplit_once('/').unwrap_or(("", &entry.name));
        let name = entry.name.clone();
        let root = &repository.git.root;
        let key = format!("{}.{name}", list.title());
        let group = SharedString::from(format!("{}.{key}", repository.name));
        let shown = match self.active_tab().map(|tab| &tab.content) {
            Some(Content::Diff(diff)) => {
                diff.root == *root && diff.is_of(&name, list == List::Staged)
            }
            _ => false,
        };
        let tip = match &entry.old_name {
            Some(old) => format!("{}: {old} to {name}", entry.change.word()),
            None => format!("{}: {name}", entry.change.word()),
        };
        let path = under(root, &name);
        let open = icon_button(format!("open.{name}"), "open-file", "Open the file", cx)
            .size(u(20.))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.open(&path, false, window, cx);
            }));
        let buttons = div()
            .flex()
            .flex_none()
            .opacity(0.)
            .group_hover(group.clone(), |style| style.opacity(1.))
            .when(entry.change != Change::Deleted, |row| row.child(open))
            .child(self.row_buttons(index, list, &name, vec![name.clone()], cx));
        let is_viewed =
            list != List::Conflicts && repository.reviewed.has(list == List::Staged, &name);
        let left = if as_tree { 29. } else { 17. };
        let fold = Fold::File(root.clone(), list, name.clone());
        let arrow = arrow_place(stand.open, format!("arrow.{key}"), cx);
        let arrow = arrow.when(stand.open.is_some(), |arrow| {
            arrow.on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.fold(fold.clone(), cx);
            }))
        });
        div()
            .id(group.clone())
            .debug_selector(move || key)
            .group(group)
            .h(u(ROW))
            .w_full()
            .pl(u(left + INDENT * stand.depth as f32))
            .pr(u(10.))
            .flex()
            .items_center()
            .gap(u(5.))
            .when(shown, |row| row.bg(p.chosen()))
            .when(!shown, |row| row.hover(move |style| style.bg(p.hover())))
            .tooltip(hint(tip))
            .cursor_pointer()
            .on_click(cx.listener({
                let name = name.clone();
                move |this, event: &ClickEvent, window, cx| {
                    let preview = event.click_count() < 2;
                    this.aim(index, cx);
                    match list {
                        List::Conflicts => this.open_merge(&name, window, cx),
                        List::Staged => this.show_change(&name, true, preview, window, cx),
                        _ => this.show_change(&name, false, preview, window, cx),
                    }
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.aim(index, cx);
                    this.change_menu(list, &name, event.position, window, cx);
                }),
            )
            .child(arrow)
            .child(file_icon(file, cx))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .when(entry.change == Change::Deleted, Styled::line_through)
                    .when(is_viewed, |name| name.text_color(hsla(p.muted)))
                    .child(file.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(u(11.))
                    .text_color(hsla(p.muted))
                    .when(!as_tree, |place| place.child(folder.to_string())),
            )
            .child(buttons)
            .children(is_viewed.then(|| {
                let selector = format!("viewed.{}", entry.name);
                div()
                    .debug_selector(move || selector)
                    .flex_none()
                    .child(viewed_mark(cx))
            }))
            .child(change_letter(entry.change, cx))
    }

    /// The menu item that marks files of a list as viewed, or takes the marks
    /// away when all of them have one.
    fn view_item(&self, menu: NativeMenu, list: List, names: &[String]) -> NativeMenu {
        if list == List::Conflicts || names.is_empty() {
            return menu;
        }
        let root = self.root();
        let stops: Vec<Stop> = names
            .iter()
            .map(|name| Stop::Change {
                root: root.clone(),
                staged: list == List::Staged,
                name: name.clone(),
            })
            .collect();
        let is_viewed = stops.iter().all(|stop| self.is_viewed(stop));
        let act = Act::View(stops, !is_viewed);
        menu.menu(view_label(is_viewed), Box::new(Do(act)))
    }

    /// Everything about a folder of changed files.
    fn changed_folder_menu(
        &self,
        list: List,
        path: &str,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(status), Some(folder)) = (self.status(), self.path_in_repository(path)) else {
            return;
        };
        let act = |act: Act| Box::new(Do(act));
        let names = names_in(list, path, status);
        let mut menu = folder_acts(list, path, &names)
            .into_iter()
            .fold(NativeMenu::new(), |menu, (label, what)| {
                menu.menu(label, act(what))
            });
        menu = self.view_item(menu, list, &names).separator();
        // It is gone when all of its files were deleted.
        let is_there = folder.is_dir();
        if is_there {
            menu = menu
                .menu(SEARCH_HERE, act(Act::SearchIn(vec![folder.clone()])))
                .menu(TERMINAL_HERE, act(Act::Terminal(folder.clone())));
        }
        menu = menu.menu(
            "History of this folder",
            act(Act::FolderHistory(folder.clone())),
        );
        if is_there {
            menu = menu
                .menu("Show in the tree", act(Act::ShowInTree(folder.clone())))
                .menu(reveal_label(), act(Act::Reveal(folder)));
        }
        menu.show(at, window, cx);
    }

    fn change_menu(
        &self,
        list: List,
        name: &str,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let act = |act: Act| Box::new(Do(act));
        let name = name.to_string();
        let one = vec![name.clone()];
        let menu = NativeMenu::new();
        let mut menu = match list {
            List::Conflicts => menu
                .menu("Open merge editor", act(Act::Merge(name.clone())))
                .menu("Keep ours", act(Act::ResolveOurs(one.clone())))
                .menu("Take theirs", act(Act::ResolveTheirs(one.clone())))
                .menu("Mark as resolved", act(Act::Stage(one))),
            List::Staged => menu
                .menu("Show changes", act(Act::ShowStaged(name.clone())))
                .menu("Unstage", act(Act::Unstage(one))),
            List::Changed => menu
                .menu("Show changes", act(Act::ShowChange(name.clone())))
                .menu("Stage", act(Act::Stage(one.clone())))
                .menu("Discard", act(Act::Discard(one))),
            List::Untracked => menu
                .menu("Show changes", act(Act::ShowChange(name.clone())))
                .menu("Stage", act(Act::Stage(one.clone())))
                .menu("Delete", act(Act::Discard(one)))
                .menu("Add to .gitignore", act(Act::Ignore(name.clone()))),
        };
        menu = self.view_item(menu, list, std::slice::from_ref(&name));
        if let Some(path) = self.path_in_repository(&name) {
            menu = menu
                .separator()
                .menu("Open the file", act(Act::Open(path.clone())))
                .menu("History of this file", act(Act::FileHistory(name.clone())))
                .menu(BESIDE_BRANCH, act(Act::ChooseBranchForFile(name)))
                .menu("Show in the tree", act(Act::ShowInTree(path.clone())))
                .menu(reveal_label(), act(Act::Reveal(path)));
        }
        menu.show(at, window, cx);
    }
}

fn message_row(repository: &Repository, window: &Window, cx: &App) -> Div {
    let p = palette(cx);
    let message = &repository.form.message;
    let focused = message.read(cx).focus_handle(cx).is_focused(window);
    let long = too_long(&message.read(cx).value());
    let selector = format!("git.message.{}", repository.name);
    div()
        .px(u(12.))
        .pt(u(4.))
        .pb(u(6.))
        .child(
            div()
                .debug_selector(move || selector)
                .rounded(CONTROL)
                .border_1()
                .border_color(hsla(if focused { p.accent } else { p.line }))
                .bg(hsla(p.bg))
                .child(
                    Textarea::new(message)
                        .appearance(false)
                        .bordered(false)
                        .text_size(u(12.)),
                ),
        )
        .children(long.map(|(said, far)| {
            div()
                .debug_selector(|| "git.too-long".into())
                .pt(u(4.))
                .text_size(u(11.))
                .text_color(hsla(if far { p.remove } else { p.change }))
                .child(said)
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn a_folder_offers_what_its_files_do() {
        let entry = |name: &str| Entry {
            name: name.into(),
            old_name: None,
            change: Change::Untracked,
        };
        let status = Status {
            untracked: ["src/a.rs", "src/ui/b.rs", "src-old/c.rs"]
                .map(entry)
                .into(),
            ..Status::default()
        };
        let names = names_in(List::Untracked, "src", &status);
        assert_eq!(names, ["src/a.rs", "src/ui/b.rs"]);
        assert!(names_in(List::Changed, "src", &status).is_empty());
        let offered = |list| folder_acts(list, "src", &names);
        let labels =
            |list| -> Vec<&str> { offered(list).iter().map(|(label, _)| *label).collect() };
        assert_eq!(labels(List::Staged), ["Unstage"]);
        assert_eq!(labels(List::Changed), ["Stage", "Discard"]);
        assert_eq!(
            labels(List::Conflicts),
            ["Keep ours", "Take theirs", "Mark as resolved"]
        );
        assert!(
            offered(List::Untracked)
                == [
                    ("Stage", Act::Stage(names.clone())),
                    ("Delete", Act::Discard(names.clone())),
                    ("Add to .gitignore", Act::Ignore("src/".into())),
                ]
        );
    }
}

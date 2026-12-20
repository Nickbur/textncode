//! The tree of the project in the sidebar (spec 7.2).

use super::act::Act;
use super::command::{Cmd, Do, Run};
use super::controls::{
    button, change_colour, change_letter, drawing, file_icon, folder_icon, hint, icon_button,
};
use super::tabs::reveal_label;
use super::theme::{hsla, palette, u};
use super::{Workbench, config};
use crate::files::name_of;
use crate::files::tree::Row;
use crate::settings::TreeOrder;

use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// What every menu of a folder has: that of the tree, of a repository and of a
/// package.
pub(super) const SEARCH_HERE: &str = "Search in this folder";
pub(super) const TERMINAL_HERE: &str = "Open terminal in this folder";

#[derive(Default)]
pub(super) struct TreeView {
    scroll: UniformListScrollHandle,
    /// A row to bring into view with the next frame.
    reveal: Option<PathBuf>,
}

/// A file or a folder on its way to another one.
#[derive(Clone)]
pub(super) struct DraggedPath {
    path: PathBuf,
    name: SharedString,
}

impl Render for DraggedPath {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::controls::dragged_label(self.name.clone(), cx)
    }
}

/// How the tree is shown.
fn view_menu(cx: &App) -> NativeMenu {
    let settings = config::settings(cx);
    let act = |act: Act| Box::new(Do(act));
    let order = TreeOrder::ALL
        .into_iter()
        .fold(NativeMenu::new(), |menu, order| {
            let chosen = settings.tree_order == order;
            menu.menu_with_check(order.label(), chosen, act(Act::SortTree(order)))
        });
    NativeMenu::new()
        .submenu("Sort by", order)
        .separator()
        .menu_with_check(
            "Show ignored files",
            settings.show_ignored,
            act(Act::ShowIgnored),
        )
        .menu_with_check(
            "Show open files",
            settings.open_files,
            act(Act::ShowOpenFiles),
        )
}

impl Workbench {
    /// Open the folders above the active file and scroll to it.
    pub(super) fn follow(&mut self, path: &Path) {
        if let Some(project) = &mut self.project {
            project.tree.reveal(path);
            self.tree.reveal = Some(path.to_path_buf());
        }
    }

    /// Open a folder of the tree and bring it into view.
    pub(super) fn show_in_tree(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.section = super::Section::Files;
        self.sidebar = true;
        self.follow(path);
        if let Some(project) = &mut self.project {
            project.tree.reveal(&path.join("."));
        }
        cx.notify();
    }

    pub(super) fn toggle_ignored(&mut self, cx: &mut Context<Self>) {
        config::update(cx, |settings| {
            settings.show_ignored = !settings.show_ignored;
        });
    }

    /// Bring the tree up to settings that were changed.
    pub(super) fn tree_settings(&mut self, cx: &mut Context<Self>) {
        let settings = config::settings(cx).clone();
        let Some(project) = &mut self.project else {
            return;
        };
        let nesting = super::project::nesting(&settings);
        let tree = &mut project.tree;
        let is_same = tree.show_ignored == settings.show_ignored
            && tree.nesting == nesting
            && tree.order == settings.tree_order;
        if !is_same {
            tree.show_ignored = settings.show_ignored;
            tree.order = settings.tree_order;
            tree.nesting = nesting;
            tree.refresh();
            cx.notify();
        }
    }

    /// Something of the tree, or a file from the system, was dropped on a
    /// folder.
    fn move_into(
        &mut self,
        path: &Path,
        folder: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let there = path.parent() == Some(folder) || folder.starts_with(path);
        if !there && let Some(name) = path.file_name() {
            let act = Act::Move(path.to_path_buf(), folder.join(name));
            self.act(act, window, cx);
        }
    }

    pub(super) fn collapse_tree(&mut self, cx: &mut Context<Self>) {
        if let Some(project) = &mut self.project {
            project.tree.collapse();
            cx.notify();
        }
    }

    pub(super) fn files_sidebar(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Div {
        let column = div().size_full().flex().flex_col();
        let Some(project) = &self.project else {
            return column
                .child(self.sidebar_head("Files".into(), cx))
                .child(self.no_folder(cx));
        };
        let folder = project.folder.clone();
        let rows = Rc::new(project.tree.rows());
        if let Some(path) = self.tree.reveal.take()
            && let Some(index) = rows.iter().position(|row| row.path == path)
        {
            self.tree
                .scroll
                .scroll_to_item(index, ScrollStrategy::Center);
        }
        let head = self
            .sidebar_head(name_of(&folder).into(), cx)
            .child(
                icon_button("tree.new-file", "new-file", "New file", cx).on_click({
                    let folder = folder.clone();
                    cx.listener(move |this, _, window, cx| {
                        this.act(Act::NewFile(folder.clone()), window, cx);
                    })
                }),
            )
            .child(
                icon_button("tree.new-folder", "new-folder", "New folder", cx).on_click({
                    let folder = folder.clone();
                    cx.listener(move |this, _, window, cx| {
                        this.act(Act::NewFolder(folder.clone()), window, cx);
                    })
                }),
            )
            .child(
                icon_button("tree.collapse", "collapse", "Collapse all", cx)
                    .on_click(cx.listener(|this, _, _, cx| this.collapse_tree(cx))),
            )
            .child(
                icon_button("tree.more", "more", "More", cx).on_click(cx.listener(
                    |_, event: &ClickEvent, window, cx| {
                        view_menu(cx).show(event.position(), window, cx);
                    },
                )),
            );
        let count = rows.len();
        let list = uniform_list(
            "tree",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                rows[range]
                    .iter()
                    .map(|row| this.tree_row(row, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.tree.scroll)
        .size_full();
        let scroll = self.tree.scroll.clone();
        let open_files = self.open_files(cx);
        let area = div()
            .id("tree-area")
            .flex_1()
            .min_h_0()
            .relative()
            .py(u(4.))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.folder_menu(folder.clone(), event.position, window, cx);
                }),
            )
            .child(list)
            .vertical_scrollbar(&scroll);
        column.child(head).child(area).children(open_files)
    }

    fn no_folder(&self, cx: &App) -> Div {
        let p = palette(cx);
        div()
            .p(u(14.))
            .flex()
            .flex_col()
            .items_start()
            .gap(u(10.))
            .child(
                div()
                    .text_color(hsla(p.muted))
                    .child("No folder is open. Its files, the search and git show here."),
            )
            .child(button("Open folder...", cx).on_click(|_, window, cx| {
                window.dispatch_action(Box::new(Run(Cmd::OpenFolder)), cx);
            }))
    }

    fn tree_row(&self, row: &Row, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let path = row.path.clone();
        let mark = self.mark_of(&path);
        let active = self.active_tab().and_then(|tab| tab.path()) == Some(path.as_path());
        let colour = match mark {
            _ if row.ignored => hsla(p.muted).opacity(0.7),
            Some(mark) => change_colour(mark, cx),
            None => hsla(p.text),
        };
        let (folder, open, opens) = (row.folder, row.open, row.opens);
        let icon = if folder {
            folder_icon(&row.name, open, cx)
        } else {
            file_icon(&row.name, cx)
        };
        // What is dropped on a file goes to the folder it is in.
        let target = if folder {
            path.clone()
        } else {
            path.parent()
                .map_or_else(|| path.clone(), Path::to_path_buf)
        };
        let toggle = cx.listener({
            let path = path.clone();
            move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                if let Some(project) = &mut this.project {
                    project.tree.toggle(&path);
                }
                this.settle(window, cx);
                cx.notify();
            }
        });
        let link = row
            .link
            .as_ref()
            .map(|to| format!("Leads to {}", to.display()));
        let selector = format!("tree.{}", row.name);
        let arrow_name = format!("arrow.{}", row.name);
        div()
            .id(SharedString::from(path.to_string_lossy().into_owned()))
            .debug_selector(move || selector)
            .h(u(25.))
            .w_full()
            .pl(u(10. + 14. * row.depth as f32))
            .pr(u(12.))
            .flex()
            .items_center()
            .gap(u(4.))
            .text_color(colour)
            .when_some(link, |view, link| view.tooltip(hint(link)))
            .when(active, |view| view.bg(p.chosen()))
            .when(!active, |view| view.hover(move |style| style.bg(p.hover())))
            .cursor_pointer()
            .on_click(cx.listener({
                let path = path.clone();
                move |this, event: &ClickEvent, window, cx| {
                    if folder {
                        if let Some(project) = &mut this.project {
                            project.tree.toggle(&path);
                        }
                        this.settle(window, cx);
                        cx.notify();
                    } else {
                        this.open(&path, event.click_count() < 2, window, cx);
                    }
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if folder {
                        this.folder_menu(path.clone(), event.position, window, cx);
                    } else {
                        this.file_menu(path.clone(), event.position, window, cx);
                    }
                }),
            )
            .on_drag(
                DraggedPath {
                    path: row.path.clone(),
                    name: row.name.clone().into(),
                },
                |dragged, _, _, cx| cx.new(|_| dragged.clone()),
            )
            .drag_over::<DraggedPath>(move |style, _, _, _| style.bg(p.chosen()))
            .on_drop(cx.listener(move |this, dragged: &DraggedPath, window, cx| {
                cx.stop_propagation();
                this.move_into(&dragged.path, &target, window, cx);
            }))
            .child(
                div()
                    .id("arrow")
                    .size(u(14.))
                    .flex_none()
                    .when(opens, |place| {
                        let arrow = if open {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        };
                        place
                            .debug_selector(move || arrow_name)
                            .on_click(toggle)
                            .child(drawing(arrow, 14., hsla(p.muted)))
                    }),
            )
            .child(icon.when(row.ignored, |icon| icon.opacity(0.5)))
            .child(div().flex_1().min_w_0().truncate().child(row.name.clone()))
            .children(mark.map(|mark| {
                if folder {
                    // The folder says that something inside changed, the file
                    // says what.
                    div()
                        .size(u(5.))
                        .mr(u(3.))
                        .flex_none()
                        .rounded_full()
                        .bg(colour.opacity(0.6))
                } else {
                    change_letter(mark, cx)
                }
            }))
    }

    fn folder_menu(
        &mut self,
        folder: PathBuf,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = &self.project else {
            return;
        };
        let is_root = project.folder == folder;
        let act = |act: Act| Box::new(Do(act));
        let mut menu = NativeMenu::new()
            .menu("New file...", act(Act::NewFile(folder.clone())))
            .menu("New folder...", act(Act::NewFolder(folder.clone())))
            .separator()
            .menu(SEARCH_HERE, act(Act::SearchIn(folder.clone())))
            .menu(TERMINAL_HERE, act(Act::Terminal(folder.clone())))
            .separator()
            .menu(
                "Open in a new window",
                act(Act::OpenFolderAside(folder.clone())),
            )
            .menu(
                "Copy path",
                act(Act::Copy(folder.to_string_lossy().into_owned())),
            )
            .menu(reveal_label(), act(Act::Reveal(folder.clone())))
            .menu(
                "History of this folder",
                act(Act::FolderHistory(folder.clone())),
            )
            .separator();
        if is_root {
            menu = menu
                .submenu("View", view_menu(cx))
                .menu("Close folder", Box::new(Run(Cmd::CloseFolder)));
        } else {
            menu = menu
                .menu("Rename...", act(Act::Rename(folder.clone())))
                .menu("Delete", act(Act::Delete(folder)));
        }
        menu.show(at, window, cx);
    }

    fn file_menu(
        &mut self,
        path: PathBuf,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let act = |act: Act| Box::new(Do(act));
        let mut menu = NativeMenu::new()
            .menu("Open", act(Act::Open(path.clone())))
            .menu("Open on the other side", act(Act::OpenAside(path.clone())));
        menu = super::preview::menu_items(menu, &path).separator();
        if let Some(name) = self.name_in_repository(&path) {
            let changed = self.mark_of(&path).is_some();
            // The menu is about this file, and so is the repository.
            self.aim_at(&path, cx);
            menu = menu
                .menu_with_disabled(
                    "Changes in this file",
                    !changed,
                    act(Act::ShowChange(name.clone())),
                )
                .menu("History of this file", act(Act::FileHistory(name)))
                .separator();
        }
        let relative = self
            .project
            .as_ref()
            .map(|project| crate::files::relative(&project.folder, &path));
        menu.menu(
            "Copy path",
            act(Act::Copy(path.to_string_lossy().into_owned())),
        )
        .menu(
            "Copy relative path",
            act(Act::Copy(relative.unwrap_or_default())),
        )
        .menu(reveal_label(), act(Act::Reveal(path.clone())))
        .separator()
        .menu("Rename...", act(Act::Rename(path.clone())))
        .menu("Delete", act(Act::Delete(path)))
        .show(at, window, cx);
    }

    pub(super) fn open_aside(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if self.groups.len() == 1 && !self.groups[0].tabs.is_empty() {
            self.groups.push(super::tabs::Group::default());
        }
        // The group that is not the active one gets the file.
        self.group = (self.group + 1) % self.groups.len();
        self.open(path, false, window, cx);
    }
}

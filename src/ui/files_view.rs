//! The tree of the project in the sidebar (spec 7.2).

use super::act::Act;
use super::command::{Cmd, Do, Run};
use super::controls::{
    button, change_colour, change_letter, file_icon, folder_icon, hint, icon_button,
};
use super::motion::{FreshRows, fresh_row, key};
use super::tabs::reveal_label;
use super::theme::{hsla, palette, u};
use super::{Workbench, config};
use crate::files::choice::{Choice, topmost};
use crate::files::tree::Row;
use crate::files::{counted, counted_paths, name_of, relative};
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

pub(super) struct TreeView {
    /// The tree has the keys for cutting, copying and pasting files.
    pub(super) focus: FocusHandle,
    pub(super) scroll: UniformListScrollHandle,
    /// A row to bring into view with the next frame.
    reveal: Option<PathBuf>,
    pub(super) choice: Choice,
    /// The mouse button went down with Ctrl or Shift held, so neither a click
    /// nor a drag follows.
    choosing: bool,
    /// What `Ctrl+Z` takes back, the last at the end.
    pub(super) done: Vec<super::tree_keys::Done>,
    /// What is done now undoes something, and is not kept for undoing.
    pub(super) undoing: bool,
    /// The rows a folder that opened brought, which fade in.
    pub(super) fresh: FreshRows,
    /// The tree had the keys when a question came, and gets them back.
    pub(super) keys_before: bool,
}

impl TreeView {
    pub(super) fn new(cx: &mut App) -> TreeView {
        TreeView {
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::default(),
            reveal: None,
            choice: Choice::default(),
            choosing: false,
            done: Vec::new(),
            undoing: false,
            fresh: FreshRows::default(),
            keys_before: false,
        }
    }
}

/// A row on its way to a folder. The chosen ones go with it if it is one of
/// them.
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

/// Whether a press with these keys chooses a row instead of opening it.
fn chooses(with: Modifiers, cx: &App) -> bool {
    with.shift || with.secondary(cx)
}

/// Cut and copy a file or a folder, and paste into it. Pasting waits for files
/// on the clipboard.
fn clipboard_acts(paths: &[PathBuf], here: &Path, what: &str) -> Vec<(String, Act)> {
    vec![
        (format!("Cut{what}"), Act::CutFiles(paths.to_vec())),
        (format!("Copy{what}"), Act::CopyFiles(paths.to_vec())),
        ("Paste".into(), Act::PasteInto(here.to_path_buf())),
        (format!("Duplicate{what}"), Act::Duplicate(paths.to_vec())),
    ]
}

/// Add acts to a menu; pasting is offered only while the clipboard holds
/// files.
fn with_acts(menu: NativeMenu, acts: Vec<(String, Act)>, can_paste: bool) -> NativeMenu {
    acts.into_iter().fold(menu, |menu, (label, act)| {
        let is_off = matches!(act, Act::PasteInto(_)) && !can_paste;
        menu.menu_with_disabled(label, is_off, Box::new(Do(act)))
    })
}

fn can_paste() -> bool {
    crate::files::clipboard::held().is_some_and(|held| !held.paths.is_empty())
}

/// What the menu of several chosen files and folders offers, in groups. The
/// row of the menu is where a paste goes.
fn acts_on(chosen: &[PathBuf], here: &Path, root: &Path) -> Vec<Vec<(String, Act)>> {
    let files: Vec<PathBuf> = chosen
        .iter()
        .filter(|path| !path.is_dir())
        .cloned()
        .collect();
    // Two or three of one kind can be compared.
    let folders = chosen.len() - files.len();
    let compare = match chosen.len() {
        2 | 3 if folders == 0 || files.is_empty() => Some((
            format!("Compare {}", counted_paths(chosen)),
            Act::Compare(chosen.to_vec()),
        )),
        _ => None,
    };
    let open = (!files.is_empty()).then(|| {
        (
            format!("Open {}", counted_paths(&files)),
            Act::OpenAll(files),
        )
    });
    let lines = |name: &dyn Fn(&Path) -> String| {
        let names: Vec<String> = chosen.iter().map(|path| name(path)).collect();
        Act::Copy(names.join("\n"))
    };
    let (all, count) = (counted_paths(chosen), chosen.len());
    // What lies in a chosen folder goes with it.
    let highest = topmost(chosen);
    let what = format!(" {all}");
    vec![
        open.into_iter().chain(compare).collect(),
        vec![(format!("Search in {all}"), Act::SearchIn(highest.clone()))],
        clipboard_acts(&highest, here, &what),
        vec![
            (
                format!("Copy {}", counted(count, "path", "paths")),
                lines(&|path| path.to_string_lossy().into_owned()),
            ),
            (
                format!("Copy {}", counted(count, "relative path", "relative paths")),
                lines(&|path| relative(root, path)),
            ),
        ],
        vec![(format!("Delete {all}"), Act::Delete(highest))],
    ]
}

impl Workbench {
    /// Open the folders above the active file and scroll to it.
    pub(super) fn follow(&mut self, path: &Path) {
        self.tree.choice.came_to_front(path);
        if let Some(project) = &mut self.project {
            project.tree.reveal(path);
            self.tree.reveal = Some(path.to_path_buf());
        }
    }

    /// Bring something into view in the tree, a folder with what is in it.
    pub(super) fn show_in_tree(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.section = super::Section::Files;
        self.sidebar = true;
        self.follow(path);
        if let Some(project) = self.project.as_mut().filter(|_| path.is_dir()) {
            project.tree.show_inside(path);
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

    /// A row of the tree was dropped on a folder.
    fn move_into(
        &mut self,
        path: &Path,
        folder: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tree.choosing {
            return;
        }
        // Ctrl+Z after a drag is about the files.
        self.give_keys_to_tree(window, cx);
        let mut paths = topmost(&self.with_chosen(path));
        // Some may be there already, and a folder can't go into itself.
        paths.retain(|path| path.parent() != Some(folder) && !folder.starts_with(path));
        if !paths.is_empty() {
            self.act(Act::Move(paths, folder.to_path_buf()), window, cx);
        }
    }

    // Choosing several rows

    /// What something done to a row is about: all chosen ones from the top
    /// down if it is among them, or it alone.
    pub(super) fn with_chosen(&self, path: &Path) -> Vec<PathBuf> {
        if self.tree.choice.has(path) {
            self.chosen_paths()
        } else {
            vec![path.to_path_buf()]
        }
    }

    /// The chosen rows from the top down.
    pub(super) fn chosen_paths(&self) -> Vec<PathBuf> {
        let Some(project) = self
            .project
            .as_ref()
            .filter(|_| !self.tree.choice.is_empty())
        else {
            return Vec::new();
        };
        let rows = project.tree.rows().into_iter().map(|row| row.path);
        rows.filter(|path| self.tree.choice.has(path)).collect()
    }

    /// Whether rows are marked as chosen on the screen.
    pub(super) fn shows_choice(&self) -> bool {
        let is_shown = self.sidebar && self.section == super::Section::Files;
        is_shown && !self.tree.choice.is_empty()
    }

    /// The button goes down on a row. With Ctrl or Shift this is all that
    /// happens: a click would be lost when the hand slips by two pixels.
    fn press_row(
        &mut self,
        path: &Path,
        with: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tree.choosing = chooses(with, cx);
        if !self.tree.choosing {
            return;
        }
        self.give_keys_to_tree(window, cx);
        if !with.shift {
            self.tree.choice.add(path);
        } else if let Some(project) = &self.project {
            self.tree.choice.reach(path, &project.tree.rows());
        }
        cx.notify();
    }

    fn click_row(
        &mut self,
        path: &Path,
        is_folder: bool,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tree.choosing {
            return;
        }
        self.tree.choice.click(path, is_folder);
        if !is_folder {
            self.open(path, clicks < 2, window, cx);
            return;
        }
        // A folder is where the next paste goes.
        self.give_keys_to_tree(window, cx);
        if let Some(project) = &mut self.project {
            project.tree.toggle(path);
            self.settle(window, cx);
        }
        cx.notify();
    }

    fn end_choice(&mut self, cx: &mut Context<Self>) {
        self.tree.choice.end();
        cx.notify();
    }

    pub(super) fn open_all(
        &mut self,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_choice(cx);
        for path in paths {
            self.open(path, false, window, cx);
        }
    }

    /// The menu of a row, or of everything chosen if the row belongs to it.
    fn row_menu(
        &mut self,
        path: PathBuf,
        is_folder: bool,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = self.with_chosen(&path);
        if let Some(project) = self.project.as_ref().filter(|_| chosen.len() > 1) {
            let groups = acts_on(&chosen, &path, &project.folder).into_iter();
            let can_paste = can_paste();
            let menu = groups.fold(NativeMenu::new(), |menu, group| {
                let is_first = menu.is_empty() || group.is_empty();
                let menu = if is_first { menu } else { menu.separator() };
                with_acts(menu, group, can_paste)
            });
            menu.show(at, window, cx);
            return;
        }
        if !self.tree.choice.has(&path) {
            self.end_choice(cx);
        }
        if is_folder {
            self.folder_menu(path, at, window, cx);
        } else {
            self.file_menu(path, at, window, cx);
        }
    }

    pub(super) fn collapse_tree(&mut self, cx: &mut Context<Self>) {
        if let Some(project) = &mut self.project {
            project.tree.collapse();
            cx.notify();
        }
    }

    pub(super) fn files_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let column = div().size_full().flex().flex_col();
        let Some(project) = &self.project else {
            return column
                .child(self.sidebar_head("Files".into(), cx))
                .child(self.no_folder(cx));
        };
        let folder = project.folder.clone();
        let rows = Rc::new(project.tree.rows());
        self.tree.choice.keep(&rows);
        let keys = rows.iter().map(|row| key(&row.path));
        self.take_rows(|this| Some(&this.tree.fresh), keys, cx);
        let has_keys = self.tree_has_keys(window);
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
                    .map(|row| {
                        let view = this.tree_row(row, has_keys, cx);
                        fresh_row(view, key(&row.path), Some(&this.tree.fresh))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.tree.scroll)
        .size_full();
        let scroll = self.tree.scroll.clone();
        let open_files = self.open_files(cx);
        let area = div()
            .id("tree-area")
            .track_focus(&self.tree.focus)
            .key_context("Tree")
            .flex_1()
            .min_h_0()
            .relative()
            .py(u(4.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.tree.choice.leave();
                    this.give_keys_to_tree(window, cx);
                    cx.notify();
                }),
            )
            .on_mouse_down(MouseButton::Right, {
                let folder = folder.clone();
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.end_choice(cx);
                    this.folder_menu(folder.clone(), event.position, window, cx);
                })
            })
            .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                cx.stop_propagation();
                this.drop_files(paths.paths().to_vec(), folder.clone(), window, cx);
            }))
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

    /// A row. While the tree has the keys, the one they are about has a frame.
    fn tree_row(&self, row: &Row, has_keys: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let path = row.path.clone();
        let mark = self.mark_of(&path);
        let choice = &self.tree.choice;
        let chosen = choice.has(&path);
        // Only what is chosen is marked, so nobody takes the open file for a
        // part of it.
        let active = choice.is_empty()
            && self.active_tab().and_then(|tab| tab.path()) == Some(path.as_path());
        let marked = chosen || active;
        let is_current = has_keys && choice.current() == Some(path.as_path());
        let is_cut = super::pasting::is_cut(&path, cx);
        let dragged = if chosen && choice.len() > 1 {
            counted(choice.len(), "item", "items").into()
        } else {
            row.name.clone().into()
        };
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
        // A closed file says with a dot that something under it changed.
        let hidden = row.hidden.iter().find_map(|path| self.mark_of(path));
        let dot = |colour: Hsla| {
            div()
                .size(u(5.))
                .mr(u(3.))
                .flex_none()
                .rounded_full()
                .bg(colour.opacity(0.6))
        };
        let hidden_name = format!("hidden.{}", row.name);
        let selector = format!("tree.{}", row.name);
        let arrow_name = format!("arrow.{}", row.name);
        let arrow = super::change_rows::arrow_place(opens.then_some(open), arrow_name, cx);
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
            .relative()
            .when(is_cut, |view| view.opacity(0.5))
            .when(is_current, |view| {
                view.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border_1()
                        .border_color(hsla(p.accent).opacity(0.7)),
                )
            })
            .when(marked, |view| view.bg(p.chosen()))
            .when(!marked, |view| view.hover(move |style| style.bg(p.hover())))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener({
                    let path = path.clone();
                    move |this, event: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.press_row(&path, event.modifiers, window, cx);
                    }
                }),
            )
            .on_click(cx.listener({
                let path = path.clone();
                move |this, event: &ClickEvent, window, cx| {
                    this.click_row(&path, folder, event.click_count(), window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.row_menu(path.clone(), folder, event.position, window, cx);
                }),
            )
            .on_drag(
                DraggedPath {
                    path: row.path.clone(),
                    name: dragged,
                },
                |dragged, _, _, cx| cx.new(|_| dragged.clone()),
            )
            .drag_over::<DraggedPath>(move |style, _, _, _| style.bg(p.chosen()))
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(p.chosen()))
            .on_drop(cx.listener({
                let target = target.clone();
                move |this, paths: &ExternalPaths, window, cx| {
                    cx.stop_propagation();
                    this.drop_files(paths.paths().to_vec(), target.clone(), window, cx);
                }
            }))
            .on_drop(cx.listener(move |this, dragged: &DraggedPath, window, cx| {
                cx.stop_propagation();
                this.move_into(&dragged.path, &target, window, cx);
            }))
            .child(arrow.when(opens, |arrow| {
                arrow
                    .on_mouse_down(MouseButton::Left, |event, _, cx| {
                        // The arrow opens a folder while others are chosen.
                        if chooses(event.modifiers, cx) {
                            cx.stop_propagation();
                        }
                    })
                    .on_click(toggle)
            }))
            .child(icon.when(row.ignored, |icon| icon.opacity(0.5)))
            .child(div().flex_1().min_w_0().truncate().child(row.name.clone()))
            .children(
                hidden.map(|mark| dot(change_colour(mark, cx)).debug_selector(move || hidden_name)),
            )
            .children(mark.map(|mark| {
                if folder {
                    // The folder says that something inside changed, the file
                    // says what.
                    dot(colour)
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
        let menu = NativeMenu::new()
            .menu("New file...", act(Act::NewFile(folder.clone())))
            .menu("New folder...", act(Act::NewFolder(folder.clone())))
            .separator()
            .menu(SEARCH_HERE, act(Act::SearchIn(vec![folder.clone()])))
            .menu(TERMINAL_HERE, act(Act::Terminal(folder.clone())))
            .separator();
        let mut acts = clipboard_acts(std::slice::from_ref(&folder), &folder, "");
        // The project itself is only pasted into.
        acts.retain(|(_, act)| !is_root || matches!(act, Act::PasteInto(_)));
        let menu = with_acts(menu, acts, can_paste()).separator();
        let menu = if is_root {
            menu
        } else {
            Self::comparing_items(menu, &folder, cx).separator()
        };
        let mut menu = menu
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
                .menu("Delete", act(Act::Delete(vec![folder])));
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
                .menu("History of this file", act(Act::FileHistory(name.clone())))
                .menu(
                    super::tabs::BESIDE_BRANCH,
                    act(Act::ChooseBranchForFile(name)),
                )
                .separator();
        } else {
            menu = menu
                .menu("History of this file", act(Act::HistoryOf(path.clone())))
                .separator();
        }
        let relative = self
            .project
            .as_ref()
            .map(|project| relative(&project.folder, &path));
        let acts = clipboard_acts(std::slice::from_ref(&path), &path, "");
        let menu = with_acts(menu, acts, can_paste()).separator();
        Self::comparing_items(menu, &path, cx)
            .separator()
            .menu(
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
            .menu("Delete", act(Act::Delete(vec![path])))
            .show(at, window, cx);
    }

    /// `Choose for comparing`, and `Compare with the chosen` once something
    /// else is chosen.
    fn comparing_items(menu: NativeMenu, path: &Path, cx: &App) -> NativeMenu {
        let (choose, compare) = (
            Act::ChooseForComparing(path.to_path_buf()),
            Act::CompareWithChosen(path.to_path_buf()),
        );
        Self::choosing_items(menu, Some(path), choose, compare, cx)
    }

    pub(super) fn choosing_items(
        menu: NativeMenu,
        own: Option<&Path>,
        choose: Act,
        compare: Act,
        cx: &App,
    ) -> NativeMenu {
        let act = |act: Act| Box::new(Do(act));
        let chosen = Self::chosen_for_comparing(cx)
            .filter(|chosen| own.is_none() || chosen.path().map(PathBuf::as_path) != own);
        let label = match &chosen {
            Some(chosen) => format!("Compare with {}", chosen.name()),
            None => "Compare with the chosen".to_string(),
        };
        menu.menu("Choose for comparing", act(choose))
            .menu_with_disabled(label, chosen.is_none(), act(compare))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn the_menu_of_several_rows_is_about_all_of_them() {
        let folder = Folder::new("menu-of-several");
        for file in ["docs/map.md", "src/a.rs", "b.rs"] {
            folder.write(file, "");
        }
        let root = &folder.0;
        let (docs, b) = (root.join("docs"), root.join("b.rs"));
        let map = docs.join("map.md");
        let offered = |chosen: &[&PathBuf]| -> Vec<(String, Act)> {
            let chosen: Vec<PathBuf> = chosen.iter().copied().cloned().collect();
            acts_on(&chosen, &b, root).into_iter().flatten().collect()
        };
        let acts = offered(&[&docs, &map, &b]);
        let labels: Vec<&str> = acts.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Open 2 files",
                "Search in 3 items",
                "Cut 3 items",
                "Copy 3 items",
                "Paste",
                "Duplicate 3 items",
                "Copy 3 paths",
                "Copy 3 relative paths",
                "Delete 3 items"
            ]
        );
        assert!(acts[0].1 == Act::OpenAll(vec![map.clone(), b.clone()]));
        assert!(acts[1].1 == Act::SearchIn(vec![docs.clone(), b.clone()]));
        // The folder takes its file along.
        let highest = vec![docs.clone(), b.clone()];
        assert!(acts[2].1 == Act::CutFiles(highest.clone()));
        assert!(acts[3].1 == Act::CopyFiles(highest.clone()));
        assert!(
            acts[4].1 == Act::PasteInto(b.clone()),
            "into the row of the menu"
        );
        assert!(acts[5].1 == Act::Duplicate(highest.clone()));
        let whole = [&docs, &map, &b].map(|path| path.to_string_lossy().into_owned());
        assert!(acts[6].1 == Act::Copy(whole.join("\n")));
        assert!(acts[7].1 == Act::Copy("docs\ndocs/map.md\nb.rs".into()));
        assert!(acts[8].1 == Act::Delete(highest));
        let folders = offered(&[&docs, &root.join("src")]);
        assert_eq!(folders[0].0, "Compare 2 folders", "nothing to open");
        // Two or three of one kind are compared.
        let a = root.join("src/a.rs");
        let two = offered(&[&a, &b]);
        assert!(
            two[1]
                == (
                    "Compare 2 files".into(),
                    Act::Compare(vec![a.clone(), b.clone()])
                )
        );
        assert_eq!(offered(&[&a, &b, &map])[1].0, "Compare 3 files");
        assert_eq!(
            offered(&[&a, &docs])[1].0,
            "Search in 2 items",
            "not of one kind"
        );
        let four = offered(&[&a, &b, &map, &root.join("src")]);
        assert_eq!(four[1].0, "Search in 4 items");
    }
}

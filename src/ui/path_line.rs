//! The line above the text (spec 2.1): the path of the file in the project and
//! the symbols the caret is in. Every part lists its neighbours.

use super::Workbench;
use super::act::Act;
use super::command::{Cmd, Do, Run};
use super::controls::{drawing, file_icon};
use super::palette::{Choice, Item, Offer};
use super::text_tab::{Symbols, TextTab};
use super::theme::{hsla, palette, u};
use crate::files::{name_of, tree};
use crate::settings::TreeOrder;
use crate::text::language::Language;
use crate::text::outline::{self, Symbol};
use crate::text::painted::indent;
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::*;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// More files than this stand in a list to choose from and not in a menu.
const MOST: usize = 25;
/// Symbols around the caret that are shown.
const DEEPEST: usize = 3;

impl Workbench {
    pub(super) fn path_line(
        &self,
        path: &Path,
        symbols: Vec<Symbol>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let root = self
            .project
            .as_ref()
            .map(|project| project.folder.clone())
            .filter(|root| path.starts_with(root));
        let parts = steps(root.as_deref(), path);
        let last = parts.len() - 1;
        let mut line = div()
            .id("path-line")
            .debug_selector(|| "path-line".into())
            .h(u(24.))
            .w_full()
            .px(u(12.))
            .flex()
            .flex_none()
            .items_center()
            .overflow_hidden()
            .bg(hsla(p.bg))
            .text_color(hsla(p.muted));
        for (index, part) in parts.into_iter().enumerate() {
            let name = name_of(&part);
            if index > 0 {
                line = line.child(drawing("chevron-right", 12., hsla(p.muted)));
            }
            let icon = (index == last).then(|| file_icon(&name, cx).size(u(14.)));
            line = line.child(
                piece(format!("path.{name}"), name, cx)
                    .children(icon)
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        this.choose_neighbour(&part, event.position(), window, cx);
                    })),
            );
        }
        for symbol in symbols {
            line = line
                .child(drawing("chevron-right", 12., hsla(p.muted)))
                .child(
                    piece(format!("symbol.{}", symbol.name), symbol.name, cx).on_click(
                        |_, window, cx| {
                            window.dispatch_action(Box::new(Run(Cmd::GoToSymbol)), cx);
                        },
                    ),
                );
        }
        line
    }

    /// What stands beside a file or a folder: in a menu, or in a list when
    /// there is too much for one.
    fn choose_neighbour(
        &mut self,
        path: &Path,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = path.parent().unwrap_or(path);
        let root = self
            .project
            .as_ref()
            .map(|project| project.folder.as_path())
            .filter(|root| folder.starts_with(root))
            .unwrap_or(folder);
        let entries = tree::entries(root, folder, false, TreeOrder::Name);
        let act = |entry: &tree::Entry| {
            if entry.folder {
                Act::ShowInTree(entry.path.clone())
            } else {
                Act::Open(entry.path.clone())
            }
        };
        if entries.len() > MOST {
            let chosen = entries.iter().position(|entry| entry.path == path);
            let items = entries.iter().map(|entry| {
                let item = Item::new(name_of(&entry.path), Choice::Do(act(entry)));
                if entry.folder {
                    item.icon("folder")
                } else {
                    item.of_file()
                }
            });
            let items = items.collect();
            self.offer_items(Offer::Neighbours, items, chosen.unwrap_or(0), window, cx);
            return;
        }
        let menu = entries.iter().fold(NativeMenu::new(), |menu, entry| {
            let name = name_of(&entry.path);
            menu.menu_with_check(name, entry.path == path, Box::new(Do(act(entry))))
        });
        menu.show(at, window, cx);
    }
}

fn piece(id: String, name: String, cx: &App) -> Stateful<Div> {
    let p = palette(cx);
    let id: SharedString = id.into();
    div()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .px(u(3.))
        .flex()
        .flex_row_reverse()
        .flex_none()
        .items_center()
        .gap(u(5.))
        .cursor_pointer()
        .hover(move |style| style.text_color(hsla(p.text)))
        .child(name)
}

/// The folders from the project down to the file, and the file.
fn steps(root: Option<&Path>, path: &Path) -> Vec<PathBuf> {
    let mut steps: Vec<PathBuf> = path
        .ancestors()
        .take_while(|step| Some(*step) != root && !step.as_os_str().is_empty())
        .filter(|step| step.file_name().is_some())
        .map(Path::to_path_buf)
        .collect();
    steps.reverse();
    steps
}

/// The symbols a line is in, the outer ones first. How deep a symbol goes is
/// told by its indent.
fn around(symbols: &[(Symbol, usize)], line: usize) -> Vec<Symbol> {
    let mut found: Vec<Symbol> = Vec::new();
    let mut inside = usize::MAX;
    for (symbol, indent) in symbols.iter().rev() {
        if symbol.line <= line && *indent < inside {
            inside = *indent;
            found.push(symbol.clone());
        }
    }
    found.reverse();
    let from = found.len().saturating_sub(DEEPEST);
    found.split_off(from)
}

/// The symbols of a longer text are read beside the window, once the typing
/// pauses.
const AT_ONCE: usize = 256 * 1024;

/// The symbols of a text with their indents.
fn read_symbols(text: &str, language: &Language) -> Vec<(Symbol, usize)> {
    let lines: Vec<&str> = text.lines().collect();
    outline::of(text, language)
        .into_iter()
        .filter(Symbol::is_open)
        .map(|symbol| {
            let deep = lines.get(symbol.line).map_or(0, |line| indent(line));
            (symbol, deep)
        })
        .collect()
}

impl TextTab {
    /// The symbols the caret is in.
    pub fn symbols_here(&self, cx: &App) -> Vec<Symbol> {
        let line = self.editor.read(cx).cursor_position().line as usize;
        around(&self.symbols(cx), line)
    }

    /// The symbols of the file with their indents, worked out again when the
    /// text changed.
    pub fn symbols(&self, cx: &App) -> Symbols {
        let version = self.sheet.borrow().text_version();
        let rope = self.editor.read(cx).text();
        let mut known = self.outline.borrow_mut();
        if known.0 != version && rope.len() < AT_ONCE {
            let symbols = read_symbols(&rope.to_string(), self.language);
            *known = (version, Rc::new(symbols));
        }
        known.1.clone()
    }
}

impl Workbench {
    /// Read the symbols of the long texts that changed.
    pub(super) fn refresh_symbols(&self, cx: &mut Context<Self>) {
        for tab in self.text_tabs() {
            let version = tab.sheet.borrow().text_version();
            let rope = tab.editor.read(cx).text().clone();
            if tab.outline.borrow().0 == version || rope.len() < AT_ONCE {
                continue;
            }
            let (editor, language) = (tab.editor.clone(), tab.language);
            let reading =
                cx.background_spawn(async move { read_symbols(&rope.to_string(), language) });
            cx.spawn(async move |this, cx| {
                let symbols = reading.await;
                let _ = this.update(cx, |this, cx| {
                    let tab = this.tab_of_editor(&editor).and_then(|tab| tab.text_tab());
                    if let Some(tab) = tab {
                        tab.outline.replace((version, Rc::new(symbols)));
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn a_path_is_shown_from_the_project_down() {
        let names = |root: Option<&str>, path: &str| -> Vec<String> {
            steps(root.map(Path::new), Path::new(path))
                .iter()
                .map(|step| name_of(step))
                .collect()
        };
        assert_eq!(
            names(Some("/work/harbor"), "/work/harbor/src/a.rs"),
            ["src", "a.rs"]
        );
        assert_eq!(names(None, "/work/a.rs"), ["work", "a.rs"]);
        assert_eq!(names(None, "a.rs"), ["a.rs"]);
    }

    #[test]
    fn the_symbols_around_a_line_are_told_by_the_indent() {
        let symbol = |name: &str, line: usize, indent: usize| {
            let kind = "fn".to_string();
            (
                Symbol {
                    name: name.into(),
                    kind,
                    line,
                },
                indent,
            )
        };
        let symbols = [
            symbol("Store", 0, 0),
            symbol("open", 2, 4),
            symbol("flush", 8, 4),
            symbol("inner", 9, 8),
            symbol("main", 20, 0),
        ];
        let names = |line: usize| -> Vec<String> {
            around(&symbols, line)
                .into_iter()
                .map(|symbol| symbol.name)
                .collect()
        };
        assert_eq!(names(3), ["Store", "open"]);
        assert_eq!(names(10), ["Store", "flush", "inner"]);
        assert_eq!(names(25), ["main"]);
        assert!(around(&[], 1).is_empty());
    }

    #[test]
    fn symbols_know_how_far_they_stand_in() {
        let rust = crate::text::language::named("Rust").unwrap();
        let found = read_symbols("impl A {\n    fn b() {}\n}\n", rust);
        let told: Vec<_> = found
            .iter()
            .map(|(symbol, deep)| (symbol.name.as_str(), *deep))
            .collect();
        assert_eq!(told, [("A", 0), ("b", 4)]);
    }
}

//! Commands on the text (spec 4): lines, cursors, the clipboard. The typing
//! itself, the selections and undo are the editor component's.

use super::overlay::Overlay;
use super::tabs::Content;
use super::text_tab::Trouble;
use super::theme::{CONTROL, hsla, mono, palette, u};
use super::{Workbench, config};
use crate::text::encoding::{self, Charset, LineEnding};
use crate::text::language::{self, Language};
use crate::text::line_at;
use crate::text::lines::{self, LineCommand};
use crate::text::matcher::{self, Query};
use crate::text::tags;
use gpui_kit::component::input::{Editor, EditorState, GutterStyle, Paste, RopeExt as _, TabSize};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashMap;
use std::ops::Range;
use std::time::Duration;

/// Scroll so that the caret is seen, with the keys going to the editor.
pub(super) fn show_caret(editor: &Entity<EditorState>, window: &mut Window, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        let position = editor.cursor_position();
        let (start, end) = {
            let range = editor.selected_range();
            (range.start, range.end)
        };
        editor.unfold_at(position, cx);
        // Moving the caret is what scrolls; the selection is put back after.
        editor.set_cursor_position(position, window, cx);
        editor.set_selected_range(start..end, cx);
        editor.focus(window, cx);
    });
}

/// Scroll so that a line stands a third of the way down, where there is text
/// to read before and after it.
pub(super) fn center(editor: &Entity<EditorState>, line: usize, cx: &mut App) {
    /// What a window of the usual size shows; the editor of a tab opened a
    /// moment ago has not been laid out yet.
    const USUAL: f32 = 28.;
    let usual = config::settings(cx).line_height as f32;
    let target = {
        let editor = editor.read(cx);
        let height = editor.line_height().map_or(usual, f32::from);
        let shown = f32::from(editor.input_bounds().size.height) / height;
        let shown = if shown > 1. { shown } else { USUAL };
        let lines = editor.text().lines_len() as f32;
        let top = (line as f32 - shown / 3.).clamp(0., (lines - shown + 1.).max(0.));
        -f64::from(top.floor() * height)
    };
    scroll_to(editor, target, cx);
}

/// A jump through the text glides to its place this long (passport "Motion").
pub(super) const JUMP: Duration = Duration::from_millis(150);

/// The glide of each editor, by the number of the one that runs: a new jump
/// takes the place of the one before.
#[derive(Default)]
struct Glides(HashMap<EntityId, u64>);

impl Global for Glides {}

/// Scroll to `target`. A jump of more than a few lines glides there, fast at
/// first; under reduced motion, without smooth scrolling and before the text
/// is laid out it is there at once.
pub(super) fn scroll_to(editor: &Entity<EditorState>, target: f64, cx: &mut App) {
    const FRAME: Duration = Duration::from_millis(16);
    let smooth = config::settings(cx).smooth && !cx.reduce_motion();
    let (from, line) = {
        let editor = editor.read(cx);
        (editor.scroll_y_f64(), editor.line_height())
    };
    let near = line.is_none_or(|line| (target - from).abs() < 3. * f64::from(f32::from(line)));
    let number = {
        let glides = cx.default_global::<Glides>();
        let number = glides.0.entry(editor.entity_id()).or_default();
        *number += 1;
        *number
    };
    if !smooth || near {
        editor.update(cx, |editor, cx| editor.set_scroll_y_f64(target, cx));
        return;
    }
    // The place it stands keeps the editor from jumping to the caret first.
    editor.update(cx, |editor, cx| editor.set_scroll_y_f64(from, cx));
    let (id, editor) = (editor.entity_id(), editor.downgrade());
    let start = cx.background_executor().now();
    cx.spawn(async move |cx| {
        let mut last = from;
        loop {
            let clock = cx.background_executor();
            clock.timer(FRAME).await;
            let since = clock.now().duration_since(start);
            let part = (since.as_secs_f64() / JUMP.as_secs_f64()).min(1.);
            let at = from + (target - from) * (1. - (1. - part).powi(3));
            let goes_on = cx.update(|cx| {
                let current = cx
                    .try_global::<Glides>()
                    .and_then(|glides| glides.0.get(&id));
                if current != Some(&number) {
                    return false;
                }
                editor
                    .update(cx, |editor, cx| {
                        // Scrolled by somebody meanwhile: the glide gives way.
                        if (editor.scroll_y_f64() - last).abs() > 1. {
                            return false;
                        }
                        editor.set_scroll_y_f64(at, cx);
                        true
                    })
                    .unwrap_or(false)
            });
            last = at;
            if !goes_on || part >= 1. {
                return;
            }
        }
    })
    .detach();
}

/// After the caret moved: a caret out of sight is brought a third of the way
/// down, gliding there.
pub(super) fn reveal(editor: &Entity<EditorState>, cx: &mut App) {
    let (row, rows) = {
        let editor = editor.read(cx);
        (
            editor.cursor_position().line as usize,
            editor.visible_row_range(),
        )
    };
    if rows.is_some_and(|rows| !rows.contains(&row)) {
        center(editor, row, cx);
    }
}

/// Change the whole text from outside: the caret stays on its line and the
/// change can be undone.
pub(super) fn replace_text(
    editor: &Entity<EditorState>,
    text: &str,
    window: AnyWindowHandle,
    cx: &mut App,
) {
    let editor = editor.clone();
    let text = text.to_string();
    // The editor can be in the middle of an update of its own.
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            editor.update(cx, |editor, cx| {
                let position = editor.cursor_position();
                let scroll = editor.scroll_y_f64();
                editor.replace_all(text, window, cx);
                editor.set_cursor_position(position, window, cx);
                editor.set_scroll_y_f64(scroll, cx);
            });
        });
    });
}

/// The editor takes the clipboard as it is, and a `\r` that another program
/// put there would be written into the file. Text without one is left to the
/// editor.
pub(super) fn paste_plain(editor: &Entity<EditorState>, window: &mut Window, cx: &mut App) {
    let pasted = cx.read_from_clipboard().and_then(|item| item.text());
    let Some(pasted) = pasted.filter(|text| text.contains('\r')) else {
        return;
    };
    cx.stop_propagation();
    editor.update(cx, |editor, cx| {
        if editor.is_editable() {
            editor.replace(encoding::normal(pasted), window, cx);
        }
    });
}

/// The line of a place, from 0, and the bytes before it in that line.
pub(super) fn line_and_column(
    text: &gpui_kit::component::input::Rope,
    at: usize,
) -> (usize, usize) {
    let line = text.offset_to_point(at).row;
    (line, at - text.line_start_offset(line))
}

/// The text the editing commands work on: the open file, or the result of a
/// merge.
pub(super) struct Code {
    pub editor: Entity<EditorState>,
    language: &'static Language,
    pub width: usize,
}

impl Code {
    pub fn text(&self, cx: &App) -> String {
        self.editor.read(cx).text().to_string()
    }
}

impl Workbench {
    pub(super) fn code(&self) -> Option<Code> {
        match &self.active_tab()?.content {
            Content::Text(text) => Some(Code {
                editor: text.editor.clone(),
                language: text.language,
                width: text.width,
            }),
            Content::Merge(merge) => Some(Code {
                editor: merge.result.clone(),
                language: merge.language,
                width: merge.width,
            }),
            _ => None,
        }
    }

    /// Replace a part of the text and select `selection` in the result, as one
    /// step of undo.
    pub(super) fn edit(
        &mut self,
        range: Range<usize>,
        with: &str,
        selection: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(code) = self.code() else {
            return;
        };
        code.editor.update(cx, |editor, cx| {
            editor.set_selected_range(range, cx);
            editor.replace(with.to_string(), window, cx);
            editor.set_selected_range(selection, cx);
        });
    }

    pub(super) fn line_command(
        &mut self,
        command: LineCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(code) = self.code() else {
            return;
        };
        let text = code.text(cx);
        let selection = code.editor.read(cx).selected_range();
        if let Some(edit) = lines::run(command, &text, selection, code.language, code.width) {
            self.edit(edit.range, &edit.text, edit.selection, window, cx);
        }
    }

    /// Copy or cut. Without a selection the whole line is taken (spec 4.5).
    pub(super) fn copy(&mut self, cut: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(code) = self.code() else {
            return;
        };
        let selections = code.editor.read(cx).selections();
        let empty = selections.iter().all(|(range, _)| range.is_empty());
        if !empty || selections.len() > 1 {
            if cut {
                window.dispatch_action(Box::new(gpui_kit::component::input::Cut), cx);
            } else {
                window.dispatch_action(Box::new(gpui_kit::component::input::Copy), cx);
            }
            return;
        }
        let text = code.text(cx);
        let line = lines::touched(&text, &selections[0].0);
        cx.write_to_clipboard(ClipboardItem::new_string(format!("{}\n", &text[line])));
        if cut {
            self.line_command(LineCommand::Delete, window, cx);
        }
    }

    /// Paste with the indent of the line the caret is in.
    pub(super) fn paste_indented(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let pasted = encoding::normal(pasted);
        let Some(code) = self.code() else {
            return;
        };
        let text = code.text(cx);
        let range = code.editor.read(cx).selected_range();
        let (_, start) = line_at(&text, range.start);
        let indent = lines::indent_of(&text[start..range.start]);
        let moved = lines::indented_like(&pasted, indent);
        let end = range.start + moved.len();
        self.edit(range, &moved, end..end, window, cx);
    }

    pub(super) fn select_line(&mut self, cx: &mut Context<Self>) {
        let Some(code) = self.code() else {
            return;
        };
        let text = code.text(cx);
        code.editor.update(cx, |editor, cx| {
            let lines = lines::touched(&text, &editor.selected_range());
            let end = (lines.end + 1).min(text.len());
            editor.set_selected_range(lines.start..end, cx);
        });
    }

    /// Select the lines around the caret up to the next empty ones.
    pub(super) fn select_block(&mut self, cx: &mut Context<Self>) {
        let Some(code) = self.code() else {
            return;
        };
        let text = code.text(cx);
        let caret = code.editor.read(cx).cursor();
        let range = block_around(&text, caret);
        code.editor
            .update(cx, |editor, cx| editor.set_selected_range(range, cx));
    }

    pub(super) fn go_to_bracket(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(code) = self.code() else {
            return;
        };
        let text = code.text(cx);
        let editor = code.editor.clone();
        let caret = editor.read(cx).cursor();
        if let Some(at) = matching_bracket(&text, caret) {
            editor.update(cx, |editor, cx| editor.set_selected_range(at..at, cx));
            show_caret(&editor, window, cx);
        }
    }

    /// Select the word under the caret, then each next place it stands in
    /// (spec 4.2). `skip` lets the last one go.
    pub(super) fn add_next(&mut self, skip: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(code) = self.code() else {
            return;
        };
        let text = code.text(cx);
        let editor = code.editor.clone();
        let mut selections = editor.read(cx).selections();
        let Some((last, _)) = selections.last().cloned() else {
            return;
        };
        if last.is_empty() {
            if let Some(word) = word_at(&text, last.start) {
                editor.update(cx, |editor, cx| editor.set_selected_range(word, cx));
            }
            return;
        }
        let found = same_text(&text, &last);
        let start = matcher::next_from(&found, last.end).unwrap_or_default();
        let next = (0..found.len())
            .map(|step| found[(start + step) % found.len()].clone())
            .find(|hit| !selections.iter().any(|(range, _)| range == hit));
        let Some(next) = next else {
            return;
        };
        if skip {
            selections.pop();
        }
        selections.push((next, false));
        editor.update(cx, |editor, cx| set_all(editor, &selections, cx));
        show_last(&editor, window, cx);
    }

    pub(super) fn add_all(&mut self, cx: &mut Context<Self>) {
        let Some(code) = self.code() else {
            return;
        };
        let text = code.text(cx);
        let editor = code.editor.clone();
        let range = editor.read(cx).selected_range();
        let Some(word) = Some(range.clone())
            .filter(|range| !range.is_empty())
            .or_else(|| word_at(&text, range.start))
        else {
            return;
        };
        let all: Vec<_> = same_text(&text, &word)
            .into_iter()
            .map(|hit| (hit, false))
            .collect();
        editor.update(cx, |editor, cx| set_all(editor, &all, cx));
    }

    /// A cursor at the end of every selected line.
    pub(super) fn split_selection(&mut self, cx: &mut Context<Self>) {
        let Some(code) = self.code() else {
            return;
        };
        let text = code.text(cx);
        code.editor.update(cx, |editor, cx| {
            let range = lines::touched(&text, &editor.selected_range());
            let mut at = range.start;
            let ends: Vec<_> = text[range]
                .split('\n')
                .map(|line| {
                    let end = at + line.len();
                    at = end + 1;
                    (end..end, false)
                })
                .collect();
            set_all(editor, &ends, cx);
        });
    }

    /// Escape in the text: of several cursors the first one stays.
    pub(super) fn one_cursor(&mut self, cx: &mut Context<Self>) {
        let Some(code) = self.code() else {
            return;
        };
        code.editor.update(cx, |editor, cx| {
            let all = editor.selections();
            let caret = if all.len() > 1 {
                all[0].0.clone()
            } else {
                let caret = editor.cursor();
                caret..caret
            };
            editor.set_selected_range(caret, cx);
        });
    }

    // How the file is written

    pub(super) fn set_ending(&mut self, ending: LineEnding, cx: &mut Context<Self>) {
        if let Some(text) = self.text_mut() {
            text.format.ending = ending;
            text.format.mixed = false;
            text.look_dirty(cx);
        } else if let Some(huge) = self.huge_mut() {
            huge.format.ending = ending;
            huge.format.mixed = false;
            huge.look_dirty(cx);
        }
        cx.notify();
    }

    pub(super) fn set_language(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(language) = language::named(name) else {
            return;
        };
        if let Some(huge) = self.huge_mut() {
            huge.language = language;
            huge.editor
                .update(cx, |editor, _| editor.language = language);
            cx.notify();
        } else if let Some(text) = self.text_mut() {
            text.language = language;
            let full = text.tier.missing().is_none();
            let id = if full { language.id } else { "text" };
            super::paint::set_language(&text.editor, language, id, &text.sheet, cx);
            cx.notify();
        }
    }

    /// Every attribute of the tag at the caret on a line of its own.
    pub(super) fn split_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(code) = self.code() else {
            return;
        };
        let text = code.text(cx);
        let caret = code.editor.read(cx).cursor();
        let unit = match self.text() {
            Some(text) if !text.spaces => "\t".to_string(),
            _ => " ".repeat(code.width),
        };
        match tags::split_attributes(&text, caret, &unit) {
            Some((range, split)) => {
                let end = range.start + split.len();
                self.edit(range, &split, end..end, window, cx);
            }
            None => self.notify("There is no tag with attributes at the caret", None, cx),
        }
    }

    pub(super) fn set_indent(&mut self, spaces: bool, width: usize, cx: &mut Context<Self>) {
        if let Some(huge) = self.huge_mut() {
            huge.editor.update(cx, |editor, cx| {
                (editor.habits.spaces, editor.habits.width) = (spaces, width);
                cx.notify();
            });
            cx.notify();
        } else if let Some(text) = self.text_mut() {
            (text.spaces, text.width) = (spaces, width);
            let size = TabSize {
                tab_size: width,
                hard_tabs: !spaces,
            };
            text.editor
                .update(cx, |editor, cx| editor.set_tab_size(size, cx));
            cx.notify();
        }
    }

    // Drawing

    pub(super) fn text_view(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let find = self.find_view(id, window, cx);
        let Some(tab) = self.tab(id).and_then(|tab| tab.text_tab()) else {
            return div();
        };
        let minimap = config::settings(cx).minimap;
        let marks = self.script_marks(tab, cx);
        let margin = marks.as_ref().map_or(0., |_| super::scripts::MARGIN);
        let editor = self.code_editor(tab, cx);
        let pasted_into = tab.editor.clone();
        let notes = self.note_marks(id, 0, margin, cx);
        let (wide, notes) = notes.unzip();
        let margin = margin + wide.unwrap_or_default();
        let offers = self.offers_words(id);
        let words = self.word_menu_view(id, window, cx);
        let Some(tab) = self.tab(id).and_then(|tab| tab.text_tab()) else {
            return div();
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children(
                tab.path
                    .as_deref()
                    .map(|path| self.path_line(path, tab.symbols_here(cx), cx)),
            )
            .children(self.waiting_view(id, tab, cx))
            .children(self.trouble_view(id, 0, tab.trouble.as_ref(), tab.format.charset, cx))
            .children(find)
            .child(
                div()
                    .when(super::preview::is_shown(tab.language), |code| {
                        code.key_context("Markdown")
                    })
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(tab.show_blame, |row| row.child(self.blame_view(tab, cx)))
                    .child(
                        div()
                            .key_context(if offers { "Code Words" } else { "Code" })
                            .debug_selector(|| "editor".into())
                            .capture_action(move |_: &Paste, window, cx| {
                                paste_plain(&pasted_into, window, cx);
                            })
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .relative()
                            .when(margin > 0., |code| code.pl(u(margin)))
                            .child(editor)
                            .children(marks)
                            .children(notes)
                            .child(Overlay {
                                editor: tab.editor.clone(),
                                layer: tab.layer.clone(),
                                sheet: tab.sheet.clone(),
                                width: tab.width,
                                author: self.line_author(tab, cx),
                            })
                            .children(self.author_place(tab, cx))
                            .children(words),
                    )
                    .when(minimap, |row| row.child(self.minimap_view(tab, cx))),
            )
    }

    /// The editor of a text as every view of one draws it: the tab, and the
    /// sides of a comparison.
    pub(super) fn code_editor(
        &self,
        tab: &super::text_tab::TextTab,
        cx: &mut Context<Self>,
    ) -> Editor {
        let settings = config::settings(cx);
        let size = settings.font_size as f32;
        let p = palette(cx);
        let view = cx.weak_entity();
        Editor::new(&tab.editor)
            .appearance(false)
            .bordered(false)
            .size_full()
            .font_family(mono(cx))
            .text_size(px(size))
            .line_height(px(settings.line_height as f32))
            .gutter_style(
                GutterStyle::default()
                    .with_gap(px(12.))
                    .with_line_number_color(hsla(p.gutter))
                    .with_active_line_number_color(hsla(p.text))
                    .with_line_number_font_size(px((size - 1.).max(8.))),
            )
            .context_menu(move |menu, _, cx| {
                view.update(cx, |this, cx| this.editor_menu(menu, cx))
                    .unwrap_or_else(|_| NativeMenu::new())
            })
    }

    pub(super) fn editor_menu(&self, menu: NativeMenu, cx: &Context<Self>) -> NativeMenu {
        use super::act::Act;
        use super::command::{Cmd, Do, Run};
        let run = |cmd: Cmd| Box::new(Run(cmd));
        let mut menu = menu
            .menu("Cut", run(Cmd::Cut))
            .menu("Copy", run(Cmd::Copy))
            .menu("Paste", run(Cmd::Paste))
            .separator()
            .menu("Select every occurrence", run(Cmd::AddAll))
            .menu("Toggle comment", run(Cmd::Line(LineCommand::Comment)))
            .menu("Add a note...", run(Cmd::AddNote))
            .separator()
            .menu("Go to definition", run(Cmd::GoToDefinition))
            .menu("Find uses", run(Cmd::FindUses))
            .menu("Find in project", run(Cmd::FindInProject))
            .separator()
            .menu("Compare with the clipboard", run(Cmd::CompareClipboard));
        let path = self.active_tab().and_then(|tab| tab.path());
        let name = path.and_then(|path| self.name_in_repository(path));
        if self.huge().is_some() && name.is_some() {
            return menu
                .separator()
                .menu("Changes in this file", run(Cmd::DiffFile))
                .menu("History of this file", run(Cmd::FileHistory));
        }
        let Some(tab) = self.text() else {
            return menu;
        };
        if let Some(name) = name {
            menu = menu
                .separator()
                .menu("Changes in this file", run(Cmd::DiffFile))
                .menu("History of this line", run(Cmd::LineHistory))
                .menu("History of this file", run(Cmd::FileHistory))
                .menu_with_check("Blame", tab.show_blame, run(Cmd::Blame));
            let line = tab.editor.read(cx).cursor_position().line as usize;
            let source = tab.blame.as_ref().and_then(|blame| blame.get(line));
            if let Some(source) = source.filter(|source| !source.is_uncommitted()) {
                menu = menu.menu(
                    "Copy the commit of this line",
                    Box::new(Do(Act::Copy(source.hash.clone()))),
                );
            }
            if self
                .status()
                .is_some_and(|status| status.conflicts.iter().any(|entry| entry.name == name))
            {
                menu = menu.menu("Open merge editor", Box::new(Do(Act::Merge(name))));
            }
        }
        menu
    }

    /// The line above the text when something is wrong with the file. With two
    /// texts in the tab it says which of them it is about.
    pub(super) fn trouble_view(
        &self,
        id: u64,
        side: usize,
        trouble: Option<&Trouble>,
        charset: Charset,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let p = palette(cx);
        let trouble = trouble?;
        let charset = charset.name();
        let texts = self.tab(id)?.texts();
        let named = texts
            .get(side)
            .filter(|_| texts.len() > 1)
            .map(|text| div().flex_none().child(text.name.clone()));
        let said = match trouble {
            Trouble::ChangedOnDisk => {
                "Another program changed this file, and it has unsaved changes here".to_string()
            }
            Trouble::Deleted => "This file was deleted or moved on the disk".to_string(),
            Trouble::Lossy => format!("Some bytes mean nothing in {charset}; saving replaces them"),
            Trouble::ReadOnly => "This file is read-only".to_string(),
            Trouble::Unencodable(c) => {
                format!("{charset} has no \"{c}\", so the file was not saved")
            }
            Trouble::SaveFailed(why) => format!("Couldn't save: {why}"),
            Trouble::ReadFailed(why) => format!("Couldn't read the file to its end: {why}"),
            Trouble::Overwritten => "Another program wrote over this file. What you typed is still here, the rest of the old text is gone".to_string(),
            Trouble::TooLarge => "Another program made this file too large to edit it beside another one. Here is what it was before".to_string(),
        };
        let row = div()
            .min_h(u(34.))
            .px(u(12.))
            .py(u(4.))
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(u(6.))
            .bg(hsla(p.panel))
            .border_b_1()
            .border_color(hsla(p.line))
            .debug_selector(move || {
                if side == 0 {
                    "trouble".into()
                } else {
                    format!("trouble.{side}")
                }
            })
            .children(named)
            .child(
                div()
                    .flex_1()
                    .min_w(u(160.))
                    .when(texts.len() > 1, |said| said.text_color(hsla(p.muted)))
                    .child(said),
            );
        // Both sides of a comparison can have the same buttons.
        let mut buttons = div().id(("fixes", side)).flex().flex_none().gap(u(6.));
        for (label, fix) in fixes(trouble) {
            buttons = buttons.child(
                super::controls::button(*label, cx)
                    .h(u(24.))
                    .rounded(CONTROL)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.turn_to_side(id, side);
                        this.fix(id, *fix, window, cx);
                    })),
            );
        }
        Some(row.child(buttons))
    }
}

/// What can be done about a trouble.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Fix {
    Keep,
    Reload,
    Compare,
    SaveAs,
    SaveAgain,
    SaveAsUtf8,
    MakeWritable,
    Close,
    Encoding,
    /// What was typed goes to a new tab.
    Typed,
}

fn fixes(trouble: &Trouble) -> &'static [(&'static str, Fix)] {
    match trouble {
        Trouble::ChangedOnDisk => &[
            ("Compare", Fix::Compare),
            ("Take the file", Fix::Reload),
            ("Keep mine", Fix::Keep),
        ],
        Trouble::Deleted => &[("Save as...", Fix::SaveAs), ("Close", Fix::Close)],
        Trouble::Lossy => &[
            ("Choose an encoding...", Fix::Encoding),
            ("Dismiss", Fix::Keep),
        ],
        Trouble::ReadOnly => &[
            ("Make writable", Fix::MakeWritable),
            ("Save as...", Fix::SaveAs),
        ],
        Trouble::Unencodable(_) => &[("Save as UTF-8", Fix::SaveAsUtf8), ("Dismiss", Fix::Keep)],
        Trouble::SaveFailed(_) => &[("Try again", Fix::SaveAgain), ("Save as...", Fix::SaveAs)],
        Trouble::ReadFailed(_) => &[("Try again", Fix::Reload), ("Close", Fix::Close)],
        Trouble::Overwritten => &[
            ("Open what I typed", Fix::Typed),
            ("Take the file", Fix::Reload),
        ],
        Trouble::TooLarge => &[("Save as...", Fix::SaveAs), ("Close", Fix::Close)],
    }
}

fn set_all(
    editor: &mut EditorState,
    selections: &[(Range<usize>, bool)],
    cx: &mut Context<EditorState>,
) {
    let Some(((first, _), rest)) = selections.split_first() else {
        return;
    };
    editor.set_selected_range(first.clone(), cx);
    for (range, _) in rest {
        editor.add_selection(range.clone(), cx);
    }
}

/// Scroll to the selection added last, with all of them kept.
fn show_last(editor: &Entity<EditorState>, _: &mut Window, cx: &mut App) {
    let target = editor.update(cx, |editor, _| {
        let (last, _) = editor.selections().last().cloned()?;
        let (Some(rows), Some(height)) = (editor.visible_row_range(), editor.line_height()) else {
            return None;
        };
        let row = editor.text().offset_to_point(last.start).row;
        if !rows.contains(&row) {
            let middle = row.saturating_sub((rows.end - rows.start) / 2);
            Some(-(middle as f64) * f64::from(f32::from(height)))
        } else {
            None
        }
    });
    if let Some(target) = target {
        scroll_to(editor, target, cx);
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn word_at(text: &str, caret: usize) -> Option<Range<usize>> {
    let start = text[..caret].rfind(|c| !is_word(c)).map_or(0, |at| {
        at + text[at..].chars().next().map_or(1, char::len_utf8)
    });
    let end = text[caret..]
        .find(|c| !is_word(c))
        .map_or(text.len(), |at| caret + at);
    (start < end).then_some(start..end)
}

/// Every place the selected text stands in; a whole word is looked for as a
/// word.
fn same_text(text: &str, selected: &Range<usize>) -> Vec<Range<usize>> {
    let query = Query {
        text: text[selected.clone()].to_string(),
        case: true,
        word: word_at(text, selected.start).as_ref() == Some(selected),
        regex: false,
    };
    query
        .compile()
        .map(|compiled| matcher::find_all(&compiled, text, 0..text.len(), 10_000))
        .unwrap_or_default()
}

pub(super) fn block_around(text: &str, caret: usize) -> Range<usize> {
    let mut start = 0;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let end = at + line.len();
        if line.trim().is_empty() {
            if at > caret {
                return start..at;
            }
            start = end;
        }
        at = end;
    }
    start.min(text.len())..text.len()
}

const BRACKETS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];

/// The partner of the bracket after the caret, or before it.
pub(super) fn matching_bracket(text: &str, caret: usize) -> Option<usize> {
    let at_caret = text[caret..].chars().next().map(|c| (caret, c));
    let before = text[..caret]
        .chars()
        .next_back()
        .map(|c| (caret - c.len_utf8(), c));
    [at_caret, before]
        .into_iter()
        .flatten()
        .find_map(|(at, c)| {
            BRACKETS.iter().find_map(|(open, close)| {
                if c == *open {
                    partner(text[at..].char_indices(), *open, *close).map(|found| at + found)
                } else if c == *close {
                    partner(text[..=at].char_indices().rev(), *close, *open)
                } else {
                    None
                }
            })
        })
}

fn partner(letters: impl Iterator<Item = (usize, char)>, deeper: char, out: char) -> Option<usize> {
    let mut depth = 0usize;
    for (at, c) in letters {
        if c == deeper {
            depth += 1;
        } else if c == out {
            depth -= 1;
            if depth == 0 {
                return Some(at);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn words_are_found_in_any_alphabet() {
        let text = "let журнал = 1;";
        assert_eq!(word_at(text, 6), Some(4..16));
        assert_eq!(word_at(text, 3), Some(0..3));
        assert_eq!(word_at("a  b", 2), None);
        assert_eq!(same_text("port ports port", &(0..4)), [0..4, 11..15]);
        assert_eq!(same_text("port ports port", &(0..3)).len(), 3);
    }

    #[test]
    fn a_bracket_finds_its_partner() {
        let text = "f(a[0], (b))";
        assert_eq!(matching_bracket(text, 1), Some(11));
        assert_eq!(matching_bracket(text, 12), Some(1));
        assert_eq!(matching_bracket(text, 3), Some(5));
        assert_eq!(matching_bracket("(", 0), None);
        assert_eq!(matching_bracket("a", 0), None);
    }

    #[test]
    fn a_block_ends_at_empty_lines() {
        let text = "a\nb\n\nc\nd\n\ne";
        assert_eq!(&text[block_around(text, 0)], "a\nb\n");
        assert_eq!(&text[block_around(text, 6)], "c\nd\n");
        assert_eq!(&text[block_around(text, 11)], "e");
    }

    #[test]
    fn every_trouble_has_a_way_out() {
        for trouble in [
            Trouble::ChangedOnDisk,
            Trouble::Deleted,
            Trouble::Lossy,
            Trouble::ReadOnly,
            Trouble::Unencodable('x'),
            Trouble::SaveFailed(String::new()),
            Trouble::TooLarge,
        ] {
            assert!(fixes(&trouble).len() >= 2, "{trouble:?}");
        }
    }
}

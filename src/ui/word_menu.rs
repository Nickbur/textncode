//! Words of the open files offered below the caret while one types (spec 6.4).
//! Tab takes the chosen one; Enter is always a new line, so nothing gets into a
//! text that was not asked for.

use super::controls::{key_caps, lit, match_style, steady_scrollbar};
use super::motion::{From, appear};
use super::theme::{POPOVER, hsla, mono, palette, u};
use super::{Workbench, config};
use crate::text::language::Language;
use crate::text::syntax::Role;
use crate::text::words::{self, Words};
use gpui_kit::component::input::{EditorState, RopeExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::ops::Range;
use std::rc::Rc;

/// Fewer letters fit too many words.
const LEAST: usize = 3;
/// Nobody goes through more of them.
const MOST: usize = 200;
const ROW: f32 = 24.;
/// Rows on the screen at once. Half a row more says that the list goes on.
const SHOWN: usize = 8;
const WIDTH: f32 = 300.;
/// The words of longer texts are not collected.
const LARGE: usize = 4 * 1024 * 1024;

/// Texts of sentences: a list below every word would only be in the way there.
const PROSE: [&str; 7] = [
    "Plain text",
    "Markdown",
    "Log",
    "Diff",
    "Git message",
    "Git rebase list",
    "Ignore list",
];

pub(crate) struct WordMenu {
    tab: u64,
    editor: Entity<EditorState>,
    /// The letters that are typed so far.
    typed: Range<usize>,
    pub words: Vec<String>,
    pub chosen: usize,
    scroll: UniformListScrollHandle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WordStep {
    Up,
    Down,
    Take,
    Close,
}

fn is_prose(language: &Language) -> bool {
    PROSE.contains(&language.name)
}

impl Workbench {
    /// The text of an editor has changed: go on with the menu, open it, or
    /// close it.
    pub(super) fn words_typed(&mut self, editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        let length = editor.read(cx).text().len();
        let before = self.typed_into.replace((editor.entity_id(), length));
        // One letter more; a paste or an undo is no typing.
        let is_letter = before.is_some_and(|(id, before)| {
            id == editor.entity_id() && (1..=4).contains(&length.saturating_sub(before))
        });
        self.word_menu = None;
        if is_letter && config::settings(cx).offer_words {
            self.offer_words(editor, false, cx);
        }
    }

    /// Offer the words that begin with what stands before the caret. `asked`
    /// is by the key, which works after the first letter and in any text.
    pub(super) fn offer_words(
        &mut self,
        editor: &Entity<EditorState>,
        asked: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self
            .tabs()
            .find(|tab| tab.texts().iter().any(|text| text.editor == *editor))
        else {
            return;
        };
        let Some(own) = tab.texts().iter().find(|text| text.editor == *editor) else {
            return;
        };
        let state = editor.read(cx);
        let selections = state.selections();
        if selections.len() != 1 || !selections[0].0.is_empty() || own.read_only {
            return;
        }
        let caret = state.cursor();
        let row = state.text().offset_to_point(caret).row;
        let start = state.text().line_start_offset(row);
        let line = state.text().slice_line(row).to_string();
        let Some(typed) = words::typed(&line, caret - start) else {
            return;
        };
        let letters = line[typed.clone()].to_string();
        if !asked {
            let role = own.role_at(row, typed.start);
            let is_quiet = matches!(role, Some(Role::Comment | Role::Quoted));
            if letters.chars().count() < LEAST || is_prose(own.language) || is_quiet {
                return;
            }
        }
        let own_words = own.vocabulary.borrow().1.clone();
        let others = self
            .text_tabs()
            .filter(|text| text.editor != *editor)
            .map(|text| text.vocabulary.borrow().1.clone());
        let lists: Vec<Rc<Words>> = std::iter::once(own_words).chain(others).collect();
        let words = words::offered(&letters, lists.iter().map(|words| &**words), MOST);
        if words.is_empty() {
            if asked {
                self.notify(format!("No other word begins with {letters}"), None, cx);
            }
            return;
        }
        self.word_menu = Some(WordMenu {
            tab: tab.id,
            editor: editor.clone(),
            typed: start + typed.start..caret,
            words,
            chosen: 0,
            scroll: UniformListScrollHandle::new(),
        });
        cx.notify();
    }

    /// The caret went away from the word, or the keys from the text.
    pub(super) fn leave_words(&mut self, editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        let is_left = self.word_menu.as_ref().is_some_and(|menu| {
            let state = editor.read(cx);
            menu.editor == *editor && state.cursor() != menu.typed.end
        });
        if is_left {
            self.word_menu = None;
            cx.notify();
        }
    }

    pub(super) fn step_in_words(
        &mut self,
        step: WordStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = &mut self.word_menu else {
            return;
        };
        let count = menu.words.len();
        match step {
            WordStep::Up => menu.chosen = (menu.chosen + count - 1) % count,
            WordStep::Down => menu.chosen = (menu.chosen + 1) % count,
            WordStep::Take => {
                let chosen = menu.chosen;
                self.take_word(chosen, window, cx);
                return;
            }
            WordStep::Close => self.word_menu = None,
        }
        if let Some(menu) = &self.word_menu {
            menu.scroll
                .scroll_to_item(menu.chosen, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn take_word(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.word_menu.take() else {
            return;
        };
        let Some(word) = menu.words.get(index).cloned() else {
            return;
        };
        let length = menu.editor.read(cx).text().len() - menu.typed.len() + word.len();
        // The word is whole: nothing more is offered for it.
        self.typed_into = Some((menu.editor.entity_id(), length));
        menu.editor.update(cx, |editor, cx| {
            editor.set_selected_range(menu.typed, cx);
            editor.replace(word, window, cx);
            editor.focus(window, cx);
        });
        cx.notify();
    }

    /// Collect the words of the texts that changed, beside the window.
    pub(super) fn refresh_words(&self, cx: &mut Context<Self>) {
        for text in self.text_tabs() {
            let version = text.sheet.borrow().text_version();
            let rope = text.editor.read(cx).text().clone();
            if text.vocabulary.borrow().0 == Some(version) || rope.len() > LARGE {
                continue;
            }
            let editor = text.editor.clone();
            let reading = cx.background_spawn(async move { Words::of(&rope.to_string()) });
            cx.spawn(async move |this, cx| {
                let words = reading.await;
                let _ = this.update(cx, |this, _| {
                    let tab = this.tab_of_editor(&editor).and_then(|tab| tab.text_tab());
                    if let Some(text) = tab {
                        text.vocabulary.replace((Some(version), Rc::new(words)));
                    }
                });
            })
            .detach();
        }
    }

    pub(super) fn offers_words(&self, tab: u64) -> bool {
        self.word_menu.as_ref().is_some_and(|menu| menu.tab == tab)
    }

    /// The list below the word, or above it where there is no room.
    pub(super) fn word_menu_view(
        &self,
        tab: u64,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Deferred> {
        let menu = self.word_menu.as_ref().filter(|menu| menu.tab == tab)?;
        let start = menu.typed.start;
        let place = menu.editor.read(cx).range_to_bounds(&(start..start))?;
        let p = palette(cx);
        let count = menu.words.len();
        let rows = if count > SHOWN {
            SHOWN as f32 + 0.5
        } else {
            count as f32
        };
        let scale = window.rem_size() / px(16.);
        let height = px((rows * ROW + 10.) * scale);
        let is_below = place.bottom() + height < window.viewport_size().height;
        let list = uniform_list(
            "words",
            count,
            cx.processor(|this, range: Range<usize>, _, cx| {
                range.filter_map(|index| this.word_row(index, cx)).collect()
            }),
        )
        .track_scroll(&menu.scroll)
        .h(u(rows * ROW));
        let panel = div()
            .debug_selector(|| "words".into())
            .occlude()
            .w(u(WIDTH))
            .py(u(4.))
            .rounded(POPOVER)
            .border_1()
            .border_color(hsla(p.input))
            .bg(hsla(p.panel))
            .shadow_lg()
            .child(
                div()
                    .id("words-list")
                    .relative()
                    .child(list)
                    .when(count > SHOWN, |view| {
                        view.child(steady_scrollbar("words-bar", &menu.scroll))
                    }),
            );
        let (corner, at, from) = if is_below {
            (
                Anchor::TopLeft,
                point(place.left(), place.bottom()),
                From::Above,
            )
        } else {
            (
                Anchor::BottomLeft,
                point(place.left(), place.top()),
                From::Below,
            )
        };
        Some(
            deferred(
                anchored()
                    .anchor(corner)
                    .position(at)
                    .snap_to_window()
                    .child(appear(panel, "words-appear", from)),
            )
            .with_priority(1),
        )
    }

    fn word_row(&self, index: usize, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let menu = self.word_menu.as_ref()?;
        let word = menu.words.get(index)?;
        let p = palette(cx);
        let is_chosen = index == menu.chosen;
        let selector = format!("word.{word}");
        let letters = menu.typed.len().min(word.len());
        let fits = 0..word.floor_char_boundary(letters);
        Some(
            div()
                .id(("word", index))
                .debug_selector(move || selector)
                .h(u(ROW))
                .w(u(WIDTH - 10.))
                .mx(u(4.))
                .px(u(8.))
                .flex()
                .items_center()
                .gap(u(8.))
                .rounded(px(3.))
                .cursor_pointer()
                .when(is_chosen, |row| row.bg(p.chosen()))
                .when(!is_chosen, |row| {
                    row.hover(move |style| style.bg(p.hover()))
                })
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    // The caret stays where the word goes.
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.take_word(index, window, cx);
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(mono(cx))
                        .child(lit(word, &[fits], match_style(cx))),
                )
                .children(is_chosen.then(|| key_caps("Tab", cx))),
        )
    }
}

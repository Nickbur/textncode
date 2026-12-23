//! Finding and replacing in the open file (spec 6.1): words, case, regular
//! expressions, only in the selection.

use super::command::Cmd;
use super::controls::{button, chip, command_button, field, icon_button};
use super::motion::{From, appear};
use super::theme::{hsla, palette, tabular_numbers, u};
use super::{Workbench, config, editing};
use crate::files::grouped;
use crate::text::matcher::{self, Query};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::ops::Range;

/// A file can match a short query everywhere; more hits than this are only
/// counted as "more".
const MOST: usize = 50_000;

pub(crate) struct FindBar {
    pub open: bool,
    pub replacing: bool,
    pub query: Entity<InputState>,
    pub with: Entity<InputState>,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
    /// Where to search when "in selection" is on.
    pub within: Option<Range<usize>>,
    pub matches: Vec<Range<usize>>,
    pub current: Option<usize>,
    pub wrong: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl FindBar {
    pub fn new(window: &mut Window, cx: &mut Context<Workbench>) -> FindBar {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
        let with = cx.new(|cx| InputState::new(window, cx).placeholder("Replace with"));
        let typed = cx.subscribe_in(&query, window, |this, _, event, window, cx| match event {
            InputEvent::Change => {
                this.look_for(cx);
                this.show_nearest(window, cx);
            }
            InputEvent::PressEnter { shift, .. } => this.step(!shift, window, cx),
            _ => {}
        });
        let replaced = cx.subscribe_in(&with, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.replace_one(window, cx);
            }
        });
        FindBar {
            open: false,
            replacing: false,
            query,
            with,
            case: config::settings(cx).search_case,
            word: false,
            regex: config::settings(cx).search_regex,
            within: None,
            matches: Vec::new(),
            current: None,
            wrong: None,
            _subscriptions: vec![typed, replaced],
        }
    }

    pub(super) fn asked(&self, cx: &App) -> Query {
        Query {
            text: self.query.read(cx).value().to_string(),
            case: self.case,
            word: self.word,
            regex: self.regex,
        }
    }
}

impl Workbench {
    pub(super) fn open_find(
        &mut self,
        replacing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (selection, text) = if let Some((range, text)) = self.chosen_far(cx) {
            (range.start as usize..range.end as usize, text)
        } else if let Some(tab) = self.text() {
            let range = tab.editor.read(cx).selected_range();
            (range.clone(), tab.text(cx)[range].to_string())
        } else {
            return;
        };
        // Asked for again from its own field, the bar keeps what was typed.
        let typing = self.find.open && self.find.query.read(cx).focus_handle(cx).is_focused(window);
        self.find.open = true;
        self.find.replacing = replacing;
        // A selection inside a line is what to look for, one over several
        // lines is where to look.
        let is_word = !text.is_empty() && !text.contains('\n');
        if typing || selection.is_empty() {
            // What was typed stays.
        } else if !is_word {
            self.find.within = Some(selection);
        } else {
            let chosen = text;
            self.find
                .query
                .update(cx, |input, cx| input.set_value(chosen, window, cx));
        }
        self.find.query.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.look_for(cx);
        cx.notify();
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.open = false;
        self.find.within = None;
        self.find.matches.clear();
        self.end_hunt(cx);
        for tab in self.text_tabs() {
            tab.hits.clear(cx);
            tab.draw_ruler(&[], cx);
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    /// The text or the tab changed under an open find bar.
    pub(super) fn matches_changed(&mut self, cx: &mut Context<Self>) {
        if self.find.open {
            self.look_for(cx);
        }
    }

    pub(super) fn look_for(&mut self, cx: &mut Context<Self>) {
        if self.huge().is_some() {
            self.find.matches.clear();
            self.find.current = None;
            return self.hunt(cx);
        }
        let query = self.find.asked(cx);
        self.find.matches.clear();
        self.find.wrong = None;
        let Some(tab) = self.text() else {
            return;
        };
        let text = tab.text(cx);
        let caret = tab.editor.read(cx).selected_range().start;
        if !query.text.is_empty() {
            let within = self
                .find
                .within
                .clone()
                .filter(|range| text.get(range.clone()).is_some())
                .unwrap_or(0..text.len());
            match query.compile() {
                Ok(compiled) => {
                    self.find.matches = matcher::find_all(&compiled, &text, within, MOST);
                }
                Err(why) => self.find.wrong = Some(why),
            }
        }
        self.find.current = matcher::next_from(&self.find.matches, caret);
        self.draw_matches(cx);
        cx.notify();
    }

    fn draw_matches(&self, cx: &mut Context<Self>) {
        if let Some(tab) = self.text() {
            tab.show_matches(&self.find.matches, self.find.current, cx);
        }
    }

    /// While the query is typed the view goes to the match, the keys stay in
    /// the field.
    fn show_nearest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.huge().is_some() {
            return self.step_far(true, true, cx);
        }
        let Some(hit) = self.current_match() else {
            return;
        };
        let Some(editor) = self.text().map(|tab| tab.editor.clone()) else {
            return;
        };
        editor.update(cx, |editor, cx| {
            use gpui_kit::component::input::RopeExt as _;
            let position = editor.text().offset_to_position(hit.start);
            editor.unfold_at(position, cx);
            editor.set_cursor_position(position, window, cx);
            editor.set_selected_range(hit, cx);
        });
        editing::reveal(&editor, cx);
        let query = self.find.query.read(cx).focus_handle(cx);
        window.focus(&query, cx);
    }

    fn current_match(&self) -> Option<Range<usize>> {
        self.find.matches.get(self.find.current?).cloned()
    }

    /// Go to the next match or the one before; with the bar closed, for the
    /// last query.
    pub(super) fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.huge().is_some() {
            if !self.find.open {
                self.find.open = true;
                self.look_for(cx);
            }
            return self.step_far(forward, false, cx);
        }
        let Some(tab) = self.text() else {
            return;
        };
        let selection = tab.editor.read(cx).selected_range();
        if !self.find.open {
            self.find.open = true;
            self.look_for(cx);
        }
        let count = self.find.matches.len();
        if count == 0 {
            return;
        }
        let on_match = self
            .find
            .matches
            .binary_search_by_key(&selection.start, |hit| hit.start);
        let next = match (on_match, forward) {
            (Ok(at), true) => (at + 1) % count,
            (Ok(at) | Err(at), false) => (at + count - 1) % count,
            (Err(at), true) => at % count,
        };
        self.find.current = Some(next);
        self.draw_matches(cx);
        let in_field = self.find.query.read(cx).focus_handle(cx).is_focused(window);
        self.show_nearest(window, cx);
        if !in_field {
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    /// Turn every match into a cursor.
    pub(super) fn select_matches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.huge().is_some() {
            return self.select_matches_far(window, cx);
        }
        let matches = self.find.matches.clone();
        let Some(editor) = self.text().map(|tab| tab.editor.clone()) else {
            return;
        };
        let Some((first, rest)) = matches.split_first() else {
            return;
        };
        editor.update(cx, |editor, cx| {
            editor.set_selected_range(first.clone(), cx);
            for hit in rest {
                editor.add_selection(hit.clone(), cx);
            }
        });
        self.close_find(window, cx);
    }

    pub(super) fn replace_one(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.huge().is_some() {
            return self.replace_one_far(cx);
        }
        let (Some(hit), Some(tab)) = (self.current_match(), self.text()) else {
            return;
        };
        let query = self.find.asked(cx);
        let Ok(compiled) = query.compile() else {
            return;
        };
        let text = tab.text(cx);
        let with = self.find.with.read(cx).value();
        let new = matcher::replacement(&query, &compiled, &text, &hit, &with);
        let end = hit.start + new.len();
        self.edit(hit, &new, end..end, window, cx);
        self.look_for(cx);
        self.show_nearest(window, cx);
        let field = self.find.with.read(cx).focus_handle(cx);
        window.focus(&field, cx);
    }

    pub(super) fn replace_every(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.huge().is_some() {
            return self.replace_far(cx);
        }
        let Some(tab) = self.text() else {
            return;
        };
        let query = self.find.asked(cx);
        let Ok(compiled) = query.compile() else {
            return;
        };
        let text = tab.text(cx);
        let within = self.find.within.clone().unwrap_or(0..text.len());
        let with = self.find.with.read(cx).value().to_string();
        let (new, count) = matcher::replace_all(&query, &compiled, &text, within, &with);
        if count == 0 {
            return;
        }
        let editor = tab.editor.clone();
        self.find.within = None;
        editor.update(cx, |editor, cx| {
            let position = editor.cursor_position();
            let scroll = editor.scroll_y_f64();
            editor.replace_all(new, window, cx);
            editor.set_cursor_position(position, window, cx);
            editor.set_scroll_y_f64(scroll, cx);
        });
        let places = if count == 1 { "place" } else { "places" };
        self.notify(format!("Replaced in {} {places}", grouped(count)), None, cx);
        self.look_for(cx);
        editing::show_caret(&editor, window, cx);
    }

    fn toggle_within(&mut self, cx: &mut Context<Self>) {
        let far = self.chosen_far(cx);
        let selection = far
            .map(|(range, _)| range.start as usize..range.end as usize)
            .or_else(|| Some(self.text()?.editor.read(cx).selected_range()))
            .filter(|range| !range.is_empty());
        self.find.within = match self.find.within {
            Some(_) => None,
            None => selection,
        };
        self.look_for(cx);
    }

    pub(super) fn find_view(
        &self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnimationElement<Div>> {
        let find = &self.find;
        let here = self.active_tab().is_some_and(|tab| tab.id == id);
        if !find.open || !here {
            return None;
        }
        let p = palette(cx);
        let empty = find.query.read(cx).value().is_empty();
        let huge = self.huge();
        let count = match (&find.wrong, find.current) {
            (Some(why), _) => why.clone(),
            _ if empty => String::new(),
            _ if huge.is_some() => huge.map(|huge| huge.found(cx)).unwrap_or_default(),
            (None, Some(at)) => {
                let more = if find.matches.len() == MOST { "+" } else { "" };
                format!(
                    "{} of {}{more}",
                    grouped(at + 1),
                    grouped(find.matches.len())
                )
            }
            (None, None) => "No matches".into(),
        };
        let nothing = match huge {
            Some(huge) => huge.found_nothing(),
            None => find.matches.is_empty(),
        };
        let failed = find.wrong.is_some() || (!empty && nothing);
        let toggle = |change: fn(&mut FindBar)| {
            cx.listener(move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx| {
                change(&mut this.find);
                this.look_for(cx);
            })
        };
        let first = div()
            .flex()
            .items_center()
            .gap(u(6.))
            .child(
                div()
                    .w(u(280.))
                    .child(field(&find.query, find.wrong.is_some(), window, cx)),
            )
            .child(
                chip("find.case", "Aa", "Match case", find.case, cx)
                    .on_click(toggle(|find| find.case = !find.case)),
            )
            .child(
                chip("find.word", "ab", "Whole words", find.word, cx)
                    .on_click(toggle(|find| find.word = !find.word)),
            )
            .child(
                chip("find.regex", ".*", "Regular expression", find.regex, cx)
                    .on_click(toggle(|find| find.regex = !find.regex)),
            )
            .child(
                chip(
                    "find.within",
                    "in selection",
                    "Only in the selected text",
                    find.within.is_some(),
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_within(cx))),
            )
            .child(command_button(Cmd::FindPrevious, "up", cx))
            .child(command_button(Cmd::FindNext, "down", cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .debug_selector(|| "find.count".into())
                    .font_features(tabular_numbers())
                    .text_color(hsla(if failed { p.remove } else { p.muted }))
                    .child(count),
            )
            .child(
                icon_button("find.close", "close", "Close (Esc)", cx)
                    .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
            );
        let bar = div()
            .debug_selector(|| "find".into())
            .px(u(12.))
            .py(u(6.))
            .flex()
            .flex_col()
            .flex_none()
            .gap(u(6.))
            .bg(hsla(p.panel))
            .border_b_1()
            .border_color(hsla(p.line))
            .child(first);
        let bar =
            bar.when(find.replacing, |bar| {
                bar.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(6.))
                        .child(div().w(u(280.)).child(field(&find.with, false, window, cx)))
                        .child(button("Replace", cx).on_click(
                            cx.listener(|this, _, window, cx| this.replace_one(window, cx)),
                        ))
                        .child(button("Replace all", cx).on_click(
                            cx.listener(|this, _, window, cx| this.replace_every(window, cx)),
                        )),
                )
            });
        Some(appear(bar, "find-appear", From::Above))
    }
}

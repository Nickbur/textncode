//! The Notes section of the rail (spec 8.11): all notes of the folder by file,
//! and the button that gives them to an agent.

use super::controls::{chip, drawing, file_icon, text_button};
use super::diff_sides::Source;
use super::notes::{place_said, state_said};
use super::tabs::Target;
use super::theme::{hsla, palette, tabular_numbers, u};
use super::{Section, Workbench, config};
use crate::files::{name_of, relative};
use crate::notes::place::Place;
use crate::notes::{Note, State};
use gpui_kit::component::diff::{DiffLinePosition, DiffSide};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::BTreeMap;
use std::path::Path;

impl Workbench {
    /// The notes of this window, the open or the closed ones, by file and line.
    pub(super) fn listed_notes(&self, cx: &App) -> Vec<Note> {
        let closed = self.notes.shows_closed;
        let mut notes: Vec<Note> = config::notes(cx)
            .notes()
            .iter()
            .filter(|note| note.is_open() != closed && self.is_note_here(note))
            .cloned()
            .collect();
        notes.sort_by_key(|note| (note.file.clone(), self.line_of(note), note.id));
        notes
    }

    pub(super) fn show_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !(self.sidebar && self.section == Section::Notes) {
            self.show_section(Section::Notes, window, cx);
        }
    }

    /// How many are open. The rail has the section when there is one, or an
    /// agent that waits.
    pub(super) fn open_notes(&self, cx: &App) -> usize {
        let notes = config::notes(cx).notes();
        notes
            .iter()
            .filter(|note| note.is_open() && self.is_note_here(note))
            .count()
    }

    /// The line of a note in its file, from 0.
    fn line_of(&self, note: &Note) -> usize {
        let place = self.notes.places.get(&note.id);
        place
            .and_then(Place::lines)
            .map_or(note.last_line(), |lines| lines.start)
    }

    /// Go to the lines of a note: in the comparison when git has changes of the
    /// file, else in the editor with the card open.
    pub(crate) fn go_to_note(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let notes = config::notes(cx).notes();
        let Some(note) = notes.iter().find(|note| note.id == id) else {
            return;
        };
        let line = self.line_of(note);
        self.aim_at(&note.file, cx);
        let changed = self.name_in_repository(&note.file).filter(|name| {
            let is_there =
                |list: &[crate::git::status::Entry]| list.iter().any(|entry| entry.name == *name);
            self.status()
                .is_some_and(|status| is_there(&status.changed) || is_there(&status.untracked))
        });
        if let Some(name) = changed {
            self.show_diff(&name, None, Source::Working, false, window, cx);
            self.scroll_to_note(id, line, cx);
            return;
        }
        if !note.file.is_file() {
            self.notify(format!("{} is gone", name_of(&note.file)), None, cx);
            return;
        }
        let target = Target {
            line,
            columns: 0..0,
        };
        self.notes.aim = Some(id);
        self.open_at(&note.file, false, Some(target), window, cx);
    }

    /// The editor has gone to a line, maybe for a note.
    pub(super) fn open_aimed_card(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.notes.aim.take() else {
            return;
        };
        if let Some(tab) = self.active_tab() {
            let (tab, side) = (tab.id, tab.side());
            self.notes.card = None;
            self.turn_card(tab, side, vec![id], cx);
        }
    }

    /// The comparison is read beside the window, so the way to the note is told
    /// to it.
    fn scroll_to_note(&mut self, id: u64, line: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab().map(|tab| tab.id) else {
            return;
        };
        if let Some(diff) = self.tab_mut(tab).and_then(|tab| tab.diff_mut()) {
            diff.aim = Some((id, line));
        }
        self.reach_note(tab, cx);
    }

    /// Go to the note a comparison was opened for, once its texts are there.
    pub(super) fn reach_note(&mut self, tab: u64, cx: &mut Context<Self>) {
        let Some((id, line)) = self
            .tab(tab)
            .and_then(|tab| tab.diff())
            .and_then(|diff| diff.aim)
        else {
            return;
        };
        let Some((compared, spots)) = self.noted(tab, cx) else {
            return;
        };
        if compared.old.is_empty() && compared.new.is_empty() {
            return;
        }
        let spot = spots.shown.iter().find(|spot| spot.id == id);
        let (side, line) = spot.map_or((DiffSide::Modified, line + 1), |spot| {
            (spot.side, spot.line)
        });
        let place = DiffLinePosition::new(compared.name.clone(), side, line);
        if let Some(diff) = self.tab_mut(tab).and_then(|tab| tab.diff_mut()) {
            diff.aim = None;
            diff.state
                .update(cx, |state, cx| state.scroll_to_line(place, cx));
        }
    }

    pub(super) fn notes_sidebar(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let notes = self.listed_notes(cx);
        let closed = self.notes.shows_closed;
        let fixed: Vec<u64> = notes
            .iter()
            .filter(|note| matches!(note.state, State::Fixed { .. }))
            .map(|note| note.id)
            .collect();
        let head = self.sidebar_head("Notes".into(), cx).child(
            chip(
                "notes.closed",
                "closed",
                "Those that were closed in the last two weeks",
                closed,
                cx,
            )
            .mr(u(6.))
            .on_click(cx.listener(|this, _, _, cx| {
                this.notes.shows_closed = !this.notes.shows_closed;
                cx.notify();
            })),
        );
        let waiting = self.waiting_agents(cx).map(|(who, _)| {
            div()
                .px(u(14.))
                .py(u(10.))
                .flex()
                .flex_col()
                .items_start()
                .gap(u(8.))
                .border_b_1()
                .border_color(hsla(p.line))
                .child(
                    div()
                        .debug_selector(|| "notes.waiting".into())
                        .text_color(hsla(p.accent))
                        .child(format!("{who} waits for notes")),
                )
                .children(self.hand_over_button(cx))
        });
        let empty = notes.is_empty().then(|| {
            div()
                .debug_selector(|| "notes.empty".into())
                .px(u(14.))
                .py(u(12.))
                .text_color(hsla(p.muted))
                .child(if closed {
                    "No note was closed in the last two weeks."
                } else {
                    "No notes here. The + beside a line of a comparison writes one, and Add a note... in the menu of the editor."
                })
        });
        let mut files: BTreeMap<&Path, Vec<&Note>> = BTreeMap::new();
        for note in &notes {
            files.entry(&note.file).or_default().push(note);
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        for (file, notes) in files {
            rows.push(self.noted_file(file, cx).into_any_element());
            for note in notes {
                rows.push(self.listed_note(note, cx).into_any_element());
            }
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(head)
            .children(waiting)
            .children((!fixed.is_empty() && !closed).then(|| {
                let count = fixed.len();
                let label = format!("Close the fixed ones ({count})");
                div()
                    .px(u(8.))
                    .py(u(4.))
                    .flex()
                    .child(
                        text_button(label, cx).on_click(cx.listener(move |this, _, _, cx| {
                            this.close_these_notes(fixed.clone(), cx);
                        })),
                    )
            }))
            .children(empty)
            .child(
                div()
                    .id("notes")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows),
            )
    }

    fn noted_file(&self, file: &Path, cx: &App) -> Div {
        let p = palette(cx);
        let root = self
            .project
            .as_ref()
            .map(|project| project.folder.as_path());
        let folder = file.parent().unwrap_or(file);
        let folder = root.map_or_else(
            || folder.display().to_string(),
            |root| relative(root, folder),
        );
        let name = name_of(file);
        div()
            .pt(u(8.))
            .px(u(14.))
            .h(u(32.))
            .flex()
            .items_center()
            .gap(u(6.))
            .child(file_icon(&name, cx))
            .child(div().flex_none().child(name))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(u(11.))
                    .text_color(hsla(p.muted))
                    .child(folder),
            )
    }

    fn listed_note(&self, note: &Note, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let (id, is_open) = (note.id, note.is_open());
        let place = self.notes.places.get(&id).filter(|_| is_open);
        let line = self.line_of(note) + 1;
        let is_fixed = matches!(note.state, State::Fixed { .. });
        let by = note.by.as_ref().map(|by| format!("from {by}"));
        let said = state_said(&note.state).or(by).filter(|_| is_open);
        let last = note.answers.last().map(|answer| {
            let who = answer.by.clone().unwrap_or_else(|| "Answer".into());
            format!("{who}: {}", answer.text.lines().next().unwrap_or_default())
        });
        let small = |text: String, colour: u32| {
            div()
                .truncate()
                .text_size(u(11.))
                .text_color(hsla(colour))
                .child(text)
        };
        let turn = if is_open {
            super::controls::icon_button(format!("notes.close.{id}"), "check", "Close", cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_these_notes(vec![id], cx);
                }))
        } else {
            super::controls::icon_button(format!("notes.reopen.{id}"), "undo", "Open again", cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.reopen_notes(&[id], cx);
                }))
        };
        div()
            .id(("notes.row", id))
            .debug_selector(move || format!("notes.row.{id}"))
            .pl(u(14.))
            .pr(u(6.))
            .py(u(5.))
            .flex()
            .items_start()
            .gap(u(8.))
            .cursor_pointer()
            .hover(move |style| style.bg(p.hover()))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.go_to_note(id, window, cx);
            }))
            .child(
                div()
                    .w(u(30.))
                    .flex_none()
                    .text_right()
                    .text_size(u(11.))
                    .font_features(tabular_numbers())
                    .text_color(hsla(p.muted))
                    .child(line.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(u(2.))
                    .child(
                        div()
                            .line_clamp(3)
                            .when(is_fixed || !is_open, |text| text.text_color(hsla(p.muted)))
                            .child(note.text.clone()),
                    )
                    .children(place.and_then(|place| place_said(note, place)).map(|said| {
                        small(said.into(), p.change)
                            .debug_selector(move || format!("notes.place.{id}"))
                    }))
                    .children(last.map(|last| small(last, p.muted)))
                    .children(said.map(|said| {
                        let colour = if is_fixed { p.add } else { p.muted };
                        small(said, colour).debug_selector(move || format!("notes.state.{id}"))
                    })),
            )
            .child(turn)
    }

    /// In the status bar, while an agent waits.
    pub(super) fn notes_part(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (who, _) = self.waiting_agents(cx)?;
        let p = palette(cx);
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(u(4.))
                .pl(u(8.))
                .debug_selector(|| "status.notes".into())
                .child(drawing("note", 12., hsla(p.accent)))
                .child(
                    text_button(format!("{who} waits for notes"), cx)
                        .on_click(cx.listener(|this, _, window, cx| this.show_notes(window, cx))),
                ),
        )
    }
}

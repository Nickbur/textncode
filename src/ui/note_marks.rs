//! The notes of a file in the editor (spec 8.11): a mark beside the line, which
//! goes along while one types, and the card a click on it opens.

use super::controls::{drawing, hint, steady_scrollbar};
use super::motion::{From, appear};
use super::notes::Card;
use super::text_tab::TextTab;
use super::theme::{CONTROL, POPOVER, hsla, palette, u};
use super::{Workbench, config};
use crate::files::disk::Stamp;
use crate::notes::place::Place;
use crate::notes::{Note, State};
use gpui_kit::component::input::{
    EditorState, OverviewRulerDecoration, OverviewRulerDecorationCollection, RopeExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::Range;

/// The width of the margin with the marks.
const MARGIN: f32 = 24.;
const CARD: f32 = 460.;
/// A card with many answers scrolls.
const HIGH: f32 = 380.;

/// Where the notes of a text are while it is typed into. Marks of the scrollbar
/// go along with the text, and are seen there as well.
pub(crate) struct Watched {
    marks: OverviewRulerDecorationCollection,
    seen: RefCell<Seen>,
}

#[derive(Default)]
struct Seen {
    /// Of the notes and of the file, when the places were looked for.
    version: Option<u64>,
    stamp: Option<Stamp>,
    notes: Vec<(u64, Place)>,
}

impl Watched {
    pub fn new(marks: OverviewRulerDecorationCollection) -> Watched {
        Watched {
            marks,
            seen: RefCell::default(),
        }
    }

    /// Put the marks where the notes are. While the file on the disk is the
    /// same one, those that are known stay where the typing took them.
    fn look(&self, version: u64, notes: &[Note], text: &TextTab, cx: &mut App) {
        let mut seen = self.seen.borrow_mut();
        if seen.version == Some(version) && seen.stamp == text.stamp {
            return;
        }
        let is_known_text = seen.version.is_some() && seen.stamp == text.stamp;
        (seen.version, seen.stamp) = (Some(version), text.stamp);
        let file = text.real_path();
        let notes: Vec<&Note> = notes
            .iter()
            .filter(|note| note.is_open() && Some(&note.file) == file.as_ref())
            .collect();
        if notes.is_empty() && seen.notes.is_empty() {
            return;
        }
        let ranges = self.marks.get_ranges(cx);
        let rope = text.editor.read(cx).text().clone();
        let whole = rope.to_string();
        let lines: Vec<&str> = whole.lines().collect();
        let of_lines = |lines: Range<usize>| {
            let last = rope.lines_len().saturating_sub(1);
            let start = rope.line_start_offset(lines.start.min(last));
            let end = rope.line_end_offset(lines.end.max(lines.start + 1).min(last + 1) - 1);
            start..end.max(start)
        };
        let mut found = Vec::new();
        for note in notes {
            let known = seen.notes.iter().position(|(id, _)| *id == note.id);
            let known = known.filter(|_| is_known_text);
            let held =
                known.and_then(|at| Some((ranges.get(at)?.clone(), seen.notes[at].1.clone())));
            let there = held.or_else(|| {
                let place = note.place(&lines);
                Some((of_lines(place.lines()?), place))
            });
            if let Some((range, place)) = there {
                found.push((range, (note.id, place)));
            }
        }
        let colour = hsla(palette(cx).text);
        let marks = found
            .iter()
            .map(|(range, _)| OverviewRulerDecoration::new(range.clone()).with_color(colour))
            .collect();
        self.marks.set(marks, cx);
        seen.notes = found.into_iter().map(|(_, note)| note).collect();
    }

    /// The notes with the lines they are at, from 0.
    fn now(&self, editor: &Entity<EditorState>, cx: &App) -> Vec<(u64, Place, Range<usize>)> {
        let seen = self.seen.borrow();
        if seen.notes.is_empty() {
            return Vec::new();
        }
        let rope = editor.read(cx).text();
        let row = |offset: usize| rope.offset_to_point(offset.min(rope.len())).row;
        self.marks
            .get_ranges(cx)
            .into_iter()
            .zip(&seen.notes)
            .map(|(range, (id, place))| {
                let lines = row(range.start)..row(range.end) + 1;
                (*id, place.clone(), lines)
            })
            .collect()
    }
}

impl Workbench {
    /// A text was saved: its notes are where the typing has taken them.
    pub(super) fn follow_notes(&self, id: u64, side: usize, cx: &App) {
        let Some(text) = self.text_at(id, side) else {
            return;
        };
        let Some(file) = text.real_path() else {
            return;
        };
        let known: Vec<(u64, Range<usize>)> = text
            .notes
            .now(&text.editor, cx)
            .into_iter()
            .map(|(id, place, lines)| match place {
                // Nothing stands there that would be the note's own.
                Place::Gone(_) => (id, lines.start..lines.start),
                _ => (id, lines),
            })
            .collect();
        if !known.is_empty() {
            let whole = text.text(cx);
            let lines: Vec<&str> = whole.lines().collect();
            config::notes(cx).follow(&file, &lines, &known);
        }
    }

    /// The marks beside a text. The editor needs a margin for them, as wide as
    /// is said here; `from` is what other marks have taken of it.
    pub(super) fn note_marks(
        &self,
        tab: u64,
        side: usize,
        from: f32,
        cx: &mut Context<Self>,
    ) -> Option<(f32, NoteMarks)> {
        let text = self.text_at(tab, side)?;
        let book = config::notes(cx);
        let notes = book.notes();
        text.notes.look(book.version(), &notes, text, cx);
        let mut rows: BTreeMap<usize, Vec<u64>> = BTreeMap::new();
        for (id, _, lines) in text.notes.now(&text.editor, cx) {
            rows.entry(lines.end - 1).or_default().push(id);
        }
        if rows.is_empty() {
            return None;
        }
        let card = self.notes.card.as_ref().filter(|card| card.tab == tab);
        let is_open = |ids: &[u64]| card.is_some_and(|card| card.ids == ids);
        let marks = rows
            .into_iter()
            .map(|(row, ids)| {
                let here = notes.iter().filter(|note| ids.contains(&note.id));
                let tip: Vec<&str> = here.clone().map(|note| note.text.as_str()).collect();
                Mark {
                    row,
                    is_new: here.clone().any(|note| note.is_ready()),
                    is_fixed: here
                        .clone()
                        .all(|note| matches!(note.state, State::Fixed { .. })),
                    // The open card has the same words.
                    tip: (!is_open(&ids)).then(|| tip.join("\n\n").into()),
                    ids,
                }
            })
            .collect();
        let marks = NoteMarks {
            editor: text.editor.clone(),
            view: cx.weak_entity(),
            tab,
            side,
            from,
            marks,
        };
        Some((MARGIN, marks))
    }

    /// Open the card of a mark, or close it again.
    pub(super) fn turn_card(
        &mut self,
        tab: u64,
        side: usize,
        ids: Vec<u64>,
        cx: &mut Context<Self>,
    ) {
        let is_open = self
            .notes
            .card
            .as_ref()
            .is_some_and(|card| card.tab == tab && card.ids == ids);
        self.notes.card = (!is_open).then_some(Card {
            tab,
            side,
            row: 0,
            ids,
        });
        cx.notify();
    }

    /// The card over an editor, below its line, or above it where there is no
    /// room. It is no part of the editor: there the keys of its field would be
    /// commands for the code.
    pub(super) fn note_card(&self, window: &Window, cx: &mut Context<Self>) -> Option<Deferred> {
        let card = self.notes.card.as_ref()?;
        let (tab, side) = (card.tab, card.side);
        let is_seen = |group: &super::tabs::Group| {
            let shown = group.tabs.get(group.active);
            shown.is_some_and(|shown| shown.id == tab)
        };
        if !self.groups.iter().any(is_seen) {
            return None;
        }
        let text = self.text_at(tab, side)?;
        let here = text.notes.now(&text.editor, cx);
        let mine: Vec<_> = here
            .into_iter()
            .filter(|(id, ..)| card.ids.contains(id))
            .collect();
        let row = mine.last().map_or(card.row, |(.., lines)| lines.end - 1);
        let editor = text.editor.read(cx);
        let line = editor.row_bounds(row)?;
        let area = editor.text_bounds()?;
        let left = area.left() + editor.line_number_width();
        let writes_new = self
            .notes
            .writing
            .as_ref()
            .is_some_and(|writing| writing.tab == tab && card.ids.is_empty());
        if mine.is_empty() && !writes_new {
            return None;
        }
        let p = palette(cx);
        let mut notes: Vec<Div> = Vec::new();
        for (id, place, _) in &mine {
            notes.extend(self.note_view(*id, place, tab, window, cx));
        }
        if writes_new {
            notes.extend(self.field_view(window, cx));
        }
        let count = notes.len();
        let rows = notes.into_iter().enumerate().map(|(index, note)| {
            note.px(u(12.)).py(u(10.)).when(index + 1 < count, |note| {
                note.border_b_1().border_color(hsla(p.line))
            })
        });
        let panel = div()
            .debug_selector(|| "note.card".into())
            .occlude()
            .relative()
            .w(u(CARD))
            .rounded(POPOVER)
            .border_1()
            .border_color(hsla(p.input))
            .bg(hsla(p.panel))
            .shadow_lg()
            .child(
                div()
                    .id("note.card.rows")
                    .max_h(u(HIGH))
                    .overflow_y_scroll()
                    .track_scroll(&self.notes.scroll)
                    .children(rows),
            )
            .child(steady_scrollbar("note.card.bar", &self.notes.scroll));
        let is_below = line.bottom() < window.viewport_size().height * 0.6;
        let (corner, at, from) = if is_below {
            (Anchor::TopLeft, point(left, line.bottom()), From::Above)
        } else {
            (Anchor::BottomLeft, point(left, line.top()), From::Below)
        };
        Some(
            deferred(
                anchored()
                    .anchor(corner)
                    .position(at)
                    .snap_to_window()
                    .child(appear(panel, "note-card-appear", from)),
            )
            .with_priority(1),
        )
    }
}

struct Mark {
    row: usize,
    ids: Vec<u64>,
    is_new: bool,
    is_fixed: bool,
    tip: Option<SharedString>,
}

/// Drawn over an editor. It has to be a child after the editor: only then it
/// knows where the rows of this frame are.
#[derive(IntoElement)]
pub(super) struct NoteMarks {
    editor: Entity<EditorState>,
    view: WeakEntity<Workbench>,
    tab: u64,
    side: usize,
    from: f32,
    marks: Vec<Mark>,
}

impl RenderOnce for NoteMarks {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        canvas(
            move |bounds, window, cx| self.place(bounds, window, cx),
            |_, marks: Vec<AnyElement>, window, cx| {
                for mut mark in marks {
                    mark.paint(window, cx);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

impl NoteMarks {
    fn place(&self, layer: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
        let state = self.editor.read(cx);
        let Some(height) = state.line_height() else {
            return Vec::new();
        };
        let rem = window.rem_size();
        let left = layer.left() + u(self.from).to_pixels(rem);
        let size = size(u(MARGIN).to_pixels(rem), height);
        let shown: Vec<(&Mark, Point<Pixels>)> = self
            .marks
            .iter()
            .filter_map(|mark| {
                let row = state.row_bounds(mark.row)?;
                let is_seen = row.top() >= layer.top() - height && row.top() < layer.bottom();
                is_seen.then(|| (mark, point(left, row.top())))
            })
            .collect();
        shown
            .into_iter()
            .map(|(mark, at)| {
                let mut drawn = self.mark(mark, cx).size_full().into_any_element();
                drawn.prepaint_as_root(at, size.into(), window, cx);
                drawn
            })
            .collect()
    }

    fn mark(&self, mark: &Mark, cx: &App) -> Div {
        let p = palette(cx);
        let line = mark.row + 1;
        let (icon, colour) = if mark.is_fixed {
            ("check", p.add)
        } else if mark.is_new {
            ("note", p.text)
        } else {
            ("note", p.muted)
        };
        let (view, tab, side) = (self.view.clone(), self.tab, self.side);
        let ids = mark.ids.clone();
        div().flex().items_center().justify_center().child(
            div()
                .id(("note.mark", mark.row))
                .debug_selector(move || format!("note.mark.{line}"))
                .size(u(20.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(CONTROL)
                .cursor_pointer()
                .hover(move |style| style.bg(p.hover()))
                .when_some(mark.tip.clone(), |mark, tip| mark.tooltip(hint(tip)))
                .child(drawing(icon, 14., hsla(colour)))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let ids = ids.clone();
                    let _ = view.update(cx, |this, cx| this.turn_card(tab, side, ids, cx));
                }),
        )
    }
}

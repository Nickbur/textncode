//! The editor of a file that is read in parts (spec 3.1): carets, typing and
//! scrolling on a [`Document`]. It answers to the same keys as the editor of
//! the library; what it looks like is in `huge_view.rs`.

use super::config;
use super::huge_tab::Place;
use super::huge_view::Frame;
use super::overlay::Caret;
use crate::huge::document::{Document, Edit, Selection, Text};
use crate::huge::rows::{Row, Rows};
use crate::huge::typing::{self, Habits, Outcome, Reach};
use crate::huge::{search, steps};
use crate::text::columns::{self, Block, Corner, Way};
use crate::text::language::Language;
use crate::text::lines::{self, LineCommand};
use gpui_kit::base::input::Enter;
use gpui_kit::*;
use regex::Regex;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// More carets than anybody follows.
pub(super) const MOST_CARETS: usize = 10_000;

/// The clipboard of the system takes no more than this in one piece.
const COPIED: u64 = 256 * 1024 * 1024;

/// Typing after a pause this long is a step of undo of its own (spec 4.4), as
/// in the editor of the library.
const PAUSE: std::time::Duration = std::time::Duration::from_millis(400);

/// The space above the first line.
const PAD: f32 = 8.;

/// What is read of a line for a block of columns.
const COLUMNS: u64 = 1024 * 1024;

/// What an input method sees around the caret.
const NEAR: u64 = 2048;

/// How far a bracket is looked for, and a block of lines.
const REACH: u64 = 4 * 1024 * 1024;

/// The matches of a search beside the scrollbar. It is filled while the search
/// goes on.
#[derive(Debug)]
pub(crate) struct Marks(Vec<AtomicBool>);

impl Default for Marks {
    fn default() -> Marks {
        Marks((0..Marks::COUNT).map(|_| AtomicBool::default()).collect())
    }
}

impl Marks {
    /// A window has not many more pixels.
    const COUNT: usize = 1024;

    pub fn set(&self, at: u64, length: u64) {
        let place = at as u128 * Marks::COUNT as u128 / u128::from(length.max(1));
        if let Some(mark) = self.0.get(place as usize) {
            mark.store(true, Ordering::Relaxed);
        }
    }

    /// The shares of the text at which there is something, from 0 to 1.
    pub fn shares(&self) -> impl Iterator<Item = f32> + '_ {
        let marks = self.0.iter().enumerate();
        marks
            .filter(|(_, mark)| mark.load(Ordering::Relaxed))
            .map(|(place, _)| place as f32 / Marks::COUNT as f32)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HugeEvent {
    Changed,
    /// Something else is selected.
    Moved,
    Focused,
    /// Something can't be done; the reason in words.
    Refused(String),
}

/// A way of the caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Start,
    Finish,
    ParagraphUp,
    ParagraphDown,
}

/// What the mouse does while its button is down.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Drag {
    /// Select by letters, words or lines, from what was pressed first.
    Text(Unit, Range<u64>),
    Columns(Corner),
    /// Move the thumb of the scrollbar, held so far from its top.
    Bar(Pixels),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unit {
    Letter,
    Word,
    Line,
}

pub(crate) struct HugeEditor {
    pub document: Document,
    /// In their order, never overlapping.
    pub selections: Vec<Selection>,
    /// The one that was made last; the view follows it.
    main: usize,
    /// How far from the left the carets want to be when they go up and down.
    goals: Vec<f32>,
    pub habits: Habits,
    pub language: &'static Language,
    /// Nothing can be changed while unsaved work is brought back.
    pub is_locked: bool,
    /// When the last letter was typed: a pause begins a new step of undo.
    typed_at: Option<Instant>,
    pub(super) focus: FocusHandle,
    pub(super) rows: Rows,
    /// The first row on the screen, how much of it is above, and how far the
    /// text is moved to the left.
    pub(super) top: u64,
    pub(super) shift: f32,
    pub(super) left: f32,
    /// The caret has to be on the screen in the next frame.
    pub(super) reveals: bool,
    pub(super) frame: Option<Frame>,
    pub(super) drag: Option<Drag>,
    /// What an input method is still working on.
    marked: Option<Range<u64>>,
    block: Option<Block>,
    /// What the search looks for, and the match it is at.
    pub(super) wanted: Option<Regex>,
    pub(super) within: Option<Range<u64>>,
    pub(super) hit: Option<Range<u64>>,
    /// Where the matches are, as shares of the text.
    pub(super) marks: Option<Arc<Marks>>,
    pub(super) caret: Caret,
    /// How the text was scrolled when the caret was drawn last.
    pub(super) scrolled: (u64, f32, f32),
    /// Pixels the text still has to scroll.
    pub(super) way: f32,
    pub(super) gliding: Option<Instant>,
}

impl EventEmitter<HugeEvent> for HugeEditor {}

impl Focusable for HugeEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl HugeEditor {
    pub fn new(
        document: Document,
        habits: Habits,
        language: &'static Language,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> HugeEditor {
        let focus = cx.focus_handle().tab_stop(true);
        cx.on_focus(&focus, window, |_, _, cx| cx.emit(HugeEvent::Focused))
            .detach();
        HugeEditor {
            document,
            selections: vec![Selection::default()],
            main: 0,
            goals: Vec::new(),
            habits,
            language,
            is_locked: false,
            typed_at: None,
            focus,
            rows: Rows::default(),
            top: 0,
            shift: -PAD,
            left: 0.,
            reveals: false,
            frame: None,
            drag: None,
            marked: None,
            block: None,
            wanted: None,
            within: None,
            hit: None,
            marks: None,
            caret: Caret::default(),
            scrolled: (0, 0., 0.),
            way: 0.,
            gliding: None,
        }
    }

    pub fn text(&self) -> &Text {
        self.document.text()
    }

    pub fn main(&self) -> Selection {
        self.selections
            .get(self.main)
            .copied()
            .unwrap_or(self.selections[0])
    }

    pub(super) fn measure(&self, window: &Window, cx: &App) -> impl Fn(char) -> f32 + use<> {
        let font = font(super::theme::mono(cx));
        let size = px(config::settings(cx).font_size as f32);
        let system = window.text_system().clone();
        move |c: char| {
            let text = SharedString::from(c.to_string());
            let run = TextRun {
                len: text.len(),
                font: font.clone(),
                color: black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            system.shape_line(text, size, &[run], None).width.into()
        }
    }

    // Selections

    /// Select something else. The view goes there.
    pub fn select(&mut self, selections: Vec<Selection>, cx: &mut Context<Self>) {
        self.document.close_step();
        self.goals.clear();
        self.block = None;
        self.take(selections);
        self.reveals = true;
        cx.emit(HugeEvent::Moved);
        cx.notify();
    }

    /// Put selections in their order and follow the last of them.
    fn take(&mut self, selections: Vec<Selection>) {
        let last = selections.last().map_or(0, |selection| selection.head);
        let mut selections = typing::in_order(selections);
        selections.truncate(MOST_CARETS);
        if selections.is_empty() {
            selections.push(Selection::default());
        }
        self.main = selections
            .iter()
            .rposition(|selection| selection.range().start <= last)
            .unwrap_or_default();
        self.selections = selections;
    }

    pub fn select_range(&mut self, range: Range<u64>, cx: &mut Context<Self>) {
        let selection = Selection {
            anchor: range.start,
            head: range.end,
        };
        self.select(vec![selection], cx);
    }

    /// Show another text from its beginning on.
    pub fn show(&mut self, document: Document, cx: &mut Context<Self>) {
        self.document = document;
        self.rows = Rows::default();
        self.stand_at(0);
        self.left = 0.;
        (self.marked, self.hit, self.way) = (None, None, 0.);
        self.select(vec![Selection::default()], cx);
    }

    /// Select a part of a line, the last one for a line there isn't.
    pub fn show_place(&mut self, place: &Place, cx: &mut Context<Self>) {
        let text = self.text();
        let line = text.line(place.line.min(text.lines() - 1));
        let at = |column: u64| text.floor(line.start.saturating_add(column).min(line.end));
        let range = at(place.columns.start)..at(place.columns.end);
        let top = place
            .top
            .map(|top| text.line_start(top.min(text.lines() - 1)));
        self.select_range(range, cx);
        if let Some(top) = top {
            self.stand_at(top);
            self.reveals = false;
        }
    }

    /// Select a part and put another place at the top of the window.
    pub fn show_offsets(&mut self, range: Range<u64>, top: u64, cx: &mut Context<Self>) {
        let text = self.text();
        let range = text.floor(range.start)..text.floor(range.end);
        let top = text.floor(top);
        self.select_range(range, cx);
        self.stand_at(top);
        self.reveals = false;
    }

    /// Go to a match of the search, if there is one.
    pub fn show_hit(&mut self, hit: Option<Range<u64>>, cx: &mut Context<Self>) {
        self.hit.clone_from(&hit);
        if let Some(hit) = hit {
            self.select_range(hit, cx);
        }
        cx.notify();
    }

    /// One more selection; `skip` lets the last one go.
    pub fn add_selection(&mut self, range: Range<u64>, skip: bool, cx: &mut Context<Self>) {
        let mut selections = self.selections.clone();
        if skip && self.main < selections.len() {
            selections.remove(self.main);
        }
        selections.push(Selection {
            anchor: range.start,
            head: range.end,
        });
        self.select(selections, cx);
    }

    /// The line and the column of the main caret, from 0.
    pub fn position(&self) -> (u64, u64) {
        let before = self.text().size_before(self.main().head);
        let start = self.text().line_start(before.lines);
        let column = before.chars - self.text().size_before(start).chars;
        (before.lines, column)
    }

    /// Escape: one caret, and nothing chosen.
    pub fn one_caret(&mut self, cx: &mut Context<Self>) {
        let selection = if self.selections.len() > 1 {
            self.selections[0]
        } else {
            Selection::caret(self.main().head)
        };
        self.select(vec![selection], cx);
    }

    // Moving

    pub(super) fn go(
        &mut self,
        step: Step,
        selects: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let measure = self.measure(window, cx);
        let vertical = matches!(step, Step::Up | Step::Down | Step::PageUp | Step::PageDown);
        let goals = std::mem::take(&mut self.goals);
        let mut kept = Vec::new();
        let mut moved = Vec::new();
        for (index, selection) in self.selections.clone().into_iter().enumerate() {
            let range = selection.range();
            let head = match step {
                // Without Shift a selection ends at the side one goes to.
                Step::Left if !selects && !range.is_empty() => range.start,
                Step::Right if !selects && !range.is_empty() => range.end,
                _ if vertical => {
                    let (head, goal) =
                        self.vertical(step, selection.head, goals.get(index).copied(), &measure);
                    kept.push(goal);
                    head
                }
                _ => self.stepped(step, selection.head, &measure),
            };
            moved.push(Selection {
                anchor: if selects { selection.anchor } else { head },
                head,
            });
        }
        let main = self.main;
        self.select(moved, cx);
        if self.selections.len() == kept.len() {
            self.goals = kept;
            self.main = main;
        }
    }

    fn stepped(&mut self, step: Step, at: u64, measure: &dyn Fn(char) -> f32) -> u64 {
        let text = self.document.text();
        match step {
            Step::Left => steps::letter_before(text, at),
            Step::Right => steps::next_letter(text, at),
            Step::WordLeft => steps::word_before(text, at),
            Step::WordRight => steps::next_word(text, at),
            Step::ParagraphUp => steps::paragraph(text, at, false),
            Step::ParagraphDown => steps::paragraph(text, at, true),
            Step::Start => 0,
            Step::Finish => text.len(),
            Step::Home => {
                let row = self.rows.at(text, at, measure);
                let first = steps::first_letter(text, &row.line);
                if !row.is_first() && at != row.range.start {
                    row.range.start
                } else if at == first {
                    row.line.start
                } else {
                    first
                }
            }
            Step::End => {
                let row = self.rows.at(text, at, measure);
                // The end of a row that goes on is the beginning of the next.
                let end = if row.is_last() {
                    row.range.end
                } else {
                    steps::letter_before(text, row.range.end)
                };
                if at == end { row.line.end } else { end }
            }
            Step::Up | Step::Down | Step::PageUp | Step::PageDown => at,
        }
    }

    fn vertical(
        &mut self,
        step: Step,
        at: u64,
        goal: Option<f32>,
        measure: &dyn Fn(char) -> f32,
    ) -> (u64, f32) {
        let text = self.document.text();
        let mut row = self.rows.at(text, at, measure);
        let goal = goal.unwrap_or_else(|| self.rows.x_of(text, &row, at, measure));
        let page = self.frame.as_ref().map_or(1, |frame| frame.page().max(1));
        let (count, down) = match step {
            Step::PageUp => (page, false),
            Step::PageDown => (page, true),
            _ => (1, step == Step::Down),
        };
        for passed in 0..count {
            let next = if down {
                self.rows.next(text, &row, measure)
            } else {
                self.rows.before(text, &row, measure)
            };
            match next {
                Some(next) => row = next,
                // From the first line up is its beginning, from the last its end.
                None if passed == 0 => return (if down { text.len() } else { 0 }, goal),
                None => break,
            }
        }
        (self.rows.at_x(text, &row, goal, measure), goal)
    }

    /// Another caret in the row above or below.
    pub(super) fn add_caret(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let measure = self.measure(window, cx);
        let edge = if down {
            self.selections.last()
        } else {
            self.selections.first()
        };
        let Some(edge) = edge.copied() else {
            return;
        };
        let step = if down { Step::Down } else { Step::Up };
        let goal = self.goals.first().copied();
        let (at, goal) = self.vertical(step, edge.head, goal, &measure);
        let mut selections = self.selections.clone();
        selections.push(Selection::caret(at));
        self.select(selections, cx);
        self.goals = vec![goal; self.selections.len()];
    }

    pub fn select_columns(&mut self, way: Way, cx: &mut Context<Self>) {
        let now = self
            .block
            .filter(|block| self.of_block(*block) == self.selections);
        let block = now.unwrap_or_else(|| {
            let main = self.main();
            Block {
                from: self.corner(main.anchor),
                to: self.corner(main.head),
            }
        });
        let last = self.text().lines() as usize - 1;
        let wide = |row: usize| columns::width(&self.start_of_line(row), self.habits.width);
        let rows = block.rows();
        if rows.len() > MOST_CARETS {
            return;
        }
        let longest = rows.map(wide).max().unwrap_or_default();
        self.choose_block(block.moved(way, last, longest), cx);
    }

    pub(super) fn choose_block(&mut self, block: Block, cx: &mut Context<Self>) {
        if block.rows().len() > MOST_CARETS {
            return;
        }
        let selections = self.of_block(block);
        self.select(selections, cx);
        self.block = Some(block);
        let row = block.to.row as u64;
        let is_there = |at: &Selection| self.text().line_of(at.head) == row;
        self.main = self.selections.iter().position(is_there).unwrap_or(0);
    }

    fn start_of_line(&self, row: usize) -> String {
        let line = self.text().line(row as u64);
        let end = self.text().floor(line.start + COLUMNS).min(line.end);
        self.text().read(line.start..end)
    }

    pub(super) fn corner(&self, at: u64) -> Corner {
        let line = self.text().line_at(at);
        let near = self.text().floor(line.start + COLUMNS).min(at);
        Corner {
            row: self.text().line_of(at) as usize,
            column: columns::width(&self.text().read(line.start..near), self.habits.width),
        }
    }

    fn of_block(&self, block: Block) -> Vec<Selection> {
        let of_row = |row: usize| {
            let part = block.part(&self.start_of_line(row), self.habits.width);
            let start = self.text().line_start(row as u64);
            let (from, to) = (start + part.start as u64, start + part.end as u64);
            if block.is_reversed() {
                Selection {
                    anchor: to,
                    head: from,
                }
            } else {
                Selection {
                    anchor: from,
                    head: to,
                }
            }
        };
        block.rows().map(of_row).collect()
    }

    // Changing

    /// Do what a key asked for. Typing goes on in the same step of undo until
    /// it pauses, other changes are one each.
    pub(super) fn apply(&mut self, outcome: Outcome, goes_on: bool, cx: &mut Context<Self>) {
        if self.is_locked {
            return;
        }
        let paused = self.typed_at.is_none_or(|at| at.elapsed() >= PAUSE);
        if !goes_on || paused {
            self.document.close_step();
        }
        self.typed_at = goes_on.then(Instant::now);
        let before = self.selections.clone();
        self.document.edit(&outcome.edits, &before, &outcome.after);
        if !goes_on {
            self.document.close_step();
        }
        self.after_change(outcome.after, cx);
    }

    fn after_change(&mut self, selections: Vec<Selection>, cx: &mut Context<Self>) {
        let main = self.main;
        self.goals.clear();
        self.block = None;
        self.take(selections);
        self.main = main.min(self.selections.len() - 1);
        self.reveals = true;
        cx.emit(HugeEvent::Changed);
        cx.notify();
    }

    /// Changes that were worked out in the background.
    pub fn adopt(
        &mut self,
        changes: Vec<crate::huge::pieces::Change>,
        text: Text,
        cx: &mut Context<Self>,
    ) {
        let before = self.selections.clone();
        let at = text.floor(self.main().head.min(text.len()));
        let after = vec![Selection::caret(at)];
        self.document.close_step();
        self.document.adopt(changes, text, &before, &after);
        self.document.close_step();
        self.after_change(after, cx);
    }

    /// Replace one place, with what is selected then.
    pub fn replace(&mut self, range: Range<u64>, with: &str, cx: &mut Context<Self>) {
        let end = range.start + with.len() as u64;
        let outcome = Outcome {
            edits: vec![Edit::new(range, with)],
            after: vec![Selection::caret(end)],
        };
        self.apply(outcome, false, cx);
    }

    pub(super) fn type_letters(&mut self, letters: &str, cx: &mut Context<Self>) {
        let habits = Habits {
            pairs: config::settings(cx).auto_close,
            ..self.habits
        };
        let outcome = typing::typed(self.text(), &self.selections, letters, habits);
        self.apply(outcome, true, cx);
    }

    pub(super) fn enter(&mut self, enter: &Enter, cx: &mut Context<Self>) {
        let outcome = if enter.shift {
            typing::insert(&self.selections, "\n")
        } else {
            typing::new_line(self.text(), &self.selections, self.habits)
        };
        self.apply(outcome, true, cx);
    }

    pub(super) fn delete(&mut self, forward: bool, reach: Reach, cx: &mut Context<Self>) {
        let habits = Habits {
            pairs: config::settings(cx).auto_close,
            ..self.habits
        };
        let outcome = typing::delete(self.text(), &self.selections, forward, reach, habits);
        let goes_on = reach == Reach::Letter && self.selections.iter().all(Selection::is_empty);
        self.apply(outcome, goes_on, cx);
    }

    pub(super) fn tab(&mut self, out: bool, cx: &mut Context<Self>) {
        let outcome = if out {
            typing::indent(self.text(), &self.selections, true, self.habits)
        } else {
            typing::tab(self.text(), &self.selections, self.habits)
        };
        self.apply_or_refuse(outcome, cx);
    }

    pub(super) fn indent(&mut self, out: bool, cx: &mut Context<Self>) {
        let outcome = typing::indent(self.text(), &self.selections, out, self.habits);
        self.apply_or_refuse(outcome, cx);
    }

    fn apply_or_refuse(&mut self, outcome: Result<Outcome, &'static str>, cx: &mut Context<Self>) {
        match outcome {
            Ok(outcome) => self.apply(outcome, false, cx),
            Err(why) => cx.emit(HugeEvent::Refused(why.into())),
        }
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if let Some(selections) = Some(())
            .filter(|()| !self.is_locked)
            .and_then(|()| self.document.undo())
        {
            self.after_change(selections, cx);
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        if let Some(selections) = Some(())
            .filter(|()| !self.is_locked)
            .and_then(|()| self.document.redo())
        {
            self.after_change(selections, cx);
        }
    }

    pub fn run_on_lines(&mut self, command: LineCommand, cx: &mut Context<Self>) {
        let outcome = typing::on_lines(
            self.text(),
            self.main(),
            command,
            self.language,
            self.habits,
        );
        match outcome {
            Ok(Some(outcome)) => self.apply(outcome, false, cx),
            Ok(None) => {}
            Err(why) => cx.emit(HugeEvent::Refused(why.into())),
        }
    }

    // The clipboard

    pub fn copy(&mut self, cut: bool, cx: &mut Context<Self>) {
        // Without a selection the line of the caret goes, which in a file of
        // one long line is all of it.
        if typing::copied_size(self.text(), &self.selections) > COPIED {
            let why = "The selection is too large for the clipboard; up to 256 MB fit".into();
            cx.emit(HugeEvent::Refused(why));
            return;
        }
        let (copied, ranges) = typing::copied(self.text(), &self.selections);
        cx.write_to_clipboard(ClipboardItem::new_string(copied));
        if cut {
            let chosen: Vec<Selection> = ranges
                .into_iter()
                .map(|range| Selection {
                    anchor: range.start,
                    head: range.end,
                })
                .collect();
            self.apply(typing::insert(&chosen, ""), false, cx);
        }
    }

    pub fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let text = crate::text::encoding::normal(text);
        self.apply(typing::paste(&self.selections, &text), false, cx);
    }

    /// Put a text in place of what is selected.
    pub fn insert(&mut self, text: &str, cx: &mut Context<Self>) {
        self.apply(typing::insert(&self.selections, text), false, cx);
    }

    /// Paste with the indent of the line the caret is in.
    pub fn paste_indented(&mut self, cx: &mut Context<Self>) {
        let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let start = self.main().range().start;
        let line = self.text().line_at(start).start;
        let before = self
            .text()
            .read(line..self.text().floor(line + COLUMNS).min(start));
        let pasted = lines::indented_like(&pasted, lines::indent_of(&before));
        self.insert(&pasted, cx);
    }

    // Commands on what is around the caret

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.select_range(0..self.text().len(), cx);
        // The eye stays where it was.
        self.reveals = false;
    }

    pub fn select_line(&mut self, cx: &mut Context<Self>) {
        let range = self.main().range();
        let start = self.text().line_at(range.start).start;
        let end = self.text().line_at(range.end).end;
        self.select_range(start..self.text().floor(end + 1), cx);
    }

    /// The lines around the caret up to the next empty ones.
    pub fn select_block(&mut self, cx: &mut Context<Self>) {
        let head = self.main().head;
        let (start, near) = steps::around(self.text(), head..head, REACH);
        let found = super::editing::block_around(&near, (head - start) as usize);
        self.select_range(start + found.start as u64..start + found.end as u64, cx);
    }

    pub fn go_to_bracket(&mut self, cx: &mut Context<Self>) {
        let head = self.main().head;
        let (start, near) = steps::around(self.text(), head..head, REACH);
        if let Some(at) = super::editing::matching_bracket(&near, (head - start) as usize) {
            self.select(vec![Selection::caret(start + at as u64)], cx);
        }
    }

    /// A caret at the end of every selected line.
    pub fn split_selection(&mut self, cx: &mut Context<Self>) {
        let range = self.main().range();
        let first = self.text().line_of(range.start);
        let last = self.text().line_of(range.end);
        let last = last.min(first + MOST_CARETS as u64 - 1);
        let ends = (first..=last).map(|line| Selection::caret(self.text().line(line).end));
        let ends = ends.collect();
        self.select(ends, cx);
    }

    /// What is chosen, or the word at the caret, for a search of the same.
    pub fn chosen_word(&self) -> Range<u64> {
        let range = self.main().range();
        if range.is_empty() {
            search::word_at(self.text(), range.start)
        } else {
            range
        }
    }

    // Scrolling

    /// Put a row at the top. Above the first one is a little space.
    pub fn stand_at(&mut self, top: u64) {
        self.top = top;
        self.shift = if top == 0 { -PAD } else { 0. };
    }

    /// Scroll by pixels, down when they are more than nothing. `false` at an
    /// end of the text.
    pub(super) fn scroll_by(&mut self, pixels: f32, measure: &dyn Fn(char) -> f32) -> bool {
        let Some(height) = self.frame.as_ref().map(|frame| f32::from(frame.line)) else {
            return false;
        };
        let text = self.document.text();
        let mut row = self.rows.at(text, self.top, measure);
        let mut shift = self.shift + pixels;
        let mut is_free = true;
        while shift < 0. {
            match self.rows.before(text, &row, measure) {
                Some(before) => {
                    row = before;
                    shift += height;
                }
                None => {
                    is_free = shift > -PAD;
                    shift = shift.max(-PAD);
                    break;
                }
            }
        }
        while shift >= height {
            match self.rows.next(text, &row, measure) {
                Some(next) => {
                    row = next;
                    shift -= height;
                }
                // The last line can stand at the top, not higher.
                None => (shift, is_free) = (0., false),
            }
        }
        (self.top, self.shift) = (row.range.start, shift);
        is_free
    }

    /// Show the text at a share of its length, from 0 to 1.
    pub(super) fn scroll_to_share(&mut self, share: f64, measure: &dyn Fn(char) -> f32) {
        let text = self.document.text();
        let at = text.floor((text.len() as f64 * share.clamp(0., 1.)) as u64);
        let top = self.rows.at(text, at, measure).range.start;
        self.stand_at(top);
    }

    /// Bring the caret on the screen: just so far when it is near, to a third
    /// of the way down when it is not.
    pub(super) fn follow_caret(&mut self, visible: usize, measure: &dyn Fn(char) -> f32) {
        let text = self.document.text();
        let wanted = self.rows.at(text, self.main().head, measure);
        let mut row = self.rows.at(text, self.top, measure);
        if wanted.range.start < row.range.start
            || (wanted.range.start == row.range.start && self.shift > 0.)
        {
            for _ in 0..visible {
                if wanted == row {
                    self.stand_at(row.range.start);
                    return;
                }
                match self.rows.before(text, &row, measure) {
                    Some(before) => row = before,
                    None => break,
                }
            }
        } else {
            let mut behind = std::collections::VecDeque::new();
            for passed in 0..visible * 2 {
                behind.push_back(row.range.start);
                // One row more than is seen whole, so that the last one is.
                if behind.len() > visible.saturating_sub(1).max(1) {
                    behind.pop_front();
                }
                if wanted == row {
                    if passed + 1 >= visible {
                        self.stand_at(behind[0]);
                    }
                    return;
                }
                match self.rows.next(text, &row, measure) {
                    Some(next) => row = next,
                    None => break,
                }
            }
        }
        let top = self.above(&wanted, visible / 3, measure);
        self.stand_at(top);
    }

    fn above(&mut self, row: &Row, count: usize, measure: &dyn Fn(char) -> f32) -> u64 {
        let text = self.document.text();
        let mut row = row.clone();
        for _ in 0..count {
            match self.rows.before(text, &row, measure) {
                Some(before) => row = before,
                None => break,
            }
        }
        row.range.start
    }

    // Input methods

    /// The part of the text an input method is told about.
    fn near(&self) -> Range<u64> {
        let head = self.main().head;
        let line = self.text().line_at(head);
        let start = self.text().floor(head.saturating_sub(NEAR)).max(line.start);
        start..self.text().floor(head + NEAR).min(line.end)
    }

    fn units_before(&self, near: &Range<u64>, at: u64) -> usize {
        let at = at.clamp(near.start, near.end);
        self.text().read(near.start..at).encode_utf16().count()
    }

    fn place_of_units(&self, near: &Range<u64>, units: usize) -> u64 {
        let part = self.text().read(near.clone());
        let mut passed = 0;
        for (at, c) in part.char_indices() {
            if passed >= units {
                return near.start + at as u64;
            }
            passed += c.len_utf16();
        }
        near.end
    }

    fn range_of(&self, units: Range<usize>) -> Range<u64> {
        let near = self.near();
        self.place_of_units(&near, units.start)..self.place_of_units(&near, units.end)
    }
}

impl EntityInputHandler for HugeEditor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let found = self.range_of(range);
        let near = self.near();
        adjusted
            .replace(self.units_before(&near, found.start)..self.units_before(&near, found.end));
        Some(self.text().read(found))
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let near = self.near();
        let main = self.main();
        let range = main.range();
        Some(UTF16Selection {
            range: self.units_before(&near, range.start)..self.units_before(&near, range.end),
            reversed: main.head < main.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let near = self.near();
        let marked = self.marked.clone()?;
        Some(self.units_before(&near, marked.start)..self.units_before(&near, marked.end))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = range
            .map(|units| self.range_of(units))
            .or(self.marked.take());
        match place {
            Some(range) => {
                let chosen = [Selection {
                    anchor: range.start,
                    head: range.end,
                }];
                self.apply(typing::insert(&chosen, text), true, cx);
            }
            None => self.type_letters(text, cx),
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = range
            .map(|units| self.range_of(units))
            .or(self.marked.take())
            .unwrap_or_else(|| self.main().range());
        let chosen = [Selection {
            anchor: place.start,
            head: place.end,
        }];
        self.apply(typing::insert(&chosen, text), true, cx);
        if self.is_locked {
            return;
        }
        let marked = place.start..place.start + text.len() as u64;
        self.marked = Some(marked.clone()).filter(|marked| !marked.is_empty());
        if let Some(selected) = selected {
            let place = |units: usize| self.place_of_units(&marked, units);
            self.selections = vec![Selection {
                anchor: place(selected.start),
                head: place(selected.end),
            }];
            self.main = 0;
        }
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_of(range);
        self.frame.as_ref()?.place(range.start)
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let at = self.frame.as_ref()?.at(point)?;
        let near = self.near();
        Some(self.units_before(&near, at))
    }
}

//! How the editor of a file that is read in parts looks and answers to the
//! mouse and the keys. Only the rows on the screen are read, wrapped and drawn.

use super::config;
use super::huge_editor::{Drag, HugeEditor, Step, Unit};
use super::overlay::blink;
use super::theme::{self, hsla, mono, palette};
use crate::huge::document::Selection;
use crate::huge::rows::{Row, Shape, Shown, Start};
use crate::huge::typing::Reach;
use crate::huge::{search, steps};
use crate::text::columns::Block;
use gpui_kit::base::actions::{SelectDown, SelectLeft, SelectRight, SelectUp};
use gpui_kit::base::input::{
    AddCursorAbove, AddCursorBelow, Backspace, Copy, Cut, Delete, DeleteToBeginningOfLine,
    DeleteToEndOfLine, DeleteToNextWordEnd, DeleteToPreviousWordStart, Enter, Indent, IndentInline,
    MoveDown, MoveEnd, MoveHome, MoveLeft, MovePageDown, MovePageUp, MoveRight, MoveToEnd,
    MoveToEndOfLine, MoveToNextWord, MoveToPreviousWord, MoveToStart, MoveToStartOfLine, MoveUp,
    Outdent, OutdentInline, Paste, Redo, SelectAll, SelectToEnd, SelectToEndOfLine,
    SelectToNextWordEnd, SelectToPreviousWordStart, SelectToStart, SelectToStartOfLine, Undo,
};
use gpui_kit::*;
use std::ops::Range;
use std::time::{Duration, Instant};

/// The space beside the line numbers.
const GAP: Pixels = px(12.);
/// The scrollbar with the space around it.
const BAR: Pixels = px(14.);
const THUMB: Pixels = px(8.);
/// The thumb of a text of any length can be taken hold of.
const LEAST_THUMB: Pixels = px(36.);
/// The part of the way the text goes in this time when it scrolls.
const GLIDE: f32 = 0.045;
/// How often the text moves on while the mouse is held outside of it.
const DRAG: Duration = Duration::from_millis(30);
/// The search looks only at what is on the screen, and never at more.
const SEARCHED: u64 = 1024 * 1024;

/// A row as it was drawn.
pub(super) struct Drawn {
    pub row: Row,
    top: Pixels,
    start: Start,
    shown: Shown,
    shaped: ShapedLine,
    /// The end of the part that is drawn.
    end: u64,
}

/// What was on the screen last, to find places by the mouse.
pub(super) struct Frame {
    bounds: Bounds<Pixels>,
    text: Bounds<Pixels>,
    pub line: Pixels,
    left: Pixels,
    rows: Vec<Drawn>,
    thumb: Option<Bounds<Pixels>>,
}

impl Frame {
    /// The rows a page has.
    pub fn page(&self) -> usize {
        (self.text.size.height / self.line) as usize
    }

    fn x_of(&self, drawn: &Drawn, at: u64) -> Pixels {
        let inside = at.clamp(drawn.start.at, drawn.end) - drawn.start.at;
        let x = drawn.shaped.x_for_index(drawn.shown.drawn(inside as usize));
        self.text.left() - self.left + px(drawn.start.x) + x
    }

    fn row_of(&self, at: u64) -> Option<&Drawn> {
        self.rows.iter().find(|drawn| {
            let range = &drawn.row.range;
            range.contains(&at) || (at == range.end && drawn.row.is_last())
        })
    }

    /// Where a place is on the screen, if it is.
    pub fn place(&self, at: u64) -> Option<Bounds<Pixels>> {
        let drawn = self.row_of(at)?;
        let origin = point(self.x_of(drawn, at), drawn.top);
        Some(Bounds::new(origin, size(px(2.), self.line)))
    }

    /// The place under a point; above and below the text in its first and its
    /// last row.
    pub fn at(&self, point: Point<Pixels>) -> Option<u64> {
        let under = |drawn: &&Drawn| point.y < drawn.top + self.line;
        let drawn = self.rows.iter().find(under).or(self.rows.last())?;
        let x = point.x - self.text.left() + self.left - px(drawn.start.x);
        let inside = drawn.shown.read(drawn.shaped.closest_index_for_x(x));
        let at = drawn.start.at + inside as u64;
        let range = &drawn.row.range;
        if at == range.end && !drawn.row.is_last() {
            // Behind the last letter of a row that goes on is the next row.
            let last = drawn.shown.text.chars().next_back();
            return Some(at - last.map_or(0, char::len_utf8) as u64);
        }
        Some(at)
    }
}

/// What is painted in one frame, from the back to the front.
struct Picture {
    /// Behind the numbers as well.
    ground: Vec<PaintQuad>,
    quads: Vec<PaintQuad>,
    numbers: Vec<(Point<Pixels>, ShapedLine)>,
    rows: Vec<(Point<Pixels>, ShapedLine)>,
    carets: Vec<Bounds<Pixels>>,
    front: Vec<PaintQuad>,
    text: Bounds<Pixels>,
    line: Pixels,
    /// How much of the carets is seen.
    seen: f32,
}

impl HugeEditor {
    /// Work out the rows that are on the screen, and everything around them.
    fn lay_out(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Picture {
        let settings = config::settings(cx).clone();
        let p = palette(cx);
        let measure = self.measure(window, cx);
        let letters = Letters {
            font: font(mono(cx)),
            size: px(settings.font_size as f32),
        };
        let line = px(settings.line_height as f32);
        let cell = measure('m');
        // Digits for the lines that are not counted yet, so that the text
        // doesn't move to the right while the file is looked through.
        let share = self.text().original().share().max(0.001);
        let lines = (self.text().lines() as f64 / f64::from(share)) as u64;
        let small = Letters {
            size: (letters.size - px(1.)).max(px(8.)),
            ..letters.clone()
        };
        let digit = letters.size_of('0', small.size, window);
        let digits = lines.max(1).ilog10().max(2) + 1;
        let gutter = digit * digits as f32 + GAP * 2.;
        let text = Bounds::new(
            point(bounds.left() + gutter, bounds.top()),
            size(
                (bounds.size.width - gutter - BAR).max(px(20.)),
                bounds.size.height,
            ),
        );
        self.rows.prepare(
            self.document.version(),
            Shape {
                wrap: settings.word_wrap.then(|| f32::from(text.size.width)),
                cell,
                tab: self.habits.width,
                font: settings.font_size as f32,
            },
        );
        let visible = (text.size.height / line).floor().max(1.) as usize;
        if std::mem::take(&mut self.reveals) && self.drag.is_none() {
            self.follow_caret(visible, &measure);
            self.follow_column(text.size.width.into(), &measure);
        }
        if settings.word_wrap {
            self.left = 0.;
        }
        let rows = self.drawn_rows(text, line, &letters, &measure, window, cx);
        let frame = Frame {
            bounds,
            text,
            line,
            left: px(self.left),
            rows,
            thumb: None,
        };
        let mut picture = Picture {
            ground: Vec::new(),
            quads: Vec::new(),
            numbers: Vec::new(),
            rows: Vec::new(),
            carets: Vec::new(),
            front: Vec::new(),
            text,
            line,
            seen: 1.,
        };
        for column in settings.ruler_columns() {
            let x = text.left() - frame.left + px(cell) * column as f32;
            let ruler = Bounds::new(point(x, text.top()), size(px(1.), text.size.height));
            picture.quads.push(fill(ruler, hsla(p.guide)));
        }
        self.draw_grounds(&frame, &mut picture, cx);
        let here = self.text().line_of(self.main().head);
        for drawn in &frame.rows {
            if drawn.row.is_first() {
                let is_here = drawn.row.number == here;
                let colour = hsla(if is_here { p.text } else { p.gutter });
                let number = (drawn.row.number + 1).to_string();
                let shaped = small.shape(&number, colour, window);
                let x = text.left() - GAP - shaped.width;
                picture.numbers.push((point(x, drawn.top), shaped));
            }
            if settings.show_whitespace {
                draw_spaces(&frame, drawn, hsla(p.guide), &mut picture.front);
            }
            let x = text.left() - frame.left + px(drawn.start.x);
            picture
                .rows
                .push((point(x, drawn.top), drawn.shaped.clone()));
        }
        if self.focus.is_focused(window) && window.is_window_active() && !self.is_locked {
            picture.carets = self
                .selections
                .iter()
                .filter_map(|selection| frame.place(selection.head))
                .collect();
            let smooth = settings.smooth && !cx.reduce_motion();
            picture.seen = self.draw_caret(&frame, smooth, &mut picture.carets, window, cx);
        }
        let thumb = self.thumb(&frame);
        if let (Some(marks), Some(_)) = (&self.marks, thumb) {
            let height = bounds.size.height - px(2.);
            for share in marks.shares() {
                let place = point(bounds.right() - px(4.), bounds.top() + height * share);
                let mark = Bounds::new(place, size(px(4.), px(2.)));
                picture.front.push(fill(mark, hsla(p.muted).opacity(0.6)));
            }
        }
        if let Some(thumb) = thumb {
            let is_held = matches!(self.drag, Some(Drag::Bar(_)));
            let ink = hsla(p.muted).opacity(if is_held { 0.8 } else { 0.45 });
            picture
                .front
                .push(fill(thumb, ink).corner_radii(THUMB / 2.));
        }
        self.frame = Some(Frame { thumb, ..frame });
        picture
    }

    fn drawn_rows(
        &mut self,
        area: Bounds<Pixels>,
        line: Pixels,
        letters: &Letters,
        measure: &dyn Fn(char) -> f32,
        window: &mut Window,
        cx: &App,
    ) -> Vec<Drawn> {
        let p = palette(cx);
        let mut found = Vec::new();
        // The text can be shorter than it was.
        self.top = self.top.min(self.text().len());
        let text = self.document.text();
        let mut row = self.rows.at(text, self.top, measure);
        let mut top = area.top() - px(self.shift.min(line.into()));
        let most = (area.size.width / px(self.rows.shape.cell.max(1.))) as usize + 4;
        while top < area.bottom() {
            let start = self.rows.window(text, &row, self.left, measure);
            let mut end = row.range.end;
            if self.rows.shape.wrap.is_none() {
                // Four bytes are the longest letter.
                end = end.min(text.floor(start.at + most as u64 * 4));
            }
            let mut part = text.read(start.at..end);
            if self.rows.shape.wrap.is_none()
                && let Some((cut, _)) = part.char_indices().nth(most)
            {
                part.truncate(cut);
                end = start.at + cut as u64;
            }
            let shown = Shown::new(&part, self.habits.width, start.column);
            let shaped = letters.shape_signs(&shown.text, hsla(p.text), hsla(p.change), window);
            let next = self.rows.next(text, &row, measure);
            found.push(Drawn {
                row,
                top,
                start,
                shown,
                shaped,
                end,
            });
            top += line;
            match next {
                Some(next) => row = next,
                None => break,
            }
        }
        found
    }

    /// The line of the caret, the matches and the selections.
    fn draw_grounds(&mut self, frame: &Frame, picture: &mut Picture, cx: &App) {
        let p = palette(cx);
        let main = self.main();
        if self.selections.len() == 1 && main.is_empty() {
            let here = self.text().line_of(main.head);
            for drawn in frame.rows.iter().filter(|drawn| drawn.row.number == here) {
                let row = Bounds::new(
                    point(frame.bounds.left(), drawn.top),
                    size(frame.bounds.size.width - BAR, frame.line),
                );
                picture.ground.push(fill(row, hsla(p.current)));
            }
        }
        let mut mark = |range: Range<u64>, colour: Hsla, is_framed: bool| {
            for drawn in &frame.rows {
                let row = &drawn.row;
                let goes_on = range.end > row.range.end && row.is_last();
                if range.start > drawn.end || range.end < drawn.start.at {
                    continue;
                }
                let from = frame.x_of(drawn, range.start.max(drawn.start.at));
                let mut to = frame.x_of(drawn, range.end.min(drawn.end));
                if goes_on && drawn.end == row.range.end {
                    // The end of the line is chosen, too.
                    to += px(self.rows.shape.cell * 0.6);
                }
                if to <= from {
                    continue;
                }
                let part = Bounds::new(point(from, drawn.top), size(to - from, frame.line));
                let quad = if is_framed {
                    outline(part, colour, BorderStyle::Solid).corner_radii(px(2.))
                } else {
                    fill(part, colour).corner_radii(px(2.))
                };
                picture.quads.push(quad);
            }
        };
        if let Some(colour) = theme::trailing() {
            for drawn in frame.rows.iter().filter(|drawn| drawn.row.is_last()) {
                let part = &drawn.shown.text;
                let blank = part.len() - part.trim_end().len();
                if blank > 0 && drawn.end == drawn.row.range.end {
                    let start = drawn.start.at + drawn.shown.read(part.len() - blank) as u64;
                    mark(start..drawn.end, colour, false);
                }
            }
        }
        for hit in self.hits_on(&frame.rows) {
            mark(hit, hsla(p.select), false);
        }
        for selection in self.selections.iter().filter(|one| !one.is_empty()) {
            mark(selection.range(), hsla(p.select), false);
        }
        if let Some(hit) = &self.hit {
            mark(hit.clone(), hsla(p.accent), true);
        }
    }

    /// The matches of the search that are on the screen.
    fn hits_on(&self, rows: &[Drawn]) -> Vec<Range<u64>> {
        let (Some(regex), Some(first), Some(last)) = (&self.wanted, rows.first(), rows.last())
        else {
            return Vec::new();
        };
        let within = self.within.clone().unwrap_or(0..self.text().len());
        // Without wrapping a row can be endless, and only a part of it is here.
        let parts: Vec<Range<u64>> = if last.end - first.start.at < SEARCHED {
            std::iter::once(first.start.at..last.end).collect()
        } else {
            rows.iter().map(|drawn| drawn.start.at..drawn.end).collect()
        };
        let mut found = Vec::new();
        for part in parts {
            // A match can begin before the screen and end behind it.
            let from = self.text().floor(part.start.saturating_sub(1024));
            let to = self.text().floor(part.end + 1024);
            let near = self.text().read(from..to);
            let hits = regex.find_iter(&near).filter(|hit| !hit.is_empty());
            found.extend(
                hits.map(|hit| from + hit.start() as u64..from + hit.end() as u64)
                    .filter(|hit| hit.start >= within.start && hit.end <= within.end),
            );
        }
        found
    }

    fn thumb(&self, frame: &Frame) -> Option<Bounds<Pixels>> {
        let length = self.text().len();
        let (first, last) = (frame.rows.first()?, frame.rows.last()?);
        if first.row.range.start == 0 && last.row.range.end == length && self.shift <= 0. {
            return None;
        }
        let height = f32::from(frame.bounds.size.height);
        let seen = (last.row.range.end - first.row.range.start) as f64 / length.max(1) as f64;
        let thumb = (height * seen as f32).clamp(LEAST_THUMB.into(), height);
        let share = first.row.range.start as f64 / length.max(1) as f64;
        let top = frame.bounds.top() + px((height - thumb) * share as f32);
        Some(Bounds::new(
            point(frame.bounds.right() - (BAR + THUMB) / 2., top),
            size(THUMB, px(thumb)),
        ))
    }

    /// Bring the caret on the screen sideways.
    fn follow_column(&mut self, width: f32, measure: &dyn Fn(char) -> f32) {
        if self.rows.shape.wrap.is_some() {
            return;
        }
        let head = self.main().head;
        let text = self.document.text();
        let row = self.rows.at(text, head, measure);
        let x = self.rows.x_of(text, &row, head, measure);
        let room = self.rows.shape.cell * 4.;
        if x < self.left + room {
            self.left = (x - room).max(0.);
        } else if x > self.left + width - room {
            self.left = x - width + room;
        }
    }

    /// Move the caret on its way to where it stands, as in the other editor.
    /// Returns how much of it is seen now, and asks for a new frame when that
    /// changes.
    fn draw_caret(
        &mut self,
        frame: &Frame,
        smooth: bool,
        carets: &mut [Bounds<Pixels>],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> f32 {
        let Some(place) = frame.place(self.main().head) else {
            return 1.;
        };
        let now = Instant::now();
        // It glides only over a text that stands still.
        let scrolled = (self.top, self.shift, self.left);
        let stands = std::mem::replace(&mut self.scrolled, scrolled) == scrolled;
        let reach = if smooth && stands && carets.len() < 2 {
            frame.line
        } else {
            px(0.)
        };
        let (at, moving) = self.caret.glide(place.origin, reach, now);
        if moving && reach > px(0.) {
            if let [caret] = carets {
                caret.origin = at;
            }
            window.request_animation_frame();
        }
        let (seen, next) = blink(self.caret.since(now));
        if let Some(wait) = next {
            if smooth && wait < DRAG {
                window.request_animation_frame();
            } else {
                self.caret.wake = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(wait).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                }));
            }
        }
        if smooth { seen } else { seen.round() }
    }

    // The mouse

    fn pressed(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some(frame) = &self.frame else {
            return;
        };
        if event.position.x > frame.bounds.right() - BAR
            && let Some(thumb) = frame.thumb
        {
            let held = if thumb.contains(&point(thumb.center().x, event.position.y)) {
                event.position.y - thumb.top()
            } else {
                thumb.size.height / 2.
            };
            self.drag = Some(Drag::Bar(held));
            self.dragged(event.position, window, cx);
            return;
        }
        let Some(at) = frame.at(event.position) else {
            return;
        };
        if event.modifiers.alt {
            let corner = self.corner(at);
            let mut selections = self.selections.clone();
            selections.push(Selection::caret(at));
            self.select(selections, cx);
            self.drag = Some(Drag::Columns(corner));
            return;
        }
        let unit = match event.click_count {
            0 | 1 => Unit::Letter,
            2 => Unit::Word,
            _ => Unit::Line,
        };
        let range = self.unit_at(unit, at);
        if event.modifiers.shift {
            let anchor = self.main().anchor;
            self.drag = Some(Drag::Text(Unit::Letter, anchor..anchor));
            self.select(vec![Selection { anchor, head: at }], cx);
        } else {
            self.drag = Some(Drag::Text(unit, range.clone()));
            self.select_range(range, cx);
        }
    }

    fn unit_at(&self, unit: Unit, at: u64) -> Range<u64> {
        match unit {
            Unit::Letter => at..at,
            Unit::Word => {
                let word = search::word_at(self.text(), at);
                if word.is_empty() {
                    at..steps::next_letter(self.text(), at).min(self.text().line_at(at).end)
                } else {
                    word
                }
            }
            Unit::Line => {
                let line = self.text().line_at(at);
                line.start..self.text().floor(line.end + 1)
            }
        }
    }

    fn dragged(&mut self, to: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(drag), Some(frame)) = (self.drag.clone(), &self.frame) else {
            return;
        };
        if let Drag::Bar(held) = drag {
            let room = frame.bounds.size.height
                - frame.thumb.map_or(LEAST_THUMB, |thumb| thumb.size.height);
            let way = to.y - held - frame.bounds.top();
            let measure = self.measure(window, cx);
            self.scroll_to_share(f64::from(way / room.max(px(1.))), &measure);
            cx.notify();
            return;
        }
        let Some(at) = frame.at(to) else {
            return;
        };
        match drag {
            Drag::Text(unit, first) => {
                let here = self.unit_at(unit, at);
                let selection = if at < first.start {
                    Selection {
                        anchor: first.end,
                        head: here.start,
                    }
                } else {
                    Selection {
                        anchor: first.start,
                        head: here.end.max(first.end),
                    }
                };
                self.select(vec![selection], cx);
            }
            Drag::Columns(from) => {
                let to = self.corner(at);
                self.choose_block(Block { from, to }, cx);
            }
            Drag::Bar(_) => {}
        }
    }

    /// While the mouse is held above or below the text, it goes on that way.
    fn drag_on(&mut self, to: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(frame) = &self.frame else {
            return;
        };
        let over = if to.y < frame.text.top() {
            to.y - frame.text.top()
        } else if to.y > frame.text.bottom() {
            to.y - frame.text.bottom()
        } else {
            return;
        };
        if matches!(self.drag, None | Some(Drag::Bar(_))) {
            return;
        }
        let measure = self.measure(window, cx);
        self.scroll_by(f32::from(over).clamp(-200., 200.), &measure);
        self.dragged(to, window, cx);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(DRAG).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let still = window.mouse_position();
                if still == to {
                    this.drag_on(to, window, cx);
                }
            });
        })
        .detach();
    }

    fn wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let settings = config::settings(cx);
        let (zooms, smooth) = (
            settings.wheel_zoom && event.modifiers.secondary(cx),
            settings.smooth && !cx.reduce_motion(),
        );
        let line = px(settings.line_height as f32);
        let delta = event.delta.pixel_delta(line);
        cx.stop_propagation();
        if zooms {
            let step = if delta.y > px(0.) { 1 } else { -1 };
            config::update(cx, |settings| settings.zoom(step));
            return;
        }
        let sideways = if event.modifiers.shift && delta.x == px(0.) {
            delta.y
        } else {
            delta.x
        };
        if sideways != px(0.) && self.rows.shape.wrap.is_none() {
            let widest = self.frame.iter().flat_map(|frame| &frame.rows);
            let widest = widest.fold(0.0_f32, |most, drawn| {
                most.max(drawn.start.x + f32::from(drawn.shaped.width))
            });
            self.left = (self.left - f32::from(sideways)).clamp(0., widest.max(0.));
            cx.notify();
            if event.modifiers.shift {
                return;
            }
        }
        let way = -f32::from(delta.y);
        if smooth && matches!(event.delta, ScrollDelta::Lines(_)) {
            self.way += way;
            if self.gliding.is_none() {
                self.gliding = Some(Instant::now());
                self.glide(window, cx);
            }
        } else {
            let measure = self.measure(window, cx);
            self.scroll_by(way, &measure);
        }
        cx.notify();
    }

    /// Go a part of the way that is left, frame after frame.
    fn glide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.on_next_frame(window, |this, window, cx| {
            let Some(last) = this.gliding else {
                return;
            };
            let passed = last.elapsed().as_secs_f32();
            this.gliding = Some(Instant::now());
            let part = 1. - (-passed / GLIDE).exp();
            let step = if this.way.abs() < 1. {
                this.way
            } else {
                this.way * part
            };
            let measure = this.measure(window, cx);
            let is_free = this.scroll_by(step, &measure);
            this.way -= step;
            if this.way == 0. || !is_free {
                (this.way, this.gliding) = (0., None);
            } else {
                this.glide(window, cx);
            }
            cx.notify();
        });
    }
}

/// The font of the code in one size.
#[derive(Clone)]
struct Letters {
    font: Font,
    size: Pixels,
}

impl Letters {
    fn run(&self, length: usize, colour: Hsla) -> TextRun {
        TextRun {
            len: length,
            font: self.font.clone(),
            color: colour,
            background_color: None,
            underline: None,
            strikethrough: None,
        }
    }

    fn shape(&self, text: &str, colour: Hsla, window: &Window) -> ShapedLine {
        let run = self.run(text.len(), colour);
        window
            .text_system()
            .shape_line(text.to_string().into(), self.size, &[run], None)
    }

    /// The signs for what has no shape stand out.
    fn shape_signs(&self, text: &str, ink: Hsla, signs: Hsla, window: &Window) -> ShapedLine {
        let is_sign = |c: char| ('\u{2400}'..='\u{2421}').contains(&c);
        if !text.contains(is_sign) {
            return self.shape(text, ink, window);
        }
        let mut runs = Vec::new();
        let mut start = 0;
        for (at, sign) in text.match_indices(is_sign) {
            if at > start {
                runs.push(self.run(at - start, ink));
            }
            runs.push(self.run(sign.len(), signs));
            start = at + sign.len();
        }
        if start < text.len() {
            runs.push(self.run(text.len() - start, ink));
        }
        window
            .text_system()
            .shape_line(text.to_string().into(), self.size, &runs, None)
    }

    fn size_of(&self, c: char, size: Pixels, window: &Window) -> Pixels {
        let one = Letters {
            size,
            ..self.clone()
        };
        one.shape(&c.to_string(), black(), window).width
    }
}

/// A dot in every space and a line in every tab.
fn draw_spaces(frame: &Frame, drawn: &Drawn, colour: Hsla, quads: &mut Vec<PaintQuad>) {
    let x = |at: usize| {
        frame.text.left() - frame.left + px(drawn.start.x) + drawn.shaped.x_for_index(at)
    };
    let middle = drawn.top + frame.line / 2.;
    let dot = px(2.);
    for (at, _) in drawn.shown.text.match_indices(' ') {
        let (from, to) = (x(at), x(at + 1));
        if to > frame.text.right() {
            break;
        }
        let place = point((from + to - dot) / 2., middle - dot / 2.);
        quads.push(fill(Bounds::new(place, size(dot, dot)), colour).corner_radii(dot / 2.));
    }
}

impl Render for HugeEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let focus = self.focus.clone();
        let _ = window;
        let body = div()
            .id("huge-editor")
            .debug_selector(|| "huge".into())
            .key_context("Input")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .cursor_text()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::pressed))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if event.pressed_button == Some(MouseButton::Left) && this.drag.is_some() {
                    this.dragged(event.position, window, cx);
                    this.drag_on(event.position, window, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.released(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.released(cx)),
            )
            .on_scroll(cx.listener(Self::wheel));
        moving(changing(body, cx), cx)
            .child(
                canvas(
                    {
                        let view = view.clone();
                        move |bounds, window, cx| {
                            view.update(cx, |this, cx| this.lay_out(bounds, window, cx))
                        }
                    },
                    move |bounds, picture, window, cx| {
                        let handler = ElementInputHandler::new(bounds, view.clone());
                        window.handle_input(&focus, handler, cx);
                        paint(bounds, picture, window, cx);
                    },
                )
                .size_full(),
            )
            .child(
                // Over the scrollbar the mouse is no text cursor.
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .h_full()
                    .w(BAR)
                    .cursor_default(),
            )
    }
}

impl HugeEditor {
    fn released(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            cx.notify();
        }
    }
}

fn paint(bounds: Bounds<Pixels>, picture: Picture, window: &mut Window, cx: &mut App) {
    let caret = hsla(palette(cx).accent).opacity(picture.seen);
    let line = picture.line;
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        for quad in picture.ground {
            window.paint_quad(quad);
        }
        for (origin, shaped) in picture.numbers {
            let _ = shaped.paint(origin, line, TextAlign::Left, None, window, cx);
        }
        let area = Bounds::new(
            picture.text.origin,
            size(picture.text.size.width + BAR, picture.text.size.height),
        );
        window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
            for quad in picture.quads {
                window.paint_quad(quad);
            }
            for (origin, shaped) in picture.rows {
                let _ = shaped.paint(origin, line, TextAlign::Left, None, window, cx);
            }
            for place in picture.carets {
                window.paint_quad(fill(place, caret));
            }
            for quad in picture.front {
                window.paint_quad(quad);
            }
        });
    });
}

type Body = Stateful<Div>;

/// The keys that move the carets.
fn moving(body: Body, cx: &mut Context<HugeEditor>) -> Body {
    macro_rules! steps {
        ($body:expr, $($action:ident => $step:expr, $selects:expr;)*) => {
            $body$(.on_action(cx.listener(|this: &mut HugeEditor, _: &$action, window, cx| {
                this.go($step, $selects, window, cx);
            })))*
        };
    }
    steps! { body,
        MoveLeft => Step::Left, false;
        MoveRight => Step::Right, false;
        MoveUp => Step::Up, false;
        MoveDown => Step::Down, false;
        MovePageUp => Step::PageUp, false;
        MovePageDown => Step::PageDown, false;
        MoveHome => Step::Home, false;
        MoveEnd => Step::End, false;
        MoveToStartOfLine => Step::Home, false;
        MoveToEndOfLine => Step::End, false;
        MoveToStart => Step::Start, false;
        MoveToEnd => Step::Finish, false;
        MoveToPreviousWord => Step::WordLeft, false;
        MoveToNextWord => Step::WordRight, false;
        SelectLeft => Step::Left, true;
        SelectRight => Step::Right, true;
        SelectUp => Step::Up, true;
        SelectDown => Step::Down, true;
        SelectToStartOfLine => Step::Home, true;
        SelectToEndOfLine => Step::End, true;
        SelectToStart => Step::Start, true;
        SelectToEnd => Step::Finish, true;
        SelectToPreviousWordStart => Step::WordLeft, true;
        SelectToNextWordEnd => Step::WordRight, true;
    }
    .on_action(cx.listener(|this, _: &AddCursorAbove, window, cx| {
        this.add_caret(false, window, cx);
    }))
    .on_action(cx.listener(|this, _: &AddCursorBelow, window, cx| {
        this.add_caret(true, window, cx);
    }))
    .on_action(cx.listener(|this, _: &SelectAll, _, cx| this.select_all(cx)))
}

/// The keys that change the text.
fn changing(body: Body, cx: &mut Context<HugeEditor>) -> Body {
    macro_rules! acts {
        ($body:expr, $($action:ident => |$this:ident, $cx:ident| $act:expr;)*) => {
            $body$(.on_action(cx.listener(|$this: &mut HugeEditor, _: &$action, _, $cx| $act)))*
        };
    }
    acts! { body,
        Backspace => |this, cx| this.delete(false, Reach::Letter, cx);
        Delete => |this, cx| this.delete(true, Reach::Letter, cx);
        DeleteToPreviousWordStart => |this, cx| this.delete(false, Reach::Word, cx);
        DeleteToNextWordEnd => |this, cx| this.delete(true, Reach::Word, cx);
        DeleteToBeginningOfLine => |this, cx| this.delete(false, Reach::Line, cx);
        DeleteToEndOfLine => |this, cx| this.delete(true, Reach::Line, cx);
        IndentInline => |this, cx| this.tab(false, cx);
        OutdentInline => |this, cx| this.tab(true, cx);
        Indent => |this, cx| this.indent(false, cx);
        Outdent => |this, cx| this.indent(true, cx);
        Undo => |this, cx| this.undo(cx);
        Redo => |this, cx| this.redo(cx);
        Copy => |this, cx| this.copy(false, cx);
        Cut => |this, cx| this.copy(true, cx);
        Paste => |this, cx| this.paste(cx);
    }
    .on_action(cx.listener(|this, enter: &Enter, _, cx| this.enter(enter, cx)))
}

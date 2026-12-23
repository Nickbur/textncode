//! A comparison small beside its texts (spec 8.3): where something was removed
//! and added, what the lines look like, and the part on the screen. Unlike the
//! minimap of a file it never scrolls: every change is in sight.

use super::diff_sides::CONTEXT;
use super::minimap::{BAR, LINE, WIDTH, words};
use super::theme::{Palette, hsla, mono, palette, u};
use super::{Drag, Workbench, config};
use crate::git::diff::Change;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::diff::{DiffLinePosition, DiffSide, DiffState};
use gpui_kit::*;
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

/// A change stays visible on the map of the longest file.
const LEAST: f32 = 2.;
/// Fewer unchanged lines than this are shown instead of folded, as the view
/// does it.
const WORTH_FOLDING: usize = 2;

/// A text that is asked for its lines by their number.
#[derive(Default)]
struct Lines {
    text: Arc<String>,
    starts: Vec<usize>,
}

impl Lines {
    fn new(text: Arc<String>) -> Lines {
        let after = text.match_indices('\n').map(|(at, _)| at + 1);
        let starts = std::iter::once(0).chain(after);
        let starts = starts.filter(|start| *start < text.len()).collect();
        Lines { text, starts }
    }

    fn get(&self, line: usize) -> &str {
        let Some(start) = self.starts.get(line) else {
            return "";
        };
        let end = self.starts.get(line + 1).copied();
        self.text[*start..end.unwrap_or(self.text.len())].trim_end_matches(['\n', '\r'])
    }
}

/// How a change is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    Changed,
    Moved,
    /// It is there, and the comparison leaves it out.
    Quiet,
}

/// Lines that stand beside each other: the same on both sides, or a change.
#[derive(Debug, PartialEq, Eq)]
struct Block {
    old: Range<usize>,
    new: Range<usize>,
    changed: bool,
    tone: Tone,
    /// The row it begins at, in two columns and in one.
    at: [usize; 2],
}

impl Block {
    fn rows(&self, inline: bool) -> usize {
        match (self.changed, inline) {
            (true, true) => self.old.len() + self.new.len(),
            _ => self.old.len().max(self.new.len()),
        }
    }

    fn start(&self, inline: bool) -> usize {
        self.at[usize::from(inline)]
    }

    /// The lines of a row that is `at` rows below the beginning.
    fn lines(&self, at: usize, inline: bool) -> (Option<usize>, Option<usize>) {
        let of = |lines: &Range<usize>, at: usize| (at < lines.len()).then(|| lines.start + at);
        if self.changed && inline {
            let below = at.checked_sub(self.old.len());
            return (of(&self.old, at), below.and_then(|at| of(&self.new, at)));
        }
        (of(&self.old, at), of(&self.new, at))
    }
}

/// How the view shows the comparison.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Shape {
    pub inline: bool,
    /// Nothing is folded.
    pub whole: bool,
}

/// Both texts and how they stand beside each other.
#[derive(Default)]
pub(super) struct DiffMap {
    old: Lines,
    new: Lines,
    blocks: Vec<Block>,
}

impl DiffMap {
    pub fn new(old: Arc<String>, new: Arc<String>, changes: Vec<(Change, Tone)>) -> DiffMap {
        let (old, new) = (Lines::new(old), Lines::new(new));
        let mut blocks: Vec<Block> = Vec::with_capacity(changes.len() * 2 + 1);
        let mut add = |old: Range<usize>, new: Range<usize>, tone: Option<Tone>| {
            if old.is_empty() && new.is_empty() {
                return;
            }
            let at = blocks.last().map_or([0, 0], |last| {
                [false, true].map(|inline| last.start(inline) + last.rows(inline))
            });
            blocks.push(Block {
                old,
                new,
                changed: tone.is_some(),
                tone: tone.unwrap_or(Tone::Quiet),
                at,
            });
        };
        let (mut old_at, mut new_at) = (0, 0);
        for (change, tone) in changes {
            add(old_at..change.old.start, new_at..change.new.start, None);
            (old_at, new_at) = (change.old.end, change.new.end);
            add(change.old, change.new, Some(tone));
        }
        add(
            old_at..old.starts.len().max(old_at),
            new_at..new.starts.len().max(new_at),
            None,
        );
        DiffMap { old, new, blocks }
    }

    fn rows(&self, inline: bool) -> usize {
        self.blocks
            .last()
            .map_or(0, |last| last.start(inline) + last.rows(inline))
    }

    fn block_at(&self, row: usize, inline: bool) -> Option<(usize, &Block)> {
        let next = self
            .blocks
            .partition_point(|block| block.start(inline) <= row);
        let index = next.checked_sub(1)?;
        Some((index, &self.blocks[index]))
    }

    fn lines_of(&self, row: usize, inline: bool) -> (Option<usize>, Option<usize>) {
        self.block_at(row, inline)
            .map_or((None, None), |(_, block)| {
                block.lines(row - block.start(inline), inline)
            })
    }

    /// The row of a line, both counted from 0.
    fn row_of(&self, side: DiffSide, line: usize, inline: bool) -> Option<usize> {
        let lines = |block: &Block| match side {
            DiffSide::Original => block.old.clone(),
            DiffSide::Modified => block.new.clone(),
        };
        let index = self
            .blocks
            .partition_point(|block| lines(block).end <= line);
        let block = self.blocks.get(index)?;
        let mut row = block.start(inline) + line.checked_sub(lines(block).start)?;
        if inline && block.changed && side == DiffSide::Modified {
            row += block.old.len();
        }
        Some(row)
    }

    /// The rows of a block that the view folds at first.
    fn folded(&self, index: usize, shape: Shape) -> Range<usize> {
        let block = &self.blocks[index];
        let (start, rows) = (block.start(shape.inline), block.rows(shape.inline));
        if shape.whole || block.changed {
            return start..start;
        }
        let before = if index == 0 { 0 } else { CONTEXT };
        let after = if index + 1 == self.blocks.len() {
            0
        } else {
            CONTEXT
        };
        if rows < before + after + WORTH_FOLDING {
            return start..start;
        }
        start + before..start + rows - after
    }

    /// The row after the last one on the screen. `height` is how many lines of
    /// the view a row takes when it is wrapped.
    fn end_of_screen(
        &self,
        top: usize,
        room: f32,
        shape: Shape,
        height: impl Fn(usize) -> usize,
    ) -> usize {
        let last = self.rows(shape.inline);
        let (mut row, mut filled) = (top, 0.);
        while row < last && filled < room {
            if let Some((index, _)) = self.block_at(row, shape.inline) {
                let folded = self.folded(index, shape);
                // One that the top stands in was opened.
                if folded.contains(&row) && !folded.contains(&top) {
                    row = folded.end;
                    filled += 1.;
                    continue;
                }
            }
            filled += height(row) as f32;
            row += 1;
        }
        row
    }

    /// The row to put at the top, so that `row` comes to the middle of a screen
    /// with `room` lines. A folded row gives way to the next one that is shown.
    fn top_for(&self, row: usize, room: f32, shape: Shape) -> usize {
        let last = self.rows(shape.inline).saturating_sub(1);
        let shown = |row: usize| {
            let (index, _) = self.block_at(row, shape.inline)?;
            Some(self.folded(index, shape)).filter(|folded| folded.contains(&row))
        };
        let mut row = row.min(last);
        if let Some(folded) = shown(row) {
            let is_nearer_up = row - folded.start < folded.end - row;
            row = if folded.end > last || (is_nearer_up && folded.start > 0) {
                folded.start.saturating_sub(1)
            } else {
                folded.end
            };
        }
        let mut left = (room / 2.) as usize;
        while left > 0 && row > 0 {
            match shown(row - 1) {
                Some(folded) if folded.start == 0 => break,
                Some(folded) => row = folded.start - 1,
                None => row -= 1,
            }
            left -= 1;
        }
        row
    }

    /// Whether the view shows its first line, with nothing but folded ones above.
    pub fn is_at_the_beginning(&self, state: &DiffState, shape: Shape) -> bool {
        let folded = if self.blocks.is_empty() {
            0..0
        } else {
            self.folded(0, shape)
        };
        let first = if folded.start == 0 { folded.end } else { 0 };
        self.top_of_screen(state, shape.inline)
            .is_none_or(|top| top <= first)
    }

    /// Where the view stands, by the first line it shows of either side. A side
    /// with nothing on the screen tells its last line above it.
    fn top_of_screen(&self, state: &DiffState, inline: bool) -> Option<usize> {
        let row = |side: DiffSide| {
            let line = state.top_visible_line(side)?.line().checked_sub(1)?;
            self.row_of(side, line, inline)
        };
        let (old, new) = (row(DiffSide::Original), row(DiffSide::Modified));
        let (Some(old), Some(new)) = (old, new) else {
            return old.or(new);
        };
        let (first, second) = (old.min(new), old.max(new));
        // Between the two only the side of the second has lines: then the first
        // is above the screen.
        let between = self.lines_of(second.saturating_sub(1), inline);
        let is_above = if second == new {
            between.0.is_none()
        } else {
            between.1.is_none()
        };
        Some(if second > first + 1 && is_above {
            second
        } else {
            first
        })
    }
}

/// What a tab with a comparison keeps for the map of it.
#[derive(Clone, Default)]
pub(super) struct MapView {
    pub map: Option<Arc<DiffMap>>,
    /// Where it was drawn.
    place: Rc<Cell<Bounds<Pixels>>>,
}

/// How high a row of the map is: less than a pixel in a long file.
fn step(rows: usize, height: f32) -> f32 {
    LINE.min(height / rows.max(1) as f32)
}

/// How many lines of the view fit on the screen, and how many letters into one.
fn capacity(
    digits: usize,
    place: Bounds<Pixels>,
    shape: Shape,
    window: &mut Window,
    cx: &App,
) -> (f32, usize) {
    let rem = window.rem_size();
    let size = rem * (f32::from(cx.theme().mono_font_size) / 16.);
    let letter = {
        let text = window.text_system();
        let id = text.resolve_font(&font(mono(cx)));
        text.ch_advance(id, size).unwrap_or(size * 0.55)
    };
    let columns = if shape.inline { 1. } else { 2. };
    let gutter = size * 0.7 * digits as f32 + rem * 2.;
    let width = place.size.width / columns - gutter;
    let letters = (width / letter).max(1.) as usize;
    (place.size.height / (size * 1.6), letters)
}

impl Workbench {
    /// The comparison with its map beside it.
    pub(super) fn with_diff_map(
        &self,
        id: u64,
        state: &Entity<DiffState>,
        view: &MapView,
        shape: Shape,
        diff: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> Div {
        let text = Rc::new(Cell::new(Bounds::default()));
        let seen = text.clone();
        let body = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .relative()
            .child(diff)
            .child(
                canvas(move |bounds, _, _| seen.set(bounds), |_, (), _, _| {})
                    .absolute()
                    .size_full(),
            );
        let row = div().size_full().flex().child(body);
        let settings = config::settings(cx);
        let (true, Some(map)) = (settings.minimap, view.map.clone()) else {
            return row;
        };
        let wraps = settings.word_wrap;
        let (p, state, place) = (palette(cx), state.clone(), view.place.clone());
        let drawing = canvas(
            {
                let place = place.clone();
                move |bounds, _, _| place.set(bounds)
            },
            move |bounds, (), window, cx| {
                let lines = map.old.starts.len().max(map.new.starts.len());
                let digits = lines.max(1).ilog10() as usize + 1;
                let (room, letters) = capacity(digits, text.get(), shape, window, cx);
                let height = |row: usize| {
                    if !wraps {
                        return 1;
                    }
                    let (old, new) = map.lines_of(row, shape.inline);
                    let of = |lines: &Lines, line: Option<usize>| {
                        let count = line.map_or(0, |line| lines.get(line).chars().count());
                        count.div_ceil(letters).max(1)
                    };
                    of(&map.old, old).max(of(&map.new, new))
                };
                let screen = map
                    .top_of_screen(state.read(cx), shape.inline)
                    .map(|top| top..map.end_of_screen(top, room, shape, height));
                draw(&map, shape.inline, screen, &p, bounds, window);
            },
        )
        .size_full();
        row.child(
            div()
                .id("diff-map")
                .debug_selector(|| "diff.map".into())
                .w(u(WIDTH))
                .h_full()
                .flex_none()
                .border_l_1()
                .border_color(hsla(p.line))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.drag = Some(Drag::DiffMap(id));
                        this.drag_diff_map(id, event.position, window, cx);
                    }),
                )
                .child(drawing),
        )
    }

    /// Put the place under the pointer in the middle of the screen.
    pub(super) fn drag_diff_map(
        &mut self,
        id: u64,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((name, state, view, shape)) = self.mapped(id) else {
            return;
        };
        let Some(map) = &view.map else {
            return;
        };
        let place = view.place.get();
        let step = step(map.rows(shape.inline), f32::from(place.size.height));
        let row = (f32::from(at.y - place.top()).max(0.) / step) as usize;
        let (room, _) = capacity(1, place, shape, window, cx);
        let top = map.top_for(row, room, shape);
        let position = match map.lines_of(top, shape.inline) {
            (_, Some(new)) => DiffLinePosition::new(name, DiffSide::Modified, new + 1),
            (Some(old), None) => DiffLinePosition::new(name, DiffSide::Original, old + 1),
            (None, None) => return,
        };
        state.update(cx, |state, cx| state.scroll_to_line(position, cx));
        cx.notify();
    }
}

fn draw(
    map: &DiffMap,
    inline: bool,
    screen: Option<Range<usize>>,
    p: &Palette,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    let height = f32::from(bounds.size.height);
    let rows = map.rows(inline);
    let step = step(rows, height);
    let band = |left: Pixels, width: Pixels, rows: Range<usize>, least: f32| {
        let top = rows.start as f32 * step;
        let tall = (rows.len() as f32 * step).max(least).min(height - top);
        Bounds::new(point(left, bounds.top() + px(top)), size(width, px(tall)))
    };
    if let Some(screen) = screen.filter(|screen| screen.len() < rows) {
        let view = band(bounds.left(), bounds.size.width, screen, LEAST);
        window.paint_quad(fill(view, hsla(p.muted).opacity(0.22)));
    }
    let gap = px(1.);
    let half = (bounds.size.width - gap) / 2.;
    let (left, right) = if inline {
        let whole = (bounds.left(), bounds.size.width);
        (whole, whole)
    } else {
        ((bounds.left(), half), (bounds.left() + half + gap, half))
    };
    let colours = |tone: Tone| match tone {
        Tone::Changed => Some((p.remove, p.add)),
        Tone::Moved => Some((p.accent, p.accent)),
        Tone::Quiet => None,
    };
    for block in &map.blocks {
        let Some((gone, come)) = colours(block.tone) else {
            continue;
        };
        let start = block.start(inline);
        let below = if inline { block.old.len() } else { 0 };
        let sides = [
            (left, start, block.old.len(), gone),
            (right, start + below, block.new.len(), come),
        ];
        for ((left, width), start, rows, colour) in sides {
            if rows > 0 {
                let band = band(left, width, start..start + rows, LEAST);
                window.paint_quad(fill(band, hsla(colour).opacity(0.4)));
            }
        }
    }
    // Where several lines share a pixel, one of them stands for all.
    let every = (LEAST / step).ceil().max(1.) as usize;
    for row in (0..rows).step_by(every) {
        let tone = map.block_at(row, inline).map(|(_, block)| block.tone);
        let tone = tone.and_then(colours);
        let (old, new) = map.lines_of(row, inline);
        let sides = [
            (&map.old, old, left, tone.map(|tone| tone.0), false),
            (&map.new, new, right, tone.map(|tone| tone.1), true),
        ];
        for (lines, line, (left, width), colour, is_new) in sides {
            let Some(line) = line else {
                continue;
            };
            // In one column the same line would be drawn twice.
            if inline && colour.is_none() && !is_new && new.is_some() {
                continue;
            }
            let ink = match colour {
                Some(colour) => hsla(colour),
                None => hsla(p.muted).opacity(0.45),
            };
            let margin = px(4.);
            let letters = (f32::from(width - margin * 2.)).max(0.) as usize;
            let top = bounds.top() + px(row as f32 * step);
            for word in words(lines.get(line).chars(), letters) {
                let bar = Bounds::new(
                    point(left + margin + px(word.start as f32), top),
                    size(px(word.len() as f32), px(BAR.min(step.max(1.)))),
                );
                window.paint_quad(fill(bar, ink));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    const FOLDED: Shape = Shape {
        inline: false,
        whole: false,
    };
    const WHOLE: Shape = Shape {
        inline: false,
        whole: true,
    };

    fn lines(count: usize) -> Arc<String> {
        Arc::new((0..count).map(|line| format!("line {line}\n")).collect())
    }

    /// 100 lines. Two at 20 became five, and three after 60 are gone.
    fn map() -> DiffMap {
        let changes = [
            Change {
                old: 20..22,
                new: 20..25,
            },
            Change {
                old: 60..63,
                new: 63..63,
            },
        ];
        let changes = changes.map(|change| (change, Tone::Changed));
        DiffMap::new(lines(100), lines(100), changes.into())
    }

    #[test]
    fn lines_are_found_by_their_number() {
        let of = |text: &str| Lines::new(Arc::new(text.to_string()));
        let text = of("a\r\n\nb");
        assert_eq!([0, 1, 2, 3].map(|line| text.get(line)), ["a", "", "b", ""]);
        assert_eq!(of("a\n").starts.len(), 1, "no line after the last ending");
        assert!(of("").starts.is_empty());
    }

    #[test]
    fn rows_hold_the_lines_that_stand_beside_each_other() {
        let map = map();
        assert_eq!(map.rows(false), 103);
        assert_eq!(map.lines_of(21, false), (Some(21), Some(21)));
        assert_eq!(map.lines_of(23, false), (None, Some(23)));
        assert_eq!(map.lines_of(25, false), (Some(22), Some(25)));
        assert_eq!(map.lines_of(63, false), (Some(60), None));
        // In one column the removed lines stand over the added ones.
        assert_eq!(map.rows(true), 105);
        assert_eq!(map.lines_of(21, true), (Some(21), None));
        assert_eq!(map.lines_of(22, true), (None, Some(20)));
        for inline in [false, true] {
            for row in 0..map.rows(inline) {
                let (old, new) = map.lines_of(row, inline);
                let back = |side, line: Option<usize>| line.map(|l| map.row_of(side, l, inline));
                for found in [back(DiffSide::Original, old), back(DiffSide::Modified, new)] {
                    assert!(found.is_none_or(|found| found == Some(row)), "{row}");
                }
            }
        }
        assert_eq!(map.row_of(DiffSide::Modified, 900, false), None);
    }

    #[test]
    fn new_and_deleted_files_have_one_side() {
        let added = Change {
            old: 0..0,
            new: 0..5,
        };
        let map = DiffMap::new(lines(0), lines(5), vec![(added, Tone::Changed)]);
        assert_eq!((map.rows(false), map.blocks.len()), (5, 1));
        assert_eq!(map.lines_of(4, false), (None, Some(4)));
        assert_eq!(DiffMap::default().rows(false), 0);
        assert_eq!(DiffMap::default().lines_of(3, false), (None, None));
    }

    #[test]
    fn the_screen_ends_past_the_folded_lines() {
        let map = map();
        assert_eq!(map.folded(0, FOLDED), 0..17);
        assert_eq!(map.folded(2, FOLDED), 28..60);
        assert_eq!(map.folded(4, FOLDED), 69..103);
        assert!(map.folded(0, WHOLE).is_empty() && map.folded(1, FOLDED).is_empty());
        let end = |top, room, shape| map.end_of_screen(top, room, shape, |_| 1);
        assert_eq!(end(0, 30., WHOLE), 30);
        // Eleven rows of the first change, the fold, and eight of the second.
        assert_eq!(end(17, 20., FOLDED), 68);
        assert_eq!(end(17, 500., FOLDED), 103);
        assert_eq!(end(30, 10., FOLDED), 40, "this fold was opened");
        let wrapped = map.end_of_screen(0, 30., WHOLE, |_| 2);
        assert_eq!(wrapped, 15);
    }

    #[test]
    fn a_press_puts_its_place_in_the_middle() {
        let map = map();
        assert_eq!(map.top_for(50, 20., WHOLE), 40);
        assert_eq!(map.top_for(3, 20., WHOLE), 0);
        assert_eq!(map.top_for(64, 4., FOLDED), 62);
        assert_eq!(
            map.top_for(30, 1., FOLDED),
            27,
            "the nearer end of the fold"
        );
        assert_eq!(map.top_for(58, 1., FOLDED), 60);
        assert_eq!(map.top_for(5, 1., FOLDED), 17, "there is nothing above");
        assert_eq!(map.top_for(500, 1., FOLDED), 68, "nor below");
        assert_eq!(map.top_for(60, 8., FOLDED), 24, "past the fold");
        assert_eq!(DiffMap::default().top_for(5, 10., FOLDED), 0);
    }

    #[test]
    fn a_long_comparison_is_pressed_together() {
        assert_eq!(step(100, 900.), LINE);
        assert_eq!(step(1800, 900.), 0.5);
        assert_eq!(step(0, 900.), LINE);
    }
}

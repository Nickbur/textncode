//! The whole file small beside the text (spec 5.1): its shape, what changed in
//! it, what the search found, and the part on the screen.

use super::text_tab::TextTab;
use super::theme::{Palette, hsla, palette, u};
use super::{Drag, Workbench};
use crate::git::diff::Mark;
use gpui_kit::component::input::{EditorState, RopeExt as _};
use gpui_kit::*;
use std::ops::Range;

pub(super) const WIDTH: f32 = 84.;
/// The height of a row and of the bar that stands for it.
pub(super) const LINE: f32 = 3.;
pub(super) const BAR: f32 = 1.5;
const LETTER: f32 = 1.;
/// Rows are cut where the map ends.
const LETTERS: usize = WIDTH as usize - 14;

/// Which rows the map shows and where the screen is on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Extent {
    first: usize,
    /// Pixels from the top of the map.
    pub(super) view: f32,
    pub(super) view_height: f32,
}

/// A file longer than the map scrolls along: at its top the map shows the
/// beginning, at its end the end.
fn extent(rows: usize, height: f32, top: f32, shown: f32) -> Extent {
    let room = height / LINE;
    let over = (rows as f32 - room).max(0.);
    let way = (rows as f32 - shown).max(1.);
    let first = (over * (top / way).clamp(0., 1.)).floor();
    Extent {
        first: first as usize,
        view: (top - first) * LINE,
        view_height: shown * LINE,
    }
}

/// The row at the top of the screen, and how many fit on it.
fn on_screen(editor: &EditorState) -> Option<(f32, f32)> {
    let height = f32::from(editor.line_height()?);
    let top = -editor.scroll_y_f64() as f32 / height;
    let shown = f32::from(editor.input_bounds().size.height) / height;
    Some((top, shown))
}

/// The map counts the rows of the screen, wrapped and folded as they are
/// there: the screen scrolls by them, so the map and the scrollbar end
/// together. With the number of rows.
pub(super) fn map_of(editor: &EditorState, height: f32) -> Option<(Extent, usize)> {
    let (top, shown) = on_screen(editor)?;
    let rows = editor.display_map().display_row_count();
    Some((extent(rows, height, top, shown), rows))
}

/// The text of a row of the screen: a part of a wrapped line, or a whole one.
fn row_text(editor: &EditorState, row: usize) -> Range<usize> {
    let display = editor.display_map();
    let line = display.display_row_to_buffer_line(row);
    let start = display.display_row_column_to_offset(row, 0);
    let goes_on = row + 1 < display.display_row_count()
        && !display.is_spacer_row(row + 1)
        && display.display_row_to_buffer_line(row + 1) == line;
    let end = if goes_on {
        display.display_row_column_to_offset(row + 1, 0)
    } else {
        editor.text().line_end_offset(line)
    };
    start..end.max(start)
}

impl Workbench {
    pub(super) fn minimap_view(&self, tab: &TextTab, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let editor = tab.editor.clone();
        let marks = tab.tints.get();
        let hits: Vec<usize> = if self.find.open {
            let state = editor.read(cx);
            let display = state.display_map();
            let lines = self.find.matches.iter().take(2000);
            lines
                .map(|hit| display.offset_to_display_row(hit.start, false))
                .collect()
        } else {
            Vec::new()
        };
        let drawing = canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| {
                let editor = editor.read(cx);
                draw(editor, &marks, &hits, &p, bounds, window);
            },
        )
        .size_full();
        div()
            .id("minimap")
            .debug_selector(|| "minimap".into())
            .w(u(WIDTH))
            .h_full()
            .flex_none()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.drag = Some(Drag::Minimap);
                    this.drag_minimap(event.position, true, cx);
                }),
            )
            .child(drawing)
    }

    /// Put the place under the pointer in the middle of the screen: gliding
    /// there after a click, at once while the pointer drags.
    pub(super) fn drag_minimap(&mut self, at: Point<Pixels>, glides: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.text() else {
            return;
        };
        let editor = tab.editor.clone();
        let target = {
            let editor = editor.read(cx);
            let Some((_, shown)) = on_screen(editor) else {
                return;
            };
            let bounds = editor.input_bounds();
            let Some((map, rows)) = map_of(editor, f32::from(bounds.size.height)) else {
                return;
            };
            let row = map.first as f32 + f32::from(at.y - bounds.top()) / LINE;
            let last = (rows as f32 - shown).max(0.);
            let top = (row - shown / 2.).clamp(0., last);
            let height = editor.line_height().unwrap_or(px(1.));
            -f64::from(top) * f64::from(f32::from(height))
        };
        if glides {
            super::editing::scroll_to(&editor, target, cx);
        } else {
            editor.update(cx, |editor, cx| editor.set_scroll_y_f64(target, cx));
        }
        cx.notify();
    }
}

fn draw(
    editor: &EditorState,
    marks: &[(Range<usize>, Mark)],
    hits: &[usize],
    p: &Palette,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    let Some((_, shown)) = on_screen(editor) else {
        return;
    };
    let Some((map, rows)) = map_of(editor, f32::from(bounds.size.height)) else {
        return;
    };
    let display = editor.display_map();
    let rope = editor.text();
    let left = bounds.left() + px(8.);
    let top_of = |row: usize| bounds.top() + px((row - map.first) as f32 * LINE);
    let last = rows.min(map.first + (f32::from(bounds.size.height) / LINE) as usize + 1);
    if rows as f32 > shown {
        let view = Bounds::new(
            point(bounds.left(), bounds.top() + px(map.view)),
            size(bounds.size.width, px(map.view_height)),
        );
        window.paint_quad(fill(view, p.hover()));
    }
    for row in (map.first..last).filter(|row| !display.is_spacer_row(*row)) {
        let line = display.display_row_to_buffer_line(row);
        let colour = marks
            .iter()
            .find(|(range, _)| range.contains(&line))
            .map(|(_, mark)| hsla(super::text_tab::mark_colour(*mark, *p)));
        let ink = colour.unwrap_or_else(|| hsla(p.muted).opacity(0.45));
        for word in words(rope.slice(row_text(editor, row)).chars(), LETTERS) {
            let bar = Bounds::new(
                point(left + px(word.start as f32 * LETTER), top_of(row)),
                size(px(word.len() as f32 * LETTER), px(BAR)),
            );
            window.paint_quad(fill(bar, ink));
        }
    }
    for row in hits.iter().filter(|row| (map.first..last).contains(row)) {
        let bar = Bounds::new(
            point(bounds.right() - px(5.), top_of(*row)),
            size(px(4.), px(BAR + 0.5)),
        );
        window.paint_quad(fill(bar, hsla(p.accent)));
    }
}

/// Runs of letters among the first ones of a line, by their place in it. A tab
/// is four letters wide.
pub(super) fn words(line: impl Iterator<Item = char>, letters: usize) -> Vec<Range<usize>> {
    let mut words: Vec<Range<usize>> = Vec::new();
    let mut at = 0;
    for c in line.take(letters) {
        if at >= letters {
            break;
        }
        let width = if c == '\t' { 4 } else { 1 };
        if !c.is_whitespace() {
            match words.last_mut() {
                Some(last) if last.end == at => last.end = at + 1,
                _ => words.push(at..at + 1),
            }
        }
        at += width;
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn a_short_file_stands_still() {
        let map = extent(50, 600., 10., 24.);
        assert_eq!((map.first, map.view), (0, 30.));
        assert_eq!(map.view_height, 72.);
    }

    #[test]
    fn a_long_file_scrolls_along_and_ends_with_the_text() {
        let height = 600.;
        assert_eq!(extent(1000, height, 0., 24.).first, 0);
        let end = extent(1000, height, 976., 24.);
        assert_eq!(end.first, 800);
        assert!((end.view + end.view_height - height).abs() < 1.);
        let middle = extent(1000, height, 488., 24.);
        assert!(middle.view > 0. && middle.view < height);
    }

    #[test]
    fn words_keep_their_gaps() {
        let words = |line: &str| words(line.chars(), LETTERS);
        assert_eq!(words("  let a"), [2..5, 6..7]);
        assert_eq!(words("\ta"), vec![4..5]);
        assert!(words("   ").is_empty());
        assert_eq!(words(&"x".repeat(500))[0].end, LETTERS);
    }
}

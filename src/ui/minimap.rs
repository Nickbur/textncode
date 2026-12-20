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
/// The height of a line and of the bar that stands for it.
pub(super) const LINE: f32 = 3.;
pub(super) const BAR: f32 = 1.5;
const LETTER: f32 = 1.;
/// Lines are cut where the map ends.
const LETTERS: usize = WIDTH as usize - 14;

/// Which lines the map shows and where the screen is on it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Extent {
    first: usize,
    /// Pixels from the top of the map.
    view: f32,
    view_height: f32,
}

/// A file longer than the map scrolls along: at its top the map shows the
/// beginning, at its end the end.
fn extent(lines: usize, height: f32, top: f32, shown: f32) -> Extent {
    let room = height / LINE;
    let over = (lines as f32 - room).max(0.);
    let way = (lines as f32 - shown).max(1.);
    let first = (over * (top / way).clamp(0., 1.)).floor();
    Extent {
        first: first as usize,
        view: (top - first) * LINE,
        view_height: shown * LINE,
    }
}

/// The line at the top of the screen, and how many fit on it.
fn on_screen(editor: &EditorState) -> Option<(f32, f32)> {
    let height = f32::from(editor.line_height()?);
    let top = -editor.scroll_y_f64() as f32 / height;
    let shown = f32::from(editor.input_bounds().size.height) / height;
    Some((top, shown))
}

impl Workbench {
    pub(super) fn minimap_view(&self, tab: &TextTab, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let editor = tab.editor.clone();
        let marks = tab.tints.get();
        let hits: Vec<usize> = if self.find.open {
            let rope = editor.read(cx).text();
            let lines = self.find.matches.iter().take(2000);
            lines
                .map(|hit| rope.offset_to_point(hit.start).row)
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
                    this.drag_minimap(event.position, cx);
                }),
            )
            .child(drawing)
    }

    /// Put the place under the pointer in the middle of the screen.
    pub(super) fn drag_minimap(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(tab) = self.text() else {
            return;
        };
        tab.editor.clone().update(cx, |editor, cx| {
            let Some((top, shown)) = on_screen(editor) else {
                return;
            };
            let bounds = editor.input_bounds();
            let lines = editor.text().lines_len();
            let map = extent(lines, f32::from(bounds.size.height), top, shown);
            let line = map.first as f32 + f32::from(at.y - bounds.top()) / LINE;
            let last = (lines as f32 - shown).max(0.);
            let top = (line - shown / 2.).clamp(0., last);
            let height = editor.line_height().unwrap_or(px(1.));
            editor.set_scroll_y_f64(-f64::from(top) * f64::from(f32::from(height)), cx);
        });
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
    let Some((top, shown)) = on_screen(editor) else {
        return;
    };
    let rope = editor.text();
    let lines = rope.lines_len();
    let map = extent(lines, f32::from(bounds.size.height), top, shown);
    let left = bounds.left() + px(8.);
    let row = |line: usize| bounds.top() + px((line - map.first) as f32 * LINE);
    let last = lines.min(map.first + (f32::from(bounds.size.height) / LINE) as usize + 1);
    if lines as f32 > shown {
        let view = Bounds::new(
            point(bounds.left(), bounds.top() + px(map.view)),
            size(bounds.size.width, px(map.view_height)),
        );
        window.paint_quad(fill(view, p.hover()));
    }
    for line in map.first..last {
        let colour = marks
            .iter()
            .find(|(range, _)| range.contains(&line))
            .map(|(_, mark)| match mark {
                Mark::Deleted => hsla(p.remove),
                _ => hsla(p.add),
            });
        let ink = colour.unwrap_or_else(|| hsla(p.muted).opacity(0.45));
        for word in words(rope.slice_line(line).chars(), LETTERS) {
            let bar = Bounds::new(
                point(left + px(word.start as f32 * LETTER), row(line)),
                size(px(word.len() as f32 * LETTER), px(BAR)),
            );
            window.paint_quad(fill(bar, ink));
        }
    }
    for line in hits.iter().filter(|line| (map.first..last).contains(line)) {
        let bar = Bounds::new(
            point(bounds.right() - px(5.), row(*line)),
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

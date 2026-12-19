//! Ways of the caret the library doesn't know (spec 4.1 and 5.1): blocks of
//! columns, paragraphs; and folding at the caret.

use super::Workbench;
use super::text_tab::TextTab;
use crate::text::columns::{self, Block, Corner, Way};
use crate::text::lines;
use gpui_kit::component::input::{EditorState, RopeExt as _};
use gpui_kit::*;
use std::ops::Range;
use std::time::Duration;

/// Further a block doesn't grow: every line of it is a cursor.
const MOST_ROWS: usize = 10_000;

/// The caret goes to another paragraph, with or without the text between.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Paragraph {
    Up,
    Down,
    SelectUp,
    SelectDown,
}

impl Workbench {
    /// Draw a block of columns with the keyboard. It goes on from the last one
    /// as long as nothing else moved the caret.
    pub(super) fn select_columns(&mut self, way: Way, cx: &mut Context<Self>) {
        let Some(code) = self.code() else {
            return;
        };
        let tab = code.width;
        let editor = code.editor.read(cx);
        let text = editor.text().clone();
        let line = |row: usize| text.slice_line(row).to_string();
        let ranges = |block: Block| -> Vec<Range<usize>> {
            block
                .rows()
                .map(|row| {
                    let start = text.line_start_offset(row);
                    let part = block.part(&line(row), tab);
                    start + part.start..start + part.end
                })
                .collect()
        };
        let now: Vec<Range<usize>> = editor.selections().into_iter().map(|(at, _)| at).collect();
        let last = self.columns.take().filter(|block| ranges(*block) == now);
        let block = last.unwrap_or_else(|| {
            let range = editor.selected_range();
            let corner = |offset: usize| {
                let row = text.offset_to_point(offset).row;
                let before = text.slice(text.line_start_offset(row)..offset).to_string();
                Corner {
                    row,
                    column: columns::width(&before, tab),
                }
            };
            let (start, end) = (corner(range.start), corner(range.end));
            if editor.cursor() == range.start {
                Block {
                    from: end,
                    to: start,
                }
            } else {
                Block {
                    from: start,
                    to: end,
                }
            }
        });
        let wide = |row: usize| columns::width(&line(row), tab);
        let longest = block.rows().map(wide).max().unwrap_or_default();
        let moved = block.moved(way, text.lines_len().saturating_sub(1), longest);
        if moved.rows().len() > MOST_ROWS {
            self.columns = Some(block);
            return;
        }
        let cursors = ranges(moved)
            .into_iter()
            .map(|range| (range, moved.is_reversed()))
            .collect();
        self.columns = Some(moved);
        code.editor
            .update(cx, |editor, cx| editor.set_selections(cursors, cx));
        let target = text.line_start_offset(moved.to.row);
        show_row(&code.editor, target, cx);
    }

    pub(super) fn go_by_paragraph(
        &mut self,
        way: Paragraph,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(code) = self.code() else {
            return;
        };
        let text = code.text(cx);
        let down = matches!(way, Paragraph::Down | Paragraph::SelectDown);
        let selects = matches!(way, Paragraph::SelectUp | Paragraph::SelectDown);
        code.editor.update(cx, |editor, cx| {
            let caret = editor.cursor();
            let to = lines::paragraph(&text, caret, down);
            let range = editor.selected_range();
            let anchor = match (selects, caret == range.start) {
                (false, _) => to,
                (true, true) => range.end,
                (true, false) => range.start,
            };
            editor.set_selections(vec![(anchor.min(to)..anchor.max(to), to < anchor)], cx);
        });
        super::editing::show_caret(&code.editor, window, cx);
    }

    /// Fold the innermost block around the caret, or open the one it stands
    /// at.
    pub(super) fn fold_here(&mut self, fold: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.text() else {
            return;
        };
        tab.editor.clone().update(cx, |editor, cx| {
            let row = editor.cursor_position().line as usize;
            let folded = editor.display_map().folded_ranges();
            let is_folded = |start: usize| folded.iter().any(|known| known.start_line == start);
            let around = editor
                .fold_candidates()
                .iter()
                .filter(|at| at.start_line <= row && row < at.end_line)
                .filter(|at| is_folded(at.start_line) != fold)
                .map(|at| at.start_line)
                .max();
            let Some(start) = around else {
                return;
            };
            if fold && start != row {
                // The caret would be hidden with the line it stands in.
                let offset = editor.text().line_end_offset(start);
                editor.set_selected_range(offset..offset, cx);
            }
            editor.set_folded(start, fold, cx);
        });
    }
}

/// Bring the moving corner of a block into view.
fn show_row(editor: &Entity<EditorState>, offset: usize, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        let point = editor.text().offset_to_point(offset);
        let Some(seen) = editor.visible_row_range() else {
            return;
        };
        let Some(height) = editor.line_height().map(f64::from) else {
            return;
        };
        let now = editor.scroll_y_f64();
        let missing = if point.row < seen.start {
            seen.start - point.row
        } else {
            (point.row + 2).saturating_sub(seen.end)
        };
        let way = if point.row < seen.start { 1. } else { -1. };
        if missing > 0 {
            editor.set_scroll_y_f64((now + way * missing as f64 * height).min(0.), cx);
        }
    });
}

impl TextTab {
    /// The lines that are folded, for the session.
    pub fn folded(&self, cx: &App) -> Vec<usize> {
        let editor = self.editor.read(cx);
        let folded = editor.display_map().folded_ranges();
        folded.iter().map(|fold| fold.start_line).collect()
    }

    /// Fold lines again once the editor knows what can be folded: the first
    /// frames of a window are drawn without.
    pub fn fold_later(&self, lines: Vec<usize>, window: &Window, cx: &mut App) {
        const PAUSE: Duration = Duration::from_millis(50);
        const TRIES: usize = 100;
        if lines.is_empty() {
            return;
        }
        let editor = self.editor.downgrade();
        window
            .spawn(cx, async move |cx| {
                for _ in 0..TRIES {
                    cx.background_executor().timer(PAUSE).await;
                    let done = editor.update(cx, |editor, cx| {
                        if editor.fold_candidates().is_empty() {
                            return false;
                        }
                        for line in &lines {
                            editor.set_folded(*line, true, cx);
                        }
                        true
                    });
                    if done.unwrap_or(true) {
                        return;
                    }
                }
            })
            .detach();
    }
}

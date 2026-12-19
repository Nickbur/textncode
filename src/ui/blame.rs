//! Who wrote a line, beside it (spec 8.5). The column is drawn over the rows
//! the editor has just laid out, so folds and wrapped lines stay in step.

use super::controls::hint;
use super::text_tab::TextTab;
use super::theme::{hsla, palette, u};
use super::{Workbench, config};
use crate::git::Git;
use crate::git::blame::{self, Source};
use gpui_kit::component::input::Rope;
use gpui_kit::*;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use std::sync::Arc;

const WIDTH: f32 = 190.;
/// A longer text is asked for its authors only by hand.
const MOST: usize = 1_500_000;

impl Workbench {
    pub(super) fn toggle_blame(&mut self, cx: &mut Context<Self>) {
        if self.repository().is_none() {
            self.notify("This file is in no repository", None, cx);
            return;
        }
        if let Some(text) = self.text_mut() {
            text.show_blame = !text.show_blame;
        }
        self.refresh_blame(cx);
        cx.notify();
    }

    /// Ask again after an edit: the lines have moved.
    pub(super) fn refresh_blame(&mut self, cx: &mut Context<Self>) {
        let active = self.active_tab().map(|tab| tab.id);
        let line = config::settings(cx).line_author;
        let wanted: Vec<(u64, Git, String, Rope)> = self
            .tabs()
            .filter_map(|tab| {
                let text = tab.text_tab()?;
                let rope = text.editor.read(cx).text();
                // The author of one line isn't worth the minutes git takes for
                // a huge file.
                let cheap = line && active == Some(tab.id) && rope.len() < MOST;
                let path = text.path.as_deref().filter(|_| text.show_blame || cheap)?;
                let git = self.git_of(path)?.clone();
                let name = self.name_in_repository(path)?;
                Some((tab.id, git, name, rope.clone()))
            })
            .collect();
        for (id, git, name, rope) in wanted {
            let reading =
                cx.background_spawn(async move { blame::read(&git, &name, &rope.to_string()) });
            cx.spawn(async move |this, cx| {
                let lines = reading.await;
                let _ = this.update(cx, |this, cx| {
                    let Some(text) = this.tab_mut(id).and_then(|tab| tab.text_tab_mut()) else {
                        return;
                    };
                    match lines {
                        Ok(lines) => text.blame = Some(lines),
                        // A file git doesn't know yet has no authors.
                        Err(_) if !text.show_blame => text.blame = None,
                        Err(error) => {
                            text.show_blame = false;
                            let why = error.summary().to_string();
                            this.notify(format!("No blame: {why}"), None, cx);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    pub(super) fn blame_view(&self, tab: &TextTab, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let editor = tab.editor.clone();
        let lines = tab.blame.clone().unwrap_or_default();
        // The message belongs to the line under the caret: a tooltip of each
        // line would need each line to be an element.
        let line = editor.read(cx).cursor_position().line as usize;
        let tip = lines
            .get(line)
            .filter(|source| !source.is_uncommitted())
            .map_or_else(
                || "Not committed yet".to_string(),
                |source| format!("{}\n{}", source.summary, &source.hash[..7]),
            );
        let column = canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| {
                let (rows, height) = {
                    let editor = editor.read(cx);
                    let Some(height) = editor.line_height() else {
                        return;
                    };
                    let shown = editor.visible_row_range().unwrap_or(0..0);
                    let rows: Vec<(usize, Pixels)> = shown
                        .filter_map(|row| Some((row, editor.row_bounds(row)?.top())))
                        .collect();
                    (rows, height)
                };
                let style = window.text_style();
                let size = style.font_size.to_pixels(window.rem_size());
                let mut above: Option<&Arc<Source>> = None;
                for (row, top) in rows {
                    let Some(source) = lines.get(row) else {
                        continue;
                    };
                    // Lines of one commit in a row are told once.
                    if above.is_some_and(|above| Arc::ptr_eq(above, source)) {
                        continue;
                    }
                    above = Some(source);
                    let text: SharedString = told(source).into();
                    let run = TextRun {
                        len: text.len(),
                        font: style.font(),
                        color: hsla(p.muted),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let shaped = window.text_system().shape_line(text, size, &[run], None);
                    let at = point(bounds.left() + px(12.), top);
                    if top >= bounds.top() - height && top < bounds.bottom() {
                        let _ = shaped.paint(at, height, TextAlign::Left, None, window, cx);
                    }
                }
            },
        )
        .size_full();
        div()
            .id("blame")
            .debug_selector(|| "blame".into())
            .w(u(WIDTH))
            .h_full()
            .flex_none()
            .overflow_hidden()
            .bg(hsla(p.panel))
            .border_r_1()
            .border_color(hsla(p.line))
            .text_size(u(11.))
            .tooltip(hint(tip))
            .child(column)
    }
}

/// "Iryna Kovalenko, 16 Dec 2026"
fn told(source: &Source) -> String {
    if source.is_uncommitted() {
        return "You, not committed".into();
    }
    let day = Timestamp::from_second(source.time).map_or_else(
        |_| String::new(),
        |time| {
            time.to_zoned_datetime(TimeZone::system())
                .strftime("%-d %b %Y")
                .to_string()
        },
    );
    let mut author: String = source.author.chars().take(18).collect();
    if author.len() < source.author.len() {
        author.push_str("...");
    }
    format!("{author}, {day}")
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn a_line_is_told_by_its_author_and_day() {
        let source = Source {
            hash: "9c1a44e".into(),
            author: "Iryna Kovalenko".into(),
            time: 1_797_430_320,
            summary: "Flush".into(),
        };
        let told_line = told(&source);
        assert!(told_line.starts_with("Iryna Kovalenko, 1") && told_line.ends_with("Dec 2026"));
        let long = Source {
            author: "Bartholomew Featherstonehaugh".into(),
            ..source
        };
        assert!(told(&long).starts_with("Bartholomew Feathe..."));
        let new = Source {
            hash: "0".repeat(40),
            ..Source::default()
        };
        assert_eq!(told(&new), "You, not committed");
    }
}

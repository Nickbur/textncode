//! The highlighter of the editors: the colours come from
//! [`crate::text::syntax`], the folds from the indent. The beginning of a file
//! is parsed at once, the rest of a large one bit by bit.

use super::theme::{self, Look};
use crate::text::colours;
use crate::text::folding::{folds, shape};
use crate::text::language::{self, Language};
use crate::text::painted::Painted;
use crate::text::syntax::{Role, State};
use gpui_kit::component::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter,
    InputHighlighterFactory, Rope, RopeExt as _,
};
use gpui_kit::*;
use regex::Regex;
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// How long parsing may hold up a frame.
const AT_ONCE: Duration = Duration::from_millis(8);
/// The same for the rest of a large file, and the pause until the next bit.
const SLICE: Duration = Duration::from_millis(5);
const PAUSE: Duration = Duration::from_millis(3);

/// The parts of a text as its highlighter knows them, for what is drawn over
/// it.
pub(crate) type Sheet = Rc<RefCell<Painted>>;

pub(super) fn sheet() -> Sheet {
    Rc::new(RefCell::new(Painted::new(
        crate::text::language::plain(),
        1,
    )))
}

pub(super) fn factory(language: &'static Language, sheet: Sheet) -> InputHighlighterFactory {
    Rc::new(move |_| Some(Box::new(Painter::new(language, sheet.clone()))))
}

/// Give an editor another language. `id` is the name its own rules, those for
/// indenting and closing brackets, go by.
pub(super) fn set_language(
    editor: &Entity<EditorState>,
    language: &'static Language,
    id: &'static str,
    sheet: &Sheet,
    cx: &mut App,
) {
    editor.update(cx, |editor, cx| {
        editor.set_highlighter(id, cx);
        editor.set_highlighter_factory(factory(language, sheet.clone()), cx);
    });
}

/// The colours of code that stands outside an editor. `look` is taken along,
/// so this can run beside the window.
pub(super) fn paint_code(
    language: &Language,
    code: &str,
    look: Look,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut state = State::start(language);
    let mut parts = Vec::new();
    let mut start = 0;
    for line in code.split_inclusive('\n') {
        let mut at = start;
        for span in state.line(line) {
            let to = (start + span.to).min(code.len());
            if to > at {
                parts.push((at..to, look.style_of(span.role)));
            }
            at = to;
        }
        start += line.len();
    }
    parts
}

/// What the comparisons paint their code with: the language comes by its name.
pub(super) fn diff_painter(
    look: Look,
) -> impl Fn(&str, &str) -> Vec<(Range<usize>, HighlightStyle)> + Send + Sync + 'static {
    move |name, code| {
        language::named(name).map_or_else(Vec::new, |language| paint_code(language, code, look))
    }
}

struct Painter {
    language: &'static Language,
    painted: Sheet,
    text: Rope,
    /// The folds of the text; none while a line changed its shape since.
    folds: Rc<RefCell<Option<Vec<FoldRange>>>>,
    rest: Option<Task<()>>,
}

impl Painter {
    fn new(language: &'static Language, painted: Sheet) -> Painter {
        *painted.borrow_mut() = Painted::new(language, 1);
        Painter {
            language,
            painted,
            text: Rope::new(),
            folds: Rc::default(),
            rest: None,
        }
    }

    /// The text after some edits. The first one of an editor, and a text that
    /// was replaced as a whole, come as edits of a text never seen here: the
    /// rows tell.
    fn take(&mut self, edits: &[InputEdit], text: &Rope) {
        let mut painted = self.painted.borrow_mut();
        let known = painted.rows() == self.text.lines_len();
        for edit in edits {
            painted.changed(
                edit.start_position.row,
                edit.old_end_position.row,
                edit.new_end_position.row,
            );
        }
        if !edits.iter().all(|edit| keeps_folds(edit, &self.text, text)) {
            self.folds.take();
        }
        self.text = text.clone();
        let rows = text.lines_len();
        if !known || painted.rows() != rows {
            *painted = Painted::new(self.language, rows);
        }
    }

    /// Parse as much as fits into a frame and leave the rest to a task, which
    /// goes on between the frames. The state of a grammar can't leave its
    /// thread.
    fn parse(&mut self, window: &mut Window, cx: &mut Context<EditorState>) {
        self.rest = None;
        if parse_for(AT_ONCE, &self.painted, &self.text) {
            return;
        }
        let (painted, text, folds) = (self.painted.clone(), self.text.clone(), self.folds.clone());
        self.rest = Some(cx.spawn_in(window, async move |editor, cx| {
            loop {
                cx.background_executor().timer(PAUSE).await;
                let from = painted.borrow().next().map_or(0, |(row, _)| row);
                let done = parse_for(SLICE, &painted, &text);
                let to = painted.borrow().next().map_or(usize::MAX, |(row, _)| row);
                // Rows that nobody sees need no new frame.
                let there = editor.update(cx, |editor, cx| {
                    if done {
                        // Now it is known which brackets are code.
                        let found = folds_of(&painted.borrow(), &text);
                        folds.replace(Some(found.clone()));
                        editor.apply_highlighter_fold_candidates(found, cx);
                    }
                    let seen = editor.visible_row_range().unwrap_or(0..0);
                    if done || (from < seen.end && seen.start < to) {
                        cx.notify();
                    }
                });
                if done || there.is_err() {
                    return;
                }
            }
        }));
    }
}

/// Parse row after row until the time is up; whether that was all.
fn parse_for(time: Duration, painted: &RefCell<Painted>, text: &Rope) -> bool {
    let begun = Instant::now();
    loop {
        let next = painted.borrow().next();
        let Some((row, before)) = next else {
            return true;
        };
        if begun.elapsed() > time {
            return false;
        }
        let mut state = (*before).clone();
        let spans = state.line(&line(text, row));
        painted.borrow_mut().take(spans, state);
    }
}

/// A line with its newline, as the grammars want it.
fn line(text: &Rope, row: usize) -> String {
    let mut line = text.slice_line(row).to_string();
    if !line.ends_with('\n') {
        line.push('\n');
    }
    line
}

impl InputHighlighter for Painter {
    fn language(&self) -> SharedString {
        self.language.name.into()
    }

    fn update(
        &mut self,
        edit: Option<InputEdit>,
        text: &Rope,
        _: bool,
        window: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        self.take(edit.as_slice(), text);
        self.parse(window, cx);
    }

    fn update_batch(
        &mut self,
        edits: &[(InputEdit, Rope)],
        _: bool,
        window: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        let Some((_, text)) = edits.last() else {
            return;
        };
        let edits: Vec<InputEdit> = edits.iter().map(|(edit, _)| *edit).collect();
        self.take(&edits, text);
        self.parse(window, cx);
    }

    fn styles(
        &self,
        range: &Range<usize>,
        _: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        runs(&self.painted.borrow(), &self.text, range)
    }

    fn fold_ranges(&self, text: &Rope) -> Vec<FoldRange> {
        let mut known = self.folds.borrow_mut();
        known
            .get_or_insert_with(|| folds_of(&self.painted.borrow(), text))
            .clone()
    }
}

/// The styles of a part of the text, one after the other without a gap.
pub(super) fn runs(
    painted: &Painted,
    text: &Rope,
    range: &Range<usize>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut runs = Vec::new();
    let mut at = range.start;
    let mut row = text.offset_to_point(range.start).row;
    while at < range.end && row < text.lines_len() {
        let start = text.line_start_offset(row);
        let line = line(text, row);
        for (part, style) in line_styles(&line, painted.spans(row)) {
            let from = (start + part.start).max(at);
            let to = (start + part.end).min(range.end);
            if from < to {
                runs.push((from..to, style));
                at = to;
            }
        }
        row += 1;
    }
    if at < range.end {
        runs.push((at..range.end, HighlightStyle::default()));
    }
    runs
}

fn folds_of(painted: &Painted, text: &Rope) -> Vec<FoldRange> {
    // The brackets of a line that was not parsed yet are not known.
    let brackets = |row: usize, line: &str| {
        let mut at = 0;
        let mut found = String::new();
        for span in painted.spans(row) {
            let to = span.to.min(line.len());
            if matches!(span.role, Role::Bracket(_)) {
                found.push_str(line.get(at..to).unwrap_or_default());
            }
            at = to;
        }
        found
    };
    folds(text.to_string().split('\n'), brackets)
        .into_iter()
        .map(|fold| FoldRange::new(fold.start, fold.end))
        .collect()
}

/// Whether the lines of an edit stand as far in as before, so that every fold
/// stays what it was. In a file of many megabytes this is worth asking.
fn keeps_folds(edit: &InputEdit, before: &Rope, after: &Rope) -> bool {
    /// A longer edit is looked at as a whole.
    const FEW: usize = 200;
    let (first, last) = (edit.start_position.row, edit.old_end_position.row);
    last == edit.new_end_position.row
        && last - first < FEW
        && before.lines_len() == after.lines_len()
        && (first..=last).all(|row| {
            let shape_in = |text: &Rope| shape(&text.slice_line(row).to_string());
            shape_in(before) == shape_in(after)
        })
}

/// The styles of a line from its first byte to its last.
fn line_styles(
    line: &str,
    spans: &[crate::text::syntax::Span],
) -> Vec<(Range<usize>, HighlightStyle)> {
    static WORDS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(TODO|FIXME)\b:?").expect("a valid expression"));
    let mut styles = Vec::new();
    let mut at = 0;
    let mut add = |part: Range<usize>, role: Role| {
        if part.is_empty() {
            return;
        }
        let style = theme::style_of(role);
        // Words to come back to stand in comments, or in plain text.
        let prose = matches!(role, Role::Comment | Role::Text);
        let words = prose
            .then(|| line.get(part.clone()))
            .flatten()
            .filter(|text| text.contains("TODO") || text.contains("FIXME"));
        let mut from = part.start;
        if let Some(text) = words {
            for word in WORDS.find_iter(text) {
                let Some(marked) = theme::marked_word(word.as_str().starts_with('F')) else {
                    break;
                };
                let here = part.start + word.start()..part.start + word.end();
                if from < here.start {
                    styles.push((from..here.start, style));
                }
                from = here.end;
                styles.push((here, marked));
            }
        }
        if from < part.end {
            styles.push((from..part.end, style));
        }
    };
    for span in spans {
        // While a line is parsed again its old parts are shown, which may be
        // longer or cut a character.
        let to = span.to.min(line.len());
        if to > at && line.is_char_boundary(to) {
            add(at..to, span.role);
            at = to;
        }
    }
    add(at..line.len(), Role::Text);
    mark_trailing(line, mark_colours(line, spans, styles))
}

/// The first letter of a colour stands on the colour itself.
fn mark_colours(
    line: &str,
    spans: &[crate::text::syntax::Span],
    styles: Vec<(Range<usize>, HighlightStyle)>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    if !theme::shows_colours() {
        return styles;
    }
    let colours = colours::find(line, spans);
    if colours.is_empty() {
        return styles;
    }
    let mut marked = Vec::new();
    for (part, style) in styles {
        let mut from = part.start;
        for (at, colour) in &colours {
            let swatch = at.start..at.start + 1;
            if swatch.start < from || swatch.end > part.end {
                continue;
            }
            if from < swatch.start {
                marked.push((from..swatch.start, style));
            }
            from = swatch.end;
            marked.push((swatch, theme::swatch(*colour)));
        }
        if from < part.end {
            marked.push((from..part.end, style));
        }
    }
    marked
}

/// Put a ground under the spaces at the end.
fn mark_trailing(
    line: &str,
    mut styles: Vec<(Range<usize>, HighlightStyle)>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let body = line.trim_end_matches(['\n', '\r']);
    let used = body.trim_end().len();
    let Some(ground) = theme::trailing().filter(|_| used < body.len()) else {
        return styles;
    };
    styles.retain(|(part, _)| part.start < used);
    if let Some((last, _)) = styles.last_mut() {
        last.end = last.end.min(used);
    }
    let style = HighlightStyle {
        background_color: Some(ground),
        ..HighlightStyle::default()
    };
    styles.push((used..body.len(), style));
    if body.len() < line.len() {
        styles.push((body.len()..line.len(), HighlightStyle::default()));
    }
    styles
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::language::named;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    fn styles(language: &str, line: &str) -> Vec<(Range<usize>, HighlightStyle)> {
        let spans = State::start(named(language).unwrap()).line(line);
        line_styles(line, &spans)
    }

    fn cover(styles: &[(Range<usize>, HighlightStyle)], length: usize) {
        let mut at = 0;
        for (part, _) in styles {
            assert_eq!(part.start, at, "{styles:?}");
            at = part.end;
        }
        assert_eq!(at, length);
    }

    #[test]
    fn words_to_come_back_to_are_marked_in_comments_only() {
        let line = "let todo = 1; // TODO: later, FIXME\n";
        let found = styles("Rust", line);
        cover(&found, line.len());
        let marked: Vec<_> = found
            .iter()
            .filter(|(_, style)| style.background_color.is_some())
            .map(|(part, _)| &line[part.clone()])
            .collect();
        assert_eq!(marked, ["TODO:", "FIXME"]);
        let code = "let a = \"TODO\";\n";
        assert!(
            styles("Rust", code)
                .iter()
                .all(|(_, style)| style.background_color.is_none())
        );
    }

    #[test]
    fn spaces_at_the_end_have_a_ground() {
        for line in ["a  \n", "let a = 1; \t\n", "   \n", "// b \r\n"] {
            let found = styles("Rust", line);
            cover(&found, line.len());
            let marked = found
                .iter()
                .find(|(_, style)| style.background_color.is_some());
            let (part, _) = marked.unwrap();
            assert!(line[part.clone()].trim().is_empty(), "{line:?}");
        }
        assert!(
            styles("Rust", "a b\n")
                .iter()
                .all(|(_, style)| style.background_color.is_none())
        );
    }

    #[test]
    fn old_parts_of_a_changed_line_do_no_harm() {
        let spans = State::start(named("Rust").unwrap()).line("let long = \"string\";\n");
        for line in ["x\n", "é\n", "\n"] {
            cover(&line_styles(line, &spans), line.len());
        }
    }

    #[test]
    fn folds_stay_while_no_line_moves_in_or_out() {
        let before = Rope::from("a {\n    b\n\n}\n");
        let edit = |from: usize, old: usize, new: usize| InputEdit {
            start_byte: from,
            old_end_byte: old,
            new_end_byte: new,
            start_position: before.offset_to_point(from),
            old_end_position: before.offset_to_point(old),
            new_end_position: before.offset_to_point(from),
        };
        let typed = Rope::from("a {\n    bc\n\n}\n");
        assert!(keeps_folds(&edit(9, 9, 10), &before, &typed));
        let moved = Rope::from("a {\n     b\n\n}\n");
        assert!(!keeps_folds(&edit(8, 8, 9), &before, &moved));
        let filled = Rope::from("a {\n    b\nc\n}\n");
        assert!(!keeps_folds(&edit(10, 10, 11), &before, &filled));
        let longer = Rope::from("a {\n    b\n\n\n}\n");
        assert!(!keeps_folds(&edit(10, 10, 11), &before, &longer));
    }

    #[test]
    fn a_comparison_is_painted_with_the_colours_it_was_given() {
        let code = "const a = 1;\n/* why\n*/ let b;\n";
        let parts = diff_painter(theme::look())("TypeScript", code);
        let of = |word: &str| {
            let at = code.find(word).unwrap();
            let found = parts.iter().find(|(part, _)| part.contains(&at));
            found.and_then(|(_, style)| style.color)
        };
        assert_eq!(of("const"), theme::style_of(Role::Keyword).color);
        assert_eq!(of("why"), theme::style_of(Role::Comment).color);
        assert_eq!(of("*/"), theme::style_of(Role::Comment).color);
        assert!(diff_painter(theme::look())("Klingon", code).is_empty());
    }
}

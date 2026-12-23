//! Commands on whole lines and selections (spec 4.6). Each takes the text and
//! the selection and returns one edit, so it is one step of undo.

use super::language::Language;
use std::borrow::Cow;
use std::ops::Range;

/// Replace `range` with `text` and select `selection` in what results.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
    pub selection: Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LineCommand {
    MoveUp,
    MoveDown,
    Duplicate,
    Delete,
    Join,
    InsertAbove,
    InsertBelow,
    Sort,
    SortCase,
    Unique,
    Comment,
    BlockComment,
    Upper,
    Lower,
    Title,
    TrimTrailing,
    ToSpaces,
    ToTabs,
}

/// The empty line after the paragraph of `at`, or the one before it; the end
/// of the text when there is none.
pub fn paragraph(text: &str, at: usize, down: bool) -> usize {
    let is_empty = |line: &str| line.trim().is_empty();
    let here = text[..at].rfind('\n').map_or(0, |start| start + 1);
    let mut inside = !is_empty(text[here..].lines().next().unwrap_or_default());
    if down {
        let rest = &text[at..];
        let first = rest.find('\n').map_or(text.len(), |end| at + end + 1);
        let mut start = first;
        for line in text[first..].split_inclusive('\n') {
            if !is_empty(line) {
                inside = true;
            } else if inside {
                return start;
            }
            start += line.len();
        }
        return text.len();
    }
    let mut end = here;
    for line in text[..end].split_inclusive('\n').rev() {
        end -= line.len();
        if !is_empty(line) {
            inside = true;
        } else if inside {
            return end;
        }
    }
    0
}

/// The whole lines a selection touches, without the last line's ending. A
/// selection that ends at the start of a line doesn't touch that line.
pub fn touched(text: &str, selection: &Range<usize>) -> Range<usize> {
    let start = text[..selection.start].rfind('\n').map_or(0, |at| at + 1);
    let last = if selection.end > selection.start && text[..selection.end].ends_with('\n') {
        selection.end - 1
    } else {
        selection.end
    };
    let end = text[last..].find('\n').map_or(text.len(), |at| last + at);
    start..end
}

/// Run a command; `None` when it would change nothing.
pub fn run(
    command: LineCommand,
    text: &str,
    selection: Range<usize>,
    language: &Language,
    tab: usize,
) -> Option<Edit> {
    let lines = touched(text, &selection);
    let body = &text[lines.clone()];
    let edit = match command {
        LineCommand::MoveUp => return move_up(text, &selection, lines),
        LineCommand::MoveDown => return move_down(text, &selection, lines),
        LineCommand::Join => return join(text, lines),
        LineCommand::Duplicate => {
            let by = body.len() + 1;
            Edit {
                range: lines.end..lines.end,
                text: format!("\n{body}"),
                selection: selection.start + by..selection.end + by,
            }
        }
        LineCommand::Delete => delete(text, lines),
        LineCommand::InsertAbove => {
            let indent = indent_of(body);
            let caret = lines.start + indent.len();
            Edit {
                range: lines.start..lines.start,
                text: format!("{indent}\n"),
                selection: caret..caret,
            }
        }
        LineCommand::InsertBelow => {
            let indent = indent_of(body);
            let caret = lines.end + 1 + indent.len();
            Edit {
                range: lines.end..lines.end,
                text: format!("\n{indent}"),
                selection: caret..caret,
            }
        }
        LineCommand::Sort | LineCommand::SortCase | LineCommand::Unique => {
            whole(lines, arrange(command, body))
        }
        LineCommand::Comment => match language.line_comment {
            Some(mark) => whole(lines, toggle_comment(body, mark)),
            None => return block_comment(text, lines, language),
        },
        LineCommand::BlockComment => {
            let range = if selection.is_empty() {
                lines
            } else {
                selection
            };
            return block_comment(text, range, language);
        }
        LineCommand::Upper | LineCommand::Lower | LineCommand::Title => {
            let range = if selection.is_empty() {
                lines
            } else {
                selection
            };
            let source = &text[range.clone()];
            let changed = match command {
                LineCommand::Upper => source.to_uppercase(),
                LineCommand::Lower => source.to_lowercase(),
                _ => title_case(source),
            };
            whole(range, changed)
        }
        LineCommand::TrimTrailing => whole(lines, trim_trailing(body)),
        LineCommand::ToSpaces => whole(lines, map_indent(body, |width| " ".repeat(width), tab)),
        LineCommand::ToTabs => whole(
            lines,
            map_indent(
                body,
                |width| "\t".repeat(width / tab) + &" ".repeat(width % tab),
                tab,
            ),
        ),
    };
    (text[edit.range.clone()] != edit.text).then_some(edit)
}

/// The whole text with spaces where its lines were indented with tabs.
pub fn spaces_for_tabs(text: &str, tab: usize) -> String {
    map_indent(text, |width| " ".repeat(width), tab)
}

/// Put `text` in place of `range` and select it.
fn whole(range: Range<usize>, text: String) -> Edit {
    Edit {
        selection: range.start..range.start + text.len(),
        range,
        text,
    }
}

fn delete(text: &str, lines: Range<usize>) -> Edit {
    let range = if lines.end < text.len() {
        lines.start..lines.end + 1
    } else {
        lines.start.saturating_sub(1)..lines.end
    };
    Edit {
        selection: range.start..range.start,
        range,
        text: String::new(),
    }
}

fn arrange(command: LineCommand, body: &str) -> String {
    let mut rows: Vec<&str> = body.split('\n').collect();
    match command {
        LineCommand::Sort => rows.sort_by_cached_key(|row| row.to_lowercase()),
        LineCommand::SortCase => rows.sort_unstable(),
        _ => {
            let mut seen = std::collections::HashSet::new();
            rows.retain(|row| seen.insert(*row));
        }
    }
    rows.join("\n")
}

fn move_up(text: &str, selection: &Range<usize>, lines: Range<usize>) -> Option<Edit> {
    if lines.start == 0 {
        return None;
    }
    let above = text[..lines.start - 1].rfind('\n').map_or(0, |at| at + 1);
    let neighbour = &text[above..lines.start - 1];
    let by = neighbour.len() + 1;
    Some(Edit {
        range: above..lines.end,
        text: format!("{}\n{neighbour}", &text[lines.clone()]),
        selection: selection.start - by..selection.end.min(lines.end) - by,
    })
}

fn move_down(text: &str, selection: &Range<usize>, lines: Range<usize>) -> Option<Edit> {
    if lines.end == text.len() {
        return None;
    }
    let next = lines.end + 1;
    let below = text[next..].find('\n').map_or(text.len(), |at| next + at);
    let neighbour = &text[next..below];
    let by = neighbour.len() + 1;
    Some(Edit {
        range: lines.start..below,
        text: format!("{neighbour}\n{}", &text[lines.clone()]),
        selection: selection.start + by..selection.end.min(lines.end) + by,
    })
}

/// One line out of the selected ones, or of this line and the next.
fn join(text: &str, lines: Range<usize>) -> Option<Edit> {
    let range = if text[lines.clone()].contains('\n') {
        lines
    } else {
        let next = text[lines.end..].strip_prefix('\n')?;
        let end = next.find('\n').unwrap_or(next.len());
        lines.start..lines.end + 1 + end
    };
    let (first, rest) = text[range.clone()].split_once('\n')?;
    let mut joined = first.trim_end().to_string();
    let mut caret = range.start + joined.len();
    for row in rest
        .split('\n')
        .map(str::trim)
        .filter(|row| !row.is_empty())
    {
        if !joined.trim().is_empty() {
            joined.push(' ');
        }
        caret = range.start + joined.len();
        joined.push_str(row);
    }
    Some(Edit {
        range,
        text: joined,
        selection: caret..caret,
    })
}

/// Lines from somewhere else with the indent of the line they go to.
pub fn indented_like(pasted: &str, indent: &str) -> String {
    let pasted = pasted.replace("\r\n", "\n");
    let own = pasted
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| indent_of(line).len())
        .min()
        .unwrap_or_default();
    let moved: Vec<String> = pasted
        .split('\n')
        .enumerate()
        .map(|(index, line)| {
            let bare = line.get(own..).unwrap_or_else(|| line.trim_start());
            if index == 0 || bare.is_empty() {
                bare.to_string()
            } else {
                format!("{indent}{bare}")
            }
        })
        .collect();
    moved.join("\n")
}

pub fn indent_of(line: &str) -> &str {
    let row = line.split('\n').next().unwrap_or(line);
    &row[..row.len() - row.trim_start_matches([' ', '\t']).len()]
}

/// Comments every line, or uncomments them when all are comments already. The
/// marks stand in one column, at the smallest indent.
fn toggle_comment(body: &str, mark: &str) -> String {
    let word = mark.trim_end();
    let filled = || body.split('\n').filter(|row| !row.trim().is_empty());
    // Only spaces and tabs are indent: other blanks, such as the wide space of
    // CJK text, are a part of the line.
    let commented = filled().next().is_some()
        && filled().all(|row| row[indent_of(row).len()..].starts_with(word));
    let column = filled()
        .map(|row| indent_of(row).len())
        .min()
        .unwrap_or_default();
    let rows: Vec<String> = body
        .split('\n')
        .map(|row| {
            if row.trim().is_empty() {
                return row.to_string();
            }
            if commented {
                let indent = indent_of(row);
                let rest = &row[indent.len() + word.len()..];
                return format!("{indent}{}", rest.strip_prefix(' ').unwrap_or(rest));
            }
            let (indent, rest) = row.split_at(column);
            format!("{indent}{word} {rest}")
        })
        .collect();
    rows.join("\n")
}

fn block_comment(text: &str, range: Range<usize>, language: &Language) -> Option<Edit> {
    let (open, close) = language.block_comment?;
    let body = &text[range.clone()];
    let inner = body.trim();
    if inner.is_empty() {
        return None;
    }
    let start = range.start + body.len() - body.trim_start().len();
    let range = start..start + inner.len();
    let bare = inner
        .strip_prefix(open)
        .and_then(|rest| rest.strip_suffix(close));
    let changed = match bare {
        Some(bare) => bare.trim().to_string(),
        None => format!("{open} {inner} {close}"),
    };
    Some(whole(range, changed))
}

fn title_case(text: &str) -> String {
    let mut begins = true;
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if begins {
            out.extend(c.to_uppercase());
        } else {
            out.extend(c.to_lowercase());
        }
        begins = !c.is_alphanumeric() && c != '\'';
    }
    out
}

/// Which lines saving may touch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    Whole,
    /// Those that differ from the saved text.
    Changed,
}

/// What saving does to the spaces of a text (spec 3.4).
#[derive(Clone, Copy, Debug)]
pub struct Tidy {
    /// Take the spaces at the ends of lines away.
    pub trim: Option<Reach>,
    /// Put spaces in place of the tabs lines are indented with.
    pub spaces: Option<Reach>,
    /// The width of a tab.
    pub width: usize,
    /// Two spaces at the end of a line break it, as in Markdown.
    pub breaks: bool,
}

/// The text with its spaces tidied. `changed` is asked for the lines that
/// differ from the saved text, from 0, only when they matter.
pub fn tidied(text: &str, tidy: &Tidy, changed: impl FnOnce() -> Vec<Range<usize>>) -> String {
    let needs = [tidy.trim, tidy.spaces].contains(&Some(Reach::Changed));
    let changed = if needs { changed() } else { Vec::new() };
    let mut next = changed.iter().peekable();
    let rows: Vec<Cow<str>> = text
        .split('\n')
        .enumerate()
        .map(|(number, row)| {
            while next.next_if(|range| range.end <= number).is_some() {}
            let is_changed = next.peek().is_some_and(|range| range.start <= number);
            let reaches = |reach| reach == Reach::Whole || is_changed;
            let mut row = Cow::Borrowed(row);
            if let Some(reach) = tidy.trim.filter(|reach| reaches(*reach)) {
                let short = row.trim_end_matches([' ', '\t']);
                let is_break = tidy.breaks
                    && reach == Reach::Changed
                    && !short.is_empty()
                    && row.ends_with("  ");
                if !is_break {
                    let length = short.len();
                    row = Cow::Owned(row[..length].to_string());
                }
            }
            if tidy.spaces.is_some_and(reaches) && indent_of(&row).contains('\t') {
                row = Cow::Owned(spaces_for_tabs(&row, tidy.width));
            }
            row
        })
        .collect();
    rows.join("\n")
}

pub fn trim_trailing(text: &str) -> String {
    let rows: Vec<&str> = text
        .split('\n')
        .map(|row| row.trim_end_matches([' ', '\t']))
        .collect();
    rows.join("\n")
}

fn map_indent(text: &str, write: impl Fn(usize) -> String, tab: usize) -> String {
    let rows: Vec<String> = text
        .split('\n')
        .map(|row| {
            let indent = indent_of(row);
            let width = indent.chars().fold(0, |width, c| {
                if c == '\t' {
                    (width / tab + 1) * tab
                } else {
                    width + 1
                }
            });
            write(width) + &row[indent.len()..]
        })
        .collect();
    rows.join("\n")
}

/// How a text is indented already: with spaces or not, and how wide. `None`
/// when too few lines are indented to tell.
pub fn detect_indent(text: &str) -> Option<(bool, usize)> {
    /// Enough lines to be sure of any real file.
    const LOOK: usize = 2000;
    let (mut tabs, mut spaces) = (0, 0);
    let mut steps = [0usize; 9];
    let mut before = 0;
    for line in text
        .lines()
        .take(LOOK)
        .filter(|line| !line.trim().is_empty())
    {
        let indent = indent_of(line);
        if indent.starts_with('\t') {
            tabs += 1;
            continue;
        }
        // The body of a block comment stands one space further in.
        if line.trim_start().starts_with('*') {
            continue;
        }
        spaces += usize::from(!indent.is_empty());
        let step = indent.len().abs_diff(before);
        if (2..steps.len()).contains(&step) {
            steps[step] += 1;
        }
        before = indent.len();
    }
    if tabs > spaces {
        return Some((false, 4));
    }
    let (width, count) = (2..steps.len())
        .map(|width| (width, steps[width]))
        .max_by_key(|(width, count)| (*count, usize::MAX - width))?;
    (count > 1).then_some((true, width))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::language::named;

    /// The text after a command, with the selection in square brackets.
    fn after(command: LineCommand, marked: &str) -> String {
        after_in("Rust", command, marked)
    }

    fn after_in(language: &str, command: LineCommand, marked: &str) -> String {
        let start = marked.find('[').unwrap();
        let end = marked.find(']').unwrap() - '['.len_utf8();
        let text = marked.replace(['[', ']'], "");
        let language = named(language).unwrap();
        let Some(edit) = run(command, &text, start..end, language, 4) else {
            return marked.to_string();
        };
        let mut out = text.clone();
        out.replace_range(edit.range, &edit.text);
        out.insert(edit.selection.end, ']');
        out.insert(edit.selection.start, '[');
        out
    }

    #[test]
    fn lines_move_past_their_neighbours_and_stop_at_the_ends() {
        use LineCommand::{MoveDown, MoveUp};
        assert_eq!(after(MoveUp, "a\nb[]b\nc"), "b[]b\na\nc");
        assert_eq!(after(MoveDown, "a[]\nbb\nc"), "bb\na[]\nc");
        assert_eq!(after(MoveDown, "[a\nb]\nc"), "c\n[a\nb]");
        assert_eq!(after(MoveDown, "[a\n]b"), "b\n[a]");
        assert_eq!(after(MoveUp, "a[]\nb"), "a[]\nb");
        assert_eq!(after(MoveDown, "a\nb[]"), "a\nb[]");
    }

    #[test]
    fn a_line_is_duplicated_deleted_and_joined() {
        use LineCommand::{Delete, Duplicate, Join};
        assert_eq!(after(Duplicate, "a[b]\nc"), "ab\na[b]\nc");
        assert_eq!(after(Delete, "a\nb[]\nc"), "a\n[]c");
        assert_eq!(after(Delete, "a\nb[]"), "a[]");
        assert_eq!(after(Delete, "a[]"), "[]");
        assert_eq!(after(Join, "let a =[]\n    1;\nb"), "let a = []1;\nb");
        assert_eq!(after(Join, "[a\n\n  b\nc]"), "a b []c");
        assert_eq!(after(Join, "a[]"), "a[]");
    }

    #[test]
    fn a_new_line_takes_the_indent_of_its_neighbour() {
        use LineCommand::{InsertAbove, InsertBelow};
        assert_eq!(after(InsertBelow, "    a[]b\nc"), "    ab\n    []\nc");
        assert_eq!(after(InsertAbove, "x\n  a[]"), "x\n  []\n  a");
    }

    #[test]
    fn sorting_keeps_the_lines_and_unique_drops_repeats() {
        use LineCommand::{Sort, SortCase, Unique};
        assert_eq!(after(Sort, "[b\nA\nc]"), "[A\nb\nc]");
        assert_eq!(after(SortCase, "[b\nA\na]"), "[A\na\nb]");
        assert_eq!(after(Unique, "[a\nb\na]"), "[a\nb]");
    }

    #[test]
    fn comments_go_on_in_one_column_and_come_off_again() {
        use LineCommand::Comment;
        let on = after(Comment, "[    if a {\n\n        b();]");
        assert_eq!(on, "[    // if a {\n\n    //     b();]");
        assert_eq!(after(Comment, &on), "[    if a {\n\n        b();]");
        assert_eq!(after(Comment, "//a[]"), "[a]");
        assert_eq!(after_in("HTML", Comment, "  <b>[]"), "  [<!-- <b> -->]");
        assert_eq!(after_in("Plain text", Comment, "a[]"), "a[]");
    }

    #[test]
    fn a_wide_space_before_a_comment_is_not_cut_in_half() {
        use LineCommand::Comment;
        assert_eq!(
            after(Comment, "\u{3000}// a[]"),
            "[// \u{3000}// a]",
            "the line is no comment yet"
        );
        assert_eq!(after(Comment, "  // \u{3000}a[]"), "[  \u{3000}a]");
    }

    #[test]
    fn a_block_comment_wraps_the_selection_only() {
        use LineCommand::BlockComment;
        assert_eq!(after(BlockComment, "a([b], c)"), "a([/* b */], c)");
        assert_eq!(after(BlockComment, "a([/* b */], c)"), "a([b], c)");
        assert_eq!(after(BlockComment, "  []\n"), "  []\n");
    }

    #[test]
    fn letters_change_case_in_any_alphabet() {
        use LineCommand::{Lower, Title, Upper};
        assert_eq!(after(Upper, "a[б]в"), "a[Б]в");
        assert_eq!(after(Lower, "ABC[]"), "[abc]");
        assert_eq!(after(Title, "[don't PANIC, пані]"), "[Don't Panic, Пані]");
    }

    #[test]
    fn indents_convert_both_ways() {
        use LineCommand::{ToSpaces, ToTabs, TrimTrailing};
        assert_eq!(after(ToSpaces, "[\ta\n  \tb]"), "[    a\n    b]");
        assert_eq!(after(ToTabs, "[      a\tb]"), "[\t  a\tb]");
        assert_eq!(spaces_for_tabs("\ta\tb\n", 2), "  a\tb\n");
        assert_eq!(after(TrimTrailing, "[a  \n\t\nb]"), "[a\n\nb]");
    }

    #[test]
    fn the_indent_of_a_file_is_recognised() {
        let two = "a:\n  b:\n    c\n  d\n";
        assert_eq!(detect_indent(two), Some((true, 2)));
        let four = "fn a() {\n    b();\n    /*\n     * text\n     */\n    if c {\n        d();\n    }\n}\n";
        assert_eq!(detect_indent(four), Some((true, 4)));
        assert_eq!(detect_indent("a\n\tb\n\tc\n"), Some((false, 4)));
        assert_eq!(detect_indent("a\nb\n"), None);
    }

    #[test]
    fn paragraphs_are_parted_by_empty_lines() {
        let text = "one\ntwo\n\n\nthree\nfour\n\nfive";
        assert_eq!(paragraph(text, 1, true), 8);
        assert_eq!(paragraph(text, 8, true), 21);
        assert_eq!(paragraph(text, 21, true), text.len());
        assert_eq!(paragraph(text, text.len(), true), text.len());
        assert_eq!(paragraph(text, text.len(), false), 21);
        assert_eq!(paragraph(text, 21, false), 9);
        assert_eq!(paragraph(text, 9, false), 0);
        assert_eq!(paragraph(text, 0, false), 0);
    }
}

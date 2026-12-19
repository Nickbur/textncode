//! Which lines of a text can be folded (spec 5.1): by the indent, by regions
//! that comments name, by brackets whose inside is not indented.

use super::painted::indent;
use regex::Regex;
use std::collections::HashSet;
use std::ops::Range;
use std::sync::LazyLock;

/// `#region` as the languages write it: `// #region`, `# region`,
/// `<!-- #region -->`, `/* #region */`, `//region`.
static REGION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:(?://|/\*|<!--|--|;)\s*#?|#\s*)(end)?region\b").expect("a constant")
});

/// What folding has to know of a line. An edit that leaves it as it was moves
/// no fold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shape {
    /// `None` for an empty line.
    indent: Option<usize>,
    /// The beginning of a region, or its end.
    region: Option<bool>,
    /// The brackets of the line, also those in strings.
    brackets: String,
}

pub fn shape(line: &str) -> Shape {
    Shape {
        indent: (!line.trim().is_empty()).then(|| indent(line)),
        region: region(line),
        brackets: line.matches(is_bracket).collect(),
    }
}

fn is_bracket(c: char) -> bool {
    "()[]{}".contains(c)
}

fn region(line: &str) -> Option<bool> {
    if !line.contains("region") {
        return None;
    }
    REGION.captures(line).map(|found| found.get(1).is_none())
}

/// The folds of a text as the line that stays and the next one that is shown
/// again. `brackets` gives those of a line that are code and not a part of a
/// string; it may not know them.
pub fn folds<'a>(
    lines: impl Iterator<Item = &'a str>,
    brackets: impl Fn(usize, &str) -> String,
) -> Vec<Range<usize>> {
    let (mut of_regions, mut of_indent, mut of_brackets) = (Vec::new(), Vec::new(), Vec::new());
    // What is open with the line it began at, the innermost last.
    let mut open_regions: Vec<usize> = Vec::new();
    let mut open_lines: Vec<(usize, usize)> = Vec::new();
    let mut open_brackets: Vec<(char, usize)> = Vec::new();
    let (mut last, mut rows) = (0, 0);
    for (row, line) in lines.enumerate() {
        rows = row + 1;
        if line.trim().is_empty() {
            continue;
        }
        match region(line) {
            Some(true) => open_regions.push(row),
            Some(false) => of_regions.extend(open_regions.pop().map(|above| above..row + 1)),
            None => {}
        }
        for bracket in brackets(row, line).chars() {
            let Some(opening) = opening(bracket) else {
                open_brackets.push((bracket, row));
                continue;
            };
            // A bracket too many closes nothing.
            if let Some(at) = open_brackets
                .iter()
                .rposition(|(known, _)| *known == opening)
            {
                of_brackets.push(open_brackets[at].1..row);
                open_brackets.truncate(at);
            }
        }
        let indent = indent(line);
        while let Some((above, _)) = open_lines.pop_if(|(_, known)| *known >= indent) {
            of_indent.push(above..last + 1);
        }
        open_lines.push((row, indent));
        last = row;
    }
    of_indent.extend(open_lines.into_iter().map(|(above, _)| above..last + 1));
    let mut known = HashSet::new();
    let mut found: Vec<Range<usize>> = of_regions
        .into_iter()
        .chain(of_indent)
        .chain(of_brackets)
        // The last line of a text has nothing below it to end at.
        .map(|fold| fold.start..fold.end.min(rows.saturating_sub(1)))
        // Only the lines between the first and the last are hidden.
        .filter(|fold| fold.end > fold.start + 1 && known.insert(fold.start))
        .collect();
    found.sort_unstable_by_key(|fold| fold.start);
    found
}

/// The bracket a closing one belongs to.
fn opening(bracket: char) -> Option<char> {
    match bracket {
        ')' => Some('('),
        ']' => Some('['),
        '}' => Some('{'),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first and the last line of every fold.
    fn all(text: &str) -> Vec<(usize, usize)> {
        folds(text.lines(), |_, line| shape(line).brackets)
            .into_iter()
            .map(|fold| (fold.start, fold.end))
            .collect()
    }

    #[test]
    fn folds_follow_the_indent_and_end_at_the_next_line() {
        let text = "a {\n    b {\n        c\n\n    }\n    d\n}\ne:\n\tf\n\tg\n\nh\n";
        assert_eq!(all(text), [(0, 6), (1, 3), (7, 10)]);
        assert!(all("one\ntwo\n").is_empty());
        assert!(all("").is_empty());
        // The last line stays: there is none below it.
        assert_eq!(all("a:\n  b\n  c"), [(0, 2)]);
    }

    #[test]
    fn regions_fold_with_their_end() {
        for (begin, end) in [
            ("// #region Berths", "// #endregion"),
            ("//region Berths", "//endregion"),
            ("# region", "# endregion"),
            ("<!-- #region -->", "<!-- #endregion -->"),
            ("/* #region */", "/* #endregion */"),
        ] {
            let text = format!("{begin}\na\nb\n{end}\nc\n");
            assert_eq!(all(&text), [(0, 4)], "{begin}");
        }
        assert!(all("// #endregion\na\nb\n").is_empty());
        assert!(all("the region\na\nb\n# endregion\n").is_empty());
    }

    #[test]
    fn brackets_fold_what_is_not_indented() {
        let text = "switch (berth) {\ncase 1:\n}\nlist = [\n1,\n2)\n]\n";
        assert_eq!(all(text), [(0, 2), (3, 6)]);
        assert!(folds(text.lines(), |_, _| String::new()).is_empty());
    }

    #[test]
    fn an_edit_that_keeps_the_shape_keeps_the_folds() {
        assert_eq!(shape("  a(b)"), shape("  long(name)"));
        assert_ne!(shape("  a"), shape("    a"));
        assert_ne!(shape("// region"), shape("// regal"));
        assert_ne!(shape("a("), shape("a"));
        assert_eq!(shape("   ").indent, None);
    }
}

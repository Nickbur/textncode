//! What a Markdown file needs before it is shown (spec 5.3), and the places in
//! it: headings by their links, boxes of lists.

use super::{language, line_at, outline};
use regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

/// The tags that stand for a block of their own.
static BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    let names = "p|div|h[1-6]|td|th|tr|table|li|ul|ol|pre|blockquote|details|summary|hr";
    Regex::new(&format!(r"(?is)<(/?)({names})\b([^>]*)>")).expect("a constant")
});
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?s)<[^>]*>").expect("a constant"));
static ALIGN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\balign\s*=\s*["']?(?:center|right)\b"#).expect("a constant")
});
/// A picture of Markdown alone in its line, with or without a link.
static PICTURE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:!\[[^\]]*\]\([^)]*\)|\[!\[[^\]]*\]\([^)]*\)\]\([^)]*\))$").expect("a constant")
});
static ITEM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(\s*)(?:[-*+]|(\d+)[.)])\s+(\[[ xX]\]\s)?").expect("a constant")
});

/// The text as the view gets it. Two things the view leaves out are written
/// into it: the marks of a list inside a task, and what brings pictures to the
/// middle of a page and beside each other. The lines keep their numbers.
pub fn shown(text: &str) -> String {
    with_marks(&with_lone_pictures(&with_pictures(text)))
}

/// Pictures in an element of HTML: the view puts each below the last and at
/// the left. Inside a `span` they stand in one line, and where the text would;
/// one alone needs some text beside it for that.
fn with_pictures(text: &str) -> String {
    let code = blocks_of_code(text);
    let tags: Vec<_> = BLOCK.captures_iter(text).collect();
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for pair in tags.windows(2) {
        // The innermost elements: the next tag of a block closes the last one.
        let (open, close) = (&pair[0], &pair[1]);
        let fits = open[1].is_empty() && !close[1].is_empty();
        let (Some(start), Some(end)) = (open.get(0), close.get(0)) else {
            continue;
        };
        if !fits || code.iter().any(|block| block.contains(&start.start())) {
            continue;
        }
        let inside = &text[start.end()..end.start()];
        let count = inside.to_lowercase().matches("<img").count();
        let alone = count == 1 && TAG.replace_all(inside, "").trim().is_empty();
        // An empty line ends the HTML and begins Markdown.
        let broken = inside.trim().lines().any(|line| line.trim().is_empty());
        if broken || count == 0 || (count == 1 && !ALIGN.is_match(&open[3])) {
            continue;
        }
        let last = start.end() + inside.trim_end().len();
        out.push_str(&text[from..start.end()]);
        out.push_str("<span>");
        out.push_str(&text[start.end()..last]);
        out.push_str(if alone { "&nbsp;</span>" } else { "</span>" });
        from = last;
    }
    out.push_str(&text[from..]);
    out
}

/// The same for a picture between a `<div align="center">` and its end, which
/// stand in lines of their own with Markdown between them.
fn with_lone_pictures(text: &str) -> String {
    let code = blocks_of_code(text);
    let mut out = String::with_capacity(text.len());
    let mut around: Vec<bool> = Vec::new();
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let at = start;
        start += line.len();
        out.push_str(line);
        if code.iter().any(|block| block.contains(&at)) {
            continue;
        }
        let words = line.trim();
        let low = words.to_lowercase();
        if low.starts_with("<div") && !low.contains("</div") {
            around.push(ALIGN.is_match(words));
        } else if low == "</div>" {
            around.pop();
        } else if around.last() == Some(&true) {
            let tags = low.contains("<img") && TAG.replace_all(words, "").is_empty();
            if tags || PICTURE.is_match(words) {
                let end = line[line.trim_end().len()..].len();
                out.insert_str(out.len() - end, "&nbsp;");
            }
        }
    }
    out
}

fn with_marks(text: &str) -> String {
    let code = blocks_of_code(text);
    let mut out = String::with_capacity(text.len());
    // The items around the line: how far each is moved in, and whether it has
    // a box.
    let mut around: Vec<(usize, bool)> = Vec::new();
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let at = start;
        start += line.len();
        let item = ITEM.captures(line);
        let Some(item) = item.filter(|_| !code.iter().any(|block| block.contains(&at))) else {
            if !line.trim().is_empty() && !line.starts_with(char::is_whitespace) {
                around.clear();
            }
            out.push_str(line);
            continue;
        };
        let indent = item[1].len();
        while around.last().is_some_and(|(above, _)| *above >= indent) {
            around.pop();
        }
        let in_task = around.last().is_some_and(|(_, task)| *task);
        let task = item.get(3).is_some();
        around.push((indent, task));
        let words = item[0].len();
        out.push_str(&line[..words]);
        if in_task && !task {
            match item.get(2) {
                Some(number) => {
                    out.push_str(number.as_str());
                    out.push_str("\\. ");
                }
                // unslop-allow: the mark of a list as the view draws it elsewhere
                None => out.push_str("\u{2022} "),
            }
        }
        out.push_str(&line[words..]);
    }
    out
}

/// The blocks between fences.
fn blocks_of_code(text: &str) -> Vec<Range<usize>> {
    let mut blocks = Vec::new();
    let mut open: Option<(usize, &str)> = None;
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let words = line.trim();
        let fence = |mark: char| {
            let count = words.chars().take_while(|c| *c == mark).count();
            (count >= 3).then(|| &words[..count])
        };
        match (open, fence('`').or_else(|| fence('~'))) {
            (None, Some(fence)) => open = Some((start, fence)),
            (Some((from, opened)), Some(_)) if words.starts_with(opened) => {
                let end = start + line.len();
                // Only a bare fence closes a block.
                if words.trim_matches(['`', '~']).is_empty() {
                    blocks.push(from..end);
                    open = None;
                }
            }
            _ => {}
        }
        start += line.len();
    }
    blocks.extend(open.map(|(from, _)| from..text.len()));
    blocks
}

/// The name a heading is linked by, made the way GitHub does it.
fn anchor(heading: &str) -> String {
    heading
        .trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

/// Where the words of the heading with this link begin, or the element that
/// has it for its name.
pub fn heading_at(text: &str, name: &str) -> Option<usize> {
    let mut seen: Vec<String> = Vec::new();
    for symbol in outline::of(text, language::named("Markdown")?) {
        let own = anchor(&symbol.name);
        let twins = seen.iter().filter(|other| **other == own).count();
        let link = match twins {
            0 => own.clone(),
            _ => format!("{own}-{twins}"),
        };
        if link == name {
            let start = line_start(text, symbol.line);
            let line = text[start..].lines().next().unwrap_or_default();
            // The marks before the words are not shown.
            let words = line.trim_start_matches(['#', ' ']);
            return Some(start + line.len() - words.len());
        }
        seen.push(own);
    }
    [format!("id=\"{name}\""), format!("name=\"{name}\"")]
        .iter()
        .find_map(|own| text.find(own.as_str()))
}

pub fn line_start(text: &str, line: usize) -> usize {
    text.split_inclusive('\n').take(line).map(str::len).sum()
}

/// The box in the line of `text` that is the line at `offset` of what is
/// shown.
pub fn box_at(text: &str, shown: &str, offset: usize) -> Option<Range<usize>> {
    let (row, _) = line_at(shown, offset);
    let start = line_start(text, row);
    let line = text[start..].lines().next()?;
    let item = ITEM.captures(line)?.get(3)?;
    Some(start + item.start()..start + item.start() + 3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_stand_in_a_line_and_in_the_middle() {
        let page = "<p align=\"center\">\n  <a href=\"x\"><img src=\"a.png\"></a>\n</p>\n\nText\n";
        let got = shown(page);
        assert!(got.contains("</a>&nbsp;</span>\n</p>"), "{got}");
        assert!(got.contains("<p align=\"center\"><span>\n"), "{got}");
        assert_eq!(got.lines().count(), page.lines().count());
        let two = "<div><p><img src=\"a\">\n<img src=\"b\"></p></div>\n";
        assert_eq!(
            shown(two),
            "<div><p><span><img src=\"a\">\n<img src=\"b\"></span></p></div>\n"
        );
        for other in [
            "<p><img src=\"a\"></p>\n",
            "<p align=\"center\">words</p>\n",
            "```html\n<p align=\"center\"><img src=\"a\"></p>\n```\n",
        ] {
            assert_eq!(shown(other), other);
        }
    }

    #[test]
    fn a_picture_between_the_tags_of_a_div_goes_to_the_middle() {
        let page = "<div align=\"center\">\n\n![a](a.png)\n\n<img src=\"b\">\n\nwords ![c](c)\n\n</div>\n\n![d](d)\n";
        let expected = "<div align=\"center\">\n\n![a](a.png)&nbsp;\n\n<img src=\"b\">&nbsp;\n\nwords ![c](c)\n\n</div>\n\n![d](d)\n";
        assert_eq!(shown(page), expected);
        let code = "<div align=\"right\">\n\n```\n![a](b)\n```\n\n[![a](b)](c)\n</div>\n";
        assert!(shown(code).contains("```\n![a](b)\n```\n\n[![a](b)](c)&nbsp;\n"));
    }

    #[test]
    fn a_list_inside_a_task_keeps_its_marks() {
        let list = "- [ ] one\n  - plain\n    - deeper\n  2. second\n  - [x] done\n- last\n\nText\n  - not\n";
        // unslop-allow: the mark of a list as the view draws it elsewhere
        let expected = "- [ ] one\n  - \u{2022} plain\n    - deeper\n  2. 2\\. second\n  - [x] done\n- last\n\nText\n  - not\n";
        assert_eq!(shown(list), expected);
        let code = "~~~\n- [ ] one\n  - plain\n~~~\n";
        assert_eq!(shown(code), code);
    }

    #[test]
    fn fences_hold_what_is_between_them() {
        let text = "````md\n```ts\n```\n````\nafter\n```\nopen";
        let blocks = blocks_of_code(text);
        assert_eq!(&text[blocks[0].clone()], "````md\n```ts\n```\n````\n");
        assert_eq!(&text[blocks[1].clone()], "```\nopen");
    }

    #[test]
    fn headings_are_found_by_their_links() {
        assert_eq!(anchor("What it isn't"), "what-it-isnt");
        assert_eq!(anchor(" `Act::Move`, twice "), "actmove-twice");
        let text = "# One\n\ntext\n\n## Two words\n\n## One\n\n<a name=\"own\"></a>\n";
        let found = |name: &str| heading_at(text, name).map(|at| &text[at..]);
        assert!(found("two-words").unwrap().starts_with("Two words\n"));
        assert!(found("one").unwrap().starts_with("One\n\ntext"));
        assert!(found("one-1").unwrap().starts_with("One\n\n<a"));
        assert!(found("own").unwrap().starts_with("name=\"own\""));
        assert_eq!(found("three"), None);
        assert_eq!(line_start(text, 2), 7);
        assert_eq!(line_start(text, 99), text.len());
    }

    #[test]
    fn a_box_is_found_in_the_text_by_its_line() {
        let text = "- [ ] one\n  - plain\n  - [x] two\n";
        let shown = shown(text);
        let at = shown.find("[x]").unwrap();
        assert_eq!(&text[box_at(text, &shown, at).unwrap()], "[x]");
        assert_eq!(&text[box_at(text, &shown, 3).unwrap()], "[ ]");
        assert_eq!(box_at(text, &shown, shown.find("plain").unwrap()), None);
    }
}

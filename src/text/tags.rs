//! Tags of HTML and its relatives: which two belong together, and putting the
//! attributes of one on lines of their own.

use std::ops::Range;

/// Elements that have no closing tag.
const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// Reading stops here: a file this long is not written by hand.
const MOST: usize = 2_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Tag {
    /// From `<` up to and with `>`.
    whole: Range<usize>,
    name: Range<usize>,
    closing: bool,
    alone: bool,
}

pub fn has_tags(language: &str) -> bool {
    matches!(
        language,
        "Astro" | "HTML" | "JavaScript" | "PHP" | "SVG" | "Svelte" | "TSX" | "Twig" | "Vue" | "XML"
    )
}

/// The names of the two tags that belong together, the one at `caret` first.
pub fn pair(text: &str, caret: usize) -> Option<(Range<usize>, Range<usize>)> {
    if text.len() > MOST {
        return None;
    }
    let tags = tags(text);
    let here = tags
        .iter()
        .position(|tag| tag.name.start <= caret && caret <= tag.name.end && !tag.alone)?;
    let name = |tag: &Tag| &text[tag.name.clone()];
    let own = &tags[here];
    let mut depth = 0usize;
    let mut search = |tag: &&Tag| {
        if tag.alone || name(tag) != name(own) {
            return false;
        }
        if tag.closing == own.closing {
            depth += 1;
            return false;
        }
        if depth == 0 {
            return true;
        }
        depth -= 1;
        false
    };
    let other = if own.closing {
        tags[..here].iter().rev().find(|tag| search(tag))
    } else {
        tags[here + 1..].iter().find(|tag| search(tag))
    }?;
    Some((own.name.clone(), other.name.clone()))
}

fn tags(text: &str) -> Vec<Tag> {
    let bytes = text.as_bytes();
    let mut tags = Vec::new();
    let mut at = 0;
    while let Some(found) = text[at..].find('<') {
        let start = at + found;
        at = start + 1;
        if text[start..].starts_with("<!--") {
            at = text[start..]
                .find("-->")
                .map_or(text.len(), |end| start + end + 3);
            continue;
        }
        let closing = bytes.get(at) == Some(&b'/');
        let from = at + usize::from(closing);
        let length = text[from..]
            .find(|c: char| !(c.is_alphanumeric() || "-_.:".contains(c)))
            .unwrap_or(text.len() - from);
        // `a < b` is no tag, and neither is `<3`.
        if length == 0 || !text[from..].starts_with(|c: char| c.is_alphabetic()) {
            continue;
        }
        let name = from..from + length;
        let Some(end) = tag_end(text, name.end) else {
            continue;
        };
        let alone = text[..end].ends_with('/')
            || VOID.contains(&text[name.clone()].to_lowercase().as_str());
        tags.push(Tag {
            whole: start..end + 1,
            name,
            closing,
            alone,
        });
        at = end + 1;
    }
    tags
}

/// The `>` that ends a tag, past the ones in quotes and in braces.
fn tag_end(text: &str, from: usize) -> Option<usize> {
    let mut quote = None;
    let mut braces = 0usize;
    for (offset, c) in text[from..].char_indices() {
        match (quote, c) {
            (Some(open), _) if c == open => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '{') => braces += 1,
            (None, '}') => braces = braces.saturating_sub(1),
            (None, '>') if braces == 0 => return Some(from + offset),
            (None, '<') if braces == 0 => return None,
            _ => {}
        }
    }
    None
}

/// The opening tag at `caret` with every attribute on a line of its own.
pub fn split_attributes(text: &str, caret: usize, unit: &str) -> Option<(Range<usize>, String)> {
    let tag = tags(text)
        .into_iter()
        .find(|tag| tag.whole.contains(&caret) && !tag.closing)?;
    let whole = &text[tag.whole.clone()];
    let end = if whole.ends_with("/>") { "/>" } else { ">" };
    let inside = &text[tag.name.end..tag.whole.end - end.len()];
    let attributes = attributes(inside);
    if attributes.is_empty() {
        return None;
    }
    let line = text[..tag.whole.start].rfind('\n').map_or(0, |at| at + 1);
    let indent: String = text[line..]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();
    let mut split = format!("<{}", &text[tag.name]);
    for attribute in attributes {
        split.push_str(&format!("\n{indent}{unit}{attribute}"));
    }
    split.push_str(&format!("\n{indent}{end}"));
    Some((tag.whole, split))
}

fn attributes(inside: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut start = None;
    let mut quote = None;
    let mut braces = 0usize;
    for (at, c) in inside.char_indices() {
        let outside = quote.is_none() && braces == 0;
        if outside && c.is_whitespace() {
            if let Some(from) = start.take() {
                found.push(&inside[from..at]);
            }
            continue;
        }
        start.get_or_insert(at);
        match (quote, c) {
            (Some(open), _) if c == open => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '{') => braces += 1,
            (None, '}') => braces = braces.saturating_sub(1),
            _ => {}
        }
    }
    found.extend(start.map(|from| &inside[from..]));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "<div a=\">\"><p>1 < 2</p><br><div/><div>x</div></div><!-- <p> -->";

    fn told(caret: usize) -> Option<(usize, usize)> {
        pair(PAGE, caret).map(|(own, other)| (own.start, other.start))
    }

    #[test]
    fn a_tag_finds_the_one_it_belongs_to() {
        let last = PAGE.rfind("</div>").unwrap() + 2;
        assert_eq!(told(2), Some((1, last)));
        assert_eq!(told(last + 3), Some((last, 1)));
        let paragraph = PAGE.find("<p>").unwrap() + 1;
        assert_eq!(
            told(paragraph),
            Some((paragraph, PAGE.find("</p>").unwrap() + 2))
        );
    }

    #[test]
    fn what_stands_alone_has_no_partner() {
        assert_eq!(told(PAGE.find("<br>").unwrap() + 2), None);
        assert_eq!(told(PAGE.find("<div/>").unwrap() + 2), None);
        assert_eq!(told(PAGE.find("<!--").unwrap() + 6), None);
        assert_eq!(told(PAGE.find("1 <").unwrap()), None);
        assert_eq!(pair("<b>", 1), None);
        assert_eq!(pair("<b", 1), None);
        assert_eq!(pair("<a <b></b>", 1), None);
        assert_eq!(pair(&" ".repeat(MOST + 1), 1), None);
        assert!(has_tags("Vue") && !has_tags("Rust"));
    }

    #[test]
    fn attributes_get_lines_of_their_own() {
        let text = "  <a href=\"x y\" on={() => a > 1} disabled>b</a>";
        let (range, split) = split_attributes(text, 5, "    ").unwrap();
        assert_eq!(&text[range.end..], "b</a>");
        assert_eq!(
            split,
            "<a\n      href=\"x y\"\n      on={() => a > 1}\n      disabled\n  >"
        );
        let (_, short) = split_attributes("<img src='a'/>", 2, "  ").unwrap();
        assert_eq!(short, "<img\n  src='a'\n/>");
        assert!(split_attributes("<b>x</b>", 1, " ").is_none());
        assert!(split_attributes("no tag", 1, " ").is_none());
    }
}

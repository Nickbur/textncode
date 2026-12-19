//! Searching a text that is not in memory (spec 3.5 and 6.1), in the
//! background and from any place on.

use super::document::Text;
use super::pieces::{Change, Piece};
use super::source;
use crate::text::matcher::{self, Query};
use regex::Regex;
use std::io::{Error, Result};
use std::ops::{ControlFlow, Range};

/// So much of the text is looked at once.
const STEP: u64 = 1024 * 1024;

/// What is read before it, so that `^` and `\b` see what stands there.
const BEFORE: u64 = 64;

/// What is read behind it: a match that begins at its end goes on there.
const AHEAD: u64 = 64 * 1024;

/// No match is longer than this.
const LONGEST: u64 = 64 * 1024 * 1024;

/// A match in the part of the text that was read.
pub struct Hit<'a> {
    pub text: &'a str,
    pub inside: Range<usize>,
    /// Where it is in the whole text.
    pub range: Range<u64>,
}

/// Show every match inside `range` to `each`, from the first to the last,
/// until it wants no more. `each` also hears how far the search is: a place
/// without a match comes as `None`.
pub fn each_match(
    text: &Text,
    regex: &Regex,
    range: Range<u64>,
    mut each: impl FnMut(Option<Hit>, u64) -> ControlFlow<()>,
) -> Result<()> {
    let range = text.floor(range.start)..text.floor(range.end);
    let mut at = range.start;
    let mut ahead = AHEAD;
    while at < range.end {
        let end = text.floor((at + STEP).min(range.end)).max(at);
        let from = text.floor(at.saturating_sub(BEFORE));
        let to = text.floor(end.saturating_add(ahead).min(range.end));
        let part = text.load(from..to)?;
        let mut next = (at - from) as usize;
        let last = (end - from) as usize;
        let mut again = None;
        while let Some(found) = regex.find_at(&part, next) {
            if found.start() >= last && end < range.end {
                break;
            }
            // It may go on in what was not read.
            if found.end() == part.len() && to < range.end && ahead < LONGEST {
                again = Some(from + found.start() as u64);
                break;
            }
            next = found.end();
            if found.is_empty() {
                let Some(letter) = part[next..].chars().next() else {
                    break;
                };
                next += letter.len_utf8();
                continue;
            }
            let range = from + found.start() as u64..from + found.end() as u64;
            let hit = Hit {
                text: &part,
                inside: found.range(),
                range,
            };
            if each(Some(hit), from + next as u64).is_break() {
                return Ok(());
            }
        }
        if let Some(start) = again {
            (at, ahead) = (start, ahead * 4);
            continue;
        }
        ahead = AHEAD;
        // A match may have reached past the part.
        at = end.max(from + next as u64);
        if at < range.end && each(None, at).is_break() {
            return Ok(());
        }
    }
    Ok(())
}

/// The match nearest to a place: the next one from `at` on, or the last one
/// that ends before it. At the end of the text it goes on at the other.
pub fn nearest(
    text: &Text,
    regex: &Regex,
    within: Range<u64>,
    at: u64,
    forward: bool,
    stop: impl Fn() -> bool,
) -> Result<Option<Range<u64>>> {
    let at = at.clamp(within.start, within.end);
    if forward {
        for range in [at..within.end, within.start..within.end] {
            let mut found = None;
            each_match(text, regex, range, |hit, _| {
                found = hit.map(|hit| hit.range);
                if found.is_some() || stop() {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            })?;
            if found.is_some() || stop() {
                return Ok(found);
            }
        }
        return Ok(None);
    }
    for (start, end) in [(within.start, at), (at, within.end)] {
        let mut to = end;
        while to > start && !stop() {
            let from = text.floor(to.saturating_sub(STEP).max(start));
            let mut found = None;
            each_match(text, regex, from..end, |hit, reached| {
                match hit {
                    // Those behind it were looked at before.
                    Some(hit) if hit.range.start < to => found = Some(hit.range),
                    Some(_) => return ControlFlow::Break(()),
                    None if reached >= to => return ControlFlow::Break(()),
                    None => {}
                }
                ControlFlow::Continue(())
            })?;
            if found.is_some() {
                return Ok(found);
            }
            to = from;
        }
    }
    Ok(None)
}

/// The changes that replace every match inside `within`. `told` hears how far
/// it is and says whether it goes on; `None` when it didn't.
pub fn replacements(
    text: &Text,
    query: &Query,
    within: Range<u64>,
    with: &str,
    mut told: impl FnMut(u64) -> bool,
) -> Result<Option<Vec<Change>>> {
    let regex = query.compile().map_err(Error::other)?;
    let mut ranges = Vec::new();
    let mut inserted: Vec<Piece> = Vec::new();
    // Groups make every replacement another one.
    let is_same = !query.regex || !with.contains('$');
    let mut goes_on = true;
    if is_same && !with.is_empty() {
        inserted.push(text.added().push(with));
    }
    each_match(text, &regex, within, |hit, reached| {
        if let Some(hit) = hit {
            ranges.push(hit.range);
            if !is_same {
                let new = matcher::replacement(query, &regex, hit.text, &hit.inside, with);
                inserted.push(text.added().push(&new));
            }
        } else {
            goes_on = told(reached);
        }
        if goes_on {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    })?;
    if !goes_on {
        return Ok(None);
    }
    let removed = text.parts(&ranges);
    let changes = ranges
        .iter()
        .zip(removed)
        .enumerate()
        .map(|(index, (range, removed))| {
            let new = if is_same {
                inserted.clone()
            } else {
                vec![inserted[index]]
            };
            Change {
                at: range.start,
                removed,
                inserted: new
                    .into_iter()
                    .filter(|piece| piece.size.bytes > 0)
                    .collect(),
            }
        })
        .collect();
    Ok(Some(changes))
}

/// The word at a place, or around it.
pub fn word_at(text: &Text, at: u64) -> Range<u64> {
    /// Nobody calls anything longer a word.
    const REACH: u64 = 1024;
    let line = text.line_at(at);
    let from = text.floor(at.saturating_sub(REACH).max(line.start));
    let to = text.floor((at + REACH).min(line.end));
    let part = text.read(from..to);
    let here = source::floor(&part, (at - from) as usize);
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let start = part[..here].rfind(|c| !is_word(c)).map_or(0, |at| {
        at + part[at..].chars().next().map_or(0, char::len_utf8)
    });
    let end = part[here..]
        .find(|c| !is_word(c))
        .map_or(part.len(), |end| here + end);
    from + start as u64..from + end as u64
}

#[cfg(test)]
mod tests {
    use super::super::document::tests::{open, sample, whole};
    use super::super::document::{Document, Edit};
    use super::*;
    use crate::testing::Folder;

    fn query(text: &str, regex: bool) -> Query {
        Query {
            text: text.into(),
            regex,
            ..Query::default()
        }
    }

    fn all(text: &Text, query: &Query, range: Range<u64>) -> Vec<Range<u64>> {
        let mut found = Vec::new();
        each_match(text, &query.compile().unwrap(), range, |hit, _| {
            found.extend(hit.map(|hit| hit.range));
            ControlFlow::Continue(())
        })
        .unwrap();
        found
    }

    /// Two megabytes and a half with something of every kind in them.
    fn long() -> String {
        let mut text = sample().repeat(6);
        let middle = source::floor(&text, STEP as usize - 10);
        text.insert_str(middle, "a word over the edge of a part");
        text
    }

    #[test]
    fn the_same_is_found_as_in_a_string() {
        let folder = Folder::new("huge-search");
        let text = long();
        let mut document = Document::new(open(&folder, &text));
        document.edit(&[Edit::new(3..3, "typed berth ")], &[], &[]);
        let text = whole(&document);
        let size = text.len();
        for (words, regex) in [
            ("7777 berth", false),
            ("over the edge", false),
            (r"^\d+9 berth", true),
            (r"\bberth .*$", true),
            (r"(?s)a word.*?7999 berth", true),
            (r"\n1\d", true),
            ("x*", true),
        ] {
            let query = query(words, regex);
            let expected = matcher::find_all(&query.compile().unwrap(), &text, 0..size, usize::MAX);
            let expected: Vec<Range<u64>> = expected
                .into_iter()
                .map(|hit| hit.start as u64..hit.end as u64)
                .collect();
            assert!(!expected.is_empty() || words == "x*", "{words}");
            assert!(
                all(document.text(), &query, 0..size as u64) == expected,
                "{words}"
            );
        }
        let inside = all(document.text(), &query("berth", false), 10..500);
        assert!(inside.iter().all(|hit| hit.start >= 10 && hit.end <= 500));
    }

    #[test]
    fn the_nearest_match_is_found_in_both_directions() {
        let folder = Folder::new("huge-nearest");
        let text = long();
        let document = Document::new(open(&folder, &text));
        let (text, size) = (document.text(), text.len() as u64);
        let regex = query("berth", false).compile().unwrap();
        let hits = all(text, &query("berth", false), 0..size);
        let go = |at: u64, forward: bool| {
            nearest(text, &regex, 0..size, at, forward, || false)
                .unwrap()
                .unwrap()
        };
        for index in [0, 1, 5000, hits.len() - 1] {
            assert_eq!(go(hits[index].start, true), hits[index]);
            let next = hits[(index + 1) % hits.len()].clone();
            assert_eq!(go(hits[index].end, true), next);
            let before = hits[(index + hits.len() - 1) % hits.len()].clone();
            assert_eq!(go(hits[index].start, false), before);
        }
        let none = query("nowhere", false).compile().unwrap();
        for forward in [true, false] {
            assert_eq!(
                nearest(text, &none, 0..size, 9, forward, || false).unwrap(),
                None
            );
            assert_eq!(
                nearest(text, &regex, 0..size, 9, forward, || true)
                    .unwrap()
                    .is_some(),
                forward
            );
        }
    }

    #[test]
    fn every_match_is_replaced_at_once() {
        let folder = Folder::new("huge-replace");
        let text = long();
        let mut document = Document::new(open(&folder, &text));
        for (words, regex, with) in [
            ("berth", false, "pier"),
            (r"(\d+) pier", true, "<$1>"),
            ("edge of a ", false, ""),
        ] {
            let query = query(words, regex);
            let before = whole(&document);
            let size = document.text().len();
            let changes = replacements(document.text(), &query, 0..size, with, |_| true);
            let changes = changes.unwrap().unwrap();
            let compiled = query.compile().unwrap();
            let (expected, count) =
                matcher::replace_all(&query, &compiled, &before, 0..before.len(), with);
            assert_eq!(changes.len(), count);
            let text = document.text().changed(&changes);
            document.adopt(changes, text, &[], &[]);
            document.close_step();
            assert!(whole(&document) == expected, "{words}");
        }
        while document.undo().is_some() {}
        assert!(whole(&document) == text);
        let stopped = replacements(document.text(), &query("a", false), 0..u64::MAX, "", |_| {
            false
        });
        assert!(stopped.unwrap().is_none());
        assert!(replacements(document.text(), &query("(", true), 0..9, "", |_| true).is_err());
    }

    #[test]
    fn a_word_has_letters_digits_and_underlines() {
        let folder = Folder::new("huge-word");
        let document = Document::new(open(&folder, "let \u{43a}\u{456}\u{442}_2 = x;\n"));
        let word = |at: u64| document.text().read(word_at(document.text(), at));
        assert_eq!(word(0), "let");
        assert_eq!(word(8), "\u{43a}\u{456}\u{442}_2");
        assert_eq!(word(13), "");
        assert_eq!(word(99), "");
    }
}

//! Finding and replacing (spec 6.1): the find bar, the project search and the
//! commands that add cursors use the same query.

use regex::{Regex, RegexBuilder};
use std::ops::Range;

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Query {
    pub text: String,
    /// Upper and lower case differ.
    pub case: bool,
    /// Only whole words.
    pub word: bool,
    pub regex: bool,
}

impl Query {
    /// Case matters when asked for, or when the query has a capital letter
    /// itself (spec 10.3).
    pub fn is_case_sensitive(&self) -> bool {
        self.case || (!self.regex && self.text.chars().any(char::is_uppercase))
    }

    /// The query as a regular expression, also the form the project search takes.
    pub fn pattern(&self) -> String {
        let body = if self.regex {
            self.text.clone()
        } else {
            regex::escape(&self.text)
        };
        if self.word {
            // Half boundaries, as `grep -w` has them: "->" or ".env" are words
            // too when no letter stands beside them.
            format!(r"\b{{start-half}}(?:{body})\b{{end-half}}")
        } else {
            body
        }
    }

    /// The error names what is wrong in a few words, for the field's hint.
    pub fn compile(&self) -> Result<Regex, String> {
        RegexBuilder::new(&self.pattern())
            .case_insensitive(!self.is_case_sensitive())
            .multi_line(true)
            .build()
            .map_err(|error| explain(&error.to_string()))
    }
}

fn explain(error: &str) -> String {
    if error.contains("look-around") {
        return "Lookahead and lookbehind are not supported".into();
    }
    if error.contains("backreferences") {
        return "Backreferences are not supported".into();
    }
    let reason = error
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("error: "))
        .unwrap_or("not a regular expression");
    let mut letters = reason.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

/// The matches inside `within`, at most `cap` of them. Empty matches (`a*`)
/// are left out: there is nothing to show or select.
pub fn find_all(query: &Regex, text: &str, within: Range<usize>, cap: usize) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = within.start;
    // The whole text is searched, not a slice, so `^` and `\b` see what stands
    // before the range.
    while let Some(hit) = query.find_at(text, at) {
        if hit.end() > within.end || found.len() == cap {
            break;
        }
        if hit.is_empty() {
            let Some(next) = text[hit.end()..].chars().next() else {
                break;
            };
            at = hit.end() + next.len_utf8();
            continue;
        }
        at = hit.end();
        found.push(hit.range());
    }
    found
}

/// The match that starts at or after `offset`, or the first one again.
pub fn next_from(matches: &[Range<usize>], offset: usize) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    let at = matches.partition_point(|hit| hit.start < offset);
    Some(if at == matches.len() { 0 } else { at })
}

/// What one match becomes: `$1` and `${name}` mean groups in a regular
/// expression and themselves otherwise.
pub fn replacement(
    query: &Query,
    compiled: &Regex,
    text: &str,
    hit: &Range<usize>,
    with: &str,
) -> String {
    if !query.regex {
        return with.to_string();
    }
    let mut out = String::new();
    match compiled.captures_at(text, hit.start) {
        Some(groups) if groups.get(0).is_some_and(|whole| whole.range() == *hit) => {
            groups.expand(with, &mut out);
        }
        _ => out.push_str(with),
    }
    out
}

/// The text with every match replaced, and how many there were.
pub fn replace_all(
    query: &Query,
    compiled: &Regex,
    text: &str,
    within: Range<usize>,
    with: &str,
) -> (String, usize) {
    let matches = find_all(compiled, text, within, usize::MAX);
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for hit in &matches {
        out.push_str(&text[at..hit.start]);
        out.push_str(&replacement(query, compiled, text, hit, with));
        at = hit.end;
    }
    out.push_str(&text[at..]);
    (out, matches.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(text: &str) -> Query {
        Query {
            text: text.into(),
            ..Query::default()
        }
    }

    /// Where the matches begin and end.
    fn hits(query: &Query, text: &str) -> Vec<(usize, usize)> {
        ends(&find_all(
            &query.compile().unwrap(),
            text,
            0..text.len(),
            usize::MAX,
        ))
    }

    fn ends(found: &[Range<usize>]) -> Vec<(usize, usize)> {
        found.iter().map(|hit| (hit.start, hit.end)).collect()
    }

    #[test]
    fn a_capital_letter_in_the_query_makes_case_matter() {
        let text = "Journal journal JOURNAL";
        assert_eq!(hits(&query("journal"), text).len(), 3);
        assert_eq!(hits(&query("Journal"), text), [(0, 7)]);
        let strict = Query {
            case: true,
            ..query("journal")
        };
        assert_eq!(hits(&strict, text), [(8, 15)]);
    }

    #[test]
    fn whole_words_and_special_characters_are_literal() {
        let word = Query {
            word: true,
            ..query("port")
        };
        assert_eq!(hits(&word, "port export port_a port"), [(0, 4), (19, 23)]);
        assert_eq!(hits(&query("a.b"), "a.b axb"), [(0, 3)]);
    }

    #[test]
    fn a_whole_word_may_begin_or_end_with_a_sign() {
        let word = |text: &str| Query {
            word: true,
            ..query(text)
        };
        assert_eq!(hits(&word(".env"), "cp .env x.env"), [(3, 7)]);
        assert_eq!(hits(&word("run("), "run( rerun("), [(0, 4)]);
        assert_eq!(hits(&word("->"), "a -> b"), [(2, 4)]);
    }

    #[test]
    fn a_range_limits_the_search_but_not_what_it_sees() {
        let start = Query {
            regex: true,
            ..query(r"^\w+")
        };
        let text = "one two\nthree";
        let found = find_all(&start.compile().unwrap(), text, 4..text.len(), 10);
        assert_eq!(ends(&found), [(8, 13)]);
    }

    #[test]
    fn empty_matches_are_skipped_and_the_cap_holds() {
        let stars = Query {
            regex: true,
            ..query("x*")
        };
        assert_eq!(hits(&stars, "aéx"), [(3, 4)]);
        let many = find_all(&query("a").compile().unwrap(), "aaaa", 0..4, 2);
        assert_eq!(many.len(), 2);
    }

    #[test]
    fn going_past_the_last_match_starts_over() {
        let matches = [2..3, 8..9];
        assert_eq!(next_from(&matches, 0), Some(0));
        assert_eq!(next_from(&matches, 3), Some(1));
        assert_eq!(next_from(&matches, 9), Some(0));
        assert_eq!(next_from(&[], 0), None);
    }

    #[test]
    fn groups_expand_only_in_a_regular_expression() {
        let swap = Query {
            regex: true,
            ..query(r"(\w+)=(\w+)")
        };
        let compiled = swap.compile().unwrap();
        let text = "a=1 b=2";
        let (out, count) = replace_all(&swap, &compiled, text, 0..text.len(), "$2=$1");
        assert_eq!((out.as_str(), count), ("1=a 2=b", 2));
        let plain = query("a");
        let (out, _) = replace_all(&plain, &plain.compile().unwrap(), text, 0..1, "$1");
        assert_eq!(out, "$1=1 b=2");
    }

    #[test]
    fn what_the_engine_lacks_is_said_in_words() {
        let error = |text: &str| {
            Query {
                regex: true,
                ..query(text)
            }
            .compile()
            .unwrap_err()
        };
        assert!(error("a(?=b)").contains("Lookahead"));
        assert!(error(r"(a)\1").contains("Backreferences"));
        assert_eq!(error("(a"), "Unclosed group");
    }
}

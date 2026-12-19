//! Colours written in code, for the preview beside them (spec 5.1).

use super::syntax::{Role, Span};
use regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

static COLOUR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?x)
        \#([0-9a-fA-F]{8}|[0-9a-fA-F]{6}|[0-9a-fA-F]{3,4})\b
        |\b(rgba?|hsla?)\(\s*([\d.]+)(?:deg)?[\s,]+([\d.]+)(%?)[\s,]+([\d.]+)%?
            \s*(?:[,/]\s*([\d.]+)(%?)\s*)?\)",
    )
    .expect("a constant")
});

/// Red, green, blue and how far it covers what is behind, all from 0 to 1.
pub type Colour = [f32; 4];

/// The colours in a line. `spans` tell what its parts are: `#123` in a comment
/// is the number of an issue.
pub fn find(line: &str, spans: &[Span]) -> Vec<(Range<usize>, Colour)> {
    // A line that is too long to be parsed has no spans and is not searched.
    if spans.is_empty() || !line.contains(['#', '(']) {
        return Vec::new();
    }
    COLOUR
        .captures_iter(line)
        .filter_map(|found| {
            let whole = found.get(0)?.range();
            // In style sheets the `#` is a sign and only the digits a value.
            let role = spans
                .iter()
                .find(|span| span.to > whole.start + 1)
                .map(|span| span.role)?;
            // The grammar of CSS is older than colours with four digits or eight
            // and takes them for signs.
            let is_new = role == Role::Operator && matches!(whole.len(), 5 | 9);
            if !is_value(role) && !is_new {
                return None;
            }
            if let Some(digits) = found.get(1) {
                let quoted = |at: Option<char>| at.is_some_and(|c| "\"'`".contains(c));
                let alone = quoted(line[..whole.start].chars().next_back())
                    && quoted(line[whole.end..].chars().next());
                // Three digits in the middle of a string can be anything.
                if role == Role::Quoted && digits.len() < 5 && !alone {
                    return None;
                }
                return Some((whole, of_digits(digits.as_str())?));
            }
            let number = |at: usize| found.get(at).and_then(|part| part.as_str().parse().ok());
            let is_share = |at: usize| found.get(at).is_some_and(|part| part.as_str() == "%");
            let parts: [f32; 3] = [number(3)?, number(4)?, number(6)?];
            let alpha = number(7).map_or(
                1.,
                |alpha: f32| if is_share(8) { alpha / 100. } else { alpha },
            );
            let [red, green, blue] = if found[2].starts_with("hsl") {
                of_hue(parts[0], parts[1] / 100., parts[2] / 100.)
            } else {
                let most = if is_share(5) { 100. } else { 255. };
                parts.map(|part| part / most)
            };
            Some((
                whole,
                [red, green, blue, alpha].map(|part| part.clamp(0., 1.)),
            ))
        })
        .collect()
}

/// Whether a part of the code can hold a colour.
fn is_value(role: Role) -> bool {
    matches!(
        role,
        Role::Quoted | Role::Value | Role::Number | Role::Function
    )
}

fn of_digits(digits: &str) -> Option<Colour> {
    let wide: String = if digits.len() < 5 {
        digits.chars().flat_map(|digit| [digit, digit]).collect()
    } else {
        digits.to_string()
    };
    let part = |at: usize| {
        wide.get(at..at + 2)
            .and_then(|part| u8::from_str_radix(part, 16).ok())
            .map(|part| f32::from(part) / 255.)
    };
    Some([part(0)?, part(2)?, part(4)?, part(6).unwrap_or(1.)])
}

fn of_hue(hue: f32, saturation: f32, lightness: f32) -> [f32; 3] {
    let spread = saturation * lightness.min(1. - lightness);
    [0., 8., 4.].map(|shift| {
        let place = (shift + hue / 30.) % 12.;
        lightness - spread * (place - 3.).min(9. - place).clamp(-1., 1.)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::language::named;
    use crate::text::syntax::State;

    fn colours(language: &str, line: &str) -> Vec<(String, [u8; 4])> {
        let mut state = State::start(named(language).unwrap());
        let spans = state.line(&format!("{line}\n"));
        find(line, &spans)
            .into_iter()
            .map(|(at, colour)| {
                let parts = colour.map(|part| (part * 255.).round() as u8);
                (line[at].to_string(), parts)
            })
            .collect()
    }

    #[test]
    fn colours_of_style_sheets_are_found() {
        let of = |value: &str| {
            let mut state = State::start(named("CSS").unwrap());
            state.line("a {\n");
            let line = format!("  color: {value};");
            let spans = state.line(&format!("{line}\n"));
            find(&line, &spans).first().map(|(at, colour)| {
                assert_eq!(&line[at.clone()], value);
                colour.map(|part| (part * 255.).round() as u8)
            })
        };
        assert_eq!(of("#f80"), Some([255, 136, 0, 255]));
        assert_eq!(of("#ff880080"), Some([255, 136, 0, 128]));
        assert_eq!(of("rgb(10, 20, 30)"), Some([10, 20, 30, 255]));
        assert_eq!(of("rgb(10 20 30 / 50%)"), Some([10, 20, 30, 128]));
        assert_eq!(of("rgba(255, 0, 0, 0.2)"), Some([255, 0, 0, 51]));
        assert_eq!(of("hsl(120, 100%, 50%)"), Some([0, 255, 0, 255]));
        assert_eq!(of("hsl(0deg 0% 100%)"), Some([255, 255, 255, 255]));
        assert_eq!(of("#ff88"), Some([255, 255, 136, 136]));
        assert_eq!(of("#ff8800f"), None);
    }

    #[test]
    fn a_string_holds_a_colour_and_a_comment_an_issue() {
        assert_eq!(
            colours("TypeScript", "const ink = \"#fff\"; // #123")[0].0,
            "#fff"
        );
        assert_eq!(
            colours("TypeScript", "const ink = \"#fff\"; // #123456").len(),
            1
        );
        assert!(colours("TypeScript", "say(\"see #123 for more\")").is_empty());
        assert_eq!(colours("JSON", "{\"ink\": \"#1e1e1e\"}").len(), 1);
        assert!(colours("Markdown", "It is #123456 now").is_empty());
        assert!(colours("Rust", "let a = call(1, 2, 3);").is_empty());
    }
}

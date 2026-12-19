//! The names a file defines, for "Go to symbol" (spec 6.3).

use super::language::Language;
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    /// The word it was defined with: "fn", "class", "#".
    pub kind: String,
    /// From 0.
    pub line: usize,
}

fn constant(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a constant")
}

static CODE: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        r"(?x)^\s*
        (?:(?:pub(?:\([^)]*\))?|export|default|async|static|public|private|protected|internal
            |abstract|final|unsafe|const|open|override|suspend)\s+)*
        (fn|struct|enum|trait|type|mod|impl|macro_rules!|function\*?|class|interface|def|func|fun
            |module|object|protocol|extension|namespace|message|service)
        (?:<[^>]*>)?\s+(?:\([^)]*\)\s*)?
        ([\p{L}_$][\p{L}\p{N}_$:.]*(?:(?:<[^>]*>)?\s+for\s+[\p{L}_][\p{L}\p{N}_:]*)?)",
    )
});

static ARROW: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        r"(?x)^\s*(?:export\s+)?(const|let)\s+([\p{L}_$][\p{L}\p{N}_$]*)\s*=\s*
        (?:async\s*)?(?:\([^)]*\)|[\p{L}_$][\p{L}\p{N}_$]*)\s*=>",
    )
});

static HEADING: LazyLock<Regex> = LazyLock::new(|| constant(r"^(#{1,6})\s+(.+?)\s*#*$"));

static SECTION: LazyLock<Regex> = LazyLock::new(|| constant(r"^\s*(\[)\[?([^\]]+)\]\]?\s*$"));

pub fn of(text: &str, language: &Language) -> Vec<Symbol> {
    let patterns: &[&LazyLock<Regex>] = match language.id {
        "markdown" => &[&HEADING],
        "toml" => &[&SECTION],
        _ => &[&CODE, &ARROW],
    };
    let mut fenced = false;
    text.lines()
        .enumerate()
        .filter_map(|(line, row)| {
            // `# a comment` inside a code block of a Markdown file is no
            // heading.
            if language.id == "markdown" && row.trim_start().starts_with("```") {
                fenced = !fenced;
            }
            if fenced {
                return None;
            }
            let found = patterns.iter().find_map(|pattern| pattern.captures(row))?;
            Some(Symbol {
                kind: found[1].to_string(),
                name: found[2].trim().to_string(),
                line,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::language::named;

    fn names(language: &str, text: &str) -> Vec<String> {
        of(text, named(language).unwrap())
            .into_iter()
            .map(|symbol| format!("{} {}", symbol.kind, symbol.name))
            .collect()
    }

    #[test]
    fn rust_items_are_listed_with_their_kind() {
        let text = "pub struct Journal {
    path: PathBuf,
}
impl<T> Drop for Journal<T> {
    pub(crate) async fn drop(&mut self) {}
}
// fn comment()
";
        assert_eq!(
            names("Rust", text),
            ["struct Journal", "impl Drop for Journal", "fn drop"]
        );
        assert_eq!(of(text, named("Rust").unwrap())[2].line, 4);
    }

    #[test]
    fn other_languages_use_their_own_words() {
        let script = "export default class App {}
export const load = async (id) => {
function* ids() {}
";
        assert_eq!(
            names("TypeScript", script),
            ["class App", "const load", "function* ids"]
        );
        assert_eq!(names("Go", "func (s *Store) Save() error {"), ["func Save"]);
        assert_eq!(names("Python", "    def save(self):"), ["def save"]);
    }

    #[test]
    fn headings_and_sections_are_the_outline_of_prose_and_settings() {
        let text = "# Harbor\n```sh\n# not a heading\n```\n## Run it ##\n";
        assert_eq!(names("Markdown", text), ["# Harbor", "## Run it"]);
        assert_eq!(
            names("TOML", "[package]\nname = \"a\"\n[[bin]]\n"),
            ["[ package", "[ bin"]
        );
    }
}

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

/// What is called a value holds no other symbols.
const VALUE_KIND: &str = "value";

impl Symbol {
    /// Whether lines can be inside of it.
    pub fn is_open(&self) -> bool {
        self.kind != VALUE_KIND
    }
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

/// `save(id: string): void {` in a class or in an object of JavaScript.
static METHOD: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        r"(?x)^\s+
        (?:(?:public|private|protected|static|readonly|override|abstract|async|get|set)\s+)*
        (\*?)\s*(\#?[\p{L}_$][\p{L}\p{N}_$]*)\s*
        (?:<[^>]*>)?\s*\([^;]*\)?\s*(?::[^;{]*)?\{\s*$",
    )
});

/// `load: async (id) => {` and `load = () => ...` in the same places.
static MEMBER: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        r"(?x)^\s+
        (?:(?:public|private|protected|static|readonly|override)\s+)*
        ()(\#?[\p{L}_$][\p{L}\p{N}_$]*)\s*(?::[^=]*)?[:=]\s*
        (?:async\s+)?(?:function\b|(?:\([^)]*\)|[\p{L}_$][\p{L}\p{N}_$]*)\s*(?::[^=]+)?=>)",
    )
});

/// A value the whole file knows.
static VALUE: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        r"(?x)^(?:export\s+)?(?:pub(?:\([^)]*\))?\s+)?(?:declare\s+)?
        (const|let|var|static|val)\s+(?:mut\s+)?
        ([\p{L}_$][\p{L}\p{N}_$]*)\s*(?:[:=;]|$)",
    )
});

/// `NAME = 1` at the left edge of a Python file.
static ASSIGNED: LazyLock<Regex> =
    LazyLock::new(|| constant(r"^()([\p{L}_][\p{L}\p{N}_]*)\s*(?::[^=]+)?=[^=]"));

/// `public async Task<int> Save(string id)` of Java, C# and Dart.
static TYPED: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        r"(?x)^\s+
        (?:(?:public|private|protected|internal|static|final|async|override|virtual|abstract
            |sealed|synchronized|external|native|extern|partial|new)\s+)*
        ()[\p{L}_][\p{L}\p{N}_.]*(?:<[^()]*>)?(?:\[\])*\??\s+
        ([\p{L}_][\p{L}\p{N}_]*)\s*(?:<[^()]*>)?\([^;]*$",
    )
});

/// `static int save(struct store *s)` of C and C++, at the left edge.
static PLAIN: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        r"(?x)^()(?:[\p{L}_][\p{L}\p{N}_:<>,]*[\s*&]+)+
        (?:[\p{L}_][\p{L}\p{N}_]*::)*(~?[\p{L}_][\p{L}\p{N}_]*)\s*\([^;]*$",
    )
});

static MACRO: LazyLock<Regex> =
    LazyLock::new(|| constant(r"^\s*\#\s*(define)\s+([\p{L}_][\p{L}\p{N}_]*)"));

/// `save() {` of a shell.
static SHELL: LazyLock<Regex> =
    LazyLock::new(|| constant(r"^\s*()([\p{L}_][\p{L}\p{N}_-]*)\s*\(\)\s*\{?\s*$"));

/// `@mixin card` and `$gap: 8px` at the left edge.
static STYLE: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        r"^\s*(?:@(mixin|function)\s+([\p{L}_][\p{L}\p{N}_-]*)|(\$)([\p{L}_][\p{L}\p{N}_-]*)\s*:)",
    )
});

static TABLE: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        r#"(?ix)^\s*create\s+(?:or\s+replace\s+)?(?:temporary\s+|unique\s+|materialized\s+)*
        (table|view|function|procedure|index|type|trigger)\s+(?:if\s+not\s+exists\s+)?
        (?:[\p{L}_][\p{L}\p{N}_]*\.)?["`]?([\p{L}_][\p{L}\p{N}_]*)"#,
    )
});

/// What stands before a bracket without being the name of anything.
const NO_NAMES: [&str; 24] = [
    "if", "for", "while", "switch", "catch", "return", "function", "else", "do", "try", "with",
    "await", "new", "typeof", "sizeof", "throw", "yield", "using", "lock", "foreach", "elif",
    "match", "case", "default",
];

type Rule = (&'static LazyLock<Regex>, &'static str);

const SCRIPT: &[Rule] = &[
    (&METHOD, "method"),
    (&MEMBER, "method"),
    (&VALUE, VALUE_KIND),
];
const VALUES: &[Rule] = &[(&VALUE, VALUE_KIND)];
const ASSIGNING: &[Rule] = &[(&ASSIGNED, VALUE_KIND)];
const TYPING: &[Rule] = &[(&TYPED, "method")];
const LIKE_C: &[Rule] = &[
    (&MACRO, VALUE_KIND),
    (&PLAIN, "function"),
    (&TYPED, "method"),
];
const SHELLS: &[Rule] = &[(&SHELL, "function")];
const STYLES: &[Rule] = &[(&STYLE, "")];
const TABLES: &[Rule] = &[(&TABLE, "")];

/// How a language defines names, besides the words all of them share.
fn rules(language: &Language) -> &'static [Rule] {
    match language.name {
        "JavaScript" | "TypeScript" | "TSX" | "Vue" | "Svelte" | "Astro" => SCRIPT,
        "Rust" | "Go" | "Zig" | "Swift" | "Kotlin" | "Scala" | "PHP" => VALUES,
        "Python" => ASSIGNING,
        "Java" | "C#" | "Dart" | "Groovy" => TYPING,
        "C" | "C++" | "Objective-C" => LIKE_C,
        "Shell script" => SHELLS,
        "SCSS" | "Sass" | "Less" => STYLES,
        "SQL" => TABLES,
        _ => &[],
    }
}

/// The name a line defines and the word that says what it is.
fn defined(row: &str, language: &Language) -> Option<(String, String)> {
    let shared = [&CODE, &ARROW];
    let found = shared.iter().find_map(|pattern| pattern.captures(row));
    if let Some(found) = found {
        return Some((found[1].to_string(), found[2].trim().to_string()));
    }
    rules(language).iter().find_map(|(pattern, kind)| {
        let found = pattern.captures(row)?;
        let mut parts = found.iter().skip(1).flatten().map(|part| part.as_str());
        let (word, name) = (parts.next()?, parts.next()?);
        let word = match (*kind, word) {
            ("", "$") => VALUE_KIND,
            ("", word) => word,
            (kind, _) => kind,
        };
        (!NO_NAMES.contains(&name)).then(|| (word.to_lowercase(), name.to_string()))
    })
}

static HEADING: LazyLock<Regex> = LazyLock::new(|| constant(r"^(#{1,6})\s+(.+?)\s*#*$"));

static SECTION: LazyLock<Regex> = LazyLock::new(|| constant(r"^\s*(\[)\[?([^\]]+)\]\]?\s*$"));

pub fn of(text: &str, language: &Language) -> Vec<Symbol> {
    let find = |row: &str| {
        let pattern = match language.id {
            "markdown" => &HEADING,
            "toml" => &SECTION,
            _ => return defined(row, language),
        };
        let found = pattern.captures(row)?;
        Some((found[1].to_string(), found[2].trim().to_string()))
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
            let (kind, name) = find(row)?;
            Some(Symbol { name, kind, line })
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
    fn methods_and_values_of_scripts_are_found() {
        let script = "export const LIMIT = 5;
const store = useStore();
class Store extends Base {
    private readonly items = new Map();
    constructor(private api: Api) {
    async save(id: string): Promise<void> {
    static of<T>(value: T) {
    #lock() {
    get size() {
    onClose = () => this.close();
    render: async (row) => {
        if (id) {
        for (const a of b) {
        return save(id);
        save(id);
    }
}
";
        assert_eq!(
            names("TypeScript", script),
            [
                "value LIMIT",
                "value store",
                "class Store",
                "method constructor",
                "method save",
                "method of",
                "method #lock",
                "method size",
                "method onClose",
                "method render",
            ]
        );
        assert_eq!(
            names(
                "Vue",
                "<script setup>\nfunction open() {}\nconst a = ref(0)\n"
            ),
            ["function open", "value a"]
        );
    }

    #[test]
    fn languages_without_a_word_for_functions_have_them_too() {
        let java = "public class Port {
    private static final int SIZE = 3;
    public List<Ship> ships(String name) {
    protected void close() throws IOException {
        return find(name);
        ship.moor(this);
        if (open) {
";
        assert_eq!(
            names("Java", java),
            ["class Port", "method ships", "method close"]
        );
        let c = "#define PORT 80
static int store_save(struct store *s, int id)
void Store::close() const {
int limit;
    call(1);
  return 0;
";
        assert_eq!(
            names("C++", c),
            ["value PORT", "function store_save", "function close"]
        );
        assert_eq!(
            names("Rust", "pub(crate) static mut SEEN: u8 = 0;"),
            ["value SEEN"]
        );
        assert_eq!(names("Go", "var limit = 5"), ["value limit"]);
        assert_eq!(names("Python", "LIMIT = 5\nif a == 5:\n"), ["value LIMIT"]);
        assert_eq!(names("Shell script", "save() {\nsave\n"), ["function save"]);
        assert_eq!(
            names("SCSS", "@mixin card($a) {\n$gap: 8px;\n  color: $gap;\n"),
            ["mixin card", "value gap"]
        );
        assert_eq!(
            names(
                "SQL",
                "CREATE TABLE IF NOT EXISTS public.\"ships\" (\nselect 1;"
            ),
            ["table ships"]
        );
        assert!(names("JSON", "{ \"a\": 1 }").is_empty());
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

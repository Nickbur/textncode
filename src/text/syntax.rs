//! What every part of a line of code is: a keyword, a string, a name. The
//! grammars are the TextMate kind, as in VS Code, so a theme written for it
//! means the same here (spec 5.2). Colours are not known to this module.

use super::language::Language;
use regex::Regex;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::LazyLock;
use syntect::highlighting::ScopeSelectors;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

/// A longer line is the output of some tool: its grammar would take seconds.
const LONG: usize = 20_000;

/// The colours of nested brackets go round after this many.
pub const DEPTHS: u32 = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Role {
    #[default]
    Text,
    Comment,
    Keyword,
    Operator,
    Tag,
    Function,
    /// A constant, a field of a library: what the theme shows in its red.
    Name,
    Number,
    Quoted,
    Type,
    /// Names the language brings along: CSS properties, standard types.
    Support,
    Attribute,
    /// `this`, `self`.
    Own,
    Escape,
    Invalid,
    Link,
    Address,
    Strong,
    Emphasis,
    Faint,
    /// A variable in a block of code.
    Variable,
    ObjectKey,
    /// Where the code goes next: `return`, `await`.
    Flow,
    /// An operator that is a word: `new`, `typeof`.
    Word,
    /// An operator of signs.
    Sign,
    TypeName,
    /// A word that is a value in CSS.
    Value,
    /// A class, an id or a state in a selector of CSS.
    Selector,
    Added,
    Removed,
    /// The key of JSON at this depth.
    Key(u8),
    Bracket(u8),
}

/// A part of a line, from the end of the one before it up to `to`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub to: usize,
    pub role: Role,
}

/// Which scopes have which role. The most exact one wins, and of two alike
/// the later one.
#[rustfmt::skip]
const ROLES: &[(Role, &str)] = &[
    (Role::Text, "variable, string constant.other.placeholder, markup.table, markup.raw.block"),
    (Role::Comment, "comment, punctuation.definition.comment"),
    (Role::Invalid, "invalid, invalid.illegal"),
    (Role::Keyword, "keyword, storage.type, storage.modifier, invalid.deprecated"),
    (Role::Operator, "keyword.control, punctuation, meta.tag, punctuation.definition.tag, keyword.other.template, \
        keyword.other.substitution, constant.other.color, keyword.operator.accessor"),
    (Role::Tag, "entity.name.tag, meta.tag.sgml"),
    (Role::Function, "entity.name.function, variable.function, support.function, support.macro, \
        keyword.other.special-method, variable.function.constructor, variable.annotation, \
        meta.function-call support.class"),
    (Role::Name, "variable.other.constant, support.other.variable, string.other.link, support.constant.json, \
        source.c++ meta.block variable.other"),
    (Role::Number, "constant.numeric, constant.numeric punctuation.separator.decimal, constant.language, \
        support.constant, constant.character, constant.escape, variable.parameter, keyword.other.unit, keyword.other"),
    (Role::Quoted, "string, constant.other.symbol, constant.other.key, entity.other.inherited-class"),
    (Role::Type, "entity.name, support.class, support.other.namespace"),
    (Role::TypeName, "entity.name.type, entity.name.class, entity.name.struct, entity.name.enum, \
        support.constant.dom, meta.type.cast.expr, meta.type.new.expr, storage.type.cs, storage.type.java, \
        storage.type.groovy"),
    (Role::Variable, "source.ts meta.block variable.other, source.ts meta.block support.constant.math, \
        source.ts meta.block support.variable.property.dom, source.ts meta.block support.variable.object, \
        source.tsx meta.block variable.other, source.tsx meta.block support.constant.math, \
        source.tsx meta.block support.variable.property.dom, source.tsx meta.block support.variable.object, \
        source.js meta.block variable.other, source.js meta.block support.constant.math, \
        source.js meta.block support.variable.property.dom, source.js meta.block support.variable.object"),
    (Role::ObjectKey, "meta.object-literal.key, meta.object-literal.key entity.name.function, variable.css, \
        variable.scss, variable.other.less, support.variable, support.type.custom-property, \
        support.type.custom-property punctuation.definition.custom-property"),
    (Role::Flow, "keyword.control.flow"),
    (Role::Sign, "keyword.operator, punctuation.separator.combinator"),
    (Role::Word, "keyword.operator.new, keyword.operator.expression, keyword.operator.cast, \
        keyword.operator.sizeof, keyword.operator.logical.python"),
    (Role::Support, "support.type, source.css support.type.property-name, source.scss support.type.property-name, \
        source.less support.type.property-name"),
    (Role::Value, "support.constant.property-value, support.constant.font-name, support.constant.color, \
        support.constant.media, constant.other.color.rgb-value, markup.raw.inline"),
    (Role::Selector, "meta.selector entity.other.attribute-name, meta.selector entity.name.tag, \
        meta.selector entity.other.pseudo-class, meta.selector entity.other.pseudo-element"),
    // The parameter of a function in CSS.
    (Role::Text, "meta.function-call support.type.custom-property.name, \
        meta.function-call support.type.custom-property punctuation.definition.custom-property, \
        source.css string.unquoted"),
    (Role::Own, "variable.language"),
    (Role::Attribute, "entity.other.attribute-name, meta.tag entity.other.attribute-name.class, \
        meta.tag entity.other.attribute-name.id"),
    (Role::Escape, "string.regexp, constant.character.escape"),
    (Role::Type, "markup.heading"),
    (Role::Quoted, "markup.heading punctuation.definition.heading"),
    (Role::Operator, "markup.bold punctuation.definition.bold, markup.quote punctuation.definition.blockquote, \
        markup.italic punctuation.definition.italic"),
    (Role::Link, "string.other.link.title, meta.link.inline.description, constant.other.reference.link"),
    (Role::Address, "markup.underline.link"),
    (Role::Strong, "markup.bold"),
    (Role::Emphasis, "markup.italic"),
    (Role::Faint, "meta.separator, \
        meta.separator punctuation.definition.thematic-break"),
    (Role::Added, "markup.inserted, markup.inserted punctuation.definition.inserted"),
    (Role::Removed, "markup.deleted, markup.deleted punctuation.definition.deleted"),
    // The grammar of Rust here names parts otherwise than the one of VS Code.
    (Role::Text, "source.rust variable.parameter, source.php variable.parameter"),
    (Role::Number, "source.php meta.function.parameters storage.type, source.php meta.function.return-type storage.type"),
    (Role::Quoted, "source.shell variable.parameter.option, \
        source.shell variable.parameter.option punctuation.definition.parameter"),
    (Role::Type, "source.shell variable.function"),
    (Role::Own, "source.rust variable.parameter variable.language"),
    (Role::TypeName, "source.rust support.type, source.rust meta.annotation.parameters"),
    (Role::Text, "source.rust variable.annotation"),
    (Role::Sign, "source.rust punctuation.accessor, \
        source.rust meta.function.closure punctuation.section.parameters, source.php punctuation.accessor"),
    (Role::TypeName, "source.rust entity.name.impl"),
    // What to do with a commit, and which one.
    (Role::Keyword, "text.git.rebase keyword.operator"),
    (Role::Number, "text.git.rebase constant.other.hash"),
];

/// The grammar of a language where it has another name than here.
const GRAMMARS: &[(&str, &str)] = &[
    ("Astro", "HTML"),
    ("Batch", "Batch File"),
    (".env", "DotENV"),
    ("Git message", "Git Commit"),
    ("Git rebase list", "Git Rebase Todo"),
    ("Ignore list", "Git Ignore"),
    // The grammar of VS Code reads both with one grammar, too.
    ("JavaScript", "TypeScriptReact"),
    ("Objective-C", "Objective-C"),
    ("Protocol Buffers", "Protocol Buffer"),
    ("SVG", "XML"),
    ("Shell script", "Bourne Again Shell (bash)"),
    ("TSX", "TypeScriptReact"),
    ("Twig", "HTML (Twig)"),
    ("Vue", "Vue Component"),
];

fn grammars() -> &'static SyntaxSet {
    static SET: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);
    &SET
}

fn grammar(name: &str) -> Option<&'static SyntaxReference> {
    grammars().find_syntax_by_name(name)
}

/// The state of the grammar between two lines.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    /// Nothing for plain text.
    parse: Option<(ParseState, ScopeStack)>,
    depth: u32,
    front: Front,
    /// The list of a rebase.
    commits: bool,
}

/// "pick 4bea91f # Restore the ledger" without its sign: git has written it
/// since 2.50, and the grammar is older.
fn without_sign(line: &str) -> String {
    let is_hash =
        |word: &str| word.len() > 3 && word.bytes().all(|digit| digit.is_ascii_hexdigit());
    match line.split_once(" # ") {
        Some((before, subject)) if before.split(' ').next_back().is_some_and(is_hash) => {
            format!("{before}   {subject}")
        }
        _ => line.to_string(),
    }
}

/// An Astro file begins with a part in TypeScript between two lines of `---`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Front {
    None,
    Before,
    Inside,
}

impl State {
    pub fn start(language: &Language) -> State {
        let known = GRAMMARS.iter().find(|(name, _)| *name == language.name);
        let name = known.map_or(language.name, |(_, grammar)| grammar);
        State {
            parse: grammar(name).map(begin),
            depth: 0,
            front: if language.name == "Astro" {
                Front::Before
            } else {
                Front::None
            },
            commits: language.name == "Git rebase list",
        }
    }

    /// There is no grammar, so no line has parts.
    pub fn is_plain(&self) -> bool {
        self.parse.is_none()
    }

    /// The parts of the next line, which ends with its newline.
    pub fn line(&mut self, line: &str) -> Vec<Span> {
        if self.front != Front::None && self.fence(line) {
            return vec![Span {
                to: line.len(),
                role: Role::Comment,
            }];
        }
        let Some((parse, stack)) = &mut self.parse else {
            return Vec::new();
        };
        if line.len() > LONG {
            return Vec::new();
        }
        let plain = self.commits.then(|| without_sign(line));
        let line = plain.as_deref().unwrap_or(line);
        // A grammar that fails leaves the rest of the file as plain text.
        let Ok(steps) = parse.parse_line(line, grammars()) else {
            self.parse = None;
            return Vec::new();
        };
        let mut spans = Vec::new();
        let mut at = 0;
        for (to, step) in steps {
            if to > at {
                add(&mut spans, line, at..to, &stack.scopes, &mut self.depth);
                at = to;
            }
            if stack.apply(&step).is_err() {
                break;
            }
        }
        if at < line.len() {
            add(
                &mut spans,
                line,
                at..line.len(),
                &stack.scopes,
                &mut self.depth,
            );
        }
        spans
    }

    /// A line of `---` changes the language of an Astro file.
    fn fence(&mut self, line: &str) -> bool {
        let fence = line.trim_end() == "---";
        match self.front {
            Front::Before if fence => {
                self.parse = grammar("TypeScript").map(begin);
                self.front = Front::Inside;
            }
            Front::Inside if fence => {
                self.parse = grammar("HTML").map(begin);
                self.front = Front::None;
            }
            // A file may do without that part.
            Front::Before if !line.trim().is_empty() => self.front = Front::None,
            _ => {}
        }
        fence
    }
}

fn begin(grammar: &SyntaxReference) -> (ParseState, ScopeStack) {
    (ParseState::new(grammar), ScopeStack::new())
}

/// Add a part, with its brackets on their own.
fn add(
    spans: &mut Vec<Span>,
    line: &str,
    part: std::ops::Range<usize>,
    scopes: &[Scope],
    depth: &mut u32,
) {
    let role = role(scopes);
    let mut push = |to: usize, role: Role| match spans.last_mut() {
        Some(last) if last.role == role || last.to == to => last.to = to,
        _ => spans.push(Span { to, role }),
    };
    if is_rust(scopes)
        && !is_annotation(scopes)
        && matches!(role, Role::Text | Role::Keyword | Role::Number)
    {
        // Brackets come in parts of their own there.
        if !line[part.clone()].contains(['(', ')', '[', ']', '{', '}']) {
            for (to, role) in rust_words(line, part, role) {
                push(to, role);
            }
            return;
        }
    }
    if !has_brackets(role, scopes) {
        push(part.end, role);
        return;
    }
    let mut at = part.start;
    for (offset, c) in line[part.clone()].char_indices() {
        let here = part.start + offset;
        let colour = match c {
            '(' | '[' | '{' => {
                *depth += 1;
                *depth - 1
            }
            ')' | ']' | '}' => {
                *depth = depth.saturating_sub(1);
                *depth
            }
            _ => continue,
        };
        if here > at {
            push(here, role);
        }
        at = here + 1;
        push(at, Role::Bracket((colour % DEPTHS) as u8));
    }
    if at < part.end {
        push(part.end, role);
    }
}

fn is_rust(scopes: &[Scope]) -> bool {
    static RUST: LazyLock<Scope> =
        LazyLock::new(|| Scope::new("source.rust").expect("a plain name"));
    scopes.first() == Some(&*RUST)
}

fn is_annotation(scopes: &[Scope]) -> bool {
    static OUTER: LazyLock<Scope> =
        LazyLock::new(|| Scope::new("meta.annotation").expect("a plain name"));
    scopes.iter().any(|scope| OUTER.is_prefix_of(*scope))
}

/// The grammar of Rust here leaves types, calls and modules without a name.
/// The one of VS Code tells them by how they are written, and so does this.
fn rust_words(line: &str, part: std::ops::Range<usize>, role: Role) -> Vec<(usize, Role)> {
    static WORD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[A-Za-z_][A-Za-z0-9_]*").expect("a constant"));
    const OTHER: &str =
        " as async become box crate dyn fn gen impl in move ref union unsafe use where ";
    let mut words = Vec::new();
    for word in WORD.find_iter(&line[part.clone()]) {
        let (name, end) = (word.as_str(), part.start + word.end());
        let after = &line[end..];
        let found = match name {
            "self" | "Self" | "super" => Role::Own,
            _ if role != Role::Text && OTHER.contains(&format!(" {name} ")) => Role::Number,
            _ if role != Role::Text => role,
            _ if name.starts_with(char::is_uppercase) && name.contains(char::is_lowercase) => {
                Role::TypeName
            }
            _ if name.starts_with(char::is_uppercase) => role,
            _ if after.starts_with("::") => Role::Type,
            _ if after.starts_with('(') || after.starts_with("!(") => Role::Function,
            _ => role,
        };
        if found != role {
            words.push((part.start + word.start(), role));
            words.push((end, found));
        }
    }
    words.push((part.end, role));
    words
}

/// Brackets count in code, not in comments, strings and prose.
fn has_brackets(role: Role, scopes: &[Scope]) -> bool {
    static PROSE: LazyLock<[Scope; 4]> = LazyLock::new(|| {
        [
            "comment",
            "string",
            "text.html.markdown",
            "constant.character",
        ]
        .map(|name| Scope::new(name).expect("a plain name"))
    });
    static CODE: LazyLock<Scope> =
        LazyLock::new(|| Scope::new("meta.interpolation").expect("a plain name"));
    if role == Role::Comment {
        return false;
    }
    // The expression inside a string of templates is code again.
    let inner = scopes.iter().rposition(|scope| CODE.is_prefix_of(*scope));
    let from = inner.map_or(0, |index| index + 1);
    !scopes[from..]
        .iter()
        .any(|scope| PROSE.iter().any(|prose| prose.is_prefix_of(*scope)))
}

fn role(scopes: &[Scope]) -> Role {
    thread_local! {
        static KNOWN: RefCell<HashMap<Vec<Scope>, Role>> = RefCell::default();
    }
    KNOWN.with_borrow_mut(|known| {
        if let Some(role) = known.get(scopes) {
            return *role;
        }
        let role = find_role(scopes);
        // The scopes of one project are a few hundred; a strange file must
        // not fill the memory.
        if known.len() > 20_000 {
            known.clear();
        }
        known.insert(scopes.to_vec(), role);
        role
    })
}

fn find_role(scopes: &[Scope]) -> Role {
    static TABLE: LazyLock<Vec<(Role, ScopeSelectors)>> = LazyLock::new(|| {
        ROLES
            .iter()
            .map(|(role, selectors)| (*role, selectors.parse().expect("the table is valid")))
            .collect()
    });
    static KEY: LazyLock<[Scope; 2]> = LazyLock::new(|| {
        ["meta.mapping.key", "meta.mapping.value"]
            .map(|name| Scope::new(name).expect("a plain name"))
    });
    static JSON: LazyLock<Scope> =
        LazyLock::new(|| Scope::new("source.json").expect("a plain name"));
    static QUOTE: LazyLock<Scope> =
        LazyLock::new(|| Scope::new("punctuation.definition.string").expect("a plain name"));
    let json = scopes
        .first()
        .is_some_and(|scope| JSON.is_prefix_of(*scope));
    if json && scopes.iter().any(|scope| KEY[0].is_prefix_of(*scope)) {
        let depth = scopes
            .iter()
            .filter(|scope| KEY[1].is_prefix_of(**scope))
            .count();
        let quote = scopes
            .last()
            .is_some_and(|scope| QUOTE.is_prefix_of(*scope));
        return if quote {
            Role::Operator
        } else {
            Role::Key(depth as u8)
        };
    }
    TABLE
        .iter()
        .filter_map(|(role, selectors)| Some((selectors.does_match(scopes)?, *role)))
        .max_by_key(|(power, _)| *power)
        .map_or(Role::Text, |(_, role)| role)
}

#[cfg(test)]
mod tests {
    use super::super::language;
    use super::*;

    /// The words of a text with their roles, spaces left out.
    fn told(name: &str, text: &str) -> Vec<(String, Role)> {
        let mut state = State::start(language::named(name).unwrap());
        let mut words = Vec::new();
        for line in text.split_inclusive('\n') {
            let mut at = 0;
            for span in state.line(line) {
                let word = line[at..span.to].trim();
                if !word.is_empty() {
                    words.push((word.to_string(), span.role));
                }
                at = span.to;
            }
        }
        words
    }

    fn role_of(words: &[(String, Role)], word: &str) -> Role {
        let found = words.iter().find(|(known, _)| known == word);
        found.unwrap_or_else(|| panic!("no {word} in {words:?}")).1
    }

    #[test]
    fn typescript_is_told_apart() {
        let words = told(
            "TypeScript",
            "import { a } from 'node:fs';\nconst NAMES = [1];\nfunction value(name) {\n    // why\n    return `x ${name}`;\n}\n",
        );
        assert_eq!(role_of(&words, "import"), Role::Operator);
        assert_eq!(role_of(&words, "const"), Role::Keyword);
        assert_eq!(role_of(&words, "node:fs"), Role::Quoted);
        assert_eq!(role_of(&words, "1"), Role::Number);
        assert_eq!(role_of(&words, "value"), Role::Function);
        assert_eq!(role_of(&words, "// why"), Role::Comment);
        assert_eq!(role_of(&words, "name"), Role::Number, "a parameter");
        let words = told(
            "TypeScript",
            "function f() {\n    const b: Promise = { key: await other };\n}\n",
        );
        assert_eq!(role_of(&words, "other"), Role::Variable);
        assert_eq!(role_of(&words, "key"), Role::ObjectKey);
        assert_eq!(role_of(&words, "await"), Role::Flow);
        assert_eq!(role_of(&words, "Promise"), Role::TypeName);
        assert_eq!(role_of(&words, "="), Role::Sign);
    }

    #[test]
    fn rust_names_are_told_by_how_they_are_written() {
        let words = told(
            "Rust",
            "fn a(&self) {\n    let b = disk::read(Kind::First, MOST);\n    super::go!();\n}\n",
        );
        for (word, role) in [
            ("fn", Role::Number),
            ("self", Role::Own),
            ("disk", Role::Type),
            ("read", Role::Function),
            ("Kind", Role::TypeName),
            ("First", Role::TypeName),
            ("super", Role::Own),
        ] {
            assert_eq!(role_of(&words, word), role, "{word}");
        }
    }

    #[test]
    fn css_has_selectors_properties_and_values() {
        let words = told(
            "CSS",
            ".card {\n    display: flex;\n    color: var(--ink);\n}\n",
        );
        assert_eq!(role_of(&words, "card"), Role::Selector);
        assert_eq!(role_of(&words, "display"), Role::Support);
        assert_eq!(role_of(&words, "flex"), Role::Value);
        assert_eq!(role_of(&words, "--ink"), Role::Text);
    }

    #[test]
    fn brackets_take_turns_by_their_depth() {
        let words = told("Rust", "fn a() { b([1]) } // (\n");
        let brackets: Vec<_> = words
            .iter()
            .filter_map(|(word, role)| match role {
                Role::Bracket(depth) => Some((word.as_str(), *depth)),
                _ => None,
            })
            .collect();
        assert_eq!(
            brackets,
            [
                ("()", 0),
                ("{", 0),
                ("(", 1),
                ("[", 2),
                ("]", 2),
                (")", 1),
                ("}", 0)
            ]
        );
    }

    #[test]
    fn keys_of_json_are_told_by_their_depth() {
        let words = told("JSON", "{\n\"a\": {\n\"b\": \"c\"\n}\n}\n");
        assert_eq!(role_of(&words, "a"), Role::Key(0));
        assert_eq!(role_of(&words, "b"), Role::Key(1));
        assert_eq!(role_of(&words, "c"), Role::Quoted);
    }

    #[test]
    fn an_astro_file_changes_its_language_at_the_fences() {
        let words = told("Astro", "---\nconst a = 1;\n---\n<p class=\"x\">a</p>\n");
        assert_eq!(role_of(&words, "---"), Role::Comment);
        assert_eq!(role_of(&words, "const"), Role::Keyword);
        assert_eq!(role_of(&words, "p"), Role::Tag);
        let without = told("Astro", "<p>a</p>\n---\n");
        assert_eq!(role_of(&without, "p"), Role::Tag);
    }

    #[test]
    fn a_state_is_the_same_again_after_a_closed_comment() {
        let rust = language::named("Rust").unwrap();
        let mut state = State::start(rust);
        state.line("fn a() {}\n");
        let before = state.clone();
        state.line("/* one\n");
        assert_ne!(state, before);
        state.line("two */\n");
        assert_eq!(state, before);
    }

    #[test]
    fn plain_text_and_endless_lines_have_no_parts() {
        assert!(
            told("Plain text", "just words (here)\n")
                .iter()
                .all(|(_, role)| *role == Role::Text)
        );
        let long = format!("let a = \"{}\";\n", "x".repeat(LONG));
        assert!(
            State::start(language::named("Rust").unwrap())
                .line(&long)
                .is_empty()
        );
    }

    #[test]
    fn every_language_has_its_grammar() {
        let without: Vec<_> = language::LANGUAGES
            .iter()
            .filter(|language| State::start(language).parse.is_none())
            .map(|language| language.name)
            .collect();
        assert_eq!(without, ["Plain text", "Log"]);
    }

    #[test]
    fn the_list_of_a_rebase_has_colours_in_both_ways_git_writes_it() {
        let language = language::named("Git rebase list").unwrap();
        let roles = |line: &str| -> Vec<(usize, Role)> {
            let mut state = State::start(language);
            let spans = state.line(line);
            spans.iter().map(|span| (span.to, span.role)).collect()
        };
        let old = roles("pick 4bea91f   Restore the ledger\n");
        assert_eq!(old[0], (4, Role::Keyword));
        assert!(old.contains(&(12, Role::Number)), "{old:?}");
        assert_eq!(roles("pick 4bea91f # Restore the ledger\n"), old);
        assert!(
            roles("# pick a # b\n")
                .iter()
                .all(|(_, role)| *role == Role::Comment)
        );
    }
}

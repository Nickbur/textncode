//! The language of a file (spec 3.8): by its name, its extension, then its
//! first line. The id is the one the highlighter knows.

use std::path::Path;

#[derive(Debug, PartialEq, Eq)]
pub struct Language {
    /// What the status bar shows.
    pub name: &'static str,
    /// The highlighter's grammar.
    pub id: &'static str,
    extensions: &'static [&'static str],
    names: &'static [&'static str],
    /// What a comment begins with, for "Toggle comment".
    pub line_comment: Option<&'static str>,
    pub block_comment: Option<(&'static str, &'static str)>,
}

type Comments = (Option<&'static str>, Option<(&'static str, &'static str)>);

const NONE: Comments = (None, None);
const C_STYLE: Comments = (Some("//"), Some(("/*", "*/")));
const HASH: Comments = (Some("#"), None);
const MARKUP: Comments = (None, Some(("<!--", "-->")));
const SQL: Comments = (Some("--"), Some(("/*", "*/")));

const fn language(
    name: &'static str,
    id: &'static str,
    extensions: &'static [&'static str],
    names: &'static [&'static str],
    comments: Comments,
) -> Language {
    Language {
        name,
        id,
        extensions,
        names,
        line_comment: comments.0,
        block_comment: comments.1,
    }
}

/// The first one stands for every file nothing else fits.
#[rustfmt::skip]
pub static LANGUAGES: &[Language] = &[
    language("Plain text", "text", &["txt", "text"], &["license", "notice", "authors"], NONE),
    language("Astro", "astro", &["astro"], &[], MARKUP),
    language("Batch", "text", &["bat", "cmd"], &[], (Some("rem "), None)),
    language("C", "c", &["c", "h"], &[], C_STYLE),
    language("C#", "csharp", &["cs", "csx"], &[], C_STYLE),
    language("C++", "cpp", &["cpp", "cc", "cxx", "hpp", "hh", "hxx", "ino"], &[], C_STYLE),
    language("CMake", "cmake", &["cmake"], &["cmakelists.txt"], HASH),
    language("CSS", "css", &["css"], &[], (None, Some(("/*", "*/")))),
    language("Dart", "java", &["dart"], &[], C_STYLE),
    language("Diff", "diff", &["diff", "patch"], &[], NONE),
    language("Dockerfile", "bash", &["dockerfile"], &["dockerfile", "containerfile"], HASH),
    language(".env", "bash", &["env"], &[".env", "env.dev", "env.prod", ".env.dev", ".env.local", ".env.production", ".env.development", ".env.example"], HASH),
    language("Elixir", "elixir", &["ex", "exs"], &[], HASH),
    language("Git message", "text", &[], &["commit_editmsg", "merge_msg", "tag_editmsg"], HASH),
    language("Git rebase list", "text", &[], &["git-rebase-todo"], HASH),
    language("Go", "go", &["go"], &[], C_STYLE),
    language("GraphQL", "graphql", &["graphql", "gql"], &[], HASH),
    language("Groovy", "java", &["groovy", "gradle"], &["jenkinsfile"], C_STYLE),
    language("HTML", "html", &["html", "htm", "xhtml"], &[], MARKUP),
    language("INI", "toml", &["ini", "cfg", "conf", "properties"], &[".editorconfig", ".npmrc", ".gitconfig"], HASH),
    language("Ignore list", "bash", &[], &[".gitignore", ".gitattributes", ".dockerignore", ".prettierignore"], HASH),
    language("JSON", "json", &["json", "jsonc", "webmanifest", "map"], &[".prettierrc"], C_STYLE),
    language("Java", "java", &["java"], &[], C_STYLE),
    language("JavaScript", "javascript", &["js", "mjs", "cjs", "jsx"], &[], C_STYLE),
    language("Kotlin", "kotlin", &["kt", "kts"], &[], C_STYLE),
    language("Less", "css", &["less"], &[], C_STYLE),
    language("Log", "text", &["log"], &[], NONE),
    language("Lua", "lua", &["lua"], &[], (Some("--"), Some(("--[[", "]]")))),
    language("Makefile", "make", &["mk"], &["makefile", "gnumakefile"], HASH),
    language("Markdown", "markdown", &["md", "mdx", "markdown"], &[], MARKUP),
    language("Objective-C", "c", &["m"], &[], C_STYLE),
    language("PHP", "php", &["php"], &[], C_STYLE),
    language("Perl", "ruby", &["pl", "pm"], &[], HASH),
    language("PowerShell", "bash", &["ps1", "psm1", "psd1"], &[], (Some("#"), Some(("<#", "#>")))),
    language("Protocol Buffers", "proto", &["proto"], &[], C_STYLE),
    language("Python", "python", &["py", "pyw", "pyi"], &[], HASH),
    language("Ruby", "ruby", &["rb", "rake", "gemspec"], &["gemfile", "rakefile", "podfile"], HASH),
    language("Rust", "rust", &["rs"], &[], C_STYLE),
    language("SCSS", "css", &["scss"], &[], C_STYLE),
    language("SQL", "sql", &["sql"], &[], SQL),
    language("SVG", "html", &["svg"], &[], MARKUP),
    language("Sass", "css", &["sass"], &[], (Some("//"), None)),
    language("Scala", "scala", &["scala", "sc", "sbt"], &[], C_STYLE),
    language("Shell script", "bash", &["sh", "bash", "zsh", "fish"], &[".bashrc", ".zshrc", ".profile"], HASH),
    language("Svelte", "svelte", &["svelte"], &[], MARKUP),
    language("Swift", "swift", &["swift"], &[], C_STYLE),
    language("TOML", "toml", &["toml"], &["cargo.lock"], HASH),
    language("TSX", "tsx", &["tsx"], &[], C_STYLE),
    language("Twig", "html", &["twig"], &[], (None, Some(("{#", "#}")))),
    language("TypeScript", "typescript", &["ts", "mts", "cts"], &[], C_STYLE),
    language("Vue", "html", &["vue"], &[], MARKUP),
    language("XML", "html", &["xml", "xsd", "xsl", "plist", "csproj", "storyboard"], &[], MARKUP),
    language("YAML", "yaml", &["yml", "yaml"], &[], HASH),
    language("Zig", "zig", &["zig", "zon"], &[], (Some("//"), None)),
];

impl Language {
    #[cfg(any(windows, test))]
    pub fn extensions(&self) -> &'static [&'static str] {
        self.extensions
    }

    /// A file name of this language, "x.rs", to find its icon by. Plain text
    /// has none.
    pub fn sample_name(&self) -> Option<String> {
        if std::ptr::eq(self, plain()) {
            return None;
        }
        let by_extension = self.extensions.first().map(|known| format!("x.{known}"));
        by_extension.or_else(|| self.names.first().map(ToString::to_string))
    }
}

pub fn plain() -> &'static Language {
    &LANGUAGES[0]
}

pub fn named(name: &str) -> Option<&'static Language> {
    LANGUAGES.iter().find(|language| language.name == name)
}

/// `types` is the user's own list, such as "*.tpl = HTML"; it goes first.
pub fn of(path: Option<&Path>, text: &str, types: &str) -> &'static Language {
    path.and_then(|path| of_list(path, types).or_else(|| of_path(path)))
        .or_else(|| of_first_line(text))
        .unwrap_or(plain())
}

fn of_list(path: &Path, types: &str) -> Option<&'static Language> {
    let name = path.file_name()?.to_str()?;
    types.split([',', ';']).find_map(|line| {
        let (pattern, language) = line.split_once('=')?;
        let pattern = globset::Glob::new(pattern.trim()).ok()?;
        let wanted = language.trim();
        pattern
            .compile_matcher()
            .is_match(name)
            .then(|| {
                LANGUAGES
                    .iter()
                    .find(|language| language.name.eq_ignore_ascii_case(wanted))
            })
            .flatten()
    })
}

fn of_path(path: &Path) -> Option<&'static Language> {
    let name = path.file_name()?.to_str()?.to_lowercase();
    LANGUAGES
        .iter()
        .find(|language| language.names.contains(&name.as_str()))
        .or_else(|| {
            let (_, extension) = name.rsplit_once('.')?;
            LANGUAGES
                .iter()
                .find(|language| language.extensions.contains(&extension))
        })
}

/// `#!/usr/bin/env python3` and the like.
fn of_first_line(text: &str) -> Option<&'static Language> {
    // unslop-allow: how a script begins
    let line = text.lines().next()?.strip_prefix("#!")?;
    let program = line
        .split_whitespace()
        .map(|part| part.rsplit('/').next().unwrap_or(part))
        .find(|part| !matches!(*part, "env" | "-S"))?;
    let bare = program.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    named(match bare {
        "sh" | "bash" | "zsh" | "dash" | "fish" => "Shell script",
        "python" => "Python",
        "node" | "deno" | "bun" => "JavaScript",
        "ruby" => "Ruby",
        "php" => "PHP",
        "lua" => "Lua",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(path: &str, text: &str) -> &'static str {
        of(Some(Path::new(path)), text, "").name
    }

    #[test]
    fn the_name_decides_before_the_extension() {
        assert_eq!(name("src/main.rs", ""), "Rust");
        assert_eq!(name("app/CMakeLists.txt", ""), "CMake");
        assert_eq!(name("Dockerfile", ""), "Dockerfile");
        assert_eq!(name("repo/.gitignore", ""), "Ignore list");
        assert_eq!(name("photo.unknown", ""), "Plain text");
        assert_eq!(of(None, "", "").name, "Plain text");
    }

    #[test]
    fn a_language_has_a_file_name_to_show() {
        assert_eq!(named("Rust").unwrap().sample_name().unwrap(), "x.rs");
        assert_eq!(
            named("Ignore list").unwrap().sample_name().unwrap(),
            ".gitignore"
        );
        assert_eq!(plain().sample_name(), None);
    }

    #[test]
    fn the_users_own_list_goes_first() {
        let name = |path: &str, types: &str| of(Some(Path::new(path)), "", types).name;
        let list = "*.tpl = html, Makefile=Shell script; *.x = Klingon, broken, [ = C";
        assert_eq!(name("a/page.tpl", list), "HTML");
        assert_eq!(name("Makefile", list), "Shell script");
        assert_eq!(name("a.x", list), "Plain text");
        assert_eq!(name("a.rs", list), "Rust");
    }

    #[test]
    fn a_script_without_an_extension_is_known_by_its_first_line() {
        assert_eq!(name("deploy", "#!/usr/bin/env python3\nprint()"), "Python");
        assert_eq!(name("hooks/pre-commit", "#!/bin/sh\n"), "Shell script");
        assert_eq!(name("tool", "#!/usr/bin/env -S node\n"), "JavaScript");
        assert_eq!(name("tool", "#!/opt/other\n"), "Plain text");
    }

    #[test]
    fn names_and_extensions_mean_one_language_each() {
        let mut seen = std::collections::HashSet::new();
        for language in LANGUAGES {
            assert_eq!(named(language.name), Some(language));
            for extension in language.extensions {
                assert!(seen.insert(format!(".{extension}")), "{extension} twice");
            }
            for name in language.names {
                assert!(seen.insert(format!("/{name}")), "{name} twice");
            }
        }
    }
}

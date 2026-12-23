//! `.editorconfig` (spec 7.4): how the files of a project are indented and
//! saved.

use super::encoding::{Charset, LineEnding};
use globset::GlobBuilder;
use std::path::Path;

/// What the files say; a property nobody names is `None`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    pub spaces: Option<bool>,
    pub width: Option<usize>,
    pub ending: Option<LineEnding>,
    pub charset: Option<Charset>,
    pub mark: Option<bool>,
    pub trim: Option<bool>,
    pub final_newline: Option<bool>,
}

/// The rules for `file`, from the files between its folder and the first one
/// that calls itself the root. The nearest wins.
pub fn rules_for(file: &Path) -> Rules {
    let mut found = Vec::new();
    for folder in file.ancestors().skip(1) {
        let Ok(text) = std::fs::read_to_string(folder.join(".editorconfig")) else {
            continue;
        };
        let root = is_root(&text);
        found.push((folder, text));
        if root {
            break;
        }
    }
    let mut rules = Rules::default();
    for (folder, text) in found.iter().rev() {
        if let Ok(relative) = file.strip_prefix(folder) {
            apply(text, relative, &mut rules);
        }
    }
    rules
}

fn is_root(text: &str) -> bool {
    meaningful(text)
        .take_while(|line| !line.starts_with('['))
        .filter_map(pair)
        .any(|(key, value)| key == "root" && value == "true")
}

fn meaningful(text: &str) -> impl Iterator<Item = &str> {
    // unslop-allow: Visual Studio writes the file with a byte order mark.
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with(['#', ';']))
}

fn pair(line: &str) -> Option<(String, String)> {
    let (key, value) = line.split_once('=')?;
    Some((key.trim().to_lowercase(), value.trim().to_lowercase()))
}

fn apply(text: &str, file: &Path, rules: &mut Rules) {
    let mut applies = false;
    let mut tab_width = None;
    for line in meaningful(text) {
        if let Some(section) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            applies = fits(section, file);
            continue;
        }
        let Some((key, value)) = pair(line).filter(|_| applies) else {
            continue;
        };
        match key.as_str() {
            "tab_width" => tab_width = size(&value),
            _ => set(rules, &key, &value),
        }
    }
    if rules.width.is_none() {
        rules.width = tab_width;
    }
}

fn set(rules: &mut Rules, key: &str, value: &str) {
    let yes = match value {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    };
    match key {
        "indent_style" => {
            rules.spaces = match value {
                "space" => Some(true),
                "tab" => Some(false),
                _ => None,
            }
        }
        "indent_size" => rules.width = size(value),
        "end_of_line" => {
            rules.ending = match value {
                "lf" => Some(LineEnding::Lf),
                "crlf" => Some(LineEnding::Crlf),
                "cr" => Some(LineEnding::Cr),
                _ => None,
            }
        }
        "charset" => {
            rules.mark = Some(value == "utf-8-bom");
            rules.charset = match value {
                "utf-8-bom" => Some(Charset::UTF8),
                "latin1" => Charset::named("windows-1252"),
                other => Charset::named(other),
            };
        }
        "trim_trailing_whitespace" => rules.trim = yes,
        "insert_final_newline" => rules.final_newline = yes,
        _ => {}
    }
}

fn size(value: &str) -> Option<usize> {
    value.parse().ok().filter(|width| (1..=16).contains(width))
}

fn fits(section: &str, file: &Path) -> bool {
    // A pattern without a slash means a name in any folder.
    let pattern = match section.strip_prefix('/') {
        Some(rooted) => rooted.to_string(),
        None if section.contains('/') => section.to_string(),
        None => format!("**/{section}"),
    };
    GlobBuilder::new(&pattern)
        .literal_separator(true)
        .build()
        .is_ok_and(|glob| glob.compile_matcher().is_match(file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    const FILE: &str = "root = true

[*]
indent_style = space
indent_size = 4
end_of_line = lf
charset = utf-8
insert_final_newline = true
trim_trailing_whitespace = true

[*.md]
trim_trailing_whitespace = false

[{Makefile,*.mk}]
indent_style = tab
";

    fn rules(file: &str) -> Rules {
        let mut rules = Rules::default();
        apply(FILE, Path::new(file), &mut rules);
        rules
    }

    #[test]
    fn a_later_section_changes_what_it_names() {
        let code = rules("src/main.rs");
        assert_eq!(
            (code.spaces, code.width, code.trim, code.final_newline),
            (Some(true), Some(4), Some(true), Some(true))
        );
        assert_eq!(rules("docs/guide.md").trim, Some(false));
        assert_eq!(rules("lib/Makefile").spaces, Some(false));
        assert_eq!(code.charset, Some(Charset::UTF8));
    }

    #[test]
    fn the_nearest_file_wins_and_root_stops_the_search() {
        let folder = Folder::new("editorconfig");
        let web = folder.0.join("web");
        let inner = web.join("src");
        std::fs::create_dir_all(&inner).unwrap();
        let write = |at: &Path, text: &str| std::fs::write(at.join(".editorconfig"), text).unwrap();
        write(
            &folder.0,
            "root=true\n[*]\nindent_size=8\nend_of_line=crlf\n",
        );
        write(&web, "# nested\n[src/*.ts]\nindent_size=2\n");
        let rules = rules_for(&inner.join("app.ts"));
        assert_eq!(
            (rules.width, rules.ending),
            (Some(2), Some(LineEnding::Crlf))
        );
        write(&web, "root=true\n[*]\ntab_width=3\n");
        let rules = rules_for(&inner.join("app.ts"));
        assert_eq!((rules.width, rules.ending), (Some(3), None));
    }

    #[test]
    fn a_byte_order_mark_is_no_part_of_the_first_line() {
        // unslop-allow: the byte order mark of Visual Studio, as it stands in the file.
        let text = "\u{feff}root = true\n[*]\nindent_size = 2\n";
        assert!(is_root(text));
        let mut rules = Rules::default();
        // unslop-allow: the same mark before a section.
        apply("\u{feff}[*]\nindent_size = 2\n", Path::new("a"), &mut rules);
        assert_eq!(rules.width, Some(2));
    }

    #[test]
    fn unknown_values_are_left_alone() {
        let mut rules = Rules::default();
        let text = "[*]\nindent_style=maybe\nindent_size=tab\nend_of_line=none\ncharset=utf-8-bom\nmax_line_length=100\ntrim_trailing_whitespace=x\nbroken";
        apply(text, Path::new("a"), &mut rules);
        assert_eq!(
            rules,
            Rules {
                mark: Some(true),
                charset: Some(Charset::UTF8),
                ..Rules::default()
            }
        );
        apply("[/a]\nend_of_line=cr", Path::new("b/a"), &mut rules);
        assert_eq!(rules.ending, None);
        apply("[/a]\nend_of_line=cr", Path::new("a"), &mut rules);
        assert_eq!(rules.ending, Some(LineEnding::Cr));
    }
}

//! The files of a project: reading and saving them, the tree, the project
//! search. Nothing here knows a window; slow work is run off the main thread
//! by the caller.

pub mod belongings;
pub mod choice;
pub mod clipboard;
pub mod compare;
pub mod copying;
pub mod disk;
pub mod folders;
pub mod icons;
pub mod nesting;
pub mod picture;
pub mod removal;
pub mod search;
pub mod symbols;
pub mod tree;

use std::path::{Path, PathBuf};

/// Windows spells canonical paths `\\?\C:\...`, which neither git nor a person
/// reads well.
pub fn plain(path: &Path) -> PathBuf {
    match path.to_str().and_then(|path| path.strip_prefix(r"\\?\")) {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

/// A path inside `root` the way git and the interface write it: "src/main.rs".
/// A path outside stays whole.
pub fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

pub fn name_of(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// "1.9 GB", "14 KB".
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut size = bytes as f64 / 1024.;
    let mut unit = 0;
    while size >= 1024. && unit + 1 < UNITS.len() {
        size /= 1024.;
        unit += 1;
    }
    if size < 10. {
        format!("{size:.1} {}", UNITS[unit])
    } else {
        format!("{size:.0} {}", UNITS[unit])
    }
}

/// How the log names a file: by its kind. The whole path is the user's own
/// business and stands there only when the log is asked for details (spec 13).
pub fn logged(path: &Path) -> String {
    if log::log_enabled!(log::Level::Debug) {
        return path.display().to_string();
    }
    match path.extension() {
        Some(kind) => format!("a .{} file", kind.to_string_lossy()),
        None => "a file or a folder".into(),
    }
}

/// "1 place", "3 120 places".
pub fn counted(number: usize, one: &str, many: &str) -> String {
    let word = if number == 1 { one } else { many };
    format!("{} {word}", grouped(number))
}

/// Some files and folders by their kind: "3 files", "2 folders", "5 items".
pub fn counted_paths(paths: &[PathBuf]) -> String {
    let folders = paths.iter().filter(|path| path.is_dir()).count();
    if folders == 0 {
        counted(paths.len(), "file", "files")
    } else if folders == paths.len() {
        counted(folders, "folder", "folders")
    } else {
        counted(paths.len(), "item", "items")
    }
}

/// One by its name, several by their number.
pub fn named(paths: &[PathBuf]) -> String {
    match paths {
        [path] => name_of(path),
        paths => counted_paths(paths),
    }
}

/// By their names as long as they are few: "a.rs, b.rs and 7 more".
pub fn listed(paths: &[PathBuf]) -> String {
    const MOST: usize = 4;
    let names: Vec<String> = paths.iter().map(|path| name_of(path)).collect();
    match names.as_slice() {
        [] => String::new(),
        [name] => name.clone(),
        [names @ .., last] if names.len() < MOST => format!("{} and {last}", names.join(", ")),
        names => {
            let (first, rest) = names.split_at(MOST - 1);
            format!("{} and {} more", first.join(", "), grouped(rest.len()))
        }
    }
}

/// 1234567 as "1 234 567".
pub fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_read_the_same_on_both_systems() {
        let root = Path::new("work").join("harbor");
        let file = root.join("src").join("main.rs");
        assert_eq!(relative(&root, &file), "src/main.rs");
        assert_eq!(relative(Path::new("other"), Path::new("a")), "a");
        assert_eq!(name_of(&file), "main.rs");
        assert_eq!(plain(Path::new(r"\\?\C:\work")), Path::new(r"C:\work"));
        let share = Path::new(r"\\?\UNC\server\share");
        assert_eq!(plain(share), share);
    }

    #[test]
    fn several_files_are_told_in_a_few_words() {
        let folder = crate::testing::Folder::new("told");
        folder.write("docs/a.md", "");
        folder.write("b.rs", "");
        folder.write("c.rs", "");
        let at = |names: &[&str]| -> Vec<PathBuf> {
            names.iter().map(|name| folder.0.join(name)).collect()
        };
        assert_eq!(counted_paths(&at(&["b.rs", "c.rs"])), "2 files");
        assert_eq!(counted_paths(&at(&["docs"])), "1 folder");
        assert_eq!(counted_paths(&at(&["docs", "b.rs"])), "2 items");
        assert_eq!(named(&at(&["docs"])), "docs");
        assert_eq!(named(&at(&["docs", "b.rs", "c.rs"])), "3 items");
        assert_eq!(listed(&[]), "");
        assert_eq!(listed(&at(&["a"])), "a");
        assert_eq!(listed(&at(&["a", "b"])), "a and b");
        assert_eq!(listed(&at(&["a", "b", "c", "d"])), "a, b, c and d");
        assert_eq!(
            listed(&at(&["a", "b", "c", "d", "e"])),
            "a, b, c and 2 more"
        );
    }

    #[test]
    fn numbers_are_short_or_grouped() {
        assert_eq!(human_size(812), "812 B");
        assert_eq!(human_size(14 * 1024), "14 KB");
        assert_eq!(human_size(2_040_109_466), "1.9 GB");
        assert_eq!(human_size(u64::MAX / 2), "8388608 TB");
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(50_000), "50 000");
        assert_eq!(grouped(1_234_567), "1 234 567");
    }
}

//! The names all files of a project define, for "Go to symbol in project"
//! (spec 6.3). A file is read again only when it has changed.

use crate::text::{language, outline};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

/// Longer files are data or were made by a machine.
const LONGEST: u64 = 1 << 20;
/// What is kept at most; nobody looks for one name among more.
const MOST: usize = 300_000;

/// Languages whose files define names worth a jump. The headings of texts and
/// the sections of settings would bury them.
const CODE: [&str; 30] = [
    "Astro",
    "C",
    "C#",
    "C++",
    "Dart",
    "Elixir",
    "Go",
    "GraphQL",
    "Groovy",
    "Java",
    "JavaScript",
    "Kotlin",
    "Lua",
    "Objective-C",
    "PHP",
    "Perl",
    "PowerShell",
    "Protocol Buffers",
    "Python",
    "Ruby",
    "Rust",
    "SQL",
    "Scala",
    "Shell script",
    "Svelte",
    "Swift",
    "TSX",
    "TypeScript",
    "Vue",
    "Zig",
];

/// A name in a file. There can be hundreds of thousands, so it is kept small.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: Box<str>,
    pub kind: Arc<str>,
    pub line: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Read {
    stamp: (SystemTime, u64),
    symbols: Arc<[Symbol]>,
}

#[derive(Debug, Default)]
pub struct Index {
    files: HashMap<String, Read>,
    /// The files in their order, each with the place of its first symbol among
    /// all of them.
    order: Vec<(String, usize)>,
}

impl Index {
    /// The index of `names` under `folder`, with what didn't change taken over.
    pub fn refreshed(&self, folder: &Path, names: &[String]) -> Index {
        let threads =
            std::thread::available_parallelism().map_or(2, |count| count.get().div_ceil(2));
        let part = names.len().div_ceil(threads).max(1);
        let parts = std::thread::scope(|scope| {
            let working: Vec<_> = names
                .chunks(part)
                .map(|names| scope.spawn(|| self.read(folder, names)))
                .collect();
            working
                .into_iter()
                .map(|work| work.join().unwrap_or_default())
                .collect::<Vec<_>>()
        });
        let files: HashMap<String, Read> = parts.into_iter().flatten().collect();
        let mut names: Vec<&String> = files.keys().collect();
        names.sort_unstable();
        let mut count = 0;
        let order = names
            .into_iter()
            .map(|name| {
                let start = count;
                count += files[name].symbols.len();
                (name.clone(), start)
            })
            .collect();
        Index { files, order }
    }

    fn read(&self, folder: &Path, names: &[String]) -> Vec<(String, Read)> {
        let mut kinds: HashSet<Arc<str>> = HashSet::new();
        let mut read = Vec::new();
        for name in names {
            let language = language::of(Some(Path::new(name)), "", "");
            if !CODE.contains(&language.name) {
                continue;
            }
            let path = path_of(folder, name);
            let Some(stamp) = stamp_of(&path).filter(|(_, size)| *size <= LONGEST) else {
                continue;
            };
            if let Some(known) = self.files.get(name).filter(|known| known.stamp == stamp) {
                read.push((name.clone(), known.clone()));
                continue;
            }
            // A name in another encoding is still found by its Latin letters.
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let symbols = outline::of(&String::from_utf8_lossy(&bytes), language)
                .into_iter()
                .map(|symbol| {
                    let kind = kinds.get(symbol.kind.as_str()).cloned().unwrap_or_else(|| {
                        let kind: Arc<str> = symbol.kind.into();
                        kinds.insert(kind.clone());
                        kind
                    });
                    Symbol {
                        name: symbol.name.into(),
                        kind,
                        line: symbol.line as u32,
                    }
                })
                .collect();
            read.push((name.clone(), Read { stamp, symbols }));
        }
        read
    }

    /// Every symbol with the name of its file, in the order of the files.
    pub fn all(&self) -> Vec<(&str, &Symbol)> {
        self.order
            .iter()
            .flat_map(|(name, _)| {
                let symbols = self.files[name].symbols.iter();
                symbols.map(move |symbol| (name.as_str(), symbol))
            })
            .take(MOST)
            .collect()
    }

    /// Every place where a name is defined.
    pub fn named(&self, name: &str) -> Vec<(&str, &Symbol)> {
        self.all()
            .into_iter()
            .filter(|(_, symbol)| {
                // A private field is used with its sign and without.
                symbol.name.trim_start_matches('#') == name
            })
            .collect()
    }

    /// The one at a place of `all`.
    pub fn at(&self, place: usize) -> Option<(&str, &Symbol)> {
        let after = self.order.partition_point(|(_, start)| *start <= place);
        let (name, start) = &self.order[after.checked_sub(1)?];
        let symbol = self.files[name].symbols.get(place - start)?;
        Some((name.as_str(), symbol))
    }
}

fn stamp_of(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = path.metadata().ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// A path from a name with forward slashes.
fn path_of(folder: &Path, name: &str) -> PathBuf {
    name.split('/')
        .fold(folder.to_path_buf(), |path, part| path.join(part))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn every_language_of_the_list_is_known() {
        for name in CODE {
            assert!(language::named(name).is_some(), "{name}");
        }
    }

    #[test]
    fn files_are_read_once_until_they_change() {
        let folder = Folder::new("symbols");
        folder.write("src/berth.rs", "pub struct Berth;\n\nfn free() {}\n");
        folder.write("web/app.ts", "export class App {}\n");
        folder.write("README.md", "# Harbor\n");
        folder.write("data.json", "{\"class\": 1}");
        let names: Vec<String> = [
            "README.md",
            "data.json",
            "gone.rs",
            "src/berth.rs",
            "web/app.ts",
        ]
        .map(String::from)
        .to_vec();
        let told = |index: &Index| -> Vec<String> {
            let line = |(file, symbol): (&str, &Symbol)| {
                format!("{} {} {file}:{}", symbol.kind, symbol.name, symbol.line)
            };
            index.all().into_iter().map(line).collect()
        };
        let first = Index::default().refreshed(&folder.0, &names);
        assert_eq!(
            told(&first),
            [
                "struct Berth src/berth.rs:0",
                "fn free src/berth.rs:2",
                "class App web/app.ts:0"
            ]
        );
        folder.write(
            "web/app.ts",
            "export class Window {}\nexport class App {}\n",
        );
        let second = first.refreshed(&folder.0, &names[..5]);
        assert!(Arc::ptr_eq(
            &first.files["src/berth.rs"].symbols,
            &second.files["src/berth.rs"].symbols
        ));
        assert_eq!(
            told(&second)[2..],
            ["class Window web/app.ts:0", "class App web/app.ts:1"]
        );
        // README.md and the data define nothing and take no place.
        let all = second.all();
        for (place, expected) in all.iter().enumerate() {
            assert_eq!(second.at(place).as_ref(), Some(expected));
        }
        assert_eq!(second.at(all.len()), None);
        let nothing = second.refreshed(&folder.0, &[]);
        assert!(nothing.all().is_empty() && nothing.at(0).is_none());
    }
}

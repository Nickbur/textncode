//! A list of names as a tree of folders, for the changes of a repository and
//! the files of a commit. A folder that holds nothing but one other folder
//! shares its row with it.

use super::nesting::{Nested, Nesting};
use std::collections::BTreeMap;

/// What a row opens, by its whole name.
#[derive(Clone, Copy, Debug)]
pub enum Place<'a> {
    Folder(&'a str),
    /// A file that others hide under.
    File(&'a str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    Folder {
        /// The whole name, "src/ui".
        path: String,
        /// What its row says: "src/ui" when `src` holds only `ui`.
        label: String,
        depth: usize,
        open: bool,
    },
    File {
        /// The place in the list the tree was made of.
        index: usize,
        depth: usize,
        /// Whether the files under it show; `None` when there are none.
        open: Option<bool>,
    },
}

#[derive(Default)]
struct Folder {
    folders: BTreeMap<String, Folder>,
    files: Vec<usize>,
}

/// The names, what hides under what, and what is open.
struct Source<'a, F> {
    names: &'a [&'a str],
    nested: Nested,
    is_open: F,
}

impl<F: Fn(Place) -> bool> Source<'_, F> {
    /// The row of a file and of those under it. One that hides has none here.
    fn add_file(&self, index: usize, depth: usize, rows: &mut Vec<Node>) {
        if self.nested.parent(index).is_some() {
            return;
        }
        let children = self.nested.children(index);
        let open = (!children.is_empty()).then(|| (self.is_open)(Place::File(self.names[index])));
        rows.push(Node::File { index, depth, open });
        if open == Some(true) {
            rows.extend(children.iter().map(|child| Node::File {
                index: *child,
                depth: depth + 1,
                open: None,
            }));
        }
    }

    fn add_folder(&self, folder: &Folder, above: &str, depth: usize, rows: &mut Vec<Node>) {
        for (name, inner) in &folder.folders {
            let mut label = name.clone();
            let mut inner = inner;
            while inner.files.is_empty() && inner.folders.len() == 1 {
                let (name, only) = inner.folders.first_key_value().expect("there is one");
                label = format!("{label}/{name}");
                inner = only;
            }
            let path = format!("{above}{label}");
            let open = (self.is_open)(Place::Folder(&path));
            rows.push(Node::Folder {
                path: path.clone(),
                label,
                depth,
                open,
            });
            if open {
                self.add_folder(inner, &format!("{path}/"), depth + 1, rows);
            }
        }
        for index in &folder.files {
            self.add_file(*index, depth, rows);
        }
    }
}

/// The rows of the tree, folders first. `is_open` tells which folders and files
/// show what they hold.
pub fn tree(names: &[&str], nesting: &Nesting, is_open: impl Fn(Place) -> bool) -> Vec<Node> {
    let mut root = Folder::default();
    for (index, name) in names.iter().enumerate() {
        let mut parts: Vec<&str> = name.split('/').collect();
        parts.pop();
        let folder = parts.into_iter().fold(&mut root, |folder, part| {
            folder.folders.entry(part.to_string()).or_default()
        });
        folder.files.push(index);
    }
    let source = Source {
        names,
        nested: nesting.nested(names),
        is_open,
    };
    let mut rows = Vec::new();
    source.add_folder(&root, "", 0, &mut rows);
    rows
}

/// The rows without folders, in the order of the names.
pub fn list(names: &[&str], nesting: &Nesting, is_open: impl Fn(Place) -> bool) -> Vec<Node> {
    let source = Source {
        names,
        nested: nesting.nested(names),
        is_open,
    };
    let mut rows = Vec::new();
    for index in 0..names.len() {
        source.add_file(index, 0, &mut rows);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: [&str; 5] = [
        "a.txt",
        "src/ui/tabs.rs",
        "src/ui/mod.rs",
        "docs/b.md",
        "docs/c/d.md",
    ];

    fn written(names: &[&str], nodes: Vec<Node>) -> Vec<String> {
        let row = |node| match node {
            Node::Folder { label, depth, .. } => format!("{}{label}/", "  ".repeat(depth)),
            Node::File { index, depth, open } => {
                let arrow = open.map_or("", |open| if open { " v" } else { " >" });
                format!("{}{}{arrow}", "  ".repeat(depth), names[index])
            }
        };
        nodes.into_iter().map(row).collect()
    }

    fn told(is_open: impl Fn(&str) -> bool) -> Vec<String> {
        let is_open = |place: Place| matches!(place, Place::Folder(path) if is_open(path));
        written(&NAMES, tree(&NAMES, &Nesting::default(), is_open))
    }

    #[test]
    fn folders_stand_first_and_lonely_ones_share_a_row() {
        assert_eq!(
            told(|_| true),
            [
                "docs/",
                "  c/",
                "    docs/c/d.md",
                "  docs/b.md",
                "src/ui/",
                "  src/ui/tabs.rs",
                "  src/ui/mod.rs",
                "a.txt"
            ]
        );
    }

    #[test]
    fn a_closed_folder_hides_what_it_holds() {
        assert_eq!(
            told(|path| path != "src/ui" && path != "docs/c"),
            ["docs/", "  c/", "  docs/b.md", "src/ui/", "a.txt"]
        );
        assert!(tree(&[], &Nesting::default(), |_| true).is_empty());
    }

    #[test]
    fn tests_wait_under_their_file() {
        let names = ["b.ts", "src/a.test.ts", "src/a.ts", "src/b.test.ts"];
        let nesting = Nesting::new("", true);
        let is_folder = |place: Place| matches!(place, Place::Folder(_));
        assert_eq!(
            written(&names, tree(&names, &nesting, is_folder)),
            ["src/", "  src/a.ts >", "  src/b.test.ts", "b.ts"]
        );
        assert_eq!(
            written(&names, tree(&names, &nesting, |_| true)),
            [
                "src/",
                "  src/a.ts v",
                "    src/a.test.ts",
                "  src/b.test.ts",
                "b.ts"
            ]
        );
        assert_eq!(
            written(&names, list(&names, &nesting, is_folder)),
            ["b.ts", "src/a.ts >", "src/b.test.ts"]
        );
        assert_eq!(
            written(
                &names,
                list(&names, &nesting, |place| {
                    matches!(place, Place::File("src/a.ts"))
                })
            ),
            ["b.ts", "src/a.ts v", "  src/a.test.ts", "src/b.test.ts"]
        );
    }
}

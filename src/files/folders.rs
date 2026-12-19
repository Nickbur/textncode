//! A list of names as a tree of folders, for the changes of a repository and
//! the files of a commit. A folder that holds nothing but one other folder
//! shares its row with it.

use std::collections::BTreeMap;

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
    },
}

#[derive(Default)]
struct Folder {
    folders: BTreeMap<String, Folder>,
    files: Vec<usize>,
}

/// The rows of the tree, folders first. `is_open` tells which folders show
/// what they hold.
pub fn tree(names: &[&str], is_open: impl Fn(&str) -> bool) -> Vec<Node> {
    let mut root = Folder::default();
    for (index, name) in names.iter().enumerate() {
        let mut parts: Vec<&str> = name.split('/').collect();
        parts.pop();
        let folder = parts.into_iter().fold(&mut root, |folder, part| {
            folder.folders.entry(part.to_string()).or_default()
        });
        folder.files.push(index);
    }
    let mut rows = Vec::new();
    add(&root, "", 0, &is_open, &mut rows);
    rows
}

fn add(
    folder: &Folder,
    above: &str,
    depth: usize,
    is_open: &impl Fn(&str) -> bool,
    rows: &mut Vec<Node>,
) {
    for (name, inner) in &folder.folders {
        let mut label = name.clone();
        let mut inner = inner;
        while inner.files.is_empty() && inner.folders.len() == 1 {
            let (name, only) = inner.folders.first_key_value().expect("there is one");
            label = format!("{label}/{name}");
            inner = only;
        }
        let path = format!("{above}{label}");
        let open = is_open(&path);
        rows.push(Node::Folder {
            path: path.clone(),
            label,
            depth,
            open,
        });
        if open {
            add(inner, &format!("{path}/"), depth + 1, is_open, rows);
        }
    }
    let files = folder.files.iter();
    rows.extend(files.map(|index| Node::File {
        index: *index,
        depth,
    }));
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

    fn told(is_open: impl Fn(&str) -> bool) -> Vec<String> {
        tree(&NAMES, is_open)
            .into_iter()
            .map(|node| match node {
                Node::Folder { label, depth, .. } => format!("{}{label}/", "  ".repeat(depth)),
                Node::File { index, depth } => format!("{}{}", "  ".repeat(depth), NAMES[index]),
            })
            .collect()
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
        assert!(tree(&[], |_| true).is_empty());
    }
}

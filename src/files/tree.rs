//! The project tree (spec 7.2): folders are read when they are opened, and the
//! rows on the screen are made from what was read.

use super::nesting::{Nested, Nesting};
use super::{name_of, relative};
use crate::settings::TreeOrder;
use ignore::WalkBuilder;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub folder: bool,
    /// git leaves it out; shown only when asked for.
    pub ignored: bool,
    /// Where it leads, when it is only a link.
    pub link: Option<PathBuf>,
}

/// A row of the tree as it is drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub path: PathBuf,
    pub name: String,
    pub depth: usize,
    pub folder: bool,
    /// Something hangs under it: a folder, or a file that others hide under.
    pub opens: bool,
    pub open: bool,
    pub ignored: bool,
    pub link: Option<PathBuf>,
    /// The files out of sight under this one.
    pub hidden: Vec<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct Tree {
    pub root: PathBuf,
    pub show_ignored: bool,
    pub nesting: Nesting,
    pub order: TreeOrder,
    read: HashMap<PathBuf, Vec<Entry>>,
    open: HashSet<PathBuf>,
}

impl Tree {
    pub fn new(root: PathBuf, show_ignored: bool, nesting: Nesting, order: TreeOrder) -> Tree {
        let mut tree = Tree {
            read: HashMap::new(),
            open: HashSet::new(),
            show_ignored,
            nesting,
            order,
            root,
        };
        tree.read(&tree.root.clone());
        tree
    }

    fn read(&mut self, folder: &Path) {
        let entries = entries(&self.root, folder, self.show_ignored, self.order);
        self.read.insert(folder.to_path_buf(), entries);
    }

    /// Look at every open folder again.
    pub fn refresh(&mut self) {
        self.open.retain(|path| path.exists());
        self.read.clear();
        self.read(&self.root.clone());
        for path in self.open.clone() {
            if path.is_dir() {
                self.read(&path);
            }
        }
    }

    pub fn toggle(&mut self, folder: &Path) {
        if !self.open.remove(folder) {
            self.open(folder);
        }
    }

    fn open(&mut self, path: &Path) {
        self.open.insert(path.to_path_buf());
        if path.is_dir() {
            self.read(path);
        }
    }

    /// Open a folder with all above it.
    pub fn show_inside(&mut self, folder: &Path) {
        self.reveal(folder);
        if folder != self.root && !self.open.contains(folder) {
            self.open(folder);
        }
    }

    /// What was open in an earlier run is open again, and nothing else: a
    /// closed folder stays closed over the open ones in it.
    pub fn reopen(&mut self, paths: Vec<PathBuf>) {
        self.open.extend(paths);
        self.refresh();
    }

    /// Open the folders above `path`, so its row is shown.
    pub fn reveal(&mut self, path: &Path) {
        let Ok(inside) = path.strip_prefix(&self.root) else {
            return;
        };
        let mut folder = self.root.clone();
        for part in inside.parent().into_iter().flat_map(Path::components) {
            folder.push(part);
            if !self.open.contains(&folder) {
                self.open(&folder.clone());
            }
        }
        // It may hide under another file.
        if let Some(parent) = self.parent_file(&folder, path) {
            self.open(&parent);
        }
    }

    fn parent_file(&self, folder: &Path, path: &Path) -> Option<PathBuf> {
        let entries = self.read.get(folder)?;
        let index = entries.iter().position(|entry| entry.path == path)?;
        let parent = self.nested(entries).parent(index)?;
        Some(entries[parent].path.clone())
    }

    /// Which entries hide under which. Folders stay out of it.
    fn nested(&self, entries: &[Entry]) -> Nested {
        let names: Vec<String> = entries
            .iter()
            .map(|entry| {
                if entry.folder {
                    String::new()
                } else {
                    name_of(&entry.path)
                }
            })
            .collect();
        self.nesting.nested(&names)
    }

    pub fn collapse(&mut self) {
        self.open.clear();
    }

    pub fn opened(&self) -> impl Iterator<Item = &PathBuf> {
        self.open.iter()
    }

    pub fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        self.add_rows(&self.root, 0, &mut rows);
        rows
    }

    fn add_rows(&self, folder: &Path, depth: usize, rows: &mut Vec<Row>) {
        let Some(entries) = self.read.get(folder) else {
            return;
        };
        let nested = self.nested(entries);
        let row = |entry: &Entry, depth: usize, opens: bool, open: bool| Row {
            path: entry.path.clone(),
            name: name_of(&entry.path),
            depth,
            folder: entry.folder,
            opens,
            open,
            ignored: entry.ignored,
            link: entry.link.clone(),
            hidden: Vec::new(),
        };
        for (index, entry) in entries.iter().enumerate() {
            if nested.parent(index).is_some() {
                continue;
            }
            let children = nested.children(index).iter().map(|child| &entries[*child]);
            let opens = entry.folder || children.len() > 0;
            let open = opens && self.open.contains(&entry.path);
            let mut own = row(entry, depth, opens, open);
            if open {
                rows.push(own);
                rows.extend(children.map(|child| row(child, depth + 1, false, false)));
            } else {
                own.hidden = children.map(|child| child.path.clone()).collect();
                rows.push(own);
            }
            if open && entry.folder {
                self.add_rows(&entry.path, depth + 1, rows);
            }
        }
    }
}

/// What a folder of the project in `root` holds, folders first. `.git` is
/// never shown. What is ignored follows [`walker`].
pub fn entries(root: &Path, folder: &Path, show_ignored: bool, order: TreeOrder) -> Vec<Entry> {
    let is_in_repository = in_repository(root);
    let kept: HashSet<PathBuf> = WalkBuilder::new(folder)
        // A project that is not under git yet has its `.gitignore` already.
        .require_git(false)
        .parents(is_in_repository)
        .max_depth(Some(1))
        .hidden(false)
        .build()
        .flatten()
        .map(ignore::DirEntry::into_path)
        .collect();
    // Outside a repository those of the project above this folder still count.
    let above = if is_in_repository {
        Vec::new()
    } else {
        ignores_between(root, folder)
    };
    let mut entries: Vec<Entry> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| Entry {
            folder: entry.path().is_dir(),
            ignored: !kept.contains(&entry.path())
                || is_ignored_above(&above, &entry.path(), entry.path().is_dir()),
            link: entry
                .file_type()
                .is_ok_and(|kind| kind.is_symlink())
                .then(|| std::fs::read_link(entry.path()).unwrap_or_default()),
            path: entry.path(),
        })
        .filter(|entry| name_of(&entry.path) != ".git" && (show_ignored || !entry.ignored))
        .collect();
    entries.sort_by_cached_key(|entry| {
        let ending = entry
            .path
            .extension()
            .filter(|_| order == TreeOrder::Type && !entry.folder);
        let modified = (order == TreeOrder::Modified)
            .then(|| entry.path.metadata().and_then(|meta| meta.modified()).ok())
            .flatten();
        (
            !entry.folder,
            std::cmp::Reverse(modified),
            ending.map(|ending| ending.to_string_lossy().to_lowercase()),
            name_of(&entry.path).to_lowercase(),
        )
    });
    entries
}

/// The `.gitignore` files from the folder above `folder` up to `root`, the
/// nearest first.
fn ignores_between(root: &Path, folder: &Path) -> Vec<Gitignore> {
    folder
        .ancestors()
        .skip(1)
        .take_while(|above| above.starts_with(root))
        .filter_map(|above| {
            let file = above.join(".gitignore");
            let mut rules = GitignoreBuilder::new(above);
            (file.is_file() && rules.add(&file).is_none())
                .then(|| rules.build().ok())
                .flatten()
        })
        .collect()
}

/// The nearest file that speaks of a path decides.
fn is_ignored_above(ignores: &[Gitignore], path: &Path, is_dir: bool) -> bool {
    ignores
        .iter()
        .map(|rules| rules.matched_path_or_any_parents(path, is_dir))
        .find(|found| !found.is_none())
        .is_some_and(|found| found.is_ignore())
}

fn in_repository(root: &Path) -> bool {
    root.ancestors().any(|folder| folder.join(".git").exists())
}

/// Everything in a project but what `.gitignore` leaves out. That of a folder
/// above counts only inside a repository: many people have one in their home
/// folder that is about something else.
pub fn walker(root: &Path) -> WalkBuilder {
    let is_in_repository = in_repository(root);
    let mut walker = WalkBuilder::new(root);
    walker
        .require_git(false)
        .parents(is_in_repository)
        .hidden(false)
        .filter_entry(|entry| entry.file_name() != ".git");
    walker
}

/// Every file of a project, relative to it, for the file finder (spec 6.3).
pub fn files(root: &Path, cap: usize) -> Vec<String> {
    let mut files: Vec<String> = walker(root)
        .build()
        .flatten()
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .take(cap)
        .map(|entry| relative(root, entry.path()))
        .collect();
    files.sort_unstable();
    files
}

#[derive(Debug, PartialEq, Eq)]
pub enum NameError {
    Empty,
    Taken,
    /// The system doesn't allow this character in a name.
    Character(char),
}

/// Whether `name` can be given to something new in `folder`. A slash makes
/// folders on the way, as in VS Code.
pub fn check_name(folder: &Path, name: &str, keeps: Option<&Path>) -> Result<PathBuf, NameError> {
    let name = name.trim().trim_matches(['/', '\\']);
    if name.is_empty() || name.split(['/', '\\']).any(|part| part.trim().is_empty()) {
        return Err(NameError::Empty);
    }
    if let Some(wrong) = name.chars().find(|c| r#"<>:"|?*"#.contains(*c)) {
        return Err(NameError::Character(wrong));
    }
    let path = name
        .split(['/', '\\'])
        .fold(folder.to_path_buf(), |path, part| path.join(part));
    // Only the case of a name changes on a volume that takes both for one. A
    // volume that tells them apart may hold another file under the new name.
    let same = keeps.is_some_and(|old| {
        old.to_string_lossy().to_lowercase() == path.to_string_lossy().to_lowercase()
            && same_file::is_same_file(old, &path).unwrap_or(false)
    });
    // A link whose target is gone is taken as well.
    if path.symlink_metadata().is_ok() && !same {
        return Err(NameError::Taken);
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    fn project(name: &str) -> Folder {
        let folder = Folder::repository(name);
        for file in [
            "src/main.rs",
            "src/git/graph.rs",
            "README.md",
            "target/big.bin",
            ".gitignore",
            "app.log",
        ] {
            folder.write(file, "");
        }
        folder.write(".gitignore", "/target\n*.log\n");
        folder
    }

    fn tree(folder: &Folder) -> Tree {
        Tree::new(folder.0.clone(), false, Nesting::default(), TreeOrder::Name)
    }

    fn shown(tree: &Tree) -> Vec<String> {
        tree.rows()
            .into_iter()
            .map(|row| format!("{}{}", "  ".repeat(row.depth), row.name))
            .collect()
    }

    #[test]
    fn folders_stand_first_and_open_one_by_one() {
        let folder = project("tree");
        let mut tree = tree(&folder);
        assert_eq!(shown(&tree), ["src", ".gitignore", "README.md"]);
        tree.toggle(&folder.0.join("src"));
        assert_eq!(
            shown(&tree),
            ["src", "  git", "  main.rs", ".gitignore", "README.md"]
        );
        tree.toggle(&folder.0.join("src"));
        assert_eq!(tree.rows().len(), 3);
    }

    #[test]
    fn the_order_can_be_chosen() {
        let folder = Folder::new("tree-order");
        for file in ["b.rs", "a.txt", "c.rs", "Makefile", "src/x"] {
            folder.write(file, "");
        }
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        for file in ["b.rs", "Makefile", "c.rs"] {
            let file = std::fs::File::options()
                .write(true)
                .open(folder.0.join(file));
            file.unwrap().set_modified(old).unwrap();
        }
        let names = |order: TreeOrder| -> Vec<String> {
            entries(&folder.0, &folder.0, true, order)
                .iter()
                .map(|entry| name_of(&entry.path))
                .collect()
        };
        assert_eq!(
            names(TreeOrder::Name),
            ["src", "a.txt", "b.rs", "c.rs", "Makefile"]
        );
        assert_eq!(
            names(TreeOrder::Type),
            ["src", "Makefile", "b.rs", "c.rs", "a.txt"]
        );
        assert_eq!(
            names(TreeOrder::Modified),
            ["src", "a.txt", "b.rs", "c.rs", "Makefile"]
        );
    }

    #[test]
    fn a_link_knows_where_it_leads() {
        let folder = Folder::new("tree-link");
        folder.write("docs/a.md", "");
        let target = folder.0.join("docs");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, folder.0.join("link")).unwrap();
        // A junction needs no rights of an administrator.
        #[cfg(windows)]
        {
            let made = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J", "link", "docs"])
                .current_dir(&folder.0)
                .output()
                .unwrap();
            assert!(made.status.success());
        }
        let found = entries(&folder.0, &folder.0, true, TreeOrder::Name);
        let link = found
            .iter()
            .find(|entry| name_of(&entry.path) == "link")
            .unwrap();
        assert!(link.folder);
        assert_eq!(link.link.as_deref().map(name_of), Some("docs".into()));
        assert_eq!(target.file_name(), link.link.as_ref().unwrap().file_name());
        assert!(found.iter().any(|entry| entry.link.is_none()));
    }

    #[test]
    fn a_gitignore_above_the_project_counts_only_in_a_repository() {
        let above = Folder::new("tree-above");
        above.write(".gitignore", "*\n");
        above.write("project/.gitignore", "*.log\n");
        above.write("project/src/main.rs", "");
        above.write("project/src/build.log", "");
        let root = above.0.join("project");
        let ignored = |folder: &Path| -> Vec<String> {
            let found = entries(&root, folder, true, TreeOrder::Name);
            let found = found.into_iter().filter(|entry| entry.ignored);
            found.map(|entry| name_of(&entry.path)).collect()
        };
        assert!(ignored(&root).is_empty(), "{:?}", ignored(&root));
        assert_eq!(ignored(&root.join("src")), ["build.log"]);
        crate::testing::make_repository(&above.0);
        assert_eq!(ignored(&root).len(), 2, "git leaves everything out here");
    }

    #[test]
    fn ignored_files_come_with_a_switch() {
        let folder = project("tree-ignored");
        let tree = Tree::new(folder.0.clone(), true, Nesting::default(), TreeOrder::Name);
        let ignored: Vec<String> = tree
            .rows()
            .into_iter()
            .filter(|row| row.ignored)
            .map(|row| row.name)
            .collect();
        assert_eq!(ignored, ["target", "app.log"]);
        assert!(!shown(&tree).contains(&".git".to_string()));
    }

    #[test]
    fn a_file_is_revealed_and_a_deleted_folder_forgotten() {
        let folder = project("tree-reveal");
        let mut tree = tree(&folder);
        tree.reveal(&folder.0.join("src/git/graph.rs"));
        assert!(shown(&tree).contains(&"    graph.rs".to_string()));
        assert_eq!(tree.opened().count(), 2);
        tree.reveal(Path::new("elsewhere"));
        std::fs::remove_dir_all(folder.0.join("src/git")).unwrap();
        tree.refresh();
        assert_eq!(tree.opened().count(), 1);
        tree.collapse();
        assert_eq!(tree.rows().len(), 3);
    }

    #[test]
    fn a_folder_without_git_leaves_out_what_its_list_says() {
        let folder = Folder::new("tree-no-git");
        folder.write("app/.gitignore", "/target\n");
        folder.write("app/target/big.bin", "");
        folder.write("app/main.rs", "");
        assert_eq!(files(&folder.0, 100), ["app/.gitignore", "app/main.rs"]);
        let inside = entries(&folder.0, &folder.0.join("app"), true, TreeOrder::Name);
        let ignored: Vec<_> = inside.iter().filter(|entry| entry.ignored).collect();
        assert_eq!((ignored.len(), ignored[0].folder), (1, true));
        // The list above says nothing about a project of its own.
        folder.write(".gitignore", "*\n");
        assert_eq!(files(&folder.0.join("app"), 100), [".gitignore", "main.rs"]);
    }

    #[test]
    fn related_files_hang_under_their_parent() {
        let folder = Folder::new("tree-nesting");
        for file in ["package.json", "package-lock.json", "a.txt", "package/x"] {
            folder.write(file, "");
        }
        let rules = Nesting::new("package.json: package-lock.json, package", false);
        let mut tree = Tree::new(folder.0.clone(), false, rules, TreeOrder::Name);
        assert_eq!(shown(&tree), ["package", "a.txt", "package.json"]);
        let parent = tree.rows().pop().unwrap();
        assert!(parent.opens && !parent.folder && !parent.open);
        assert_eq!(parent.hidden, [folder.0.join("package-lock.json")]);
        tree.toggle(&parent.path);
        assert!(tree.rows().iter().all(|row| row.hidden.is_empty()));
        assert_eq!(
            shown(&tree),
            ["package", "a.txt", "package.json", "  package-lock.json"]
        );
        tree.refresh();
        assert_eq!(tree.rows().len(), 4);
        tree.collapse();
        tree.reveal(&folder.0.join("package-lock.json"));
        assert_eq!(tree.rows().len(), 4);
    }

    #[test]
    fn a_test_hangs_under_its_file_however_the_tree_is_sorted() {
        let folder = Folder::new("tree-tests");
        for file in ["app.test.ts", "app.ts", "app.sync.test.ts", "app_test/x"] {
            folder.write(file, "");
        }
        for order in TreeOrder::ALL {
            let rules = Nesting::new("", true);
            let mut tree = Tree::new(folder.0.clone(), false, rules, order);
            assert_eq!(shown(&tree), ["app_test", "app.ts"]);
            tree.reveal(&folder.0.join("app.test.ts"));
            let mut names = shown(&tree);
            names[2..].sort();
            assert_eq!(
                names,
                ["app_test", "app.ts", "  app.sync.test.ts", "  app.test.ts"]
            );
        }
    }

    #[test]
    fn the_finder_lists_what_git_would() {
        let folder = project("finder");
        assert_eq!(
            files(&folder.0, 100),
            [".gitignore", "README.md", "src/git/graph.rs", "src/main.rs"]
        );
        assert_eq!(files(&folder.0, 2).len(), 2);
    }

    #[test]
    fn a_new_name_has_to_be_free_and_allowed() {
        let folder = project("names");
        let check = |name: &str| check_name(&folder.0, name, None);
        assert_eq!(check("  "), Err(NameError::Empty));
        assert_eq!(check("a//b"), Err(NameError::Empty));
        assert_eq!(check("a?b"), Err(NameError::Character('?')));
        assert_eq!(check("README.md"), Err(NameError::Taken));
        assert_eq!(
            check("docs/guide.md"),
            Ok(folder.0.join("docs").join("guide.md"))
        );
        let old = folder.0.join("README.md");
        assert!(check_name(&folder.0, "readme.md", Some(&old)).is_ok());
        // Where the volume tells the case apart, the other file stays.
        let (small, large) = (folder.write("x.txt", "x"), folder.0.join("X.txt"));
        std::fs::write(&large, "X").unwrap();
        let renamed = check_name(&folder.0, "X.txt", Some(&small));
        if folder.read("x.txt") == "x" {
            assert_eq!(renamed, Err(NameError::Taken));
        } else {
            assert_eq!(renamed, Ok(large));
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("gone.txt", folder.0.join("link.txt")).unwrap();
            assert_eq!(check("link.txt"), Err(NameError::Taken));
        }
    }
}

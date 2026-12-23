//! Copying files and folders, and moving them where a rename can't go: to
//! another drive (spec 7.3). Nothing is ever written over.

use super::{disk, name_of, removal};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// What became of the files that were carried to a folder.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Carried {
    /// Each with the place it has now.
    pub made: Vec<(PathBuf, PathBuf)>,
    /// A move found the name taken, so these stay where they are.
    pub taken: Vec<PathBuf>,
    /// What didn't come over, with the reason.
    pub refused: Vec<(PathBuf, String)>,
    pub stopped: bool,
}

/// How a file or a folder came over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Made,
    Failed,
    Stopped,
}

/// The files of the work done so far and of all of it, for `go_on`.
struct Progress<'a> {
    done: u64,
    total: u64,
    go_on: &'a mut dyn FnMut(u64, u64) -> bool,
    refused: Vec<(PathBuf, String)>,
}

/// A name in `folder` that nothing has yet: "store copy.rs", then "store copy
/// 2.rs".
pub fn free_name(folder: &Path, name: &str, is_folder: bool) -> PathBuf {
    let is_taken = |name: &str| fs::symlink_metadata(folder.join(name)).is_ok();
    if !is_taken(name) {
        return folder.join(name);
    }
    let (stem, ending) = match name.rfind('.') {
        Some(dot) if dot > 0 && !is_folder => name.split_at(dot),
        _ => (name, ""),
    };
    // A copy of a copy counts on instead of growing: "store copy 2.rs".
    let stem = without_copy(stem);
    let names = (1..).map(|number| match number {
        1 => format!("{stem} copy{ending}"),
        number => format!("{stem} copy {number}{ending}"),
    });
    let free = names.into_iter().find(|name| !is_taken(name));
    folder.join(free.expect("one number is free"))
}

/// "store" of "store copy" and of "store copy 2".
fn without_copy(stem: &str) -> &str {
    let bare = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    let bare = if bare.len() < stem.len() {
        bare.strip_suffix(' ').unwrap_or(stem)
    } else {
        stem
    };
    bare.strip_suffix(" copy")
        .filter(|rest| !rest.is_empty())
        .unwrap_or(stem)
}

/// Copy each of `paths` into `folder`, or beside itself without one, or move
/// it with `moving`. `go_on` hears how many files of all are done and says
/// whether to go on.
pub fn carry(
    paths: &[PathBuf],
    folder: Option<&Path>,
    moving: bool,
    go_on: &mut dyn FnMut(u64, u64) -> bool,
) -> Carried {
    // The top of a drive has no folder to be copied beside, and counting its
    // files would read the whole drive.
    let paths: Vec<(&PathBuf, &Path)> = paths
        .iter()
        .filter_map(|path| Some((path, folder.or(path.parent())?)))
        .collect();
    let mut progress = Progress {
        done: 0,
        total: paths.iter().map(|(path, _)| count(path)).sum(),
        go_on,
        refused: Vec::new(),
    };
    let mut carried = Carried::default();
    for (path, folder) in paths {
        // It would copy what it has just made, without an end.
        if folder.starts_with(path) {
            let why = "it can't go into itself".to_string();
            progress.refused.push((path.clone(), why));
            continue;
        }
        let name = name_of(path);
        let to = if moving {
            folder.join(&name)
        } else {
            free_name(folder, &name, path.is_dir())
        };
        if moving && fs::symlink_metadata(&to).is_ok() {
            carried.taken.push(path.clone());
            continue;
        }
        let refused_before = progress.refused.len();
        match progress.copy(path, &to) {
            Step::Failed => {}
            Step::Stopped => {
                // Half of a folder is worth nothing, and a file that wasn't
                // begun is not there.
                if path.is_dir() {
                    let _ = removal::for_good(&to);
                }
                carried.stopped = true;
                break;
            }
            // What moves comes over whole, or stays where it was.
            Step::Made if moving && progress.refused.len() > refused_before => {
                let _ = removal::for_good(&to);
            }
            Step::Made => {
                if moving && let Err(e) = removal::for_good(path) {
                    progress.refused.push((path.clone(), disk::reason(&e)));
                }
                carried.made.push((path.clone(), to));
            }
        }
    }
    carried.refused = progress.refused;
    carried
}

/// Copy each file or folder onto its place, which may be on another drive. What
/// is there already goes to the bin first (spec 18.3); what the bin doesn't
/// take stays, and the copy with it.
pub fn copy_over(pairs: &[(PathBuf, PathBuf)], go_on: &mut dyn FnMut(u64, u64) -> bool) -> Carried {
    let mut progress = Progress {
        done: 0,
        total: pairs.iter().map(|(from, _)| count(from)).sum(),
        go_on,
        refused: Vec::new(),
    };
    let mut carried = Carried::default();
    for (from, to) in pairs {
        if fs::symlink_metadata(to).is_ok()
            && let Err(why) = removal::to_bin(to)
        {
            progress.refused.push((to.clone(), why.said("trash")));
            continue;
        }
        if let Some(folder) = to.parent()
            && let Err(e) = fs::create_dir_all(folder)
        {
            progress.refused.push((to.clone(), disk::reason(&e)));
            continue;
        }
        match progress.copy(from, to) {
            Step::Failed => {}
            Step::Stopped => {
                if from.is_dir() {
                    let _ = removal::for_good(to);
                }
                carried.stopped = true;
                break;
            }
            Step::Made => carried.made.push((from.clone(), to.clone())),
        }
    }
    carried.refused = progress.refused;
    carried
}

/// The files in a folder and all below it; a link is one.
fn count(path: &Path) -> u64 {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| count(&entry.path()))
            .sum(),
        _ => 1,
    }
}

impl Progress<'_> {
    fn refuse(&mut self, path: &Path, e: &io::Error) -> Step {
        self.refused.push((path.to_path_buf(), disk::reason(e)));
        Step::Failed
    }

    fn copy(&mut self, from: &Path, to: &Path) -> Step {
        let kind = match fs::symlink_metadata(from) {
            Ok(meta) => meta.file_type(),
            Err(e) => return self.refuse(from, &e),
        };
        if kind.is_dir() {
            if let Err(e) = fs::create_dir(to) {
                return self.refuse(from, &e);
            }
            let entries = match fs::read_dir(from) {
                Ok(entries) => entries,
                Err(e) => {
                    self.refuse(from, &e);
                    return Step::Made;
                }
            };
            for entry in entries {
                // A name the folder couldn't give is refused, so that a move
                // keeps its source.
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(e) => {
                        self.refuse(from, &e);
                        continue;
                    }
                };
                if self.copy(&entry.path(), &to.join(entry.file_name())) == Step::Stopped {
                    return Step::Stopped;
                }
            }
            return Step::Made;
        }
        // Asked before anything of the file is made, so that a stop leaves
        // nothing of it behind.
        if !(self.go_on)(self.done, self.total) {
            return Step::Stopped;
        }
        self.done += 1;
        let copied = if kind.is_symlink() {
            copy_link(from, to)
        } else {
            copy_file(from, to)
        };
        match copied {
            Ok(()) => Step::Made,
            Err(e) => self.refuse(from, &e),
        }
    }
}

/// The name is taken first, so that a file that came meanwhile stays.
fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)?;
    fs::copy(from, to).map(drop).inspect_err(|_| {
        let _ = fs::remove_file(to);
    })
}

/// A link stays a link and doesn't bring along what it leads to. Windows makes
/// one only with the rights of an administrator or in developer mode.
fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
    let target = fs::read_link(from)?;
    #[cfg(windows)]
    {
        if fs::metadata(from).is_ok_and(|meta| meta.is_dir()) {
            std::os::windows::fs::symlink_dir(target, to)
        } else {
            std::os::windows::fs::symlink_file(target, to)
        }
    }
    #[cfg(not(windows))]
    std::os::unix::fs::symlink(target, to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = walkdir(folder)
            .into_iter()
            .map(|path| super::super::relative(folder, &path))
            .collect();
        names.sort();
        names
    }

    fn walkdir(folder: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for entry in fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                found.extend(walkdir(&path));
            } else {
                found.push(path);
            }
        }
        found
    }

    fn always(_: u64, _: u64) -> bool {
        true
    }

    #[test]
    fn a_taken_name_gets_a_copy_with_a_number() {
        let folder = Folder::new("free-name");
        for file in [
            "store.rs",
            "store copy.rs",
            ".env",
            "v2",
            "docs.d/a.md",
            "a 2.txt",
        ] {
            folder.write(file, "");
        }
        let root = &folder.0;
        let free = |name: &str, is_folder: bool| name_of(&free_name(root, name, is_folder));
        assert_eq!(free("tide.rs", false), "tide.rs");
        assert_eq!(free("store.rs", false), "store copy 2.rs");
        assert_eq!(free("store copy.rs", false), "store copy 2.rs");
        assert_eq!(free(".env", false), ".env copy");
        assert_eq!(free("v2", false), "v2 copy");
        assert_eq!(free("docs.d", true), "docs.d copy");
        assert_eq!(free("a 2.txt", false), "a 2 copy.txt");
        assert_eq!(without_copy("copy"), "copy");
        assert_eq!(without_copy(" copy"), " copy");
    }

    #[test]
    fn a_folder_is_copied_whole_and_its_copy_beside_it() {
        let folder = Folder::new("carry-copy");
        folder.write("docs/map.md", "map");
        folder.write("docs/old/tides.md", "tides");
        folder.write("a.rs", "a");
        std::fs::create_dir_all(folder.0.join("docs/empty")).unwrap();
        let root = &folder.0;
        let mut heard = Vec::new();
        let paths = [root.join("docs"), root.join("a.rs")];
        let carried = carry(&paths, Some(root), false, &mut |done, of| {
            heard.push((done, of));
            true
        });
        assert_eq!(
            heard,
            [(0, 3), (1, 3), (2, 3)],
            "an empty folder has no files"
        );
        assert_eq!(
            carried.made,
            [
                (root.join("docs"), root.join("docs copy")),
                (root.join("a.rs"), root.join("a copy.rs"))
            ]
        );
        assert!(carried.refused.is_empty() && !carried.stopped);
        assert_eq!(
            names(root),
            [
                "a copy.rs",
                "a.rs",
                "docs copy/map.md",
                "docs copy/old/tides.md",
                "docs/map.md",
                "docs/old/tides.md"
            ]
        );
        assert!(root.join("docs copy/empty").is_dir());
        assert_eq!(fs::read_to_string(root.join("a copy.rs")).unwrap(), "a");
    }

    #[test]
    fn a_copy_over_puts_the_old_one_in_the_bin_first() {
        let folder = Folder::new("copy-over");
        folder.write("left/a.rs", "new");
        folder.write("left/docs/map.md", "map");
        folder.write("right/a.rs", "old");
        let root = &folder.0;
        let pairs = [
            (root.join("left/a.rs"), root.join("right/a.rs")),
            (root.join("left/docs"), root.join("right/deep/docs")),
            (root.join("left/gone.rs"), root.join("right/gone.rs")),
        ];
        let carried = copy_over(&pairs, &mut always);
        assert_eq!(carried.made.len(), 2);
        assert_eq!(carried.refused.len(), 1, "gone.rs was never there");
        assert_eq!(fs::read_to_string(root.join("right/a.rs")).unwrap(), "new");
        assert!(root.join("right/deep/docs/map.md").exists());
        let stopped = copy_over(&pairs[1..2], &mut |_, _| false);
        assert!(stopped.stopped && !root.join("right/deep/docs").exists());
        // A file where its folder should go is in the way.
        folder.write("right/blocked", "x");
        let blocked = [(root.join("left/a.rs"), root.join("right/blocked/a.rs"))];
        assert_eq!(copy_over(&blocked, &mut always).refused.len(), 1);
    }

    #[test]
    fn a_duplicate_stays_beside_each_one() {
        let folder = Folder::new("carry-beside");
        folder.write("docs/map.md", "map");
        folder.write("a.rs", "a");
        let root = &folder.0;
        let paths = [root.join("docs/map.md"), root.join("a.rs")];
        let carried = carry(&paths, None, false, &mut always);
        let made: Vec<&Path> = carried.made.iter().map(|(_, to)| to.as_path()).collect();
        assert_eq!(
            made,
            [root.join("docs/map copy.md"), root.join("a copy.rs")]
        );
        let top = carry(&[PathBuf::from("/")], None, false, &mut always);
        assert_eq!(top, Carried::default(), "the top of a drive has no folder");
    }

    #[test]
    fn a_move_leaves_nothing_behind_and_never_writes_over() {
        let folder = Folder::new("carry-move");
        folder.write("docs/map.md", "map");
        folder.write("b.rs", "b");
        folder.write("to/b.rs", "kept");
        let root = &folder.0;
        let to = root.join("to");
        let paths = [
            root.join("docs"),
            root.join("b.rs"),
            root.join("gone.rs"),
            to.clone(),
        ];
        let carried = carry(&paths, Some(&to), true, &mut always);
        assert_eq!(carried.made, [(root.join("docs"), to.join("docs"))]);
        assert_eq!(carried.taken, [root.join("b.rs")]);
        let refused: Vec<&Path> = carried
            .refused
            .iter()
            .map(|(path, _)| path.as_path())
            .collect();
        assert_eq!(
            refused,
            [root.join("gone.rs"), to.clone()],
            "it was never there"
        );
        assert_eq!(carried.refused[1].1, "it can't go into itself");
        assert_eq!(names(root), ["b.rs", "to/b.rs", "to/docs/map.md"]);
        assert_eq!(fs::read_to_string(to.join("b.rs")).unwrap(), "kept");
    }

    #[test]
    fn a_stop_removes_the_half_copied_folder() {
        let folder = Folder::new("carry-stop");
        for file in ["docs/a.md", "docs/b.md", "docs/c.md", "e.rs"] {
            folder.write(file, "x");
        }
        let root = &folder.0;
        let paths = [root.join("docs"), root.join("e.rs")];
        let carried = carry(&paths, Some(root), false, &mut |done, _| done < 2);
        assert!(carried.stopped && carried.made.is_empty());
        assert!(!root.join("docs copy").exists() && !root.join("e copy.rs").exists());
        let carried = carry(&[root.join("e.rs")], None, false, &mut |_, _| false);
        assert!(carried.stopped && !root.join("e copy.rs").exists());
    }

    #[test]
    fn what_another_program_holds_is_named_and_a_move_keeps_it_whole() {
        let folder = Folder::new("carry-held");
        folder.write("docs/held.db", "x");
        folder.write("docs/free.md", "y");
        let root = &folder.0;
        let held = root.join("docs/held.db");
        let _lock = lock(&held);
        let to = root.join("to");
        fs::create_dir(&to).unwrap();
        let carried = carry(&[root.join("docs")], Some(&to), true, &mut always);
        assert_eq!(carried.refused.len(), 1);
        assert_eq!(carried.refused[0].0, held);
        assert!(carried.made.is_empty() && !to.join("docs").exists());
        assert!(root.join("docs/free.md").exists(), "it stays where it was");
        let carried = carry(&[root.join("docs")], Some(&to), false, &mut always);
        assert_eq!(carried.made.len(), 1, "a copy keeps what came");
        assert!(to.join("docs/free.md").exists() && !to.join("docs/held.db").exists());
    }

    /// A file nobody else can read while the result lives.
    #[cfg(windows)]
    fn lock(path: &Path) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt as _;
        fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(path)
            .unwrap()
    }

    #[cfg(not(windows))]
    fn lock(path: &Path) -> fs::File {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
        fs::File::open(path.parent().unwrap()).unwrap()
    }

    #[cfg(not(windows))]
    #[test]
    fn a_link_stays_a_link() {
        let folder = Folder::new("carry-link");
        folder.write("docs/map.md", "map");
        let root = &folder.0;
        std::os::unix::fs::symlink(root.join("docs"), root.join("link")).unwrap();
        carry(&[root.join("link")], Some(root), false, &mut always);
        assert_eq!(
            fs::read_link(root.join("link copy")).unwrap(),
            root.join("docs")
        );
    }
}

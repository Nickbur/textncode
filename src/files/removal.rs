//! Deleting (spec 7.3): to the Recycle Bin or the Trash, and for good what
//! can't go there.

use super::{disk, logged};
use std::fs;
use std::io::{ErrorKind, Result};
use std::path::Path;

/// Why something stays out of the bin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
    /// A program has it open, or something inside. The bin takes a folder by
    /// moving it, and Windows moves none with an open file or folder in it.
    InUse,
    TooLarge,
    /// The drive has no bin: a share, a stick.
    NoBin,
    Forbidden,
    Other(String),
}

impl Kept {
    /// Why, in a few words, with the name of the bin of this system.
    pub fn said(&self, bin: &str) -> String {
        match self {
            Kept::InUse => "another program has something in it open".into(),
            Kept::TooLarge => format!("too large for the {bin}"),
            Kept::NoBin => format!("no {bin} on this drive, or it is turned off"),
            Kept::Forbidden => "no rights to it".into(),
            Kept::Other(said) => said.clone(),
        }
    }
}

/// What Windows answers when the bin doesn't take something (`sherrors.h` and
/// `winerror.h`).
mod code {
    pub const DENIED: [u32; 2] = [0x8027_0021, 0x8007_0005];
    pub const SHARING: [u32; 2] = [0x8027_0027, 0x8007_0020];
    pub const TOO_LARGE: [u32; 2] = [0x8027_0037, 0x8027_0038];
    pub const NO_BIN: [u32; 2] = [0x8027_0036, 0x8027_003A];
}

pub fn to_bin(path: &Path) -> std::result::Result<(), Kept> {
    // A test must not fill the owner's Recycle Bin.
    if cfg!(test) {
        return for_good(path).map_err(|e| Kept::Other(disk::reason(&e)));
    }
    bin().delete(path).map_err(|error| match error {
        trash::Error::Os { code, description } => {
            let code = code as u32;
            log::warn!("the bin doesn't take {}: {code:#010x}", logged(path));
            judge(code, description, path)
        }
        error => Kept::Other(error.to_string()),
    })
}

/// The bin of the system. On macOS the file manager moves things there itself:
/// the crate's default asks Finder through AppleScript, which macOS refuses a
/// signed program that has no permission to control Finder.
fn bin() -> trash::TrashContext {
    #[cfg_attr(
        not(target_os = "macos"),
        expect(unused_mut, reason = "only macOS has a way to choose")
    )]
    let mut context = trash::TrashContext::default();
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos as _};
        context.set_delete_method(DeleteMethod::NsFileManager);
    }
    context
}

fn judge(code: u32, said: String, path: &Path) -> Kept {
    if code::SHARING.contains(&code) {
        Kept::InUse
    } else if code::DENIED.contains(&code) {
        // The same answer for a folder in use and for one that is not ours.
        if may_delete(path) {
            Kept::InUse
        } else {
            Kept::Forbidden
        }
    } else if code::TOO_LARGE.contains(&code) {
        Kept::TooLarge
    } else if code::NO_BIN.contains(&code) {
        Kept::NoBin
    } else {
        Kept::Other(said)
    }
}

/// Whether the rights are there, whoever has it open.
#[cfg(windows)]
fn may_delete(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt as _;
    const DELETE: u32 = 0x0001_0000;
    const SHARE_ALL: u32 = 7;
    const FOLDERS_TOO: u32 = 0x0200_0000;
    let opened = fs::OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(SHARE_ALL)
        .custom_flags(FOLDERS_TOO)
        .open(path);
    !opened.is_err_and(|e| e.kind() == ErrorKind::PermissionDenied)
}

#[cfg(not(windows))]
fn may_delete(_: &Path) -> bool {
    false
}

/// Without a way back. A link goes, and not what it leads to.
pub fn for_good(path: &Path) -> Result<()> {
    let is_folder = fs::symlink_metadata(path)?.is_dir();
    let gone = if is_folder {
        fs::remove_dir_all(path)
    } else {
        // A link to a folder is deleted as a folder on Windows.
        fs::remove_file(path).or_else(|e| fs::remove_dir(path).map_err(|_| e))
    };
    match gone {
        // Something went by itself meanwhile: a lock of git.
        Err(e) if e.kind() == ErrorKind::NotFound && !path.exists() => Ok(()),
        gone => gone,
    }
}

/// Delete the folders that are empty without `path`, up to those that have to
/// stay. git does the same with the files it knows.
pub fn empty_folders(path: &Path, stay: &[&Path]) {
    let gone = |folder: &&Path| {
        stay.iter().all(|stays| !stays.starts_with(folder)) && fs::remove_dir(folder).is_ok()
    };
    path.ancestors().skip(1).take_while(gone).for_each(drop);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[cfg(target_os = "macos")]
    #[test]
    fn the_trash_of_macos_is_reached_without_finder() {
        use trash::macos::{DeleteMethod, TrashContextExtMacos as _};
        assert!(matches!(bin().delete_method(), DeleteMethod::NsFileManager));
    }

    #[test]
    fn the_reasons_of_windows_are_told_apart() {
        let folder = Folder::new("removal-reasons");
        let file = folder.write("a.txt", "a");
        let of = |code| judge(code, "words".into(), &file);
        assert_eq!(of(0x8027_0027), Kept::InUse);
        assert_eq!(of(0x8027_0037), Kept::TooLarge);
        assert_eq!(of(0x8027_0036), Kept::NoBin);
        assert_eq!(of(0x8027_0001), Kept::Other("words".into()));
        let denied = if cfg!(windows) {
            Kept::InUse
        } else {
            Kept::Forbidden
        };
        assert_eq!(of(0x8027_0021), denied, "the file is ours to delete");
    }

    #[test]
    fn a_folder_goes_with_files_that_are_read_only() {
        let folder = Folder::new("removal-folder");
        let object = folder.write("project/.git/objects/pack/one.pack", "pack");
        let mut rights = fs::metadata(&object).unwrap().permissions();
        rights.set_readonly(true);
        fs::set_permissions(&object, rights).unwrap();
        let project = folder.0.join("project");
        for_good(&project).unwrap();
        assert!(!project.exists());
        let file = folder.write("a.txt", "a");
        for_good(&file).unwrap();
        assert!(!file.exists());
        assert!(for_good(&file).is_err(), "there is nothing any more");
    }

    #[test]
    fn folders_go_with_their_last_file() {
        let folder = Folder::new("removal-empty");
        let file = folder.write("notes/old/todo.md", "a");
        folder.write("src/a.rs", "a");
        let other = folder.write("src/ui/b.rs", "b");
        for gone in [&file, &other] {
            fs::remove_file(gone).unwrap();
            empty_folders(gone, &[&folder.0]);
        }
        assert!(!folder.0.join("notes").exists());
        assert!(!folder.0.join("src/ui").exists());
        assert!(folder.0.join("src/a.rs").exists());
        let open = folder.0.join("open");
        let last = folder.write("open/inside/c.txt", "c");
        fs::remove_file(&last).unwrap();
        empty_folders(&last, &[&folder.0, &open]);
        assert!(!open.join("inside").exists());
        assert!(open.exists(), "the window shows this folder");
    }

    /// An editor that watches a folder holds it open in this way.
    #[cfg(windows)]
    #[test]
    fn a_folder_that_is_watched_can_go_for_good() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let folder = Folder::new("removal-watched");
        folder.write("project/.git/HEAD", "ref: refs/heads/main");
        let project = folder.0.join("project");
        let watched = fs::OpenOptions::new()
            .access_mode(1)
            .share_mode(7)
            .custom_flags(0x0200_0000)
            .open(project.join(".git"))
            .unwrap();
        let moved = fs::rename(&project, folder.0.join("bin"));
        assert_eq!(moved.unwrap_err().kind(), ErrorKind::PermissionDenied);
        for_good(&project).unwrap();
        assert!(!project.exists());
        drop(watched);
    }
}

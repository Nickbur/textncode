//! Reading a file into an editor and saving it back (spec 3.2 and 3.4).

use crate::text::encoding::{self, Charset, Decoded, Format};
use std::fs::File;
use std::io::{Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const MB: u64 = 1024 * 1024;

/// Files above this size are read in parts. Measured with the editor of the
/// library: a file of 100 MB holds the window up for more than a second while
/// it opens and takes 550 MB of memory, one of 250 MB takes 1.3 GB.
pub const WHOLE: u64 = 32 * MB;

/// A line longer than this is laid out only where it is seen; above it the
/// editor doesn't wrap or colour the file (spec 3.2).
pub const LONG_LINE: usize = 20_000;

/// What the editor leaves out for a file to stay quick (spec 3.2). Files that
/// are larger still are read in parts, see [`crate::huge::open`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tier {
    #[default]
    Full,
    /// No syntax colours.
    Plain,
}

impl Tier {
    pub fn of(bytes: u64, longest_line: usize) -> Tier {
        if bytes > 4 * MB || longest_line > LONG_LINE {
            Tier::Plain
        } else {
            Tier::Full
        }
    }

    /// What is off, for the status bar.
    pub fn missing(self) -> Option<&'static str> {
        (self == Tier::Plain).then_some("large file: no highlight")
    }
}

/// Enough to tell whether a file is still the one that was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub size: u64,
    pub modified: Option<SystemTime>,
}

impl Stamp {
    pub fn of(path: &Path) -> Option<Stamp> {
        let meta = std::fs::metadata(path).ok().filter(|meta| meta.is_file())?;
        Some(Stamp {
            size: meta.len(),
            modified: meta.modified().ok(),
        })
    }
}

/// Where a file lies when the way to it goes through a link: its own, or one
/// of a folder. A drive with a letter of its own is no link.
pub fn leads_to(path: &Path) -> Option<PathBuf> {
    let is_link = |place: &Path| {
        std::fs::symlink_metadata(place).is_ok_and(|meta| meta.file_type().is_symlink())
    };
    path.ancestors()
        .any(is_link)
        .then(|| std::fs::canonicalize(path).ok())?
        .map(|target| super::plain(&target))
}

pub struct Loaded {
    pub decoded: Decoded,
    pub stamp: Stamp,
    pub tier: Tier,
    pub read_only: bool,
}

#[derive(Debug)]
pub enum ReadError {
    /// Zero bytes at the start, the mark of pictures, archives and programs.
    NotText(u64),
    Failed(String),
}

/// Read a file; `charset` is the encoding picked by the user, if any.
/// `anyway` opens what doesn't look like text.
pub fn read(
    path: &Path,
    charset: Option<Charset>,
    fallback: Charset,
    anyway: bool,
) -> Result<Loaded, ReadError> {
    let failed = |e: std::io::Error| ReadError::Failed(reason(&e));
    // The time is taken before the text: a program that writes in between
    // makes the file look changed, never the other way round, and a save
    // then asks before it writes over that change.
    let meta = std::fs::metadata(path).map_err(failed)?;
    let bytes = std::fs::read(path).map_err(failed)?;
    if !anyway && charset.is_none() && encoding::is_binary(&bytes) {
        return Err(ReadError::NotText(meta.len()));
    }
    let decoded = match charset {
        Some(charset) => encoding::decode_as(&bytes, charset, false),
        None => encoding::decode(&bytes, fallback),
    };
    let longest = decoded.text.split('\n').map(str::len).max().unwrap_or(0);
    Ok(Loaded {
        tier: Tier::of(meta.len(), longest),
        stamp: Stamp {
            size: meta.len(),
            modified: meta.modified().ok(),
        },
        read_only: meta.permissions().readonly(),
        decoded,
    })
}

/// The system's reason in a few words, without the number in brackets.
pub fn reason(error: &std::io::Error) -> String {
    let text = error.to_string();
    text.split(" (os error")
        .next()
        .unwrap_or(&text)
        .trim_end_matches('.')
        .to_string()
}

#[derive(Debug, PartialEq, Eq)]
pub enum SaveError {
    ReadOnly,
    /// The encoding has no bytes for this character.
    Unencodable(char),
    Failed(String),
}

/// Write the whole file under a temporary name next to it, then put it in
/// place: a crash in the middle leaves the old file.
pub fn save(path: &Path, text: &str, format: Format) -> Result<Stamp, SaveError> {
    let bytes = encoding::encode(text, format).map_err(SaveError::Unencodable)?;
    write(path, &bytes)
}

pub fn write(path: &Path, bytes: &[u8]) -> Result<Stamp, SaveError> {
    replace(path, |file| file.write_all(bytes))
}

/// Let `write` fill a new file and put it where `path` is.
pub fn replace(
    path: &Path,
    write: impl FnOnce(&mut File) -> std::io::Result<()>,
) -> Result<Stamp, SaveError> {
    let failed = |e: std::io::Error| SaveError::Failed(reason(&e));
    // A link stays a link: its target is written.
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| link_target(path));
    let permissions = std::fs::metadata(&target)
        .ok()
        .map(|meta| meta.permissions());
    if permissions.as_ref().is_some_and(|p| p.readonly()) {
        return Err(SaveError::ReadOnly);
    }
    let temp = temporary(&target, "tmp");
    let put = || -> std::io::Result<()> {
        drop(new_file(&temp, permissions.as_ref())?);
        super::belongings::carry(&target, &temp)?;
        let mut file = File::options().write(true).open(&temp)?;
        write(&mut file)?;
        file.sync_all()?;
        drop(file);
        if let Some(permissions) = permissions {
            std::fs::set_permissions(&temp, permissions)?;
        }
        put_over(&temp, &target)
    };
    put().map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        failed(e)
    })?;
    Stamp::of(&target).ok_or_else(|| SaveError::Failed("The file is gone".into()))
}

/// Where a link whose target is gone points: writing there makes the target
/// again, or fails when its folder is gone too. Anything else is itself.
fn link_target(path: &Path) -> PathBuf {
    match std::fs::read_link(path) {
        Ok(target) => path
            .parent()
            .map_or_else(|| target.clone(), |folder| folder.join(&target)),
        Err(_) => path.to_path_buf(),
    }
}

/// The new file a text is written into. On Unix it is made with the rights of
/// the file it replaces, so a private file is never readable by others while
/// it is written, nor when a crash leaves it behind.
fn new_file(path: &Path, rights: Option<&std::fs::Permissions>) -> std::io::Result<File> {
    let mut options = File::options();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    if let Some(rights) = rights {
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        options.mode(rights.mode() & 0o777);
    }
    #[cfg(not(unix))]
    let _ = rights;
    options.open(path)
}

/// Put a file in the place of another one, which may still be read from: a
/// huge text is never in memory as a whole.
fn put_over(new: &Path, target: &Path) -> std::io::Result<()> {
    let Err(e) = std::fs::rename(new, target) else {
        return Ok(());
    };
    // Some disks, such as USB sticks, don't let go of a file that is open, but
    // allow it another name.
    let aside = temporary(target, "old");
    if e.kind() != std::io::ErrorKind::PermissionDenied || std::fs::rename(target, &aside).is_err()
    {
        return Err(e);
    }
    let put = std::fs::rename(new, target);
    if put.is_err() {
        let _ = std::fs::rename(&aside, target);
    } else {
        let _ = std::fs::remove_file(&aside);
    }
    put
}

fn temporary(target: &Path, ending: &str) -> PathBuf {
    let name = super::name_of(target);
    target.with_file_name(format!(".{name}.{}.{ending}", std::process::id()))
}

/// What a file held, to bring it back later. A large one is not read: as long
/// as it is open it stays on the disk, also when another one has its name.
#[derive(Debug)]
pub enum Kept {
    /// There was no file.
    Nothing,
    Bytes(Vec<u8>),
    File(File),
    /// There was a file, and it couldn't be read: nothing is put back, and it
    /// is never deleted for it.
    Unreadable(String),
}

impl Kept {
    pub fn of(path: &Path) -> Kept {
        let size = match std::fs::metadata(path) {
            Ok(meta) => meta.len(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Kept::Nothing,
            Err(e) => return Kept::Unreadable(reason(&e)),
        };
        let kept = if size > WHOLE {
            File::open(path).map(Kept::File)
        } else {
            std::fs::read(path).map(Kept::Bytes)
        };
        kept.unwrap_or_else(|e| Kept::Unreadable(reason(&e)))
    }

    /// The folders of the file may be gone as well.
    pub fn put_back(self, path: &Path) -> Result<(), SaveError> {
        if let (Kept::Bytes(_) | Kept::File(_), Some(folder)) = (&self, path.parent()) {
            std::fs::create_dir_all(folder).map_err(|e| SaveError::Failed(reason(&e)))?;
        }
        match self {
            Kept::Nothing => {
                return std::fs::remove_file(path).map_err(|e| SaveError::Failed(reason(&e)));
            }
            Kept::Unreadable(why) => return Err(SaveError::Failed(why)),
            Kept::Bytes(bytes) => write(path, &bytes),
            Kept::File(mut old) => replace(path, |new| {
                old.seek(SeekFrom::Start(0))?;
                std::io::copy(&mut old, new).map(drop)
            }),
        }
        .map(drop)
    }
}

pub fn make_writable(path: &Path) -> std::io::Result<()> {
    let mut permissions = std::fs::metadata(path)?.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        permissions.set_mode(permissions.mode() | 0o200);
    }
    #[cfg(not(unix))]
    #[expect(
        clippy::permissions_set_readonly_false,
        reason = "only Unix makes a file writable for everybody this way"
    )]
    permissions.set_readonly(false);
    std::fs::set_permissions(path, permissions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    use crate::text::encoding::LineEnding;

    fn open(path: &Path) -> Result<Loaded, ReadError> {
        read(path, None, Charset::UTF8, false)
    }

    #[test]
    fn a_saved_file_keeps_its_endings_and_leaves_nothing_behind() {
        let folder = Folder::new("disk");
        let path = folder.write("a.txt", "one\r\ntwo\r\n");
        let loaded = open(&path).unwrap();
        assert_eq!(loaded.decoded.format.ending, LineEnding::Crlf);
        let stamp = save(&path, "one\ntwo\nthree\n", loaded.decoded.format).unwrap();
        assert_eq!(folder.read("a.txt"), "one\r\ntwo\r\nthree\r\n");
        assert_ne!(stamp, loaded.stamp);
        assert_eq!(Stamp::of(&path), Some(stamp));
        assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 1);
    }

    #[test]
    fn a_read_only_file_is_kept_until_it_is_made_writable() {
        let folder = Folder::new("read-only");
        let path = folder.write("a.txt", "old");
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&path, permissions).unwrap();
        assert!(open(&path).unwrap().read_only);
        let format = Format::default();
        assert_eq!(save(&path, "new", format), Err(SaveError::ReadOnly));
        make_writable(&path).unwrap();
        save(&path, "new", format).unwrap();
        assert_eq!(folder.read("a.txt"), "new");
    }

    #[test]
    fn what_is_not_text_opens_only_when_asked() {
        let folder = Folder::new("binary");
        let path = folder.0.join("a.bin");
        std::fs::write(&path, b"PK\x03\x04\0\0\x08\0\x01").unwrap();
        assert!(matches!(open(&path), Err(ReadError::NotText(9))));
        let forced = read(&path, None, Charset::UTF8, true).unwrap();
        assert!(forced.decoded.text.starts_with("PK"));
    }

    #[test]
    fn failures_are_told_in_words() {
        let folder = Folder::new("failures");
        let Err(ReadError::Failed(why)) = open(&folder.0.join("gone.txt")) else {
            panic!("the file is not there");
        };
        assert!(!why.is_empty() && !why.contains("os error"), "{why}");
        let inside = folder.0.join("no-such-folder").join("a.txt");
        assert!(matches!(
            save(&inside, "a", Format::default()),
            Err(SaveError::Failed(_))
        ));
        let old = Format {
            charset: Charset::named("windows-1252").unwrap(),
            ..Format::default()
        };
        let path = folder.0.join("a.txt");
        assert_eq!(save(&path, "ї", old), Err(SaveError::Unencodable('ї')));
        assert!(Stamp::of(&folder.0).is_none(), "a folder");
    }

    #[test]
    fn a_large_file_comes_back_without_having_been_read() {
        let folder = Folder::new("kept");
        let (small, large) = (folder.write("a.txt", "small"), folder.0.join("b.log"));
        let mut text = "first line\n".to_string();
        text.push_str(&"x".repeat(WHOLE as usize));
        std::fs::write(&large, &text).unwrap();
        let kept = [&small, &large].map(|path| Kept::of(path));
        assert!(matches!(kept, [Kept::Bytes(_), Kept::File(_)]));
        let new = folder.0.join("c.txt");
        let nothing = Kept::of(&new);
        write(&new, b"new").unwrap();
        write(&small, b"other").unwrap();
        write(&large, b"other").unwrap();
        for (kept, path) in kept.into_iter().zip([&small, &large]) {
            kept.put_back(path).unwrap();
        }
        nothing.put_back(&new).unwrap();
        let inside = folder.0.join("gone/with/d.txt");
        Kept::Bytes(b"d".into()).put_back(&inside).unwrap();
        assert_eq!(folder.read("gone/with/d.txt"), "d");
        assert_eq!(folder.read("a.txt"), "small");
        assert!(folder.read("b.log") == text);
        assert!(!new.exists());
        assert!(Kept::Nothing.put_back(&new).is_err(), "it is gone already");
    }

    #[cfg(unix)]
    #[test]
    fn a_private_file_is_never_open_to_others_while_it_is_saved() {
        use std::io::Write as _;
        use std::os::unix::fs::PermissionsExt as _;
        let folder = Folder::new("private");
        let path = folder.write(".env", "KEY=old\n");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let rights = |meta: std::fs::Metadata| meta.permissions().mode() & 0o777;
        replace(&path, |file| {
            assert_eq!(
                rights(file.metadata()?),
                0o600,
                "the new file, before the text"
            );
            file.write_all(b"KEY=new\n")
        })
        .unwrap();
        assert_eq!(rights(std::fs::metadata(&path).unwrap()), 0o600);
        assert_eq!(folder.read(".env"), "KEY=new\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_whose_target_is_gone_stays_a_link() {
        let folder = Folder::new("dangling");
        let link = folder.0.join("link.txt");
        std::os::unix::fs::symlink("target.txt", &link).unwrap();
        save(&link, "made again", Format::default()).unwrap();
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(folder.read("target.txt"), "made again");
        let far = folder.0.join("far.txt");
        std::os::unix::fs::symlink("no-such-folder/target.txt", &far).unwrap();
        assert!(matches!(
            save(&far, "a", Format::default()),
            Err(SaveError::Failed(_))
        ));
        assert!(far.symlink_metadata().unwrap().file_type().is_symlink());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_could_not_be_read_is_never_deleted_to_bring_it_back() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = Folder::new("unreadable");
        let path = folder.write("locked.txt", "mine");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o200)).unwrap();
        // Somebody who may read everything reads it anyway.
        if std::fs::read(&path).is_err() {
            let kept = Kept::of(&path);
            assert!(matches!(kept, Kept::Unreadable(_)), "{kept:?}");
            assert!(kept.put_back(&path).is_err());
            assert!(path.exists());
        }
    }

    #[test]
    fn colours_go_off_in_large_files_and_long_lines() {
        assert_eq!(Tier::of(MB, 100), Tier::Full);
        assert_eq!(Tier::of(5 * MB, 100), Tier::Plain);
        assert_eq!(Tier::of(1, LONG_LINE + 1), Tier::Plain);
        assert_eq!(Tier::Full.missing(), None);
        assert_eq!(Tier::Plain.missing(), Some("large file: no highlight"));
    }
}

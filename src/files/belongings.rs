//! What a file has besides its text (spec 3.4): rights and an owner of its own,
//! the marks other programs hung on it ("downloaded from the web", a tag of
//! Finder), the day it was made. Saving writes a new file in the place of the
//! old one, and all of that would stay behind.

use std::fs::{File, FileTimes, Metadata};
use std::io;
use std::path::Path;

/// Give `new`, which is still empty and closed, what `old` has. The rights come
/// before the text, so nobody can read it in between. What the disk or the
/// rights of the user don't allow is left out; only an encrypted file is never
/// written in the open.
pub fn carry(old: &Path, new: &Path) -> io::Result<()> {
    let Ok(meta) = std::fs::metadata(old) else {
        return Ok(());
    };
    #[cfg(windows)]
    windows::protect(&meta, new)?;
    let steps = [
        ("the day it was made", made(&meta, new)),
        #[cfg(windows)]
        ("streams", windows::streams(old, new)),
        #[cfg(windows)]
        ("rights", windows::rights(old, new)),
        #[cfg(target_os = "macos")]
        ("marks and rights", macos::marks(old, new)),
        #[cfg(target_os = "macos")]
        ("the owner", macos::owner(&meta, new)),
    ];
    for (what, step) in steps {
        if let Err(e) = step {
            log::debug!("not carried over on saving: {what}: {e}");
        }
    }
    Ok(())
}

fn made(meta: &Metadata, new: &Path) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    use std::os::macos::fs::FileTimesExt as _;
    #[cfg(windows)]
    use std::os::windows::fs::FileTimesExt as _;
    let times = FileTimes::new().set_created(meta.created()?);
    File::options().write(true).open(new)?.set_times(times)
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::CString;
    use std::fs::Metadata;
    use std::io;
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::MetadataExt as _;
    use std::path::Path;

    /// The extended attributes, the resource fork among them, and the list of
    /// rights.
    pub fn marks(old: &Path, new: &Path) -> io::Result<()> {
        let name = |path: &Path| CString::new(path.as_os_str().as_bytes());
        let (from, to) = (name(old)?, name(new)?);
        let what = libc::COPYFILE_XATTR | libc::COPYFILE_ACL;
        // SAFETY: both names end with a zero and live until the call is over;
        // without a state the call needs nothing else.
        let done =
            unsafe { libc::copyfile(from.as_ptr(), to.as_ptr(), std::ptr::null_mut(), what) };
        if done < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn owner(meta: &Metadata, new: &Path) -> io::Result<()> {
        std::os::unix::fs::chown(new, Some(meta.uid()), Some(meta.gid()))
    }
}

#[cfg(windows)]
mod windows {
    use std::ffi::OsString;
    use std::fs::{File, Metadata};
    use std::io;
    use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
    use std::os::windows::fs::MetadataExt as _;
    use std::os::windows::io::AsRawHandle as _;
    use std::path::Path;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{
        ERROR_HANDLE_EOF, INVALID_HANDLE_VALUE, LocalFree, WIN32_ERROR,
    };
    use windows_sys::Win32::Security::Authorization::{
        GetNamedSecurityInfoW, SE_FILE_OBJECT, SetNamedSecurityInfoW,
    };
    use windows_sys::Win32::Security::{
        ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, EqualSid, GROUP_SECURITY_INFORMATION, GetAce,
        GetSecurityDescriptorControl, INHERITED_ACE, OWNER_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED,
        UNPROTECTED_DACL_SECURITY_INFORMATION,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        COMPRESSION_FORMAT_DEFAULT, EncryptFileW, FILE_ATTRIBUTE_COMPRESSED,
        FILE_ATTRIBUTE_ENCRYPTED, FindClose, FindFirstStreamW, FindNextStreamW,
        FindStreamInfoStandard, WIN32_FIND_STREAM_DATA,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::FSCTL_SET_COMPRESSION;

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain([0]).collect()
    }

    fn check(code: WIN32_ERROR) -> io::Result<()> {
        match code {
            0 => Ok(()),
            code => Err(io::Error::from_raw_os_error(code.cast_signed())),
        }
    }

    /// Encrypted by Windows or packed: the new file has to be so before
    /// anything is in it.
    pub fn protect(meta: &Metadata, new: &Path) -> io::Result<()> {
        let now = std::fs::metadata(new)?.file_attributes();
        let wants = |attribute| meta.file_attributes() & !now & attribute != 0;
        if wants(FILE_ATTRIBUTE_ENCRYPTED) {
            // SAFETY: the name ends with a zero and lives until the call is over.
            if unsafe { EncryptFileW(wide(new).as_ptr()) } == 0 {
                return Err(io::Error::last_os_error());
            }
        } else if wants(FILE_ATTRIBUTE_COMPRESSED)
            && let Err(e) = pack(new)
        {
            log::debug!("not packed on saving: {e}");
        }
        Ok(())
    }

    fn pack(new: &Path) -> io::Result<()> {
        let file = File::options().read(true).write(true).open(new)?;
        let (how, mut returned) = (COMPRESSION_FORMAT_DEFAULT, 0);
        // SAFETY: the handle is open, the input is two bytes as the call wants
        // them, and there is no output.
        let done = unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                FSCTL_SET_COMPRESSION,
                (&raw const how).cast(),
                2,
                null_mut(),
                0,
                &raw mut returned,
                null_mut(),
            )
        };
        if done == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// The other streams of a file, such as `:Zone.Identifier`, the mark of a
    /// download.
    pub fn streams(old: &Path, new: &Path) -> io::Result<()> {
        for name in names(old)? {
            let of = |path: &Path| {
                let mut whole = path.as_os_str().to_os_string();
                whole.push(&name);
                whole
            };
            io::copy(&mut File::open(of(old))?, &mut File::create(of(new))?)?;
        }
        Ok(())
    }

    /// ":Zone.Identifier" and its like. The text itself is a stream without a
    /// name.
    fn names(path: &Path) -> io::Result<Vec<OsString>> {
        let mut found = WIN32_FIND_STREAM_DATA::default();
        let name = wide(path);
        // SAFETY: the name ends with a zero, and `found` is what this level of
        // the call fills.
        let search = unsafe {
            FindFirstStreamW(
                name.as_ptr(),
                FindStreamInfoStandard,
                (&raw mut found).cast(),
                0,
            )
        };
        if search == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut names = Vec::new();
        let ended = loop {
            let long = found.cStreamName.iter().take_while(|c| **c != 0).count();
            let name = String::from_utf16_lossy(&found.cStreamName[..long]);
            if let Some(name) = name.strip_suffix(":$DATA").filter(|name| *name != ":") {
                names.push(OsString::from_wide(
                    &name.encode_utf16().collect::<Vec<_>>(),
                ));
            }
            // SAFETY: the search is open until `FindClose` below.
            if unsafe { FindNextStreamW(search, (&raw mut found).cast()) } == 0 {
                break io::Error::last_os_error();
            }
        };
        // SAFETY: it was opened above and is closed once.
        unsafe { FindClose(search) };
        if ended.raw_os_error() == Some(ERROR_HANDLE_EOF.cast_signed()) {
            Ok(names)
        } else {
            Err(ended)
        }
    }

    /// Who owns a file and who may do what with it.
    struct Security {
        /// The others point into it.
        descriptor: PSECURITY_DESCRIPTOR,
        owner: PSID,
        group: PSID,
        rights: *mut ACL,
    }

    impl Security {
        fn of(path: &Path) -> io::Result<Security> {
            let mut found = Security {
                descriptor: null_mut(),
                owner: null_mut(),
                group: null_mut(),
                rights: null_mut(),
            };
            // SAFETY: the name ends with a zero; the call fills the pointers
            // with places in the descriptor it allocates.
            check(unsafe {
                GetNamedSecurityInfoW(
                    wide(path).as_ptr(),
                    SE_FILE_OBJECT,
                    OWNER_SECURITY_INFORMATION
                        | GROUP_SECURITY_INFORMATION
                        | DACL_SECURITY_INFORMATION,
                    &raw mut found.owner,
                    &raw mut found.group,
                    &raw mut found.rights,
                    null_mut(),
                    &raw mut found.descriptor,
                )
            })?;
            Ok(found)
        }

        /// Whether the file takes no rights from its folder.
        fn stands_alone(&self) -> bool {
            let (mut control, mut revision) = (0, 0);
            // SAFETY: the descriptor is a valid one until `drop`.
            let read = unsafe {
                GetSecurityDescriptorControl(self.descriptor, &raw mut control, &raw mut revision)
            };
            read != 0 && control & SE_DACL_PROTECTED != 0
        }

        /// Whether somebody gave rights to this very file.
        fn has_own_rights(&self) -> bool {
            if self.rights.is_null() {
                return false;
            }
            // SAFETY: the list lies in the descriptor, which lives until `drop`.
            let count = u32::from(unsafe { (*self.rights).AceCount });
            (0..count).any(|index| {
                let mut entry = null_mut();
                // SAFETY: the index is below the count, and every entry begins
                // with this header.
                unsafe {
                    GetAce(self.rights, index, &raw mut entry) != 0
                        && u32::from((*entry.cast::<ACE_HEADER>()).AceFlags) & INHERITED_ACE == 0
                }
            })
        }
    }

    impl Drop for Security {
        fn drop(&mut self) {
            // SAFETY: the system allocated it for this very call.
            unsafe { LocalFree(self.descriptor) };
        }
    }

    /// Rights a file has from its folder come by themselves; most files have no
    /// others.
    pub fn rights(old: &Path, new: &Path) -> io::Result<()> {
        let (before, now) = (Security::of(old)?, Security::of(new)?);
        let set = |what, owner: PSID, group: PSID, rights: *const ACL| {
            // SAFETY: the name ends with a zero, and the rest lies in
            // `before`, which outlives the call.
            check(unsafe {
                SetNamedSecurityInfoW(
                    wide(new).as_ptr(),
                    SE_FILE_OBJECT,
                    what,
                    owner,
                    group,
                    rights,
                    null(),
                )
            })
        };
        // SAFETY: both descriptors are alive.
        let same = |a: PSID, b: PSID| unsafe { EqualSid(a, b) } != 0;
        let mut given = Ok(());
        if !same(before.owner, now.owner) {
            // Only an administrator may give a file away.
            given = set(OWNER_SECURITY_INFORMATION, before.owner, null_mut(), null());
        }
        if !same(before.group, now.group) {
            let group = set(GROUP_SECURITY_INFORMATION, null_mut(), before.group, null());
            given = given.and(group);
        }
        let alone = before.stands_alone();
        if alone || before.has_own_rights() {
            let from_folder = if alone {
                PROTECTED_DACL_SECURITY_INFORMATION
            } else {
                UNPROTECTED_DACL_SECURITY_INFORMATION
            };
            set(
                DACL_SECURITY_INFORMATION | from_folder,
                null_mut(),
                null_mut(),
                before.rights,
            )?;
        }
        given
    }
}

#[cfg(test)]
mod tests {
    use crate::files::disk;
    use crate::testing::Folder;
    use std::path::Path;
    use std::process::Command;
    use std::time::{Duration, SystemTime};

    /// What a program of the system prints about a file.
    fn said(program: &str, args: &[&str]) -> String {
        let output = Command::new(program).args(args).output().unwrap();
        let said = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(output.status.success(), "{program}: {said}");
        said
    }

    fn name(path: &Path) -> &str {
        path.to_str().unwrap()
    }

    #[test]
    fn the_day_a_file_was_made_stays() {
        let folder = Folder::new("belongings-made");
        let path = folder.write("a.txt", "old");
        let long_ago = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
        {
            #[cfg(target_os = "macos")]
            use std::os::macos::fs::FileTimesExt as _;
            #[cfg(windows)]
            use std::os::windows::fs::FileTimesExt as _;
            let times = std::fs::FileTimes::new().set_created(long_ago);
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_times(times).unwrap();
        }
        disk::write(&path, b"new").unwrap();
        let meta = std::fs::metadata(&path).unwrap();
        assert_eq!(meta.created().unwrap(), long_ago);
        assert!(meta.modified().unwrap() > long_ago + Duration::from_secs(1000));
        assert_eq!(folder.read("a.txt"), "new");
    }

    #[test]
    fn a_file_that_is_new_has_nothing_to_carry() {
        let folder = Folder::new("belongings-new");
        let (gone, new) = (folder.0.join("gone.txt"), folder.write("b.txt", ""));
        assert!(super::carry(&gone, &new).is_ok());
        disk::write(&gone, b"first").unwrap();
        assert_eq!(folder.read("gone.txt"), "first");
    }

    #[cfg(windows)]
    #[test]
    fn the_mark_of_a_download_stays() {
        let folder = Folder::new("belongings-streams");
        let path = folder.write("a.txt", "old");
        let zone = format!("{}:Zone.Identifier", name(&path));
        std::fs::write(&zone, "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
        std::fs::write(format!("{}:note", name(&path)), "seen").unwrap();
        disk::write(&path, b"new").unwrap();
        assert_eq!(folder.read("a.txt"), "new");
        assert!(std::fs::read_to_string(&zone).unwrap().contains("ZoneId=3"));
        let note = std::fs::read_to_string(format!("{}:note", name(&path)));
        assert_eq!(note.unwrap(), "seen");
    }

    #[cfg(windows)]
    #[test]
    fn rights_of_a_file_stay() {
        // The number of the group "Users", whose name depends on the language.
        const USERS: &str = "*S-1-5-32-545";
        let folder = Folder::new("belongings-rights");
        let path = folder.write("a.txt", "old");
        let of = |path: &Path| said("icacls", &[name(path)]).replace(name(path), "");
        let inherited = of(&path);
        disk::write(&path, b"new").unwrap();
        assert_eq!(
            of(&path),
            inherited,
            "what comes from the folder is the same"
        );
        said(
            "icacls",
            &[name(&path), "/grant", &format!("{USERS}:(R,WA)")],
        );
        let own = of(&path);
        assert_ne!(own, inherited);
        disk::write(&path, b"newer").unwrap();
        assert_eq!(of(&path), own);
        // Cut off from the folder: nothing of it comes back.
        said("icacls", &[name(&path), "/inheritance:d"]);
        let alone = of(&path);
        disk::write(&path, b"newest").unwrap();
        assert_eq!(of(&path), alone);
        assert!(!alone.contains("(I)"));
        assert_eq!(folder.read("a.txt"), "newest");
    }

    #[cfg(windows)]
    #[test]
    fn a_packed_file_stays_packed() {
        use std::os::windows::fs::MetadataExt as _;
        const PACKED: u32 = 0x800;
        let folder = Folder::new("belongings-packed");
        let path = folder.write("a.txt", "old");
        said("compact", &["/c", name(&path)]);
        let is_packed = || std::fs::metadata(&path).unwrap().file_attributes() & PACKED != 0;
        assert!(is_packed());
        disk::write(&path, b"new").unwrap();
        assert!(is_packed());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn marks_of_finder_stay() {
        let folder = Folder::new("belongings-marks");
        let path = folder.write("a.txt", "old");
        said("xattr", &["-w", "com.example.note", "seen", name(&path)]);
        disk::write(&path, b"new").unwrap();
        let note = said("xattr", &["-p", "com.example.note", name(&path)]);
        assert_eq!(note.trim(), "seen");
        assert_eq!(folder.read("a.txt"), "new");
    }
}

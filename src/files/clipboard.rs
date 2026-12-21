//! Files on the clipboard of the system, so that they go both ways between the
//! tree and Explorer or Finder (spec 7.2).

use std::path::PathBuf;

/// The files the clipboard holds, and whether they were cut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
}

#[cfg(not(test))]
pub use system::{forget, held, put};

#[cfg(test)]
pub use fake::{forget, held, put, take_over};

/// Explorer says with "Preferred DropEffect" whether files were cut: a move
/// is 2, a copy 5 (copy and link).
#[cfg(all(windows, not(test)))]
mod system {
    use super::Held;
    use clipboard_win::options::DoClear;
    use clipboard_win::{Clipboard, raw};
    use std::path::PathBuf;

    const MOVE: u32 = 2;
    const COPY: u32 = 5;
    /// Another program may have it open for a moment.
    const TRIES: usize = 10;

    fn effect() -> Option<u32> {
        raw::register_format("Preferred DropEffect").map(|format| format.get())
    }

    pub fn put(paths: &[PathBuf], cut: bool) -> Result<(), String> {
        let _open = Clipboard::new_attempts(TRIES).map_err(|e| e.to_string())?;
        let names: Vec<String> = paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        raw::set_file_list_with(&names, DoClear).map_err(|e| e.to_string())?;
        let said = if cut { MOVE } else { COPY };
        if let Some(format) = effect() {
            raw::set_without_clear(format, &said.to_le_bytes()).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn held() -> Option<Held> {
        let _open = Clipboard::new_attempts(TRIES).ok()?;
        let mut paths = Vec::new();
        raw::get_file_list_path(&mut paths).ok()?;
        let mut said = Vec::new();
        let said = effect()
            .and_then(|format| raw::get_vec(format, &mut said).ok())
            .and_then(|_| Some(u32::from_le_bytes(said.get(..4)?.try_into().ok()?)));
        let cut = said.is_some_and(|said| said & MOVE != 0 && said & 1 == 0);
        Some(Held { paths, cut })
    }

    /// Empty the clipboard if it still holds these files.
    pub fn forget(paths: &[PathBuf]) {
        let same = held().is_some_and(|held| held.paths == paths);
        if same && let Ok(_open) = Clipboard::new_attempts(TRIES) {
            let _ = raw::empty();
        }
    }
}

/// Finder has no cut: the files are only copied there, and the program keeps
/// in mind what it cut itself.
#[cfg(all(not(windows), not(test)))]
mod system {
    use super::Held;
    use std::path::PathBuf;
    use std::sync::Mutex;

    static CUT: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    /// The clipboard gives paths back as the system spells them.
    fn plain(paths: &[PathBuf]) -> Vec<PathBuf> {
        let plain = |path: &PathBuf| path.canonicalize().unwrap_or_else(|_| path.clone());
        paths.iter().map(plain).collect()
    }

    fn remember(paths: Vec<PathBuf>) {
        *CUT.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = paths;
    }

    pub fn put(paths: &[PathBuf], cut: bool) -> Result<(), String> {
        let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
        clipboard
            .set()
            .file_list(paths)
            .map_err(|e| e.to_string())?;
        remember(if cut { plain(paths) } else { Vec::new() });
        Ok(())
    }

    pub fn held() -> Option<Held> {
        let paths = arboard::Clipboard::new().ok()?.get().file_list().ok()?;
        let cut = *CUT.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) == plain(&paths);
        Some(Held { paths, cut })
    }

    pub fn forget(paths: &[PathBuf]) {
        if held().is_some_and(|held| plain(&held.paths) == plain(paths))
            && let Ok(mut clipboard) = arboard::Clipboard::new()
        {
            let _ = clipboard.clear();
        }
        remember(Vec::new());
    }
}

/// A test must not take the clipboard of the computer it runs on.
#[cfg(test)]
mod fake {
    use super::Held;
    use std::cell::RefCell;
    use std::path::PathBuf;

    thread_local! {
        static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
    }

    pub fn put(paths: &[PathBuf], cut: bool) -> Result<(), String> {
        let paths = paths.to_vec();
        HELD.set(Some(Held { paths, cut }));
        Ok(())
    }

    pub fn held() -> Option<Held> {
        HELD.with_borrow(Clone::clone)
    }

    pub fn forget(paths: &[PathBuf]) {
        HELD.with_borrow_mut(|held| {
            if held.as_ref().is_some_and(|held| held.paths == paths) {
                *held = None;
            }
        });
    }

    /// Another program put something else there.
    pub fn take_over() {
        HELD.set(None);
    }
}

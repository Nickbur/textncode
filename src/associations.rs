//! Opening files and folders from Explorer and Finder (spec 3.8 and 13).
//!
//! The Windows installer runs `textncode --register-file-types`, and the
//! uninstaller takes everything away with `--remove-file-types`. Windows lets
//! only the user choose the default app, so registering makes text\ncode one of
//! the choices. It all sits under `HKEY_CURRENT_USER`, as the installer is per
//! user:
//! - a ProgID per extension (`textncode.rs`) under `Software\Classes`, with the
//!   type's name, the app's icon and the command that opens the file;
//! - that ProgID as a value of `Software\Classes\.rs\OpenWithProgids`, which
//!   lists text\ncode in Open with without touching the type's default;
//! - `Software\burakov\textncode\Capabilities` with the ProgIDs, named in
//!   `Software\RegisteredApplications`, which gives text\ncode its page in
//!   Default apps;
//! - "Open in text\ncode" in the menu of files, folders, disks and of the empty
//!   space in a folder;
//! - the program's folder in the user's `Path`, for `textncode .` in a
//!   terminal.
//!
//! macOS knows the types from the app's Info.plist (Cargo.toml).
//!
//! Debug builds use their own names ("textncode-dev"), so developing never
//! touches an installed copy's entries.

use crate::text::language::LANGUAGES;

/// Text that has no language of its own here.
const OTHERS: [&str; 9] = [
    "asc", "csv", "lock", "nfo", "reg", "rst", "srt", "tex", "tsv",
];

/// Every type text\ncode offers to open, with what it is called.
pub fn types() -> Vec<(&'static str, String)> {
    let known = LANGUAGES.iter().flat_map(|language| {
        let name = format!("{} file", language.name);
        let extensions = language.extensions().iter();
        extensions.map(move |extension| (*extension, name.clone()))
    });
    let others = OTHERS.map(|extension| {
        let name = format!("{} file", extension.to_uppercase());
        (extension, name)
    });
    known.chain(others).collect()
}

#[cfg(windows)]
pub use platform::{install, remove};

/// What Windows gets to know.
#[cfg(any(windows, test))]
mod registry {
    use super::types;
    use crate::config::{APP_NAME, PRODUCT_NAME};
    use std::path::Path;

    const CLASSES: &str = r"Software\Classes";

    /// The registry list of apps that have a page in Default apps.
    pub const REGISTERED_APPLICATIONS: &str = r"Software\RegisteredApplications";

    /// What the menu belongs to, with the word Explorer puts the path in for.
    const PLACES: [(&str, &str); 4] = [
        ("*", "%1"),
        ("Directory", "%1"),
        (r"Directory\Background", "%V"),
        ("Drive", "%1"),
    ];

    /// The entries for comparing (spec 18.6), on files and on folders: the
    /// word after the name of the app, the label, the switch, and when
    /// Explorer offers it. `Single` is for one chosen item only.
    const COMPARING: [(&str, &str, &str, &str); 3] = [
        ("compare", "Compare", "--compare", "Player"),
        ("choose", "Choose for comparing", "--choose", "Single"),
        (
            "chosen",
            "Compare with the chosen",
            "--compare-with-chosen",
            "Single",
        ),
    ];
    const COMPARED: [&str; 2] = ["*", "Directory"];

    fn comparing(place: &str, word: &str) -> String {
        class(&format!(r"{place}\shell\{APP_NAME}.{word}"))
    }

    /// The key `RegisteredApplications` points at.
    pub fn capabilities() -> String {
        format!(r"Software\burakov\{APP_NAME}\Capabilities")
    }

    pub fn prog_id(extension: &str) -> String {
        format!("{APP_NAME}.{extension}")
    }

    fn class(name: &str) -> String {
        format!(r"{CLASSES}\{name}")
    }

    fn menu(place: &str) -> String {
        class(&format!(r"{place}\shell\{APP_NAME}"))
    }

    fn command(exe: &Path, word: &str) -> String {
        format!("\"{}\" \"{word}\"", exe.display())
    }

    /// A registry key to write, from `HKEY_CURRENT_USER`, with its string
    /// values; the default value has the empty name.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Key {
        pub path: String,
        pub values: Vec<(String, String)>,
    }

    impl Key {
        fn new(path: String, values: &[(&str, &str)]) -> Key {
            let own = |text: &str| text.to_string();
            let values = values.iter().map(|(name, value)| (own(name), own(value)));
            Key {
                path,
                values: values.collect(),
            }
        }
    }

    /// Every key of the program `exe`.
    pub fn keys(exe: &Path) -> Vec<Key> {
        let icon = format!("\"{}\",0", exe.display());
        let mut keys = Vec::new();
        let mut associations = Vec::new();
        for (extension, name) in types() {
            let id = prog_id(extension);
            let own = class(&id);
            keys.push(Key::new(own.clone(), &[("", &name)]));
            keys.push(Key::new(format!(r"{own}\DefaultIcon"), &[("", &icon)]));
            let opens = command(exe, "%1");
            let open = format!(r"{own}\shell\open\command");
            keys.push(Key::new(open, &[("", &opens)]));
            let listed = class(&format!(r".{extension}\OpenWithProgids"));
            keys.push(Key::new(listed, &[(&id, "")]));
            associations.push((format!(".{extension}"), id));
        }
        for (place, word) in PLACES {
            let label = format!("Open in {PRODUCT_NAME}");
            let path = menu(place);
            keys.push(Key::new(path.clone(), &[("", &label), ("Icon", &icon)]));
            let opens = command(exe, word);
            keys.push(Key::new(format!(r"{path}\command"), &[("", &opens)]));
        }
        for place in COMPARED {
            for (word, label, switch, model) in COMPARING {
                let label = if word == "compare" {
                    format!("{label} with {PRODUCT_NAME}")
                } else {
                    label.to_string()
                };
                let path = comparing(place, word);
                let values = [
                    ("", label.as_str()),
                    ("Icon", &icon),
                    ("MultiSelectModel", model),
                ];
                keys.push(Key::new(path.clone(), &values));
                let command = format!("\"{}\" {switch} \"%1\"", exe.display());
                keys.push(Key::new(format!(r"{path}\command"), &[("", &command)]));
            }
        }
        let about = [
            ("ApplicationName", PRODUCT_NAME),
            (
                "ApplicationDescription",
                "A text and code editor with git review built in.",
            ),
            ("ApplicationIcon", &icon),
        ];
        keys.push(Key::new(capabilities(), &about));
        keys.push(Key {
            path: format!(r"{}\FileAssociations", capabilities()),
            values: associations,
        });
        let page = capabilities();
        let listed = REGISTERED_APPLICATIONS.to_string();
        keys.push(Key::new(listed, &[(APP_NAME, &page)]));
        keys
    }

    /// What taking it all away deletes.
    #[derive(Default)]
    pub struct Removal {
        /// Whole keys.
        pub keys: Vec<String>,
        /// A key and the value to delete from it.
        pub values: Vec<(String, String)>,
        /// Keys deleted only when nothing else is left in them, child before
        /// parent, so the registry ends as it was before.
        pub if_empty: Vec<String>,
    }

    pub fn removal() -> Removal {
        let mut removal = Removal::default();
        for (extension, _) in types() {
            let id = prog_id(extension);
            removal.keys.push(class(&id));
            let listed = class(&format!(r".{extension}\OpenWithProgids"));
            removal.values.push((listed.clone(), id));
            removal.if_empty.push(listed);
            removal.if_empty.push(class(&format!(".{extension}")));
        }
        for (place, _) in PLACES {
            removal.keys.push(menu(place));
            removal.if_empty.push(class(&format!(r"{place}\shell")));
            removal.if_empty.push(class(place));
        }
        for place in COMPARED {
            for (word, ..) in COMPARING {
                removal.keys.push(comparing(place, word));
            }
        }
        removal.if_empty.push(class("Directory"));
        removal.keys.push(capabilities());
        let own = format!(r"Software\burakov\{APP_NAME}");
        removal
            .if_empty
            .extend([own, r"Software\burakov".to_string()]);
        removal
    }

    /// The user's `Path` with the program's folder at its end; `None` when it
    /// is there already.
    pub fn with_folder(path: &str, folder: &str) -> Option<String> {
        if folders(path).any(|known| is_same(known, folder)) {
            return None;
        }
        let path = path.trim_end_matches(';');
        Some(if path.is_empty() {
            folder.to_string()
        } else {
            format!("{path};{folder}")
        })
    }

    /// The same without it; `None` when it isn't there.
    pub fn without_folder(path: &str, folder: &str) -> Option<String> {
        let kept: Vec<&str> = path
            .split(';')
            .filter(|known| !is_same(known, folder))
            .collect();
        let without = kept.join(";");
        (without != path).then_some(without)
    }

    fn folders(path: &str) -> impl Iterator<Item = &str> {
        path.split(';').filter(|folder| !folder.trim().is_empty())
    }

    fn is_same(one: &str, other: &str) -> bool {
        let plain = |folder: &str| folder.trim().trim_end_matches('\\').to_lowercase();
        plain(one) == plain(other)
    }
}

#[cfg(windows)]
mod platform {
    use super::registry::{
        Key, REGISTERED_APPLICATIONS, capabilities, keys, removal, with_folder, without_folder,
    };
    use crate::config::APP_NAME;
    use anyhow::{Context, Result};
    use std::io::ErrorKind;
    use std::path::Path;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_EXPAND_SZ};
    use winreg::types::{FromRegValue as _, ToRegValue as _};
    use winreg::{RegKey, RegValue};

    /// Where Windows keeps the user's own variables.
    const ENVIRONMENT: &str = "Environment";

    /// Write everything under `root` (`HKEY_CURRENT_USER` outside the tests).
    pub fn write(root: &RegKey, exe: &Path) -> Result<()> {
        for Key { path, values } in keys(exe) {
            let (key, _) = root
                .create_subkey(&path)
                .with_context(|| format!("cannot create {path}"))?;
            for (name, value) in values {
                key.set_value(&name, &value)
                    .with_context(|| format!("cannot write {path}"))?;
            }
        }
        change_path(root, exe, with_folder)
    }

    fn gone(outcome: std::io::Result<()>, what: &str) -> Result<()> {
        match outcome {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e).with_context(|| format!("cannot delete {what}")),
        }
    }

    fn is_empty(root: &RegKey, path: &str) -> bool {
        root.open_subkey_with_flags(path, KEY_READ)
            .and_then(|key| key.query_info())
            .is_ok_and(|info| info.sub_keys == 0 && info.values == 0)
    }

    /// Take away what [`write`] wrote. The value that names the page in Default
    /// apps goes only while it still points at our key.
    pub fn erase(root: &RegKey, exe: &Path) -> Result<()> {
        let flags = KEY_SET_VALUE | KEY_READ;
        if let Ok(key) = root.open_subkey_with_flags(REGISTERED_APPLICATIONS, flags)
            && key
                .get_value::<String, _>(APP_NAME)
                .is_ok_and(|page| page == capabilities())
        {
            gone(key.delete_value(APP_NAME), REGISTERED_APPLICATIONS)?;
        }
        let removal = removal();
        for path in &removal.keys {
            gone(root.delete_subkey_all(path), path)?;
        }
        for (path, name) in &removal.values {
            if let Ok(key) = root.open_subkey_with_flags(path, KEY_SET_VALUE) {
                gone(key.delete_value(name), path)?;
            }
        }
        for path in &removal.if_empty {
            if is_empty(root, path) {
                gone(root.delete_subkey(path), path)?;
            }
        }
        change_path(root, exe, without_folder)
    }

    /// Change the user's `Path`, which keeps its type: it may name other
    /// variables.
    fn change_path(
        root: &RegKey,
        exe: &Path,
        change: fn(&str, &str) -> Option<String>,
    ) -> Result<()> {
        let folder = exe.parent().context("the program is in no folder")?;
        let (key, _) = root
            .create_subkey(ENVIRONMENT)
            .context("cannot open the user's variables")?;
        let nothing = String::new();
        let before = match key.get_raw_value("Path") {
            Ok(value) => value,
            Err(e) if e.kind() == ErrorKind::NotFound => RegValue {
                vtype: REG_EXPAND_SZ,
                ..nothing.to_reg_value()
            },
            Err(e) => return Err(e).context("cannot read the user's Path"),
        };
        // Anything but a text is left alone.
        let Ok(path) = String::from_reg_value(&before) else {
            return Ok(());
        };
        let Some(path) = change(&path, &folder.to_string_lossy()) else {
            return Ok(());
        };
        let after = RegValue {
            vtype: before.vtype.clone(),
            ..path.to_reg_value()
        };
        key.set_raw_value("Path", &after)
            .context("cannot write the user's Path")
    }

    fn user() -> RegKey {
        RegKey::predef(HKEY_CURRENT_USER)
    }

    /// Explorer reads the new types at once, and terminals opened from now on
    /// get the new `Path`.
    fn tell_windows() {
        use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
        };
        let what: Vec<u16> = "Environment\0".encode_utf16().collect();
        // SAFETY: SHCNE_ASSOCCHANGED takes no items, so both pointers are null;
        // the name of what changed outlives the call that waits for the answers.
        unsafe {
            SHChangeNotify(
                SHCNE_ASSOCCHANGED as i32,
                SHCNF_IDLIST,
                std::ptr::null(),
                std::ptr::null(),
            );
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                0,
                what.as_ptr() as isize,
                SMTO_ABORTIFHUNG,
                2000,
                std::ptr::null_mut(),
            );
        }
    }

    pub fn install(exe: &Path) -> Result<()> {
        write(&user(), exe)?;
        tell_windows();
        Ok(())
    }

    pub fn remove(exe: &Path) -> Result<()> {
        erase(&user(), exe)?;
        tell_windows();
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::super::registry::prog_id;
        use super::*;
        use crate::scratch_registry::Scratch;
        use winreg::enums::REG_SZ;

        const FOLDER: &str = r"C:\Users\Taras Melnyk\AppData\Local\Programs\textncode";

        fn exe() -> std::path::PathBuf {
            Path::new(FOLDER).join("textncode.exe")
        }

        /// Every key below one, to compare.
        fn all(root: &RegKey, path: &str) -> Vec<String> {
            let Ok(key) = root.open_subkey_with_flags(path, KEY_READ) else {
                return Vec::new();
            };
            let mut found = vec![path.to_string()];
            for name in key.enum_keys().flatten() {
                found.extend(all(root, &format!(r"{path}\{name}")));
            }
            found
        }

        #[test]
        fn writing_and_erasing_leaves_the_registry_as_it_was() {
            let scratch = Scratch::new("round-trip");
            let root = &scratch.root;
            root.create_subkey(r"Software\Classes").unwrap();
            let (environment, _) = root.create_subkey(ENVIRONMENT).unwrap();
            environment.set_value("Path", &r"C:\tools").unwrap();
            let before = all(root, "Software");
            write(root, &exe()).unwrap();
            write(root, &exe()).unwrap();
            let value = |path: &str, name: &str| {
                let key = root.open_subkey_with_flags(path, KEY_READ).unwrap();
                key.get_value::<String, _>(name).unwrap()
            };
            let open = format!(r"Software\Classes\{}\shell\open\command", prog_id("rs"));
            assert_eq!(value(&open, ""), format!("\"{}\" \"%1\"", exe().display()));
            let menu = format!(r"Software\Classes\Directory\Background\shell\{APP_NAME}");
            assert_eq!(value(&menu, ""), r"Open in text\ncode");
            assert_eq!(value(REGISTERED_APPLICATIONS, APP_NAME), capabilities());
            assert_eq!(value(ENVIRONMENT, "Path"), format!(r"C:\tools;{FOLDER}"));
            erase(root, &exe()).unwrap();
            assert_eq!(value(ENVIRONMENT, "Path"), r"C:\tools");
            let after = all(root, "Software");
            // The list of registered apps is the system's own and is always there.
            let after: Vec<_> = after
                .into_iter()
                .filter(|path| path != REGISTERED_APPLICATIONS)
                .collect();
            assert_eq!(after, before);
            erase(root, &exe()).unwrap();
        }

        #[test]
        fn entries_of_others_stay() {
            let scratch = Scratch::new("others");
            let root = &scratch.root;
            let (listed, _) = root
                .create_subkey(r"Software\Classes\.md\OpenWithProgids")
                .unwrap();
            listed.set_value("Typora.md", &"").unwrap();
            root.create_subkey(r"Software\Classes\*\shell\Other")
                .unwrap();
            let (registered, _) = root.create_subkey(REGISTERED_APPLICATIONS).unwrap();
            let other = r"Software\Other\Capabilities".to_string();
            write(root, &exe()).unwrap();
            // Another program has taken the name meanwhile.
            registered.set_value(APP_NAME, &other).unwrap();
            erase(root, &exe()).unwrap();
            let names: Vec<String> = listed.enum_values().map(|value| value.unwrap().0).collect();
            assert_eq!(names, ["Typora.md"]);
            assert!(root.open_subkey(r"Software\Classes\*\shell\Other").is_ok());
            assert_eq!(registered.get_value::<String, _>(APP_NAME).unwrap(), other);
        }

        #[test]
        fn the_path_keeps_its_type() {
            let scratch = Scratch::new("path");
            let root = &scratch.root;
            let kind = |root: &RegKey| {
                let key = root.open_subkey(ENVIRONMENT).unwrap();
                key.get_raw_value("Path").unwrap().vtype
            };
            change_path(root, &exe(), with_folder).unwrap();
            assert_eq!(kind(root), REG_EXPAND_SZ);
            let (key, _) = root.create_subkey(ENVIRONMENT).unwrap();
            key.set_value("Path", &"").unwrap();
            change_path(root, &exe(), with_folder).unwrap();
            assert_eq!(kind(root), REG_SZ);
            key.set_value("Path", &7_u32).unwrap();
            change_path(root, &exe(), with_folder).unwrap();
            assert_eq!(key.get_value::<u32, _>("Path").unwrap(), 7);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::registry::*;
    use super::*;
    use crate::config::APP_NAME;
    use std::path::Path;

    #[test]
    fn every_type_is_named_once_and_gets_no_default() {
        let types = types();
        let mut extensions: Vec<_> = types.iter().map(|known| known.0).collect();
        extensions.sort_unstable();
        let count = extensions.len();
        extensions.dedup();
        assert_eq!(extensions.len(), count);
        assert!(types.contains(&("rs", "Rust file".into())));
        assert!(types.contains(&("csv", "CSV file".into())));
        let keys = keys(Path::new(r"C:\x\textncode.exe"));
        // Nothing writes the default value of an extension's own key.
        let own = |key: &Key| key.path.ends_with(r"\.rs");
        assert!(!keys.iter().any(own));
        let menus = keys.iter().filter(|key| key.path.ends_with(r"\command"));
        let words = menus.filter(|key| key.values[0].1.ends_with("\"%V\""));
        assert_eq!(words.count(), 1);
        let compare = keys
            .iter()
            .find(|key| {
                key.path
                    .ends_with(&format!(r"\Directory\shell\{APP_NAME}.compare\command"))
            })
            .expect("a folder can be compared");
        assert!(compare.values[0].1.contains("--compare \"%1\""));
    }

    #[test]
    fn everything_that_is_written_can_be_taken_away() {
        let removal = removal();
        for key in keys(Path::new(r"C:\x\textncode.exe")) {
            let inside =
                |whole: &String| key.path == *whole || key.path.starts_with(&format!(r"{whole}\"));
            let value = (key.path.clone(), key.values[0].0.clone());
            assert!(
                removal.keys.iter().any(inside)
                    || removal.values.contains(&value)
                    || key.path == REGISTERED_APPLICATIONS,
                "{} stays",
                key.path
            );
        }
        // A child goes before its parent, or the parent is never empty.
        let at = |path: &str| removal.if_empty.iter().position(|known| known == path);
        assert!(at(r"Software\Classes\.rs\OpenWithProgids") < at(r"Software\Classes\.rs"));
        assert!(at(r"Software\Classes\Directory\shell") < at(r"Software\Classes\Directory"));
    }

    #[test]
    fn a_folder_joins_the_path_once() {
        let folder = r"C:\Programs\textncode";
        let joined = with_folder(r"C:\a;C:\b;", folder).unwrap();
        assert_eq!(joined, r"C:\a;C:\b;C:\Programs\textncode");
        assert_eq!(with_folder(&joined, r"c:\programs\TEXTNCODE\"), None);
        assert_eq!(with_folder("", folder).unwrap(), folder);
        assert_eq!(without_folder(&joined, folder).unwrap(), r"C:\a;C:\b");
        assert_eq!(without_folder(r"C:\a;;C:\b", folder), None);
        assert_eq!(without_folder(folder, folder).unwrap(), "");
    }

    /// The macOS app gets its document types from Cargo.toml.
    #[test]
    fn the_document_types_of_the_mac_app_are_the_same_list() {
        let manifest = include_str!("../Cargo.toml");
        let list = manifest.split("file-associations = [").nth(1).unwrap();
        let list = list.split("extensions = [").nth(1).unwrap();
        let named: Vec<&str> = list[..list.find(']').unwrap()]
            .split(',')
            .map(|item| item.trim().trim_matches('"'))
            .filter(|item| !item.is_empty())
            .collect();
        let known: Vec<&str> = types().into_iter().map(|known| known.0).collect();
        assert_eq!(named, known);
    }
}

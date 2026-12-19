//! Which icon a file or a folder has: Material Icon Theme, packed by
//! `scripts/pack-file-icons.mjs`. An icon is known by its name, "rust".

use serde::Deserialize;
use std::collections::HashMap;
use std::sync::LazyLock;

type Names = HashMap<String, String>;

#[derive(Deserialize)]
struct Pack {
    /// The drawings by their names.
    icons: HashMap<String, String>,
    /// An open folder by its closed one.
    open: Names,
    #[serde(flatten)]
    dark: Map,
    /// What looks different on a light ground.
    light: Map,
}

#[derive(Deserialize)]
struct Map {
    files: Names,
    extensions: Names,
    folders: Names,
}

static PACK: LazyLock<Pack> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../assets/file-icons.json")).expect("the pack is valid")
});

/// The drawing of an icon.
pub fn svg(icon: &str) -> Option<&'static str> {
    PACK.icons.get(icon).map(String::as_str)
}

pub fn of_file(name: &str, light: bool) -> &'static str {
    let name = name.to_lowercase();
    find(light, |map| {
        map.files.get(&name).or_else(|| {
            // "config.test.ts" is asked for as "test.ts", then as "ts".
            name.match_indices('.')
                .find_map(|(at, _)| map.extensions.get(&name[at + 1..]))
        })
    })
    .unwrap_or("file")
}

pub fn of_folder(name: &str, open: bool, light: bool) -> &'static str {
    let name = name.to_lowercase();
    let icon = find(light, |map| map.folders.get(&name)).unwrap_or("folder");
    if open {
        PACK.open.get(icon).map_or(icon, String::as_str)
    } else {
        icon
    }
}

fn find(light: bool, by: impl Fn(&'static Map) -> Option<&'static String>) -> Option<&'static str> {
    let own = light.then(|| by(&PACK.light)).flatten();
    own.or_else(|| by(&PACK.dark)).map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_known_by_its_name_and_then_by_its_extension() {
        assert_eq!(of_file("package.json", false), "nodejs");
        assert_eq!(of_file("tsconfig.build.json", false), "tsconfig");
        assert_eq!(of_file("main.RS", false), "rust");
        assert_eq!(of_file("page.vue", false), "vue");
        assert_eq!(of_file(".gitignore", false), "git");
        assert_eq!(of_file("nothing-known", false), "file");
        assert_eq!(of_file("a.test.ts", false), "test-ts");
    }

    #[test]
    fn a_folder_is_closed_or_open() {
        assert_eq!(of_folder("src", false, false), "folder-src");
        assert_eq!(of_folder("SRC", true, false), "folder-src-open");
        assert_eq!(of_folder("harbor", true, false), "folder-open");
    }

    #[test]
    fn every_icon_that_is_named_is_there() {
        for map in [&PACK.dark, &PACK.light] {
            for icon in map.files.values().chain(map.extensions.values()) {
                assert!(svg(icon).is_some(), "{icon}");
            }
            for icon in map.folders.values() {
                assert!(svg(icon).is_some() && svg(&PACK.open[icon]).is_some());
            }
        }
        for icon in ["file", "folder", "folder-open"] {
            assert!(svg(icon).unwrap().starts_with("<svg"));
        }
        assert!(svg("klingon").is_none());
    }

    #[test]
    fn a_light_ground_has_drawings_of_its_own() {
        let (name, icon) = PACK.light.files.iter().next().unwrap();
        assert_eq!(of_file(name, true), icon);
        assert_eq!(of_file("main.rs", true), "rust");
    }
}

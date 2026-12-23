//! The app's own icons (passport, "Icons"), and the component library's for its
//! controls.

use crate::files::icons;
use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

/// The logo, for About.
pub const LOGO: &str = "logo.svg";

macro_rules! icons {
    ($($name:literal,)*) => {
        const ICONS: &[(&str, &[u8])] = &[
            $((concat!("own/", $name, ".svg"), include_bytes!(concat!("../assets/icons/", $name, ".svg"))),)*
        ];
    };
}

// Drawn on the 16 grid with lines of 1.5 and round ends.
icons![
    "branch",
    "check",
    "chevron-down",
    "chevron-left",
    "chevron-right",
    "close",
    "cloud",
    "collapse",
    "commit",
    "copy",
    "diff",
    "down",
    "eye",
    "fetch",
    "file",
    "files",
    "folder",
    "graph",
    "list",
    "menu",
    "minus",
    "more",
    "new-file",
    "new-folder",
    "note",
    "open-file",
    "panel-below",
    "panel-right",
    "person",
    "play",
    "plus",
    "preview",
    "pull",
    "push",
    "reflog",
    "refresh",
    "repository",
    "ring",
    "ring-arc",
    "scripts",
    "search",
    "settings",
    "sync",
    "tag",
    "tree",
    "undo",
    "up",
    "window-maximize",
    "window-minimize",
    "window-restore",
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == LOGO {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/logo.svg"))));
        }
        // The icons of files come from their own pack (`files::icons`).
        if let Some(name) = path
            .strip_prefix("files/")
            .and_then(|name| name.strip_suffix(".svg"))
        {
            return Ok(icons::svg(name).map(|svg| Cow::Borrowed(svg.as_bytes())));
        }
        match ICONS.iter().find(|(name, _)| *name == path) {
            Some((_, bytes)) => Ok(Some(Cow::Borrowed(bytes))),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut names: Vec<SharedString> = ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect();
        names.extend(gpui_kit::assets::Assets.list(path)?);
        Ok(names)
    }
}

/// The asset path of an own icon.
pub fn icon(name: &str) -> SharedString {
    let path: SharedString = format!("own/{name}.svg").into();
    debug_assert!(
        ICONS.iter().any(|(own, _)| *own == path.as_ref()),
        "no icon {name}"
    );
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_own_icon_is_drawn_on_the_16_grid_with_round_ends() {
        for (name, bytes) in ICONS {
            let svg = std::str::from_utf8(bytes).unwrap();
            assert!(svg.contains("viewBox=\"0 0 16 16\""), "{name}");
            assert!(svg.contains("stroke-linecap=\"round\""), "{name}");
            assert!(svg.contains("stroke-width=\"1.5\""), "{name}");
        }
        assert_eq!(Assets.list("own/").unwrap().len(), ICONS.len());
    }

    #[test]
    fn own_and_library_icons_are_both_served() {
        assert!(Assets.load(&icon("branch")).unwrap().is_some());
        assert!(Assets.load("icons/check.svg").unwrap().is_some());
        assert!(Assets.load(LOGO).unwrap().is_some());
        assert!(Assets.load("files/rust.svg").unwrap().is_some());
        assert!(Assets.load("files/klingon.svg").unwrap().is_none());
    }
}

//! The menus: the system's menu bar on macOS, the button in the title bar on
//! Windows. Both hold the same commands.

use super::command::{Cmd, Run};
use crate::text::lines::LineCommand as L;
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::*;

#[cfg(target_os = "macos")]
gpui_kit::actions!(textncode, [HideApp, HideOtherApps, ShowAllApps]);

/// The menus with their commands; `None` is a line between them.
#[rustfmt::skip]
const MENUS: &[(&str, &[Option<Cmd>])] = &[
    ("File", &[
        Some(Cmd::NewFile), Some(Cmd::NewWindow), None,
        Some(Cmd::OpenFile), Some(Cmd::OpenFolder), Some(Cmd::OpenFolderAside), Some(Cmd::CloseFolder), None,
        Some(Cmd::Save), Some(Cmd::SaveAs), Some(Cmd::SaveAll), None,
        Some(Cmd::CloseTab), Some(Cmd::ReopenTab),
    ]),
    ("Edit", &[
        Some(Cmd::Undo), Some(Cmd::Redo), None,
        Some(Cmd::Cut), Some(Cmd::Copy), Some(Cmd::Paste), Some(Cmd::PasteIndented), None,
        Some(Cmd::Line(L::Comment)), Some(Cmd::Line(L::Duplicate)), Some(Cmd::Line(L::MoveUp)),
        Some(Cmd::Line(L::MoveDown)), Some(Cmd::Line(L::Join)), Some(Cmd::Line(L::Delete)), None,
        Some(Cmd::Line(L::Sort)), Some(Cmd::Line(L::Unique)), Some(Cmd::Line(L::TrimTrailing)), Some(Cmd::SplitTag),
    ]),
    ("Selection", &[
        Some(Cmd::SelectAll), Some(Cmd::SelectLine), Some(Cmd::SelectBlock), None,
        Some(Cmd::AddNext), Some(Cmd::SkipNext), Some(Cmd::AddAll), Some(Cmd::SplitSelection),
    ]),
    ("Find", &[
        Some(Cmd::Find), Some(Cmd::Replace), Some(Cmd::FindNext), Some(Cmd::FindPrevious), None,
        Some(Cmd::FindInProject), Some(Cmd::ReplaceInProject), None,
        Some(Cmd::GoToFile), Some(Cmd::GoToSymbol), Some(Cmd::GoToProjectSymbol), Some(Cmd::GoToLine), Some(Cmd::ExpandToBracket), None,
        Some(Cmd::GoToDefinition), Some(Cmd::FindUses), Some(Cmd::Back), Some(Cmd::Forward), None,
        Some(Cmd::CompareClipboard),
    ]),
    ("View", &[
        Some(Cmd::Palette), Some(Cmd::RunScript), Some(Cmd::Preview), Some(Cmd::PreviewAside), None,
        Some(Cmd::ToggleSidebar), Some(Cmd::ToggleStatusBar), Some(Cmd::Split), Some(Cmd::SplitDown), Some(Cmd::MoveToOther), None,
        Some(Cmd::Wrap), Some(Cmd::Minimap), Some(Cmd::Whitespace), Some(Cmd::FoldAll), Some(Cmd::UnfoldAll), None,
        Some(Cmd::ZoomIn), Some(Cmd::ZoomOut), Some(Cmd::ZoomReset),
    ]),
    ("Git", &[
        Some(Cmd::Repositories), Some(Cmd::Clone), None,
        Some(Cmd::History), Some(Cmd::FileHistory), Some(Cmd::LineHistory), Some(Cmd::DiffFile), Some(Cmd::Blame), Some(Cmd::Reflog), None,
        Some(Cmd::Sync), Some(Cmd::Fetch), Some(Cmd::Pull), Some(Cmd::Push), None,
        Some(Cmd::Commit), Some(Cmd::UndoCommit), None,
        Some(Cmd::SwitchBranch), Some(Cmd::NewBranch), Some(Cmd::NewBranchFrom), Some(Cmd::DeleteBranch), Some(Cmd::MergeBranch), Some(Cmd::RebaseBranch), Some(Cmd::CherryPick), None,
        Some(Cmd::Stash), Some(Cmd::StashPop), None,
        Some(Cmd::NextChange), Some(Cmd::PreviousChange), Some(Cmd::ViewedAndOn), Some(Cmd::Viewed), Some(Cmd::AddNote), None,
        Some(Cmd::CompareBranches), Some(Cmd::CompareFileWithBranch), None,
        Some(Cmd::GitOutput),
    ]),
];

/// The menu behind the button of the title bar.
pub(super) fn window_menu() -> NativeMenu {
    let mut menu = NativeMenu::new();
    for (name, items) in MENUS {
        let mut inner = NativeMenu::new();
        for item in *items {
            inner = match item {
                Some(cmd) => inner.menu(cmd.label(), Box::new(Run(*cmd))),
                None => inner.separator(),
            };
        }
        menu = menu.submenu(*name, inner);
    }
    menu.separator()
        .menu(Cmd::Settings.label(), Box::new(Run(Cmd::Settings)))
        .menu(Cmd::CheckUpdates.label(), Box::new(Run(Cmd::CheckUpdates)))
        .menu(Cmd::About.label(), Box::new(Run(Cmd::About)))
        .separator()
        .menu(Cmd::Quit.label(), Box::new(Run(Cmd::Quit)))
}

/// Put the menus into the menu bar of macOS.
#[cfg(target_os = "macos")]
pub(super) fn install(cx: &mut App) {
    let item = |cmd: Cmd| MenuItem::action(cmd.label(), Run(cmd));
    cx.on_action(|_: &HideApp, cx| cx.hide());
    cx.on_action(|_: &HideOtherApps, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAllApps, cx| cx.unhide_other_apps());
    cx.bind_keys([
        KeyBinding::new("cmd-h", HideApp, None),
        KeyBinding::new("cmd-alt-h", HideOtherApps, None),
    ]);
    let mut menus = vec![Menu::new(crate::config::PRODUCT_NAME).items([
        item(Cmd::About),
        item(Cmd::CheckUpdates),
        MenuItem::separator(),
        item(Cmd::Settings),
        MenuItem::separator(),
        MenuItem::action("Hide", HideApp),
        MenuItem::action("Hide others", HideOtherApps),
        MenuItem::action("Show all", ShowAllApps),
        MenuItem::separator(),
        item(Cmd::Quit),
    ])];
    menus.extend(MENUS.iter().map(|(name, items)| {
        Menu::new(*name).items(
            items
                .iter()
                .map(|cmd| cmd.map_or_else(MenuItem::separator, item)),
        )
    }));
    cx.set_menus(menus);
}

#[cfg(not(target_os = "macos"))]
pub(super) fn install(_: &mut App) {}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn the_menus_hold_named_commands_once() {
        let mut seen = std::collections::HashSet::new();
        for cmd in MENUS.iter().flat_map(|(_, items)| *items).flatten() {
            assert!(!cmd.label().is_empty(), "{cmd:?}");
            assert!(seen.insert(*cmd), "{cmd:?} twice");
        }
        assert!(!window_menu().is_empty());
    }
}

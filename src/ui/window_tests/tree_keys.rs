//! The tree used with the keyboard: deleting, renaming, choosing, going from
//! row to row; undoing what was done to files, copies beside themselves, files
//! dropped from Explorer, and two files compared.

use super::*;
use crate::files::clipboard;
use crate::ui::tree_keys::TreeStep;
use gpui_kit::{ExternalPaths, FileDropEvent};

const FILES: [(&str, &str); 5] = [
    ("docs/map.md", "map"),
    ("old/b.rs", "old"),
    ("a.rs", "a"),
    ("b.rs", "b"),
    ("e.rs", "e"),
];

/// The keys that delete on this system: macOS has no Delete key of its own.
const DELETE: &str = if cfg!(target_os = "macos") {
    "cmd-backspace"
} else {
    "delete"
};
const DELETE_FOR_GOOD: &str = if cfg!(target_os = "macos") {
    "cmd-alt-backspace"
} else {
    "shift-delete"
};

impl Window {
    fn current_row(&mut self) -> Option<String> {
        self.read(|this| {
            let project = this.project.as_ref().unwrap();
            let current = this.tree.choice.current()?;
            Some(crate::files::relative(&project.folder, current))
        })
    }

    /// Press a key of this system as it is written.
    fn press(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.settle();
    }

    /// Drop files from another program on a place of the window.
    fn drop_files(&mut self, paths: Vec<PathBuf>, at: Point<Pixels>) {
        let paths = ExternalPaths(paths.into());
        self.cx.simulate_event(FileDropEvent::Entered {
            position: at,
            paths,
        });
        self.cx
            .simulate_event(FileDropEvent::Pending { position: at });
        self.cx
            .simulate_event(FileDropEvent::Submit { position: at });
        self.settle();
        self.wait(300);
    }
}

#[test]
fn delete_takes_the_chosen_rows_and_the_frame_goes_on() {
    let mut window = Window::plain("keys-delete", &FILES);
    window.choose_rows(&["tree.a.rs", "tree.e.rs"]);
    window.set(|settings| settings.confirm_delete = true);
    window.press(DELETE);
    assert!(window.is_drawn("item.a.rs") && window.is_drawn("item.e.rs"));
    window.keys("escape");
    assert!(window.path("a.rs").exists());
    window.set(|settings| settings.confirm_delete = false);
    window.press(DELETE);
    window.wait(300);
    assert!(!window.path("a.rs").exists() && !window.path("e.rs").exists());
    assert_eq!(window.current_row().as_deref(), Some("b.rs"));
    window.press(DELETE);
    window.wait(300);
    assert!(!window.path("b.rs").exists(), "the framed row goes alone");
}

#[test]
fn shift_delete_always_asks_first() {
    let mut window = Window::plain("keys-for-good", &FILES);
    window.click("tree.old");
    window.press(DELETE_FOR_GOOD);
    assert!(window.is_drawn("dialog"), "even without the setting");
    window.click("Cancel");
    assert!(window.path("old").exists());
    window.press(DELETE_FOR_GOOD);
    window.click("Delete for good");
    window.wait(300);
    assert!(!window.path("old").exists());
}

#[test]
fn f2_renames_and_ctrl_z_takes_it_back() {
    let mut window = Window::plain("keys-rename", &FILES);
    window.keys("ctrl-z");
    assert_eq!(window.notice(), "", "the keys are with the text");
    window.click("tree.docs");
    window.keys("ctrl-z");
    assert_eq!(window.notice(), "Nothing to undo in the tree");
    window.press("f2");
    window.keys("ctrl-a backspace");
    window.type_in("notes");
    window.keys("enter");
    assert!(window.path("notes/map.md").exists());
    window.click("tree.notes");
    window.keys("ctrl-z");
    assert!(window.path("docs/map.md").exists() && !window.path("notes").exists());
    assert_eq!(window.notice(), "Moved back: docs");
    window.keys("ctrl-z");
    assert_eq!(
        window.notice(),
        "Nothing to undo in the tree",
        "moving back is not undone again"
    );
}

#[test]
fn ctrl_a_chooses_every_row_that_is_shown() {
    let mut window = Window::plain("keys-all", &FILES);
    window.click("tree.old");
    window.keys("ctrl-a");
    assert_eq!(
        window.chosen_rows(),
        ["docs", "old", "old/b.rs", "a.rs", "b.rs", "e.rs"]
    );
}

#[test]
fn the_arrows_move_the_frame_and_open_folders() {
    let mut window = Window::plain("keys-arrows", &FILES);
    window.click("tree.docs");
    assert!(window.is_drawn("tree.map.md"), "the click opened it");
    window.keys("down");
    assert_eq!(window.current_row().as_deref(), Some("docs/map.md"));
    window.keys("left");
    assert_eq!(window.current_row().as_deref(), Some("docs"));
    window.keys("left");
    assert!(!window.is_drawn("tree.map.md"), "it closes");
    window.keys("right");
    assert!(window.is_drawn("tree.map.md"));
    window.keys("right");
    assert_eq!(window.current_row().as_deref(), Some("docs/map.md"));
    window.keys("shift-down");
    assert_eq!(window.chosen_rows(), ["docs/map.md", "old"]);
    window.keys("shift-down");
    assert_eq!(window.chosen_rows(), ["docs/map.md", "old", "a.rs"]);
    window.keys("down");
    assert!(window.chosen_rows().is_empty());
    window.keys("end");
    assert_eq!(window.current_row().as_deref(), Some("e.rs"));
    window.keys("home");
    assert_eq!(window.current_row().as_deref(), Some("docs"));
    window.keys("enter");
    assert!(!window.is_drawn("tree.map.md"), "Enter closes a folder");
    window.keys("end enter");
    assert_eq!(window.titles(), ["e.rs"]);
    assert!(!window.read(|this| this.tabs().next().unwrap().preview));
    window.keys("up");
    assert_eq!(
        window.current_row().as_deref(),
        Some("e.rs"),
        "the keys went to the file"
    );
    window.run(Cmd::Tree(TreeStep::Up));
    assert_eq!(window.current_row().as_deref(), Some("b.rs"));
}

#[test]
fn duplicates_and_pastes_are_undone_into_the_bin() {
    clipboard::take_over();
    let mut window = Window::plain("keys-duplicate", &FILES);
    window.act(Act::Duplicate(vec![
        window.path("a.rs"),
        window.path("docs"),
    ]));
    window.wait(300);
    assert_eq!(window.file("a copy.rs"), "a");
    assert_eq!(window.file("docs copy/map.md"), "map");
    window.update(|this, _, cx| this.undo_files(cx));
    window.wait(300);
    assert!(!window.path("a copy.rs").exists() && !window.path("docs copy").exists());
    assert!(window.notice().contains("went to the"));
    // A drag back that finds the place taken leaves the file where it is.
    window.act(Act::Move(vec![window.path("e.rs")], window.path("old")));
    std::fs::write(window.path("e.rs"), "new").unwrap();
    window.update(|this, _, cx| this.undo_files(cx));
    assert!(window.path("old/e.rs").exists());
    assert_eq!(
        window.notice(),
        "e.rs stays: its old place is taken, or it is gone"
    );
}

#[test]
fn files_dropped_from_explorer_are_copied_into_the_folder() {
    let mut window = Window::plain("keys-drop", &FILES);
    let outside = window.place.join("outside.txt");
    std::fs::write(&outside, "far").unwrap();
    let on = |window: &mut Window, row| window.place(row).center();
    let docs = on(&mut window, "tree.docs");
    window.drop_files(vec![outside.clone()], docs);
    assert_eq!(window.file("docs/outside.txt"), "far");
    assert!(outside.exists(), "a drop copies");
    let file = on(&mut window, "tree.b.rs");
    window.drop_files(vec![outside.clone()], file);
    assert!(
        window.path("outside.txt").exists(),
        "into the folder of the file"
    );
    let below = window.place("tree.e.rs").bottom_left() + point(px(40.), px(80.));
    window.drop_files(vec![outside.clone()], below);
    assert!(
        window.path("outside copy.txt").exists(),
        "beside the rows: the project"
    );
    window.update(|this, _, cx| this.undo_files(cx));
    window.wait(300);
    assert!(!window.path("outside copy.txt").exists());
}

#[test]
fn two_files_are_compared_with_what_is_typed() {
    let mut window = Window::plain("keys-compare", &FILES);
    window.open("b.rs");
    window.keys("ctrl-end");
    window.type_in("\nmore");
    let (a, b) = (window.path("a.rs"), window.path("b.rs"));
    window.act(Act::Compare(vec![a, b]));
    window.wait(600);
    let (title, new, dirty) = window.workbench.read_with(&window.cx, |this, cx| {
        match &this.active_tab().unwrap().content {
            Content::Pair(pair) => (pair.title(), pair.sides[1].text(cx), pair.sides[1].dirty),
            _ => panic!("a comparison"),
        }
    });
    assert_eq!(title, "a.rs - b.rs");
    assert_eq!(new, "b\nmore", "the unsaved text counts");
    assert!(dirty);
}

#[test]
fn a_name_that_changed_only_its_letters_goes_back() {
    let mut window = Window::plain("keys-recase", &[("map.md", "map")]);
    let names = |window: &mut Window| {
        let mut names: Vec<String> = std::fs::read_dir(&window.folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let (old, new) = (window.path("map.md"), window.path("Map.md"));
    window.update(|this, _, cx| this.rename_to(&old, &new, cx));
    assert_eq!(names(&mut window), ["Map.md"]);
    window.update(|this, _, cx| this.undo_files(cx));
    assert_eq!(names(&mut window), ["map.md"]);
}

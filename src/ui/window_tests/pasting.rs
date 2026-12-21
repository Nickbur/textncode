//! Files and folders of the tree cut, copied and pasted, with the keys and
//! from the menus.

use super::*;
use crate::files::clipboard::{self, Held};
use crate::files::copying::Carried;

const FILES: [(&str, &str); 5] = [
    ("docs/map.md", "map"),
    ("old/b.rs", "old"),
    ("a.rs", "a"),
    ("b.rs", "b"),
    ("e.rs", "e"),
];

impl Window {
    fn held(&mut self) -> Option<Held> {
        clipboard::held()
    }

    fn is_cut(&mut self, name: &str) -> bool {
        let path = self.path(name);
        self.workbench
            .read_with(&self.cx, |_, cx| super::super::pasting::is_cut(&path, cx))
    }

    fn has_keys_in_tree(&mut self) -> bool {
        self.workbench
            .update_in(&mut self.cx, |this, window, _| this.tree_has_keys(window))
    }
}

#[test]
fn the_keys_copy_chosen_files_into_the_folder_clicked_last() {
    clipboard::take_over();
    let mut window = Window::plain("paste-keys", &FILES);
    window.choose_rows(&["tree.a.rs", "tree.e.rs"]);
    assert!(window.has_keys_in_tree());
    window.keys("ctrl-c");
    let copied = vec![window.path("a.rs"), window.path("e.rs")];
    assert_eq!(
        window.held(),
        Some(Held {
            paths: copied,
            cut: false
        })
    );
    window.click("tree.docs");
    window.keys("ctrl-v");
    window.wait(300);
    assert_eq!(window.file("docs/a.rs"), "a");
    assert_eq!(
        window.chosen_rows(),
        ["docs/a.rs", "docs/e.rs"],
        "what came is shown"
    );
    window.keys("ctrl-v");
    window.wait(300);
    assert!(window.path("docs/a copy.rs").exists() && window.path("docs/e copy.rs").exists());
    // A click beside the rows pastes into the project, and a file into its folder.
    let below = window.place("tree.e.rs").bottom_left() + point(px(40.), px(80.));
    window.cx.simulate_click(below, Modifiers::none());
    window.keys("ctrl-v");
    window.wait(300);
    assert!(window.path("a copy.rs").exists());
    window.act(Act::PasteInto(window.path("old/b.rs")));
    window.wait(300);
    assert!(window.path("old/a.rs").exists());
}

#[test]
fn the_keys_stay_with_the_text_after_a_click_in_a_file() {
    clipboard::take_over();
    let mut window = Window::plain("paste-text", &FILES);
    window.click("tree.docs");
    assert!(window.has_keys_in_tree());
    window.click("tree.a.rs");
    assert!(!window.has_keys_in_tree());
    window.keys("ctrl-a ctrl-c");
    assert_eq!(window.held(), None, "the text was copied, not the file");
    window.click("tree.docs");
    window.keys("ctrl-c");
    assert_eq!(window.held().unwrap().paths, [window.path("docs")]);
    window.keys("escape");
    assert!(
        !window.has_keys_in_tree(),
        "Escape gives them back to the file"
    );
}

#[test]
fn cut_files_fade_and_move_without_writing_over() {
    clipboard::take_over();
    let mut window = Window::plain("paste-cut", &FILES);
    window.open("e.rs");
    window.act(Act::CutFiles(vec![
        window.path("b.rs"),
        window.path("e.rs"),
    ]));
    assert!(window.is_cut("b.rs") && window.is_cut("e.rs") && !window.is_cut("a.rs"));
    window.act(Act::PasteInto(window.path("old")));
    assert_eq!(window.notice(), "b.rs is already there");
    assert_eq!(window.file("old/b.rs"), "old");
    assert!(window.path("b.rs").exists() && window.path("old/e.rs").exists());
    assert_eq!(window.held(), None, "the clipboard is emptied");
    assert!(!window.is_cut("b.rs"));
    let moved = window.path("old/e.rs");
    assert!(window.read(|this| this.tabs().any(|tab| tab.path() == Some(moved.as_path()))));
    assert_eq!(window.chosen_rows(), ["old/e.rs"]);
    // Pasted where it is already, nothing happens.
    window.act(Act::CutFiles(vec![window.path("a.rs")]));
    window.act(Act::PasteInto(window.folder.clone()));
    assert!(window.path("a.rs").exists());
}

#[test]
fn a_cut_ends_with_escape_and_with_another_clipboard() {
    clipboard::take_over();
    let mut window = Window::plain("paste-escape", &FILES);
    window.act(Act::CutFiles(vec![window.path("a.rs")]));
    window.keys("escape");
    assert!(!window.is_cut("a.rs") && window.held().is_none());
    window.act(Act::CutFiles(vec![window.path("a.rs")]));
    window.update(|this, _, cx| this.check_cut(cx));
    assert!(window.is_cut("a.rs"), "the clipboard still holds it");
    clipboard::take_over();
    window.update(|this, _, cx| this.check_cut(cx));
    assert!(!window.is_cut("a.rs"));
    window.act(Act::PasteInto(window.path("docs")));
    assert_eq!(window.notice(), "The clipboard holds no files");
}

#[test]
fn a_folder_is_copied_beside_itself_but_never_into_itself() {
    clipboard::take_over();
    let mut window = Window::plain("paste-itself", &FILES);
    std::fs::create_dir(window.path("docs/deep")).unwrap();
    window.act(Act::CopyFiles(vec![window.path("docs")]));
    window.act(Act::PasteInto(window.path("docs")));
    window.wait(300);
    assert_eq!(window.file("docs copy/map.md"), "map");
    window.act(Act::PasteInto(window.path("docs/deep")));
    window.wait(300);
    assert_eq!(window.notice(), "A folder can't go into itself: docs");
    assert!(!window.path("docs/deep/docs").exists());
    std::fs::remove_file(window.path("docs/map.md")).unwrap();
    window.act(Act::CopyFiles(vec![window.path("docs/map.md")]));
    window.act(Act::PasteInto(window.path("old")));
    assert_eq!(window.notice(), "map.md is not there any more");
}

#[test]
fn what_lies_on_another_drive_is_copied_and_then_deleted() {
    clipboard::take_over();
    let mut window = Window::plain("paste-far", &FILES);
    window.open("a.rs");
    let (a, old) = (window.path("a.rs"), window.path("old"));
    window.update(|this, _, cx| this.carry(vec![a, old.clone()], Some(old), true, cx));
    window.wait(300);
    assert!(!window.path("a.rs").exists() && window.path("old/a.rs").exists());
    assert_eq!(
        window.notice(),
        "Couldn't move old: it can't go into itself"
    );
    let moved = window.path("old/a.rs");
    assert!(window.read(|this| this.tabs().any(|tab| tab.path() == Some(moved.as_path()))));
    let stopped = Carried {
        stopped: true,
        ..Carried::default()
    };
    window.update(|this, _, cx| this.carried(stopped, false, cx));
    assert_eq!(window.notice(), "Copying was stopped");
}

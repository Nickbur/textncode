//! Several files and folders of the tree chosen at once: with Ctrl and Shift,
//! by a hand that slips, and what is done to all of them.

use super::*;
use crate::files::removal::Kept;

const FILES: [(&str, &str); 6] = [
    ("docs/map.md", "map"),
    ("old/b.rs", "old"),
    ("old/c.rs", "old"),
    ("a.rs", "a"),
    ("b.rs", "b"),
    ("e.rs", "e"),
];

impl Window {
    /// What Ctrl is on Windows and Cmd on macOS.
    pub(super) fn ctrl(&mut self) -> Modifiers {
        self.app.read(Modifiers::secondary_key)
    }

    pub(super) fn click_with(&mut self, selector: &'static str, keys: Modifiers) {
        let at = self.place(selector).center();
        self.cx.simulate_click(at, keys);
        self.settle();
    }

    /// Choose rows one after the other with Ctrl held.
    pub(super) fn choose_rows(&mut self, rows: &[&'static str]) {
        let ctrl = self.ctrl();
        for row in rows {
            self.click_with(row, ctrl);
        }
    }

    /// Press on a row, go to another one and let go there.
    fn carry(&mut self, from: &'static str, to: &'static str, keys: Modifiers) {
        let (from, to) = (self.place(from).center(), self.place(to).center());
        self.cx.simulate_mouse_down(from, MouseButton::Left, keys);
        for at in [from + point(px(6.), px(0.)), to] {
            self.cx.simulate_event(MouseMoveEvent {
                position: at,
                pressed_button: Some(MouseButton::Left),
                modifiers: keys,
            });
            self.settle();
        }
        self.cx.simulate_mouse_up(to, MouseButton::Left, keys);
        self.settle();
    }

    /// The chosen rows from the top down.
    pub(super) fn chosen_rows(&mut self) -> Vec<String> {
        self.read(|this| {
            let project = this.project.as_ref().unwrap();
            let rows = project.tree.rows().into_iter();
            rows.filter(|row| this.tree.choice.has(&row.path))
                .map(|row| crate::files::relative(&project.folder, &row.path))
                .collect()
        })
    }
}

#[test]
fn rows_are_chosen_with_ctrl_and_a_plain_click_ends_it() {
    let mut window = Window::plain("choosing", &FILES);
    window.click("tree.a.rs");
    window.choose_rows(&["tree.e.rs", "tree.docs"]);
    assert_eq!(window.chosen_rows(), ["docs", "a.rs", "e.rs"]);
    assert_eq!(window.titles(), ["a.rs"], "choosing opens nothing");
    assert!(!window.is_drawn("tree.map.md"));
    window.choose_rows(&["tree.a.rs"]);
    assert_eq!(
        window.chosen_rows(),
        ["docs", "e.rs"],
        "the second one takes it out"
    );
    // The arrow opens a folder and leaves the choice alone, with a key too.
    window.choose_rows(&["arrow.docs"]);
    assert!(window.is_drawn("tree.map.md"));
    window.choose_rows(&["tree.map.md"]);
    assert_eq!(window.chosen_rows(), ["docs", "docs/map.md", "e.rs"]);
    window.click("arrow.docs");
    assert_eq!(
        window.chosen_rows(),
        ["docs", "e.rs"],
        "nobody sees the map"
    );
    window.click("tree.b.rs");
    assert!(window.chosen_rows().is_empty());
    assert!(window.titles().contains(&"b.rs".to_string()));
}

#[test]
fn shift_chooses_the_rows_between() {
    let mut window = Window::plain("choosing-shift", &FILES);
    window.click("tree.b.rs");
    window.click_with("tree.docs", Modifiers::shift());
    assert_eq!(window.chosen_rows(), ["docs", "old", "a.rs", "b.rs"]);
    window.click_with("tree.e.rs", Modifiers::shift());
    assert_eq!(window.chosen_rows(), ["b.rs", "e.rs"]);
    assert_eq!(window.titles(), ["b.rs"]);
}

#[test]
fn a_choice_ends_with_escape_beside_the_rows_and_with_another_file() {
    let mut window = Window::plain("choosing-ends", &FILES);
    window.open("a.rs");
    window.open("b.rs");
    let choose = |window: &mut Window| {
        window.choose_rows(&["tree.docs", "tree.e.rs"]);
        assert_eq!(window.chosen_rows(), ["docs", "e.rs"], "not the open file");
    };
    choose(&mut window);
    window.keys("escape");
    assert!(window.chosen_rows().is_empty());
    choose(&mut window);
    let below = window.place("tree.e.rs").bottom_left() + point(px(40.), px(60.));
    window.cx.simulate_click(below, Modifiers::none());
    window.settle();
    assert!(window.chosen_rows().is_empty());
    choose(&mut window);
    window.click("tab.a.rs");
    assert!(window.chosen_rows().is_empty());
    choose(&mut window);
    // Out of sight it does not stand in the way of the text.
    window.run(Cmd::ShowSearch);
    window.keys("escape");
    assert_eq!(window.read(|this| this.tree.choice.len()), 2);
}

#[test]
fn a_hand_that_slips_moves_nothing() {
    let mut window = Window::plain("choosing-slips", &FILES);
    let ctrl = window.ctrl();
    window.carry("tree.e.rs", "tree.docs", ctrl);
    assert!(window.path("e.rs").exists() && !window.path("docs/e.rs").exists());
    assert_eq!(window.chosen_rows(), ["e.rs"]);
    window.carry("tree.b.rs", "tree.docs", Modifiers::shift());
    assert!(window.path("b.rs").exists());
    assert_eq!(window.chosen_rows(), ["b.rs", "e.rs"]);
}

#[test]
fn dragging_one_chosen_row_moves_all() {
    let mut window = Window::plain("choosing-moves", &FILES);
    window.open("b.rs");
    window.choose_rows(&["tree.a.rs", "tree.b.rs", "tree.docs"]);
    window.set(|settings| settings.confirm_move = true);
    window.carry("tree.a.rs", "tree.old", Modifiers::none());
    for item in ["item.docs", "item.a.rs", "item.b.rs"] {
        assert!(window.is_drawn(item), "{item} is in the question");
    }
    window.click("Move");
    assert_eq!(window.notice(), "b.rs is already there");
    assert_eq!(window.file("old/b.rs"), "old", "nothing is written over");
    assert!(window.path("b.rs").exists());
    assert!(window.path("old/docs/map.md").exists() && window.path("old/a.rs").exists());
    assert_eq!(
        window.chosen_rows(),
        ["old/docs", "old/a.rs", "b.rs"],
        "they can be dragged back at once"
    );
    // A row that is not chosen goes alone, and a folder never into itself.
    window.set(|settings| settings.confirm_move = false);
    window.carry("tree.e.rs", "tree.docs", Modifiers::none());
    assert!(window.path("old/docs/e.rs").exists() && window.path("old/a.rs").exists());
    window.carry("tree.b.rs", "tree.docs", Modifiers::none());
    assert_eq!(window.file("old/docs/b.rs"), "b");
    assert!(window.path("old/docs/a.rs").exists());
    let moved = window.path("old/docs/b.rs");
    assert!(window.read(|this| this.tabs().any(|tab| tab.path() == Some(moved.as_path()))));
    window.keys("ctrl-z");
    assert!(
        window.path("b.rs").exists(),
        "the keys are with the tree after a drag"
    );
}

#[test]
fn several_files_are_opened_and_deleted_together() {
    let mut window = Window::plain("choosing-deletes", &FILES);
    window.choose_rows(&["tree.a.rs", "tree.e.rs"]);
    let path = window.path("e.rs");
    let files = window.read(|this| this.with_chosen(&path));
    assert_eq!(files, [window.path("a.rs"), window.path("e.rs")]);
    let other = window.path("b.rs");
    let alone = window.read(|this| this.with_chosen(&other));
    assert_eq!(alone, [other], "it is not chosen");
    window.act(Act::OpenAll(files.clone()));
    let mut titles = window.titles();
    titles.sort();
    assert_eq!(titles, ["a.rs", "e.rs"]);
    assert!(window.chosen_rows().is_empty());
    let all = vec![files[0].clone(), files[1].clone(), window.path("old")];
    window.set(|settings| settings.confirm_delete = true);
    window.act(Act::Delete(all.clone()));
    assert!(window.is_drawn("item.old") && window.is_drawn("item.a.rs"));
    window.click("Delete");
    assert!(all.iter().all(|path| !path.exists()) && window.path("b.rs").exists());
    assert_eq!(
        window.tab(|tab, _| tab.trouble.clone()),
        Some(Trouble::Deleted)
    );
}

#[test]
fn one_question_names_everything_the_bin_does_not_take() {
    let mut window = Window::plain("choosing-for-good", &FILES);
    let kept = |window: &Window| {
        vec![
            (window.path("docs"), Kept::InUse),
            (window.path("a.rs"), Kept::TooLarge),
            (window.path("b.rs"), Kept::Forbidden),
            (window.path("e.rs"), Kept::Forbidden),
            (window.path("old"), Kept::NoBin),
            (window.path("old/b.rs"), Kept::Other("no such bin".into())),
        ]
    };
    let refused = kept(&window);
    window.update(|this, _, cx| this.not_in_the_bin(refused, cx));
    assert_eq!(
        window.notice(),
        "Couldn't delete b.rs and e.rs: you have no rights to them"
    );
    assert!(window.is_drawn("item.docs: another program has something in it open"));
    let large = if cfg!(windows) {
        "item.a.rs: too large for the Recycle Bin"
    } else {
        "item.a.rs: too large for the Trash"
    };
    assert!(window.is_drawn(large));
    assert!(window.is_drawn("item.b.rs: no such bin"));
    assert!(window.is_drawn("Try again"));
    window.click("Delete for good");
    window.wait(2000);
    assert!(!window.path("docs").exists() && !window.path("old").exists());
    assert!(!window.path("a.rs").exists() && window.path("b.rs").exists());
}

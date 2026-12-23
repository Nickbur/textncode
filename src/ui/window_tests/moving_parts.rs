//! Motion (passport "Motion"): panels come in from what opened them, folds
//! open with their rows fading in, the sidebar and tabs take their place over
//! a short time, and jumps through the text glide. The other tests run under
//! reduced motion, where all of it stands at its end at once.

use super::*;
use crate::ui::motion::APPEAR;

impl Window {
    /// Motion as a person without "Reduce motion" sees it.
    fn moving(&mut self) {
        self.app.update(|cx| cx.set_reduce_motion(false));
        self.settle();
    }

    fn end_motion(&mut self) {
        self.wait(APPEAR.as_millis() as u64 + 20);
    }

    fn scrolled(&mut self) -> f64 {
        self.tab(|tab, cx| tab.editor.read(cx).scroll_y_f64())
    }
}

/// Opens a panel with `open` under reduced motion and with motion: where it
/// stands at first, and where reduced motion puts it at once.
fn coming_and_placed(
    window: &mut Window,
    open: impl Fn(&mut Window),
    close: impl Fn(&mut Window),
    panel: &'static str,
) -> (Bounds<Pixels>, Bounds<Pixels>) {
    open(window);
    let placed = window.place(panel);
    close(window);
    assert!(!window.is_drawn(panel));
    window.moving();
    open(window);
    let coming = window.place(panel);
    window.end_motion();
    assert_eq!(
        window.place(panel),
        placed,
        "it ends where reduced motion puts it"
    );
    (coming, placed)
}

#[test]
fn the_palette_comes_down_from_above() {
    let mut window = Window::project(STORE);
    let open = |window: &mut Window| window.run(Cmd::Palette);
    let close = |window: &mut Window| window.keys("escape");
    let (coming, placed) = coming_and_placed(&mut window, open, close, "palette");
    assert!(coming.top() < placed.top(), "{coming:?} {placed:?}");
    assert_eq!(coming.left(), placed.left());
}

#[test]
fn a_notice_comes_up_from_below() {
    let mut window = Window::project(STORE);
    let open = |window: &mut Window| window.update(|this, _, cx| this.notify("Saved", None, cx));
    let close = |window: &mut Window| {
        window.click("notice");
        window.wait(9000);
    };
    let (coming, placed) = coming_and_placed(&mut window, open, close, "notice");
    assert!(coming.top() > placed.top(), "{coming:?} {placed:?}");
}

#[test]
fn a_dialog_fades_in_where_it_stands() {
    let mut window = Window::project(STORE);
    let open = |window: &mut Window| window.run(Cmd::NewBranch);
    let close = |window: &mut Window| window.keys("escape");
    let (coming, placed) = coming_and_placed(&mut window, open, close, "dialog");
    assert_eq!(coming, placed);
}

#[test]
fn the_rows_of_an_opened_folder_fade_in_and_settle() {
    let mut window = Window::project("");
    window.moving();
    let fresh = |window: &mut Window, name: &str| {
        let path = window.path(name);
        window.read(|this| this.tree.fresh.borrow().of(&crate::ui::motion::key(&path)))
    };
    window.click("tree.src");
    assert!(window.is_drawn("tree.main.rs"));
    assert!(
        fresh(&mut window, "src/main.rs").is_some(),
        "it came with the fold"
    );
    assert!(
        fresh(&mut window, "README.md").is_none(),
        "it was there before"
    );
    window.end_motion();
    assert!(fresh(&mut window, "src/main.rs").is_none());
    // A folder that closes takes its rows at once.
    window.click("tree.src");
    assert!(!window.is_drawn("tree.main.rs"));
}

#[test]
fn the_sidebar_shrinks_away_and_grows_back() {
    let mut window = Window::project(STORE);
    let full = window.place("sidebar").size.width;
    window.moving();
    window.keys("ctrl-b");
    window.wait(APPEAR.as_millis() as u64 / 2);
    let shrinking = window.place("sidebar-place").size.width;
    assert!(
        shrinking < full,
        "it is on its way: {shrinking:?} of {full:?}"
    );
    window.end_motion();
    assert!(!window.is_drawn("sidebar"));
    window.keys("ctrl-b");
    let growing = window.place("sidebar-place").size.width;
    assert!(growing < full, "{growing:?} of {full:?}");
    window.end_motion();
    assert_eq!(window.place("sidebar").size.width, full);
}

#[test]
fn a_tab_grows_into_its_place_and_leaves_it_shrinking() {
    let mut window = Window::project(STORE);
    window.moving();
    window.open("README.md");
    let tab = |window: &mut Window| window.place("tab.README.md").size.width;
    let growing = tab(&mut window);
    window.end_motion();
    let grown = tab(&mut window);
    assert!(growing < grown, "{growing:?} {grown:?}");
    window.run(Cmd::CloseTab);
    let gone = |window: &mut Window| window.read(|this| this.groups[0].gone.len());
    assert_eq!(gone(&mut window), 1, "its place shrinks away");
    assert!(!window.titles().contains(&"README.md".to_string()));
    window.end_motion();
    assert_eq!(gone(&mut window), 0);
}

#[test]
fn a_jump_through_the_text_glides_and_a_step_does_not() {
    let text: String = (1..=600).map(|line| format!("line {line}\n")).collect();
    let mut window = Window::plain("glide", &[("long.txt", &text)]);
    window.open("long.txt");
    window.moving();
    let start = window.scrolled();
    window.run(Cmd::GoToLine);
    window.type_in("400");
    window.keys("enter");
    let on_the_way = window.scrolled();
    window.wait(300);
    let there = window.scrolled();
    assert_eq!(window.line(), 400);
    assert!(
        there < on_the_way && on_the_way <= start,
        "{start} {on_the_way} {there}"
    );
    // The line stands a third of the way down, as without motion.
    let row = window.tab(|tab, cx| tab.editor.read(cx).visible_row_range().unwrap());
    assert!(row.contains(&399) && row.start + 5 < 399, "{row:?}");
    // A line further on the screen is no jump.
    window.keys("down");
    window.settle();
    assert_eq!(window.scrolled(), there);
}

#[test]
fn a_match_out_of_sight_is_brought_to_a_third_of_the_screen() {
    let lines = |from: usize| (from..from + 600).map(|line| format!("line {line}\n"));
    let text: String = lines(1)
        .chain(["the needle\n".into()])
        .chain(lines(602))
        .collect();
    let mut window = Window::plain("reveal", &[("long.txt", &text)]);
    window.open("long.txt");
    window.keys("ctrl-f");
    window.type_in("needle");
    let rows = window.tab(|tab, cx| tab.editor.read(cx).visible_row_range().unwrap());
    assert!(rows.start + 5 < 600 && 600 + 5 < rows.end, "{rows:?}");
}

#[test]
fn the_files_of_a_list_of_changes_fade_in_when_it_opens() {
    use crate::ui::changes::{List, Row};
    let mut window = Window::project(STORE);
    window.run(Cmd::ShowChanges);
    window.moving();
    let name = window.names(|status| &status.changed)[0].clone();
    let file = Row::File {
        repository: 0,
        list: List::Changed,
        name,
        depth: 0,
        open: None,
    };
    let fresh =
        |window: &mut Window| window.read(|this| this.changes.fresh.borrow().of(&file.key()));
    window.choose("list.harbor.Changes");
    window.end_motion();
    assert_eq!(fresh(&mut window), None, "folded away");
    window.choose("list.harbor.Changes");
    assert!(fresh(&mut window).is_some(), "it came with the list");
    window.end_motion();
    assert_eq!(fresh(&mut window), None);
}

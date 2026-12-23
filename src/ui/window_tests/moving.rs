//! The tree in another order, the list of open files, tabs that go to a
//! window of their own.

use super::*;
use crate::settings::TreeOrder;

impl Window {
    /// The window that was opened last, as one to look into.
    fn newest(&mut self) -> (Entity<Workbench>, VisualTestContext) {
        self.wait(600);
        let handle = *self.app.windows().last().expect("a window");
        let cx = VisualTestContext::from_window(handle, &self.app);
        let workbench = self.app.update(|app| {
            handle
                .update(app, |root, _, cx| {
                    let root = root.downcast::<Root>().expect("the root of a window");
                    let view = root.read(cx).view().clone();
                    view.downcast::<Workbench>().expect("a workbench")
                })
                .expect("the window")
        });
        (workbench, cx)
    }
}

#[test]
fn the_tree_is_sorted_as_the_menu_says() {
    let mut window = Window::plain("tree-sorted", &[("b.rs", ""), ("a.txt", ""), ("c.rs", "")]);
    let names = |window: &mut Window| {
        window.read(|this| {
            let rows = this.project.as_ref().unwrap().tree.rows();
            rows.iter().map(|row| row.name.clone()).collect::<Vec<_>>()
        })
    };
    assert_eq!(names(&mut window), ["a.txt", "b.rs", "c.rs"]);
    window.act(Act::SortTree(TreeOrder::Type));
    assert_eq!(names(&mut window), ["b.rs", "c.rs", "a.txt"]);
    assert_eq!(window.settings().tree_order, TreeOrder::Type);
}

#[test]
fn open_files_are_listed_below_the_tree() {
    let mut window = Window::plain("open-files", &[("a.txt", "a"), ("b.txt", "b")]);
    assert!(!window.is_drawn("open-files"), "nothing is open");
    window.open("a.txt");
    window.open("b.txt");
    assert!(window.is_drawn("open-files") && !window.is_drawn("open.a.txt"));
    window.click("open-files");
    window.click("open.a.txt");
    assert_eq!(
        window.read(|this| this.active_tab().unwrap().title()),
        "a.txt"
    );
    window.act(Act::ShowOpenFiles);
    assert!(!window.is_drawn("open-files"));
}

#[test]
fn a_tab_goes_to_a_window_with_its_unsaved_text() {
    let mut window = Window::plain("tab-moves", &[("a.txt", "a"), ("b.txt", "b")]);
    window.open("a.txt");
    window.open("b.txt");
    window.keys("ctrl-end");
    window.type_in("erth");
    window.run(Cmd::TabToWindow);
    assert_eq!(window.titles(), ["a.txt"]);
    let (there, cx) = window.newest();
    let (text, dirty, folder) = there.read_with(&cx, |this, cx| {
        let tab = this.text().expect("the tab");
        let folder = this.project.as_ref().expect("the folder").folder.clone();
        (tab.text(cx), tab.dirty, folder)
    });
    assert_eq!((text.as_str(), dirty), ("berth", true));
    assert_eq!(folder, window.folder);
    assert_eq!(window.file("b.txt"), "b", "nothing was saved");
}

#[test]
fn what_git_shows_is_asked_for_again_in_the_new_window() {
    let mut window = Window::scenario("history");
    window.run(Cmd::History);
    window.run(Cmd::TabToWindow);
    let (there, cx) = window.newest();
    window.wait(600);
    let commits = there.read_with(&cx, |this, _| match &this.active_tab()?.content {
        Content::History(history) => Some(history.commits.len()),
        _ => None,
    });
    assert!(commits.is_some_and(|commits| commits > 1), "{commits:?}");
}

#[test]
fn a_file_dropped_on_a_tab_gives_it_its_text() {
    let mut window = Window::plain("drop-on-tab", &[("a.txt", "one\n"), ("b.txt", "two\n")]);
    window.open("a.txt");
    let path = window.path("b.txt");
    let id = window.read(|this| this.active_tab().unwrap().id);
    window.update(|this, window, cx| this.insert_files(id, &[path], window, cx));
    assert_eq!(window.text(), "two\none\n");
    let gone = window.path("gone.txt");
    window.update(|this, window, cx| this.insert_files(id, &[gone], window, cx));
    assert!(window.notice().contains("can't be read"));
    // A file of 33 MB that takes no room on the disk.
    let large = window.path("large.log");
    let file = std::fs::File::create(&large).unwrap();
    file.set_len(crate::files::disk::WHOLE + 1024 * 1024)
        .unwrap();
    window.update(|this, window, cx| this.insert_files(id, &[large], window, cx));
    assert!(window.notice().contains("too large"));
    assert_eq!(
        window.text(),
        "two
one
"
    );
}

#[test]
fn the_status_bar_tells_whether_lines_are_wrapped() {
    let mut window = Window::plain("status-wrap", &[("a.txt", "a")]);
    window.open("a.txt");
    assert!(window.settings().word_wrap);
    window.click("status.wrap");
    assert!(!window.settings().word_wrap);
}

//! Several windows at once: each with a folder of its own, files that come from
//! another launch, and quitting all of them together.

use super::*;
use crate::instance::Wish;
use crate::ui::receiving::{Quitting, receive};
use crate::ui::{restore_windows, workbenches};

impl Window {
    fn wish(&mut self, paths: &[&Path]) {
        let paths = paths.iter().map(|path| path.to_path_buf()).collect();
        self.receive(Wish::Open {
            paths,
            apart: false,
            wait: None,
        });
    }

    fn token_at(&self, name: &str) -> PathBuf {
        let token = self.path(name);
        std::fs::write(&token, "").unwrap();
        token
    }

    /// `textncode --wait` with these files; the file the launch watches.
    fn waiting(&mut self, name: &str, paths: &[&Path]) -> PathBuf {
        let token = self.token_at(name);
        self.receive(Wish::Open {
            paths: paths.iter().map(|path| path.to_path_buf()).collect(),
            apart: false,
            wait: Some(token.clone()),
        });
        token
    }

    fn receive(&mut self, wish: Wish) -> Option<Quitting> {
        let answer = self.app.update(|cx| receive(wish, cx));
        self.app.run_until_parked();
        answer
    }

    /// The folders of all windows by their names, and the titles of their tabs.
    fn windows(&mut self) -> Vec<(String, Vec<String>)> {
        self.app.update(|cx| {
            let windows = workbenches(cx);
            let mut told: Vec<_> = windows
                .iter()
                .map(|window| {
                    let window = window.read(cx);
                    let folder = window.project.as_ref().map(|project| &project.folder);
                    let name = folder.map(|folder| crate::files::name_of(folder));
                    let titles = window.tabs().map(super::super::tabs::Tab::title);
                    (name.unwrap_or_default(), titles.collect())
                })
                .collect();
            told.sort();
            told
        })
    }
}

/// Two folders beside each other, the first one open.
fn two_folders(name: &str) -> (Window, PathBuf) {
    let window = Window::plain(name, &[("a.txt", "a"), ("inner/b.txt", "b")]);
    let other = window.folder.with_file_name("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("c.txt"), "c").unwrap();
    (window, other)
}

#[test]
fn a_window_that_the_system_holds_is_not_passed_over() {
    let (mut window, _) = two_folders("receive-held");
    assert!(window.app.update(crate::ui::receiving::all_reachable));
    // While a window handles an event, as during the menu of its frame or a
    // drag of it on Windows, it can't be reached.
    let held = window.update(|_, _, cx| crate::ui::receiving::all_reachable(cx));
    assert!(!held);
    assert_eq!(window.app.update(|cx| workbenches(cx).len()), 1);
    let found = window.update(|_, _, cx| workbenches(cx).len());
    assert_eq!(found, 0, "workbenches passes the held window over");
}

#[test]
fn every_folder_has_its_window() {
    let (mut window, other) = two_folders("receive");
    window.set(|settings| settings.start_empty = false);
    let own = window.folder.clone();
    window.wish(&[&other]);
    let folders = |window: &mut Window| {
        let windows = window.windows();
        windows
            .into_iter()
            .map(|window| window.0)
            .collect::<Vec<_>>()
    };
    assert_eq!(folders(&mut window), ["other", "project"]);
    // Each folder is there already.
    window.wish(&[&own, &other]);
    assert_eq!(folders(&mut window), ["other", "project"]);
    // Files go to the window of their folder.
    window.wish(&[&own.join("inner/b.txt"), &other.join("c.txt")]);
    assert_eq!(
        window.windows(),
        [
            ("other".into(), vec!["c.txt".into()]),
            ("project".into(), vec!["b.txt".into()])
        ]
    );
    // Started once more, the program opens one more window, and a folder that
    // comes then takes it.
    window.wish(&[]);
    assert_eq!(folders(&mut window), ["", "other", "project"]);
    window.wish(&[&own.join("inner")]);
    assert_eq!(folders(&mut window), ["inner", "other", "project"]);
    window.receive(Wish::Open {
        paths: vec![own],
        apart: true,
        wait: None,
    });
    assert_eq!(folders(&mut window).len(), 4);
    assert_eq!(window.receive(Wish::RegisterTypes), None);
}

#[test]
fn a_launch_waits_until_its_tabs_are_closed() {
    let (mut window, other) = two_folders("receive-wait");
    let (own, far) = (window.path("a.txt"), other.join("c.txt"));
    let one = window.waiting("one.waits", &[&own]);
    assert_eq!(window.titles(), ["a.txt"]);
    assert_eq!(
        window.notice(),
        "Another program waits until this tab is closed"
    );
    // The tab is there already for the second launch, and it has another one.
    let two = window.waiting("two.waits", &[&own, &far]);
    assert_eq!(window.titles().len(), 2);
    assert!(one.exists() && two.exists());
    window.run(Cmd::CloseTab);
    assert!(two.exists(), "one of its tabs is open");
    window.run(Cmd::CloseTab);
    assert!(!one.exists() && !two.exists());
    // It waits on when the tab goes to a window of its own.
    let moved = window.waiting("moved.waits", &[&own]);
    let id = window.read(|this| this.active_tab().unwrap().id);
    window.act(Act::TabToWindow(id));
    window.wait(500);
    assert!(window.titles().is_empty() && moved.exists());
    let close = |cx: &mut gpui_kit::App| {
        for workbench in workbenches(cx) {
            let handle = workbench.read(cx).window;
            let _ = handle.update(cx, |_, window, cx| {
                workbench.update(cx, |this, cx| this.run(Cmd::CloseTab, window, cx));
            });
        }
    };
    window.app.update(close);
    window.app.run_until_parked();
    assert!(!moved.exists());
    // A window that is closed too early never gets the tab.
    let late = window.token_at("late.waits");
    let paths = vec![window.path("never.txt")];
    window.update(|_, _, cx| crate::ui::receiving::expect(&paths, Some(late.clone()), cx));
    window.wait(30_000);
    assert!(late.exists());
    window.wait(31_000);
    assert!(!late.exists());
    // What can't be shown has a tab as well.
    let gone = window.waiting("gone.waits", &[Path::new("C:/no/such.txt")]);
    assert!(gone.exists());
    window.run(Cmd::CloseTab);
    assert!(!gone.exists());
}

#[test]
fn the_first_launch_compares_in_the_window_it_opens() {
    let folder = Folder::new("receive-compare");
    let paths = vec![folder.write("a.rs", "a\n"), folder.write("b.rs", "b\n")];
    let data = folder.0.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let app = TestAppContext::single();
    app.update(|cx| {
        gpui_kit::init(cx);
        config::install(data, cx);
        config::update(cx, |settings| settings.fetch_seconds = 0);
        let how = crate::instance::Comparing::Now;
        let wish = Wish::Compare {
            paths,
            how,
            wait: None,
        };
        restore_windows(Vec::new(), false, Some(wish), cx);
    });
    app.run_until_parked();
    let titles = app.update(|cx| {
        let windows = workbenches(cx);
        let titles = windows.iter().map(|window| {
            let tabs = window.read(cx).tabs().map(super::super::tabs::Tab::title);
            tabs.collect::<Vec<_>>()
        });
        titles.collect::<Vec<_>>()
    });
    assert_eq!(
        titles,
        [vec!["a.rs - b.rs".to_string()]],
        "one window, no empty tab"
    );
}

#[test]
fn all_windows_come_back_with_their_folders() {
    let (mut window, other) = two_folders("receive-again");
    window.open("a.txt");
    window.type_in("typed ");
    window.wish(&[&other]);
    window.wish(&[&other.join("c.txt")]);
    window.wait(500);
    assert_eq!(window.receive(Wish::Quit), Some(Quitting::Done));
    let (data, place) = (window.data.clone(), std::mem::take(&mut window.place));
    let third = window.folder.join("inner");
    drop(window);
    let app = TestAppContext::single();
    app.update(|cx| {
        gpui_kit::init(cx);
        config::install(data.clone(), cx);
        config::update(cx, |settings| settings.fetch_seconds = 0);
        restore_windows(vec![third], false, None, cx);
    });
    app.run_until_parked();
    let told = app.update(|cx| {
        let windows = workbenches(cx);
        let mut told: Vec<_> = windows
            .iter()
            .map(|window| {
                let window = window.read(cx);
                let folder = &window.project.as_ref().unwrap().folder;
                let dirty = window.tabs().filter(|tab| tab.is_dirty()).count();
                (crate::files::name_of(folder), dirty)
            })
            .collect();
        told.sort();
        told
    });
    assert_eq!(
        told,
        [
            ("inner".into(), 0),
            ("other".into(), 0),
            ("project".into(), 1)
        ]
    );
    let _ = std::fs::remove_dir_all(place);
}

#[test]
fn quitting_asks_about_what_would_be_lost() {
    let (mut window, _) = two_folders("receive-quit");
    window.open("a.txt");
    window.type_in("typed ");
    window.set(|settings| settings.restore_unsaved = false);
    assert_eq!(window.receive(Wish::Quit), Some(Quitting::Asks));
    window.settle();
    assert!(window.is_drawn("dialog"));
    window.update(|this, window, cx| this.accept(window, cx));
    assert_eq!(window.file("a.txt"), "typed a");
    assert_eq!(window.titles(), ["a.txt"], "it comes back next time");
    assert_eq!(window.receive(Wish::Quit), Some(Quitting::Done));
}

#[test]
fn an_unfinished_merge_is_asked_about_also_when_text_is_kept() {
    let mut window = Window::scenario("conflict");
    window.update(|this, window, cx| {
        let Some(Content::Merge(merge)) = this.active_tab_mut().map(|tab| &mut tab.content) else {
            panic!("the conflict is open");
        };
        let result = merge.result.clone();
        result.update(cx, |editor, cx| editor.insert("by hand", window, cx));
    });
    assert!(window.read(|this| this.active_tab().unwrap().is_dirty()));
    assert_eq!(window.receive(Wish::Quit), Some(Quitting::Asks));
    window.settle();
    assert!(window.is_drawn("dialog"));
    assert!(!window.update(|this, _, cx| this.may_close(cx)));
}

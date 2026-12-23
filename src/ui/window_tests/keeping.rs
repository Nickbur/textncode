//! What comes back with the next run: the place of the window, messages that
//! were not used, searches.

use super::*;
use crate::window_frame::Opening;
use gpui_kit::WindowBounds;

impl Window {
    /// The same window after the program was closed and started again.
    pub(super) fn again(mut self) -> Window {
        self.wait(500);
        let (data, folder) = (self.data.clone(), self.folder.clone());
        let place = std::mem::take(&mut self.place);
        drop(self);
        let mut window = Window::open_on(data, place, Some(folder), true);
        window.wait(500);
        window
    }

    fn session(&mut self) -> crate::session::Session {
        let sessions = crate::config::sessions_dir(&self.data);
        Store::all(&sessions)[0].load().expect("a session")
    }
}

#[test]
fn a_quit_past_the_menu_still_writes_everything_down() {
    let mut window = Window::scenario("several");
    window.choose("repository.tides");
    window.click("git.message.tides");
    window.type_in("Half a mess");
    let data = window.app.update(|cx| {
        crate::ui::receiving::write_down(cx);
        config::shared(cx).read(cx).data.clone()
    });
    let folders = std::fs::read_to_string(crate::config::folders_path(&data));
    assert!(folders.unwrap().contains("Half a mess"));
}

#[test]
fn a_message_that_was_not_used_waits_for_the_next_run() {
    let mut window = Window::scenario("several");
    window.choose("repository.tides");
    window.click("git.message.tides");
    window.type_in("Half a mess");
    let mut window = window.again();
    window.choose("repository.tides");
    assert_eq!(window.message(), "Half a mess");
    window.click("git.message.tides");
    window.keys("end");
    window.type_in("age");
    window.keys("ctrl-enter");
    assert_eq!(window.message(), "");
    let mut window = window.again();
    window.choose("repository.tides");
    assert_eq!(window.message(), "", "it was used");
}

#[test]
fn a_long_first_line_is_counted() {
    let mut window = Window::scenario("changes");
    window.click("git.message.harbor");
    window.type_in(&"berth ".repeat(8));
    assert!(!window.is_drawn("git.too-long"));
    window.type_in("and one more");
    assert!(window.is_drawn("git.too-long"));
}

#[test]
fn searches_are_offered_again() {
    let mut window = Window::plain("searches", &[("a.rs", "port = pier;\n")]);
    window.keys("ctrl-shift-f");
    for query in ["port", "pier"] {
        window.keys("ctrl-a");
        window.type_in(query);
        window.keys("enter");
    }
    let mut window = window.again();
    window.keys("ctrl-shift-f");
    let query = |window: &mut Window| {
        window.workbench.read_with(&window.cx, |this, cx| {
            this.search.query.read(cx).value().to_string()
        })
    };
    assert!(window.is_drawn("recent-search.pier"));
    window.keys("up");
    assert_eq!(query(&mut window), "pier");
    window.keys("up up");
    assert_eq!(query(&mut window), "port");
    window.keys("down down");
    assert_eq!(
        query(&mut window),
        "",
        "below the newest is the empty field"
    );
    window.click("recent-search.port");
    window.wait(300);
    window.wait(100);
    assert_eq!(window.read(|this| this.search.found.len()), 1);
    // Opening a match remembers the query as well.
    window.keys("ctrl-a");
    window.type_in("por");
    window.wait(300);
    window.wait(100);
    window.click("hit.a.rs.1");
    assert_eq!(window.read(|this| this.search.recent[0].clone()), "por");
}

#[test]
fn a_window_remembers_its_place() {
    let mut window = Window::plain("place", &[("a.txt", "a")]);
    window.cx.simulate_resize(size(px(1111.), px(777.)));
    window.wait(500);
    let frame = window.session().frame.expect("the place of the window");
    assert_eq!((frame.width, frame.height), (1111., 777.));
    window.app.update(|cx| {
        let standard = size(px(1280.), px(820.));
        let place = Opening::new(Some(frame), standard, cx).bounds;
        assert!(matches!(place, WindowBounds::Windowed(bounds) if bounds.size.width == px(1111.)));
        // The next window without tabs of its own opens there, too.
        super::super::frame::install(cx);
        assert_eq!(
            super::super::frame::beside(frame),
            super::super::frame::next(cx).unwrap()
        );
    });
}

#[test]
fn what_is_kept_is_cleared_but_for_what_is_shown() {
    let mut window = Window::scenario("changes");
    window.click("git.message.harbor");
    window.type_in("Half a mess");
    window.open("README.md");
    window.type_in("unsaved ");
    window.wait(500);
    crate::remembered::change(&window.data, &window.folder.join("src"), |notes| {
        notes.searched("berth");
    });
    let killed = crate::config::sessions_dir(&window.data).join("99");
    std::fs::create_dir_all(&killed).unwrap();
    window.app.update(super::super::clear_kept);
    window.wait(500);
    let notes = |folder: &Path| crate::remembered::of(&window.data, folder);
    assert_eq!(notes(&window.folder).draft, "Half a mess");
    assert!(notes(&window.folder.join("src")).searches.is_empty());
    assert!(!killed.exists());
    let tabs = window.session().groups.concat();
    assert!(tabs.iter().any(|tab| tab.unsaved.is_some()));
}

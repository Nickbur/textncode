//! Newer versions, as the windows tell about them.

use super::*;
use crate::ui::updates::{self, Updates};
use crate::update::{Feed, SAMPLE, serve};

fn state(app: &mut TestAppContext) -> Updates {
    app.update(|cx| updates::shared(cx).read(cx).clone())
}

fn ask(app: &mut TestAppContext, feed: Feed, quiet: bool) {
    app.update(|cx| updates::ask(feed, quiet, cx));
    app.run_until_parked();
}

#[test]
fn a_newer_version_is_told_about_in_the_window_in_use() {
    let mut window = Window::project("src/main.rs");
    ask(&mut window.app, serve("0.0.1", Some(SAMPLE)), true);
    assert!(matches!(state(&mut window.app), Updates::Latest));
    assert!(window.read(|this| this.notices.is_empty()));
    let asked = window.settings().updates_asked;
    assert!(asked > 0, "the next question waits for its day");
    // Without an answer nothing is said, and it is asked again soon.
    window.set(|settings| settings.updates_asked = 0);
    ask(&mut window.app, serve("99.0.0", None), true);
    assert!(matches!(state(&mut window.app), Updates::Latest));
    assert!(window.read(|this| this.notices.is_empty()));
    assert_eq!(window.settings().updates_asked, 0);

    ask(&mut window.app, serve("99.0.0", Some(SAMPLE)), true);
    let said = window.read(|this| this.notices.last().map(|notice| notice.text.clone()));
    assert_eq!(said.as_deref(), Some(r"text\ncode 99.0.0 is out"));
    // This copy was not put here by the installer.
    window.click("Download page");
    let page = window.app.opened_url().expect("a page is opened");
    assert!(page.ends_with("/releases/tag/v99.0.0"), "{page}");
}

#[test]
fn settings_ask_and_tell_what_came_of_it() {
    let mut settings = SettingsOf::new("settings-updates");
    settings.click("Look for a newer version");
    assert!(!settings.now().updates);
    assert!(settings.cx.debug_bounds("Check now").is_some());
    ask(&mut settings.app, serve("1.0.0", None), false);
    let Updates::Failed(why) = state(&mut settings.app) else {
        panic!("there is no release")
    };
    assert_eq!(why, "GitHub has no release to compare with");
    ask(&mut settings.app, serve("99.0.0", Some(SAMPLE)), false);
    settings.cx.run_until_parked();
    assert!(settings.cx.debug_bounds("Check now").is_none());
    settings.click("Download page");
    assert!(settings.app.opened_url().is_some());
}

#[test]
fn unsaved_text_that_nothing_keeps_is_settled_before_an_update() {
    let mut window = Window::project("src/main.rs");
    ask(
        &mut window.app,
        serve("99.0.0", Some(b"not what was signed")),
        false,
    );
    let install = |window: &mut Window| {
        window.app.update(updates::install);
        window.app.run_until_parked();
        state(&mut window.app)
    };
    window.set(|settings| settings.restore_unsaved = false);
    window.type_in("// typed ");
    let Updates::Found(_, Some(why)) = install(&mut window) else {
        panic!("the text would be lost")
    };
    assert_eq!(why, "Save your files first");
    window.set(|settings| settings.restore_unsaved = true);
    // Nothing is put in place that our key has not signed.
    let Updates::Failed(why) = install(&mut window) else {
        panic!("the download was changed on its way")
    };
    assert!(why.contains("isn't signed with our key"), "{why}");
}

#[test]
fn a_quit_that_is_refused_brings_the_update_button_back() {
    let mut window = Window::project("src/main.rs");
    ask(&mut window.app, serve("99.0.0", Some(SAMPLE)), false);
    let Updates::Found(found, _) = state(&mut window.app) else {
        panic!("99.0.0 is newer")
    };
    // Typed while the download ran, with nothing to keep it.
    window.set(|settings| settings.restore_unsaved = false);
    window.type_in("// typed ");
    window.app.update(|cx| updates::leave(found, cx));
    window.settle();
    assert!(window.is_drawn("dialog"));
    let Updates::Found(_, Some(why)) = state(&mut window.app) else {
        panic!("the button is there again")
    };
    assert_eq!(why, "Save your files first");
}

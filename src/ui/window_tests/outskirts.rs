//! What stands around the text: the width of the sidebar, the status bar, and
//! what they tell about the file.

use super::*;
use crate::ui::diff_sides::Source;

#[test]
fn every_window_keeps_the_width_of_its_sidebar() {
    let mut window = Window::plain("edge-width", &[("a.txt", "a\n")]);
    let edge = window.place("sidebar").right();
    let middle = window.place("sidebar").center().y;
    window.drag(point(edge, middle), point(edge + px(80.), middle));
    let wide = window.place("sidebar").size.width;
    assert!(wide > px(320.), "{wide:?}");
    // Another window has made its own narrow in the meantime.
    window.set(|settings| settings.sidebar_width = 210.);
    let mut window = window.again();
    assert_eq!(window.place("sidebar").size.width, wide);
}

#[test]
fn the_status_bar_is_put_away_and_comes_when_it_is_needed() {
    let mut window = Window::plain("edge-status", &[("a.txt", "a\n")]);
    window.open("a.txt");
    assert!(window.is_drawn("status.position"));
    window.run(Cmd::ToggleStatusBar);
    assert!(!window.is_drawn("status.position"));
    assert!(window.notice().starts_with("The status bar is hidden"));
    let mut window = window.again();
    assert!(!window.is_drawn("status.position"), "it stays away");
    // Long work has its Stop button there.
    let job = window.update(|this, _, cx| this.begin_working("Copying a.txt", cx));
    assert!(window.is_drawn("status.working"));
    window.update(|this, _, cx| this.done_working(&job, cx));
    assert!(!window.is_drawn("status.position"));
    window.run(Cmd::ToggleStatusBar);
    assert!(window.is_drawn("status.position"));
}

#[test]
fn a_merge_that_waits_brings_the_status_bar_back() {
    let mut window = Window::scenario("conflict");
    window.run(Cmd::ToggleStatusBar);
    assert!(window.update(|this, _, cx| this.status_hidden && this.shows_status_bar(cx)));
    window.git(&["merge", "--abort"]);
    window.update(|this, _, cx| this.find_repositories(cx));
    window.wait(500);
    assert!(!window.update(|this, _, cx| this.shows_status_bar(cx)));
}

#[test]
fn a_file_behind_a_link_says_where_it_lies() {
    let mut window = Window::plain("edge-link", &[("real/a.txt", "a\n")]);
    let (real, link) = (window.path("real"), window.path("link"));
    #[cfg(windows)]
    {
        // A junction needs no rights of its own, as a link would.
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([&link, &real])
            .output()
            .unwrap();
        assert!(made.status.success());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&real, &link).unwrap();
    window.open("real/a.txt");
    assert!(!window.is_drawn("status.link"));
    window.act(Act::Open(link.join("a.txt")));
    assert!(window.is_drawn("status.link"));
    let target = window.tab(|text, _| text.link.clone());
    assert_eq!(target, Some(real.join("a.txt")));
    window.type_in("b");
    window.keys("ctrl-s");
    assert_eq!(window.file("real/a.txt"), "ba\n");
}

#[test]
fn a_comparison_says_that_the_text_is_not_saved() {
    let mut window = Window::plain("edge-unsaved", &[("a.txt", "one\n"), ("b.txt", "b\n")]);
    make_repository(&window.folder);
    window.git(&["add", "."]);
    window.git(&["commit", "--quiet", "--message", "One"]);
    window.update(|this, _, cx| this.find_repositories(cx));
    window.wait(500);
    window.open("a.txt");
    window.type_in("x");
    window.run(Cmd::DiffFile);
    window.wait(300);
    assert!(window.is_drawn("diff.unsaved"));
    window.act(Act::FileHistory("a.txt".into()));
    window.wait(300);
    assert!(!window.is_drawn("versions.unsaved"), "two commits");
    window.click("Compare with now");
    window.wait(300);
    assert!(window.is_drawn("versions.unsaved"));
    window.run(Cmd::SaveAll);
    window.wait(300);
    assert!(!window.is_drawn("versions.unsaved"));
}

#[test]
fn what_was_typed_after_staging_is_shown_and_not_what_is_staged() {
    let mut window = Window::plain("edge-staged", &[("a.txt", "one\n")]);
    make_repository(&window.folder);
    window.git(&["add", "."]);
    window.update(|this, _, cx| this.find_repositories(cx));
    window.wait(500);
    window.open("a.txt");
    window.run(Cmd::DiffFile);
    window.wait(300);
    assert_eq!(
        diff(&mut window, |diff| diff.source.clone()),
        Source::Staged
    );
    window.run(Cmd::CloseTab);
    window.type_in("x");
    window.run(Cmd::DiffFile);
    window.wait(300);
    assert_eq!(
        diff(&mut window, |diff| diff.source.clone()),
        Source::Working
    );
    assert!(window.is_drawn("diff.unsaved"));
}

#[test]
fn settings_nobody_knows_are_told_once() {
    let folder = Folder::new("edge-settings");
    let path = crate::config::settings_path(&folder.0);
    let text = r#"{"appearance":"light","gone":1,"keys":{"Save":"f2","Teleport":"f4"}}"#;
    std::fs::write(&path, text).unwrap();
    let app = TestAppContext::single();
    let told = app.update(|cx| {
        gpui_kit::init(cx);
        config::install(folder.0.clone(), cx);
        config::shared(cx).read(cx).repairs.clone()
    });
    assert_eq!(told.unknown, ["gone", "the key of Teleport"]);
    let (settings, repairs) = Settings::load(&path);
    assert_eq!(settings.keys.len(), 1);
    assert_eq!(repairs, crate::settings::Repairs::default());
}

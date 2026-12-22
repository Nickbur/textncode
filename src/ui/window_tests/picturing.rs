//! Pictures: in a tab, beside their old version, and the picture of an SVG
//! (spec 5.4).

use super::*;
use crate::files::picture::sample;
use crate::ui::picture_tab::PictureTab;
use crate::ui::reviewing::Stop;

const SVG: &str = "<svg width=\"24\" height=\"16\" viewBox=\"0 0 24 16\"></svg>\n";

impl Window {
    fn picture<R>(&mut self, read: impl FnOnce(&PictureTab) -> R) -> R {
        self.read(|this| match &this.active_tab().unwrap().content {
            Content::Picture(picture) => read(picture),
            _ => panic!("a picture"),
        })
    }

    fn sizes(&mut self) -> [Option<(u32, u32)>; 2] {
        diff(self, |diff| diff.picture_sizes().expect("pictures"))
    }

    fn draw(&self, name: &str, width: u32, height: u32) {
        let bytes = sample(width, height, [200, 80, 40, 255]);
        std::fs::write(self.path(name), bytes).unwrap();
    }
}

#[test]
fn a_picture_opens_in_a_tab_and_follows_its_file() {
    let mut window = Window::plain("picture", &[("a.txt", "a\n")]);
    window.draw("logo.png", 40, 30);
    window.open("logo.png");
    assert_eq!(window.titles(), ["logo.png"]);
    assert_eq!(window.picture(PictureTab::size), Some((40, 30)));
    assert!(window.is_drawn("picture") && window.is_drawn("picture.said"));
    // The keys for the size of the text are for the picture here.
    let zoom = |window: &mut Window| window.picture(|picture| picture.view.zoom);
    assert_eq!(zoom(&mut window), None, "it fits the room");
    window.keys("ctrl-=");
    window.click("picture.larger");
    assert_eq!(zoom(&mut window), Some(4.));
    window.keys("ctrl--");
    assert_eq!(zoom(&mut window), Some(2.));
    window.click("picture.zoom");
    window.click("picture.smaller");
    assert_eq!(zoom(&mut window), Some(0.5));
    window.keys("ctrl-0");
    assert_eq!(zoom(&mut window), None);
    window.click("picture.larger");
    window.click("picture.fit");
    assert_eq!(zoom(&mut window), None);
    window.draw("logo.png", 64, 64);
    window.update(|this, _, cx| this.reread_files(cx));
    assert_eq!(window.picture(PictureTab::size), Some((64, 64)));
    // It is there again after a restart.
    window.wait(800);
    let (data, folder) = (window.data.clone(), window.folder.clone());
    let place = std::mem::take(&mut window.place);
    drop(window);
    let mut window = Window::open_on(data, place, Some(folder), true);
    assert_eq!(window.picture(PictureTab::size), Some((64, 64)));
    std::fs::write(window.path("logo.png"), "\0no picture").unwrap();
    window.update(|this, _, cx| this.reread_files(cx));
    assert_eq!(window.picture(PictureTab::size), None);
    assert!(!window.is_drawn("picture"));
}

#[test]
fn two_versions_of_a_picture_stand_beside_each_other() {
    let mut window = Window::plain("picture-diff", &[("a.txt", "a\n")]);
    make_repository(&window.folder);
    window.draw("logo.png", 40, 30);
    window.git(&["add", "."]);
    window.git(&["commit", "--quiet", "--message", "One"]);
    window.draw("logo.png", 80, 60);
    window.draw("new.png", 10, 10);
    window.update(|this, _, cx| this.find_repositories(cx));
    window.wait(500);
    window.act(Act::ShowChange("logo.png".into()));
    assert_eq!(window.sizes(), [Some((40, 30)), Some((80, 60))]);
    assert!(window.is_drawn("picture.before") && window.is_drawn("picture.after"));
    window.click("diff.inline");
    window.keys("ctrl-=");
    assert_eq!(diff(&mut window, |diff| diff.view.zoom), Some(2.));
    // A picture is a file one goes through like any other.
    window.keys("f8");
    assert_eq!(window.sizes(), [None, Some((10, 10))]);
    assert!(window.is_drawn("picture.after") && !window.is_drawn("picture.before"));
    window.keys("alt-f5");
    assert_eq!(window.sizes()[0], Some((40, 30)));
    window.git(&["add", "."]);
    window.git(&["commit", "--quiet", "--message", "Two"]);
    window.act(Act::FileHistory("logo.png".into()));
    window.wait(300);
    let has_both = window.read(|this| match &this.active_tab().unwrap().content {
        Content::Versions(versions) => versions
            .pictures
            .as_ref()
            .is_some_and(|sides| sides.iter().all(Option::is_some)),
        _ => panic!("the history"),
    });
    assert!(has_both && window.is_drawn("picture.before"));
}

#[test]
fn an_svg_is_text_with_a_picture() {
    let files = [("icon.svg", SVG), ("other.svg", SVG)];
    let mut window = Window::plain("svg", &files);
    make_repository(&window.folder);
    window.git(&["add", "."]);
    window.git(&["commit", "--quiet", "--message", "One"]);
    window.update(|this, _, cx| this.find_repositories(cx));
    window.open("icon.svg");
    assert_eq!(window.text(), SVG);
    window.run(Cmd::Preview);
    assert_eq!(window.titles(), ["icon.svg", "Preview icon.svg"]);
    assert_eq!(window.picture(PictureTab::size), Some((24, 16)));
    // It is drawn from what is typed, saved or not.
    window.click("Open the text");
    window.caret(1, 12);
    window.keys("shift-right shift-right");
    window.type_in("48");
    window.wait(500);
    window.run(Cmd::Preview);
    assert_eq!(window.picture(PictureTab::size), Some((48, 16)));
    window.run(Cmd::Preview);
    assert_eq!(
        window.read(|this| this.active_tab().unwrap().title()),
        "icon.svg"
    );
    window.keys("ctrl-s");
    window.run(Cmd::DiffFile);
    assert!(!window.is_drawn("picture.before"), "the texts come first");
    window.click("diff.drawn");
    assert!(window.is_drawn("picture.before") && window.is_drawn("picture.after"));
    window.click("diff.drawn");
    assert_eq!(diff(&mut window, |diff| diff.changes.len()), 1);
    window.act(Act::Preview(window.path("other.svg"), true));
    assert_eq!(window.read(|this| this.groups.len()), 2);
}

#[test]
fn compared_pictures_are_shown_and_gone_through() {
    let files = [("left/a.txt", "a\n"), ("right/a.txt", "a\n")];
    let mut window = Window::plain("picture-folders", &files);
    window.draw("left/logo.png", 40, 30);
    window.draw("right/logo.png", 41, 31);
    window.act(Act::Compare(vec![
        window.path("left/logo.png"),
        window.path("right/logo.png"),
    ]));
    window.wait(300);
    assert_eq!(window.sizes(), [Some((40, 30)), Some((41, 31))]);
    window.act(Act::Compare(vec![
        window.path("left"),
        window.path("right"),
    ]));
    window.compared();
    window.keys("ctrl-shift-tab");
    assert!(
        window.read(
            |this| matches!(this.stop(), Some(Stop::Beside { path, .. }) if path == "logo.png")
        )
    );
}

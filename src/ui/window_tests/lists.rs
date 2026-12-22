//! Lists longer than the window: every row can be reached with the mouse, by
//! the wheel and by the bar, without typing a letter.

use super::*;
use crate::ui::palette::{Choice, Kind, Offer};

/// More than any list ever showed at once.
const MANY: usize = 250;

/// A project with many files in a folder, and a repository with as many
/// branches and tags.
fn crowded(name: &str) -> Window {
    let names: Vec<String> = (0..MANY)
        .map(|number| format!("many/file{number:03}.txt"))
        .collect();
    let files: Vec<(&str, &str)> = names.iter().map(|name| (name.as_str(), "")).collect();
    let mut window = Window::plain(name, &files);
    make_repository(&window.folder);
    window.git(&["add", "."]);
    window.git(&["commit", "--quiet", "--message", "Start"]);
    let hash = window.git(&["rev-parse", "HEAD"]);
    // As git writes them down itself, which takes a process for each otherwise.
    let refs = |kind: &str| -> String {
        let lines = (0..MANY).map(|number| format!("{hash} refs/{kind}{number:03}\n"));
        lines.collect()
    };
    let packed = format!(
        "# pack-refs with: peeled fully-peeled sorted \n{}{}",
        refs("heads/feature"),
        refs("tags/v")
    );
    std::fs::write(window.path(".git/packed-refs"), packed).unwrap();
    window.update(|this, _, cx| {
        this.list_files(cx);
        this.find_repositories(cx);
    });
    window.wait(500);
    window
}

impl Window {
    fn rows(&mut self) -> usize {
        self.read(|this| this.palette.as_ref().expect("a list").rows.len())
    }

    /// Turn the wheel until nothing moves any more.
    fn wheel_down(&mut self) {
        let middle = self.place("palette").center();
        for _ in 0..self.rows() / 4 {
            self.wheel(middle, Modifiers::none());
        }
    }
}

#[test]
fn the_last_of_many_branches_is_chosen_with_the_mouse() {
    let mut window = crowded("lists-branches");
    window.run(Cmd::SwitchBranch);
    // Three commands and the branches but the current one.
    assert_eq!(window.rows(), 3 + MANY);
    assert!(window.is_drawn("palette.12"), "half a row tells of more");
    assert!(!window.is_drawn("palette.252"));
    window.keys("escape");

    window.run(Cmd::DeleteBranch);
    assert_eq!(window.rows(), MANY);
    window.wheel_down();
    let (row, list) = (window.place("palette.249"), window.place("palette"));
    assert!(row.bottom() <= list.bottom(), "the last row shows whole");
    window.click("palette.249");
    assert!(window.is_drawn("dialog"));
    window.keys("enter");
    window.wait(500);
    let left = window.git(&["branch", "--list", "feature249"]);
    assert_eq!(left, "");
}

#[test]
fn the_bar_of_a_list_is_dragged_to_its_end() {
    let mut window = crowded("lists-bar");
    window.run(Cmd::GoToFile);
    assert_eq!(window.rows(), MANY);
    let list = window.place("palette");
    let bar = point(list.right() - px(6.), window.place("palette.0").center().y);
    window.drag(bar, point(bar.x, list.bottom() + px(40.)));
    assert!(window.is_drawn("palette.249"));
    window.click("palette.249");
    assert_eq!(window.titles(), ["file249.txt"]);
}

#[test]
fn a_list_stays_inside_a_small_window() {
    let mut window = crowded("lists-small");
    window.cx.simulate_resize(size(px(720.), px(420.)));
    window.set(|settings| settings.scale = 1.4);
    window.run(Cmd::GoToFile);
    assert!(window.place("palette").bottom() < px(420.));
    window.wheel_down();
    let row = window.place("palette.249");
    assert!(row.bottom() < window.place("palette").bottom());
}

#[test]
fn what_is_too_much_for_a_menu_opens_as_a_list() {
    let mut window = crowded("lists-menus");
    window.open("many/file200.txt");
    window.click("path.file200.txt");
    assert_eq!(window.rows(), MANY);
    let chosen = window.read(|this| this.palette.as_ref().unwrap().chosen);
    assert_eq!(chosen, 200, "the file one is at");
    assert!(window.is_drawn("palette.200"));
    window.click("palette.201");
    assert!(window.titles().contains(&"file201.txt".to_string()));

    window.run(Cmd::History);
    window.click("history.refs");
    // "All branches", "Current branch", the branches with the current one.
    assert_eq!(window.rows(), 2 + MANY + 1);
    let first = window.read(|this| this.offered(0).unwrap().choice);
    assert_eq!(first, Choice::Do(Act::Narrow(Narrow::Branch(None))));
    window.type_in("feature249");
    window.keys("enter");
    let rev = history(&mut window, |history| history.filter.rev.clone());
    assert_eq!(rev.as_deref(), Some("feature249"));
}

#[test]
fn every_tag_is_offered_for_what_the_menu_does() {
    let mut window = crowded("lists-tags");
    let last = || "v249".to_string();
    for (offer, act) in [
        (Offer::CheckOutTags, Act::CheckOut(last())),
        (Offer::PushTags, Act::PushTag(last())),
        (Offer::DeleteTags, Act::DeleteTag(last())),
    ] {
        window.act(Act::Offer(offer));
        assert_eq!(window.rows(), MANY);
        window.type_in("v249");
        let chosen = window.read(|this| this.offered(0).unwrap());
        assert_eq!(chosen.choice, Choice::Do(act));
        window.keys("escape");
    }
}

/// The scenario with branches here and on the server, and two tags.
fn harbor() -> Window {
    let window = Window::scenario("clean");
    window.git(&["tag", "v0.9"]);
    window.git(&["tag", "berths-1", "HEAD~1"]);
    let mut window = window;
    window.update(|this, _, cx| this.look_all(cx));
    window.wait(500);
    window
}

impl Window {
    fn kinds(&mut self) -> Vec<(Kind, usize)> {
        self.read(|this| this.palette.as_ref().expect("a list").kinds.clone())
    }

    fn kind(&mut self) -> Kind {
        self.read(|this| this.palette.as_ref().expect("a list").kind)
    }

    /// The words and the note of every row.
    fn offers(&mut self) -> Vec<(String, String)> {
        let count = self.rows();
        self.read(|this| {
            let row = |index| this.offered(index).map(|item| (item.text, item.note));
            (0..count).filter_map(row).collect()
        })
    }
}

#[test]
fn branches_of_the_server_and_tags_have_tabs_of_their_own() {
    let mut window = harbor();
    window.run(Cmd::SwitchBranch);
    let kinds = window.kinds();
    assert_eq!(
        kinds.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
        [Kind::Local, Kind::Remote, Kind::Tags]
    );
    assert_eq!(window.kind(), Kind::Local);
    let local = window.offers();
    assert_eq!(local.len(), 3 + kinds[0].1, "the commands stand here");
    assert!(local.iter().all(|(name, _)| !name.starts_with("origin/")));

    window.click("kind.Remote");
    let remote = window.offers();
    assert_eq!(remote.len(), kinds[1].1);
    assert!(remote.iter().all(|(name, _)| name.starts_with("origin/")));
    let main = remote.iter().find(|(name, _)| name == "origin/main");
    assert!(main.unwrap().1.ends_with(", here as main"));

    window.keys("tab");
    assert_eq!((window.kind(), window.rows()), (Kind::Tags, kinds[2].1));
    window.keys("tab");
    assert_eq!(window.kind(), Kind::Local);
    window.keys("shift-tab");
    assert_eq!(window.kind(), Kind::Tags);
    window.type_in("v0.9");
    window.keys("enter");
    assert!(window.read(|this| this.status().unwrap().branch.is_none()));
}

#[test]
fn typing_finds_a_name_under_every_tab() {
    let mut window = harbor();
    window.run(Cmd::SwitchBranch);
    window.type_in("berths-1");
    assert_eq!(window.kind(), Kind::Tags, "it is nowhere else");
    let counts: Vec<usize> = window.kinds().iter().map(|(_, count)| *count).collect();
    assert_eq!(counts, [0, 0, 1]);
    window.click("kind.Local");
    assert_eq!(window.kind(), Kind::Tags, "an empty tab can't be chosen");
    window.keys("tab");
    assert_eq!(window.kind(), Kind::Tags);
    window.keys("ctrl-a backspace");
    assert_eq!(window.kind(), Kind::Local, "back to where it began");
    window.type_in("no such name anywhere");
    let offered = window.offers();
    assert_eq!(offered.len(), 3);
    assert_eq!(offered[0].0, "Create new branch...");
}

#[test]
fn a_branch_of_the_server_that_is_here_is_switched_to_and_not_made_again() {
    let mut window = harbor();
    window.run(Cmd::NewBranch);
    window.type_in("quay");
    window.keys("enter");
    window.run(Cmd::SwitchBranch);
    window.click("kind.Remote");
    window.type_in("origin/main");
    window.keys("enter");
    let head = window.read(|this| this.status().unwrap().head());
    assert_eq!(
        (head.as_str(), window.notice().as_str()),
        ("main", "On main")
    );
}

#[test]
fn the_field_keeps_the_keys_wherever_the_list_is_clicked() {
    let mut window = harbor();
    window.run(Cmd::SwitchBranch);
    window.type_in("v0.9");
    let typed = |window: &mut Window| {
        let query = window.read(|this| this.palette.as_ref().unwrap().query.clone());
        window.app.read(|cx| query.read(cx).value().to_string())
    };
    let mut expected = "v0.9".to_string();
    for part in ["an empty tab", "beside the tabs", "below the rows"] {
        let (list, tab) = (window.place("palette"), window.place("kind.Local"));
        let at = match part {
            "an empty tab" => tab.center(),
            "beside the tabs" => point(list.right() - px(20.), tab.center().y),
            _ => point(list.center().x, list.bottom() - px(3.)),
        };
        window.cx.simulate_click(at, Modifiers::none());
        window.settle();
        window.type_in("x");
        expected.push('x');
        assert_eq!(typed(&mut window), expected, "after a click on {part}");
    }
}

#[test]
fn a_list_of_one_kind_has_no_tabs() {
    let mut window = harbor();
    window.run(Cmd::DeleteBranch);
    assert!(window.rows() > 0 && window.kinds().is_empty());
    assert!(!window.is_drawn("kind.Local"));
    window.keys("tab");
    assert!(window.rows() > 0);
    window.keys("escape");
    for branch in window.git(&["branch", "--format=%(refname:short)"]).lines() {
        if branch != "main" {
            window.git(&["branch", "--delete", "--force", "--quiet", branch]);
        }
    }
    window.update(|this, _, cx| this.look_all(cx));
    window.wait(500);
    window.run(Cmd::MergeBranch);
    assert_eq!(
        window.kind(),
        Kind::Remote,
        "there is nothing to merge here"
    );
    window.keys("escape");
    window.run(Cmd::SwitchBranch);
    assert_eq!((window.kind(), window.rows()), (Kind::Local, 3));
}

#[test]
fn a_commit_of_another_branch_is_picked_from_a_list() {
    let mut window = Window::plain("lists-pick", &[("a.txt", "a\n")]);
    make_repository(&window.folder);
    window.git(&["add", "."]);
    window.git(&["commit", "--quiet", "--message", "First"]);
    window.git(&["switch", "--quiet", "--create", "side"]);
    for name in ["Tide", "Berth"] {
        std::fs::write(window.path(&format!("{name}.txt")), name).unwrap();
        window.git(&["add", "."]);
        window.git(&["commit", "--quiet", "--message", name]);
    }
    window.git(&["switch", "--quiet", "-"]);
    window.update(|this, _, cx| this.find_repositories(cx));
    window.wait(500);
    window.run(Cmd::CherryPick);
    window.wait(500);
    assert_eq!(window.rows(), 2, "what this branch doesn't have");
    window.type_in("tide");
    window.keys("enter");
    window.wait(800);
    assert_eq!(window.failure(), None);
    assert_eq!(window.git(&["log", "-1", "--format=%s"]), "Tide");
    assert!(window.path("Tide.txt").exists() && !window.path("Berth.txt").exists());
}

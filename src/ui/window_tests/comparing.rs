//! Comparisons (spec 18): the section, the tab of two trees, copying, making
//! the sides alike, the disk, a restart, two files side by side, three sides,
//! patches, and what comes from outside.

use super::*;
use crate::files::compare::{LEFT, RIGHT, State};
use crate::instance::{Comparing, Wish};
use crate::ui::folders::FoldersTab;
use crate::ui::pair::PairTab;

const SIDES: [(&str, &str); 9] = [
    ("harbor/src/main.rs", "fn main() {}\n"),
    ("fork/src/main.rs", "fn main() {}\n"),
    ("harbor/src/tide.rs", "let tide = 4;\n"),
    ("fork/src/tide.rs", "let tide = 5;\n"),
    ("harbor/README.md", "harbor\r\n"),
    ("fork/README.md", "harbor\n"),
    ("harbor/only-left.txt", "l"),
    ("fork/docs/only-right.md", "r"),
    ("harbor/node_modules/x/index.js", "x"),
];

impl Window {
    fn sides(&self) -> Vec<PathBuf> {
        vec![self.path("harbor"), self.path("fork")]
    }

    /// The comparison of folders in front.
    fn folders<R>(&mut self, read: impl FnOnce(&FoldersTab) -> R) -> R {
        self.read(|this| match &this.active_tab().expect("a tab").content {
            Content::Folders(folders) => read(folders),
            _ => panic!("a comparison of folders"),
        })
    }

    /// Wait until both sides are read and every file compared.
    fn compared(&mut self) {
        for _ in 0..200 {
            std::thread::sleep(Duration::from_millis(10));
            self.wait(250);
            if !self.folders(FoldersTab::is_reading) {
                return;
            }
        }
        panic!("the comparison never ended");
    }

    fn shown_rows(&mut self) -> Vec<(String, State)> {
        self.folders(FoldersTab::shown)
    }

    fn compare(&mut self, sides: Vec<PathBuf>) {
        self.act(Act::Compare(sides));
        self.compared();
    }

    /// Real time goes by for the disk and the reading, and the clock of the
    /// window with it, until `done` holds.
    fn until_seen(&mut self, done: impl Fn(&mut Window) -> bool) {
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(30));
            self.wait(250);
            if done(self) {
                return;
            }
        }
        panic!("it never came to pass");
    }

    fn folders_id(&mut self) -> u64 {
        self.read(|this| this.active_tab().unwrap().id)
    }

    /// The comparison of two files in front.
    fn pair<R>(&mut self, read: impl FnOnce(&PairTab, &gpui_kit::App) -> R) -> R {
        self.workbench.read_with(&self.cx, |this, cx| {
            match &this.active_tab().expect("a tab").content {
                Content::Pair(pair) => read(pair, cx),
                _ => panic!("a comparison of files"),
            }
        })
    }

    fn both(&mut self) -> [String; 2] {
        self.pair(|pair, cx| [LEFT, RIGHT].map(|side| pair.sides[side].text(cx)))
    }

    fn changes(&mut self) -> usize {
        self.pair(|pair, _| pair.blocks.len())
    }

    fn conflicts(&mut self) -> usize {
        self.read(|this| match &this.active_tab().expect("a tab").content {
            Content::Merge(merge) => merge.conflicts.len(),
            _ => panic!("a merge of three files"),
        })
    }

    /// What another launch or Explorer asks for.
    fn comes(&mut self, paths: Vec<PathBuf>, how: Comparing, wait: Option<PathBuf>) {
        self.app
            .update(|cx| crate::ui::receiving::receive(Wish::Compare { paths, how, wait }, cx));
        self.app.run_until_parked();
    }

    /// A file a waiting launch would watch.
    fn token(&self, name: &str) -> PathBuf {
        let token = self.path(name);
        std::fs::write(&token, "").unwrap();
        token
    }
}

const TIDES: [(&str, &str); 2] = [
    (
        "harbor/tide.rs",
        "let tide = 4;\nlet Wind = 2;\nlet moon = 1;\nlet sea = 0;\n",
    ),
    (
        "fork/tide.rs",
        "let tide = 4;\nlet wind = 2;\nlet moon = 1;\n",
    ),
];

#[test]
fn two_folders_are_compared_in_a_tab() {
    let mut window = Window::plain("compare-tab", &SIDES);
    let sides = window.sides();
    window.compare(sides.clone());
    assert_eq!(window.titles(), ["harbor - fork"]);
    assert_eq!(
        window.shown_rows(),
        [
            ("docs".to_string(), State::Only(RIGHT)),
            ("src".to_string(), State::Different),
            ("only-left.txt".to_string(), State::Only(LEFT)),
        ],
        "the same rows and node_modules are out of sight"
    );
    assert!(window.is_drawn("folders.counts"));
    window.click("folders.same");
    assert!(
        window
            .shown_rows()
            .iter()
            .any(|(path, _)| path == "README.md")
    );
    window.click("folders.same");
    // The next difference opens the folders above it.
    window.run(Cmd::NextChange);
    window.run(Cmd::NextChange);
    let current = window.folders(|tab| tab.choice.current().map(Path::to_path_buf));
    assert_eq!(current, Some(PathBuf::from("src/tide.rs")));
    assert!(
        window
            .shown_rows()
            .iter()
            .any(|(path, _)| path == "src/tide.rs")
    );
    window.run(Cmd::PreviousChange);
    window.run(Cmd::PreviousChange);
    let current = window.folders(|tab| tab.choice.current().map(Path::to_path_buf));
    assert_eq!(current, Some(PathBuf::from("only-left.txt")));
    // The same sides again bring the tab to the front.
    window.act(Act::Compare(sides));
    assert_eq!(window.titles().len(), 1);
    window.click("folders.left-out");
    window.compared();
    assert!(
        window
            .shown_rows()
            .iter()
            .any(|(path, _)| path == "node_modules")
    );
    window.click("folders.quick");
    window.compared();
    assert!(window.folders(|tab| tab.quick));
}

#[test]
fn a_double_click_compares_two_files_and_opens_one() {
    let mut window = Window::plain("compare-open", &SIDES);
    window.compare(window.sides());
    window.click("folders.row.src");
    let tide = window.place("folders.row.src/tide.rs").center();
    for click_count in [1, 2] {
        window.cx.simulate_event(gpui_kit::MouseDownEvent {
            button: MouseButton::Left,
            position: tide,
            modifiers: Modifiers::none(),
            click_count,
            first_mouse: false,
        });
        window.cx.simulate_event(gpui_kit::MouseUpEvent {
            button: MouseButton::Left,
            position: tide,
            modifiers: Modifiers::none(),
            click_count,
        });
    }
    window.settle();
    window.wait(500);
    assert!(
        window
            .titles()
            .iter()
            .any(|title| title == "tide.rs - tide.rs")
    );
    let id = window.read(|this| this.tabs().next().unwrap().id);
    window.update(|this, window, cx| this.show_tab(id, window, cx));
    window.click("folders.row.only-left.txt");
    window.act(Act::CompareOpen(id));
    assert!(window.titles().contains(&"only-left.txt".to_string()));
}

#[test]
fn files_are_copied_across_and_a_side_made_alike() {
    let mut window = Window::plain("compare-copy", &SIDES);
    // Of one size and one time, as in two folders from one archive: a copy
    // that takes the time along must be noticed all the same.
    let time = std::time::SystemTime::now() - Duration::from_secs(3600);
    for tide in ["harbor/src/tide.rs", "fork/src/tide.rs"] {
        let file = std::fs::File::options()
            .write(true)
            .open(window.path(tide))
            .unwrap();
        file.set_modified(time).unwrap();
    }
    window.compare(window.sides());
    let id = window.folders_id();
    window.click("folders.row.only-left.txt");
    window.keys("alt-right");
    window.wait(300);
    assert_eq!(window.file("fork/only-left.txt"), "l");
    window.click("Right like left");
    assert!(window.is_drawn("item.delete docs") && window.is_drawn("item.copy src/tide.rs"));
    window.click("Make alike");
    window.wait(500);
    assert!(!window.path("fork/docs").exists());
    assert_eq!(window.file("fork/src/tide.rs"), "let tide = 4;\n");
    window.until_seen(|window| window.shown_rows().is_empty());
    assert!(window.is_drawn("folders.alike"));
    // Nothing left to do says so.
    let question = window
        .read(|this| this.ask_alike(id, LEFT, RIGHT, true))
        .unwrap();
    assert!(question.text.contains("like the left already"));
}

#[test]
fn a_side_is_deleted_and_the_disk_is_followed() {
    let mut window = Window::plain("compare-delete", &SIDES);
    window.compare(window.sides());
    let id = window.folders_id();
    window.click("folders.row.docs");
    window.act(Act::CompareDelete(id, RIGHT));
    window.wait(500);
    assert!(!window.path("fork/docs").exists());
    // Another program writes: the comparison follows after a pause.
    std::fs::write(window.path("fork/src/tide.rs"), "let tide = 4;\n").unwrap();
    window.until_seen(|window| window.shown_rows().iter().all(|(path, _)| path != "src"));
    window.act(Act::CompareReveal(id, LEFT));
}

#[test]
fn the_section_takes_sides_typed_chosen_or_from_the_recent_ones() {
    let mut window = Window::plain("compare-section", &SIDES);
    window.run(Cmd::ShowCompare);
    assert!(window.is_drawn("compare.three"));
    assert!(window.is_drawn("compare.nothing-yet"));
    let sides = window.sides();
    window.update(|this, window, cx| {
        for (index, side) in sides.iter().enumerate() {
            let input = this.compare.fields[index].clone();
            let text = side.display().to_string();
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
    });
    window.click("Swap");
    window.click("Compare");
    window.compared();
    assert_eq!(window.titles(), ["fork - harbor"]);
    assert_eq!(
        window.settings().compare_recent[0],
        [sides[1].clone(), sides[0].clone()]
    );
    window.run(Cmd::CloseTab);
    window.click("compare.recent.0");
    window.compared();
    assert_eq!(window.titles(), ["fork - harbor"]);
    assert!(!window.is_drawn("compare.nothing-yet"));
    window.click("compare.forget.0");
    assert!(window.settings().compare_recent.is_empty());
    window.click("compare.three");
    assert!(window.read(|this| this.compare.three));
    // A file and a folder: the file of the same name in it.
    window.act(Act::Compare(vec![
        window.path("harbor/README.md"),
        window.path("fork"),
    ]));
    window.wait(500);
    assert!(
        window
            .titles()
            .contains(&"README.md - README.md".to_string())
    );
    window.act(Act::Compare(vec![
        window.path("harbor/only-left.txt"),
        window.path("fork"),
    ]));
    assert_eq!(window.notice(), "fork has no only-left.txt");
    window.act(Act::Compare(vec![window.path("gone"), window.path("fork")]));
    assert!(window.notice().ends_with("is not there"));
    window.update(|this, window, cx| this.compare_typed(window, cx));
    window.run(Cmd::ShowCompare);
}

#[test]
fn a_side_chosen_in_the_tree_is_compared_with_another() {
    let mut window = Window::plain("compare-chosen", &SIDES);
    window.act(Act::CompareWithChosen(window.path("fork")));
    assert!(window.titles().is_empty(), "nothing was chosen");
    window.act(Act::ChooseForComparing(window.path("harbor")));
    assert_eq!(window.notice(), "harbor is chosen for comparing");
    window.act(Act::CompareWithChosen(window.path("fork")));
    window.compared();
    assert_eq!(window.titles(), ["harbor - fork"]);
}

#[test]
fn a_comparison_comes_back_after_a_restart() {
    let mut window = Window::plain("compare-again", &SIDES);
    window.compare(window.sides());
    let mut window = window.again();
    window.compared();
    assert_eq!(window.titles(), ["harbor - fork"]);
    assert!(!window.shown_rows().is_empty());
}

#[test]
fn two_files_are_edited_side_by_side_and_carried_across() {
    let mut window = Window::plain("compare-pair", &TIDES);
    let sides = vec![window.path("harbor/tide.rs"), window.path("fork/tide.rs")];
    window.act(Act::Compare(sides.clone()));
    window.wait(500);
    assert_eq!(window.titles(), ["tide.rs - tide.rs"]);
    assert_eq!(window.changes(), 2);
    assert!(window.is_drawn("pair.count") && window.is_drawn("pair.side.1"));
    window.click("pair.case");
    assert_eq!(window.changes(), 1, "Wind and wind are the same now");
    window.click("pair.case");
    files::answer(window.path("tide.patch"));
    window.click("Save as patch");
    window.wait(300);
    let patch = window.file("tide.patch");
    assert!(patch.contains("-let Wind = 2;\n+let wind = 2;"), "{patch}");
    assert!(patch.contains("-let sea = 0;"));
    assert_eq!(window.notice(), "Saved as tide.patch");
    // The arrow of a change carries the left over the right.
    window.click("pair.right.0");
    let carried = "let tide = 4;\nlet Wind = 2;\nlet moon = 1;\n";
    assert_eq!(window.both()[RIGHT], carried);
    assert_eq!(window.changes(), 1);
    // So do the keys, for the change of the caret's line.
    window.caret(4, 0);
    window.keys("alt-right");
    let [left, right] = window.both();
    assert_eq!(left, right);
    assert_eq!(window.changes(), 0);
    // What is typed is compared at once.
    window.caret(1, 0);
    window.type_in("// ");
    assert_eq!(window.changes(), 1);
    window.run(Cmd::NextChange);
    assert_eq!(window.line(), 1);
    window.click("All to the left");
    assert_eq!(window.both()[LEFT], TIDES[0].1);
    assert_eq!(window.changes(), 0);
    window.caret(2, 0);
    window.type_in("// ");
    assert!(window.both()[LEFT].contains("// let Wind"));
    // Both sides come back unsaved after a restart.
    let mut window = window.again();
    assert_eq!(window.titles(), ["tide.rs - tide.rs"]);
    assert!(window.both()[LEFT].contains("// let Wind"));
    assert_eq!(window.both()[RIGHT], TIDES[0].1);
    assert_eq!(window.changes(), 1);
    window.click("Save both");
    assert!(window.file("harbor/tide.rs").contains("// let Wind"));
    assert_eq!(window.file("fork/tide.rs"), TIDES[0].1);
    assert!(window.pair(|pair, _| !pair.is_dirty()));
}

impl Window {
    fn scrolls(&mut self) -> [f64; 2] {
        self.pair(|pair, cx| {
            [LEFT, RIGHT].map(|side| pair.sides[side].editor.read(cx).scroll_y_f64())
        })
    }

    /// The pointer goes over a side and scrolls it by `by`, as the wheel does.
    fn scroll_side(&mut self, side: usize, by: f64) {
        let over = self.place(if side == LEFT {
            "pair.side.0"
        } else {
            "pair.side.1"
        });
        self.cx
            .simulate_mouse_move(over.center(), None, Modifiers::none());
        self.update(|this, _, cx| {
            let editor = this.active_pair().and_then(|id| this.pair_editor(id, side));
            editor
                .unwrap()
                .update(cx, |editor, cx| editor.scroll_by_y_f64(by, cx));
        });
        for _ in 0..6 {
            self.settle();
        }
    }
}

#[test]
fn the_sides_scroll_together_and_never_pull_each_other_back() {
    let lines = |count: usize| -> String {
        (1..=count)
            .map(|line| format!("let berth_{line} = {line};\n"))
            .collect()
    };
    let (long, short) = (lines(130), lines(71));
    let mut window = Window::plain(
        "compare-scroll",
        &[("long.rs", long.as_str()), ("short.rs", short.as_str())],
    );
    window.act(Act::Compare(vec![
        window.path("long.rs"),
        window.path("short.rs"),
    ]));
    window.wait(600);
    assert_eq!(window.changes(), 1);
    // The left side leads: the right one follows line for line.
    window.scroll_side(LEFT, -540.);
    let [moved, followed] = window.scrolls();
    assert!(
        (moved + 540.).abs() < 1.,
        "the left side stays where it went: {moved}"
    );
    assert!((moved - followed).abs() < 1., "{moved} {followed}");
    // Far below the end of the short side, the long one stays where it was
    // put, and the short one stops at its own end.
    window.scroll_side(LEFT, -2160.);
    let [far, end] = window.scrolls();
    assert!(
        (far + 2700.).abs() < 1.,
        "the short side did not pull it back: {far}"
    );
    assert!(end > far, "{end}");
    // The pointer over the right side: it leads now.
    window.scroll_side(RIGHT, 5000.);
    assert_eq!(window.scrolls(), [0., 0.]);
}

#[test]
fn files_that_are_not_text_are_only_same_or_different() {
    let png = "\u{89}PNG\r\n\u{1a}\n\0\0\0\rIHDR";
    let mut window = Window::plain("compare-binary", &[("a.png", png), ("b.png", png)]);
    window.act(Act::Compare(vec![
        window.path("a.png"),
        window.path("b.png"),
    ]));
    window.wait(500);
    assert_eq!(
        window.notice(),
        "a.png and b.png are not text; they are the same"
    );
    std::fs::write(window.path("b.png"), b"\x89PNG\r\n\x1a\n\0\0\0\x01").unwrap();
    window.act(Act::Compare(vec![
        window.path("a.png"),
        window.path("b.png"),
    ]));
    window.wait(500);
    assert!(window.notice().ends_with("they are different"));
    assert!(window.titles().is_empty());
}

#[test]
fn files_read_in_parts_are_compared_as_git_compares_them() {
    // Long lines of these letters make a small file one that is read in parts.
    let heavy = format!(
        "line\n{}",
        "\u{437}\u{430}\u{442}\u{43e}\u{43a}\u{430} ".repeat(8_000)
    );
    let mut window = Window::plain(
        "compare-parts",
        &[("log/a.log", "line\n"), ("log/b.log", heavy.as_str())],
    );
    window.act(Act::Compare(vec![
        window.path("log/a.log"),
        window.path("log/b.log"),
    ]));
    window.wait(600);
    let title = window.read(|this| match &this.active_tab().unwrap().content {
        Content::Diff(diff) => diff.title(),
        _ => panic!("a comparison that can't be edited"),
    });
    assert_eq!(title, "a.log - b.log");
    assert!(window.is_drawn("diff.said"), "named from the project");
}

#[test]
fn three_files_are_merged_into_a_result() {
    let mut window = Window::plain(
        "compare-three-files",
        &[
            ("left.rs", "a\nB\nc\n"),
            ("right.rs", "a\nb\nC\n"),
            ("base.rs", "a\nb\nc\n"),
            ("odd.rs", "a\nX\nc\n"),
        ],
    );
    let token = window.token("merge.waits");
    let paths = ["left.rs", "right.rs", "base.rs", "merged.rs"].map(|name| window.path(name));
    window.comes(paths.to_vec(), Comparing::Merge, Some(token.clone()));
    window.wait(500);
    assert_eq!(window.titles(), ["merged.rs (merge)"]);
    assert_eq!(window.conflicts(), 0);
    window.click("Save and close");
    assert_eq!(window.file("merged.rs"), "a\nB\nC\n");
    assert!(window.titles().is_empty());
    assert!(!token.exists(), "the launch that waits goes on");
    // A line both sides changed otherwise is a conflict.
    let sides = ["left.rs", "odd.rs", "base.rs"].map(|name| window.path(name));
    window.act(Act::Compare(sides.to_vec()));
    window.wait(500);
    assert_eq!(window.conflicts(), 1);
    // --merge needs four paths; the launch is not kept waiting.
    let token = window.token("wrong.waits");
    window.comes(
        vec![window.path("left.rs")],
        Comparing::Merge,
        Some(token.clone()),
    );
    assert!(window.notice().starts_with("--merge takes"));
    assert!(!token.exists());
    let token = window.token("gone.waits");
    let gone = ["left.rs", "right.rs", "nowhere.rs", "x.rs"].map(|name| window.path(name));
    window.comes(gone.to_vec(), Comparing::Merge, Some(token.clone()));
    window.wait(500);
    assert_eq!(window.notice(), "One of the three files can't be read");
    assert!(!token.exists());
}

#[test]
fn three_folders_are_compared_against_the_base() {
    let mut window = Window::plain(
        "compare-three-folders",
        &[
            ("base/same.rs", "a"),
            ("left/same.rs", "a"),
            ("right/same.rs", "a"),
            ("base/both.rs", "a\n"),
            ("left/both.rs", "b\n"),
            ("right/both.rs", "c\n"),
        ],
    );
    let sides = ["left", "right", "base"].map(|name| window.path(name));
    window.compare(sides.to_vec());
    assert_eq!(window.titles(), ["left - right - base"]);
    assert!(!window.is_drawn("Save as patch"), "a patch has two sides");
    assert!(window.is_drawn("folders.happened.both.rs"));
    let both = window
        .shown_rows()
        .into_iter()
        .find(|(path, _)| path == "both.rs");
    let said = window.folders(|tab| {
        tab.compared
            .happened(tab.compared.find("both.rs").unwrap(), &both.unwrap().1)
    });
    assert_eq!(said, Some("conflict"));
    let id = window.folders_id();
    window.click("folders.row.both.rs");
    window.act(Act::CompareOpen(id));
    window.wait(500);
    assert_eq!(window.conflicts(), 1);
}

#[test]
fn folders_are_saved_as_one_patch() {
    let mut window = Window::plain("compare-patch", &SIDES);
    window.compare(window.sides());
    files::answer(window.path("folders.patch"));
    window.click("Save as patch");
    window.wait(300);
    let patch = window.file("folders.patch");
    assert!(patch.contains("diff --git a/src/tide.rs b/src/tide.rs"));
    assert!(patch.contains("+++ b/docs/only-right.md"));
    // Cancelled, the dialog writes nothing.
    window.click("Save as patch");
    window.wait(300);
    assert_eq!(window.file("folders.patch"), patch);
}

#[test]
fn comparisons_come_from_other_launches_and_explorer() {
    let mut window = Window::plain("compare-outside", &SIDES);
    let token = window.token("diff.waits");
    window.comes(window.sides(), Comparing::Now, Some(token.clone()));
    window.compared();
    assert_eq!(window.titles(), ["harbor - fork"]);
    // A second launch for the same comparison waits for the same tab.
    let again = window.token("again.waits");
    window.comes(window.sides(), Comparing::Now, Some(again.clone()));
    assert_eq!(window.titles(), ["harbor - fork"]);
    assert!(token.exists() && again.exists(), "the comparison is open");
    window.run(Cmd::CloseTab);
    assert!(
        !token.exists() && !again.exists(),
        "closing it lets both go"
    );
    // One side is no comparison, and Explorer's choosing never waits.
    let token = window.token("one.waits");
    window.comes(
        vec![window.path("harbor")],
        Comparing::Now,
        Some(token.clone()),
    );
    assert_eq!(
        window.notice(),
        "Compare takes two or three files or folders"
    );
    assert!(!token.exists());
    let token = window.token("choose.waits");
    window.comes(
        vec![window.path("fork")],
        Comparing::Choose,
        Some(token.clone()),
    );
    assert!(!token.exists());
    // Explorer starts the program once for each item; they come together.
    for side in window.sides() {
        window.comes(vec![side], Comparing::Gather, None);
    }
    window.wait(600);
    window.compared();
    assert_eq!(window.titles(), ["harbor - fork"]);
    window.run(Cmd::CloseTab);
    window.comes(vec![window.path("harbor")], Comparing::Gather, None);
    window.wait(600);
    assert_eq!(window.notice(), "harbor is chosen for comparing");
    let many = [
        "harbor/README.md",
        "fork/README.md",
        "harbor/src",
        "fork/src",
    ];
    window.comes(
        many.map(|name| window.path(name)).to_vec(),
        Comparing::Gather,
        None,
    );
    window.wait(600);
    assert_eq!(
        window.notice(),
        "Choose two or three files or folders to compare"
    );
    window.comes(vec![window.path("fork")], Comparing::Choose, None);
    window.comes(vec![window.path("harbor")], Comparing::WithChosen, None);
    window.compared();
    assert_eq!(window.titles(), ["fork - harbor"]);
    // A side that is not there lets a waiting launch go at once.
    let token = window.token("gone.waits");
    window.comes(
        vec![window.path("gone"), window.path("fork")],
        Comparing::Now,
        Some(token.clone()),
    );
    assert!(window.notice().ends_with("is not there"));
    assert!(!token.exists());
    // A closed window lets every launch go that waits for it.
    let token = window.token("window.waits");
    window.comes(window.sides(), Comparing::Now, Some(token.clone()));
    window.compared();
    assert!(token.exists());
    window.update(|this, _, _| this.let_all_waiting_go());
    assert!(!token.exists());
}

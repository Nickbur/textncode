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
    pub(super) fn compared(&mut self) {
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
fn other_rules_and_compare_again_decide_every_file_anew() {
    let mut window = Window::plain(
        "compare-rules",
        &[
            ("harbor/tide.rs", "let tide = 4;\n"),
            ("fork/tide.rs", "let tide = 5;\n"),
        ],
    );
    let sides = window.sides();
    // One size and one time: by size and date the two are the same.
    let time = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let put = |path: PathBuf, text: &str| {
        std::fs::write(&path, text).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(time).unwrap();
    };
    put(sides[0].join("tide.rs"), "let tide = 4;\n");
    put(sides[1].join("tide.rs"), "let tide = 5;\n");
    window.compare(sides.clone());
    if !window.folders(|tab| tab.quick) {
        window.click("folders.quick");
        window.compared();
    }
    let differs = |window: &mut Window| {
        window
            .shown_rows()
            .contains(&("tide.rs".to_string(), State::Different))
    };
    assert!(!differs(&mut window), "the same by size and date");
    window.click("folders.quick");
    window.compared();
    assert!(differs(&mut window), "what they hold differs");
    // Changed in a way that leaves the size and the time as they were.
    put(sides[0].join("tide.rs"), "let tide = 5;\n");
    window.click("folders.again");
    window.compared();
    assert!(!differs(&mut window));
    put(sides[0].join("tide.rs"), "let tide = 6;\n");
    window.click("folders.again");
    window.compared();
    assert!(differs(&mut window));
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
fn a_name_that_differs_only_in_case_is_written_over_and_not_deleted() {
    let mut window = Window::plain(
        "compare-case",
        &[("harbor/Readme.md", "new\n"), ("fork/README.md", "old\n")],
    );
    let sides = window.sides();
    // A volume that tells the case apart has two files here: nothing to test.
    if !sides[1].join("Readme.md").exists() {
        return;
    }
    window.compare(sides.clone());
    window.click("Right like left");
    window.click("Make alike");
    window.wait(500);
    window.until_seen(|window| window.shown_rows().is_empty());
    assert_eq!(
        std::fs::read_to_string(sides[1].join("Readme.md")).unwrap(),
        "new\n"
    );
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

#[test]
fn what_was_typed_into_a_side_outlives_the_other_side() {
    let mut window = Window::plain("compare-gone", &TIDES);
    let sides = vec![window.path("harbor/tide.rs"), window.path("fork/tide.rs")];
    window.act(Act::Compare(sides.clone()));
    window.wait(500);
    window.caret(1, 0);
    window.type_in("// ");
    window.wait(500);
    // The right side had nothing unsaved, and its file is gone.
    std::fs::remove_file(&sides[1]).unwrap();
    let mut window = window.again();
    assert_eq!(window.titles(), ["tide.rs"]);
    assert!(window.text().starts_with("// let tide"));
    assert!(window.read(|this| this.active_tab().unwrap().is_dirty()));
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
fn a_side_follows_the_disk_and_never_writes_over_it() {
    let mut window = Window::plain("compare-disk", &SIDES);
    let sides = ["harbor/src/tide.rs", "fork/src/tide.rs"];
    let paths = sides.map(|name| window.path(name)).to_vec();
    window.act(Act::Compare(paths));
    window.until_seen(|window| window.is_drawn("pair.count"));
    // Nothing was typed: the side takes what is there now.
    std::fs::write(window.path(sides[1]), "let tide = 6; // ebb\n").unwrap();
    window.update(|this, _, cx| this.reread_files(cx));
    assert_eq!(window.both()[1], "let tide = 6; // ebb\n");
    assert!(!window.pair(|pair, _| pair.is_dirty()));
    // The same file is open in a tab as well, and saved there.
    window.keys("alt-right");
    assert!(window.pair(|pair, _| pair.sides[RIGHT].dirty));
    std::fs::write(window.path(sides[1]), "let tide = 7;\n").unwrap();
    window.click("Save both");
    assert_eq!(window.file(sides[1]), "let tide = 7;\n");
    assert!(window.is_drawn("trouble.1") && !window.is_drawn("trouble"));
    // It can be looked at beside the disk before one decides.
    window.click("Compare");
    let changes = window.read(|this| match &this.active_tab().unwrap().content {
        Content::Diff(diff) => diff.changes.len(),
        _ => panic!("the side against the disk"),
    });
    assert_eq!(changes, 1);
    window.keys("ctrl-w");
    window.click("Take the file");
    assert_eq!(window.both()[1], "let tide = 7;\n");
    assert!(!window.is_drawn("trouble.1"));
    // Save all writes both sides, not only the one with the caret.
    window.update(|this, window, cx| {
        let pair = this.active_pair().unwrap();
        for (side, text) in ["left\n", "right\n"].into_iter().enumerate() {
            let editor = this.pair_editor(pair, side).unwrap();
            editor.update(cx, |editor, cx| {
                editor.replace_all(text.to_string(), window, cx)
            });
        }
    });
    window.keys("ctrl-alt-s");
    assert_eq!(sides.map(|name| window.file(name)), ["left\n", "right\n"]);
}

#[test]
fn a_side_that_became_too_large_says_so() {
    let mut window = Window::plain("compare-large", &SIDES);
    let sides = ["harbor/src/tide.rs", "fork/src/tide.rs"];
    let paths = sides.map(|name| window.path(name)).to_vec();
    window.act(Act::Compare(paths));
    window.until_seen(|window| window.is_drawn("pair.count"));
    let long = format!("// {}\n", "\u{44f}".repeat(120 * 1024));
    std::fs::write(window.path(sides[0]), long).unwrap();
    window.update(|this, _, cx| this.reread_files(cx));
    assert_eq!(window.both()[0], "let tide = 4;\n");
    assert!(window.is_drawn("trouble"));
}

#[test]
fn files_that_are_not_text_are_only_same_or_different() {
    let packed = "PK\u{3}\u{4}\0\0\u{8}";
    let mut window = Window::plain("compare-binary", &[("a.zip", packed), ("b.zip", packed)]);
    window.act(Act::Compare(vec![
        window.path("a.zip"),
        window.path("b.zip"),
    ]));
    window.wait(500);
    assert_eq!(
        window.notice(),
        "a.zip and b.zip are not text; they are the same"
    );
    std::fs::write(window.path("b.zip"), b"PK\x03\x04\0\0\x09").unwrap();
    window.act(Act::Compare(vec![
        window.path("a.zip"),
        window.path("b.zip"),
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
    window.update(|this, _, _| {
        this.next_done.clear();
        this.waiters.clear();
    });
    assert!(!token.exists());
}

impl Window {
    fn copy_text(&mut self, text: &str) {
        let item = gpui_kit::ClipboardItem::new_string(text.to_string());
        self.cx.write_to_clipboard(item);
    }

    fn active_id(&mut self) -> u64 {
        self.read(|this| this.active_tab().unwrap().id)
    }
}

#[test]
fn the_clipboard_is_compared_with_a_file() {
    let mut window = Window::plain("compare-clipboard", &TIDES);
    window.open("fork/tide.rs");
    window.copy_text("");
    window.run(Cmd::CompareClipboard);
    assert_eq!(window.notice(), "There is no text on the clipboard");
    window.copy_text("let tide = 5;\r\nlet wind = 2;\r\n");
    window.run(Cmd::CompareClipboard);
    window.until_seen(|window| window.is_drawn("pair.count"));
    assert_eq!(window.titles().last().unwrap(), "Clipboard - tide.rs");
    assert!(window.is_drawn("pair.copy.0") && !window.is_drawn("pair.copy.1"));
    assert_eq!(window.changes(), 2);
    let languages = window.pair(|pair, _| pair.sides.each_ref().map(|side| side.language.name));
    assert_eq!(languages, ["Rust", "Rust"]);
    assert!(!window.pair(|pair, _| pair.is_dirty()));
    // The change goes into the file, and nobody is asked about the copy.
    window.click("pair.right.0");
    window.click("Save both");
    assert!(window.file("fork/tide.rs").starts_with("let tide = 5;"));
    // The copy is there again after a restart.
    window.wait(800);
    let mut window = window.again();
    window.until_seen(|window| window.is_drawn("pair.count"));
    assert_eq!(window.both()[LEFT], "let tide = 5;\nlet wind = 2;\n");
    assert!(!window.pair(|pair, _| pair.is_dirty()));
    window.run(Cmd::CloseTab);
    assert_eq!(window.titles(), ["tide.rs"], "it closes without a question");
}

#[test]
fn tabs_without_a_file_are_compared() {
    let mut window = Window::plain("compare-untitled", &TIDES);
    window.run(Cmd::NewFile);
    window.type_in("one two");
    let first = window.active_id();
    window.act(Act::ChooseTab(first));
    assert_eq!(window.notice(), "one two is chosen for comparing");
    window.run(Cmd::NewFile);
    window.type_in("one three");
    let second = window.active_id();
    window.act(Act::CompareTab(second));
    window.until_seen(|window| window.is_drawn("pair.count"));
    assert_eq!(window.titles().last().unwrap(), "one two - one three");
    assert_eq!(window.both(), ["one two", "one three"]);
    // It goes to another window with both texts.
    let id = window.active_id();
    window.act(Act::TabToWindow(id));
    window.wait(500);
    assert_eq!(window.titles(), ["one two", "one three"]);
    // A folder is nothing to compare a text with, and neither is a third side.
    window.act(Act::CompareWithChosen(window.path("fork")));
    assert_eq!(
        window.notice(),
        "A text is compared with a file, not with a folder"
    );
    window.act(Act::CompareWithChosen(window.path("gone.rs")));
    assert!(window.notice().ends_with("is not there"));
    std::fs::write(window.path("a.bin"), b"\0\x01").unwrap();
    window.act(Act::CompareWithChosen(window.path("a.bin")));
    window.wait(300);
    assert_eq!(window.notice(), "a.bin is too large or not text");
}

#[test]
fn a_field_of_the_section_stands_for_the_clipboard_or_a_tab() {
    use crate::ui::compare_view::Loose;
    let mut window = Window::plain("compare-loose", &TIDES);
    window.run(Cmd::NewFile);
    window.type_in("typed");
    let id = window.active_id();
    window.run(Cmd::ShowCompare);
    window.act(Act::FillSide(LEFT, Loose::Tab(id)));
    window.act(Act::FillSide(RIGHT, Loose::Clipboard));
    // What was copied last counts, not what was there when it was chosen.
    window.copy_text("copied");
    window.click("Swap");
    window.click("Compare");
    window.until_seen(|window| window.is_drawn("pair.count"));
    assert_eq!(window.both(), ["copied", "typed"]);
    window.run(Cmd::CloseTab);
    window.update(|this, window, cx| {
        this.close_now(&[id], window, cx);
        this.compare_typed(window, cx);
    });
    assert_eq!(window.notice(), "typed is not open any more");
    window.update(|this, window, cx| {
        this.compare.three = true;
        this.fill_loose(RIGHT, Loose::Clipboard, window, cx);
        this.fill_loose(crate::files::compare::BASE, Loose::Clipboard, window, cx);
        this.compare_typed(window, cx);
    });
    assert_eq!(window.notice(), "A text without a file has one other side");
}

#[test]
fn a_launch_waits_for_compared_pictures_as_well() {
    let mut window = Window::plain("compare-picture-waits", &[("a.txt", "a\n")]);
    let paths = ["one.png", "two.png"]
        .map(|name| window.path(name))
        .to_vec();
    for (index, path) in paths.iter().enumerate() {
        let side = index as u32 + 4;
        let bytes = crate::files::picture::sample(side, side, [1, 2, 3, 255]);
        std::fs::write(path, bytes).unwrap();
    }
    let token = window.token("picture.waits");
    window.comes(paths, Comparing::Now, Some(token.clone()));
    window.wait(300);
    assert!(token.exists() && window.is_drawn("picture.before"));
    window.run(Cmd::CloseTab);
    assert!(!token.exists());
}

#[test]
fn compared_files_stay_unwrapped_when_wrapping_is_turned_on() {
    let long = format!("{}\nend\n", "tide ".repeat(400));
    let files = [("a.txt", long.as_str()), ("b.txt", long.as_str())];
    let mut window = Window::plain("compare-wrap", &files);
    window.set(|settings| settings.word_wrap = false);
    let sides = vec![window.path("a.txt"), window.path("b.txt")];
    window.act(Act::Compare(sides));
    window.wait(500);
    window.set(|settings| settings.word_wrap = true);
    window.wait(500);
    let rows_apart = window.pair(|pair, cx| {
        [LEFT, RIGHT].map(|side| {
            let editor = pair.sides[side].editor.read(cx);
            let top = |row| editor.row_bounds(row).unwrap().top();
            (top(1) - top(0)) / editor.line_height().unwrap()
        })
    });
    assert_eq!(rows_apart, [1., 1.]);
}

#[test]
fn the_keys_go_through_the_rows_of_two_folders() {
    let mut window = Window::plain("compare-keys", &SIDES);
    window.compare(window.sides());
    let paths = |window: &mut Window| {
        window.folders(|tab| {
            let rows = tab.rows();
            let items = &tab.compared.items;
            rows.iter()
                .map(|row| items[row.item].path.clone())
                .collect::<Vec<_>>()
        })
    };
    let current = |window: &mut Window| {
        let current = window.folders(|tab| tab.choice.current().map(Path::to_path_buf));
        current.map(|path| path.to_string_lossy().into_owned())
    };
    let chosen = |window: &mut Window| window.folders(|tab| tab.choice.len());
    let rows = paths(&mut window);
    window.click("folders.row.src");
    assert!(paths(&mut window).len() > rows.len(), "the folder opened");
    window.keys("left");
    assert_eq!(paths(&mut window), rows, "and closed with the key");
    window.keys("right");
    window.keys("right");
    let opened = paths(&mut window);
    let inside = opened
        .iter()
        .position(|path| path == "src")
        .map(|at| opened[at + 1].clone());
    assert_eq!(current(&mut window), inside, "into the folder");
    window.keys("left");
    assert_eq!(current(&mut window).as_deref(), Some("src"), "back to it");
    window.keys("home");
    let first = paths(&mut window)[0].clone();
    assert_eq!(current(&mut window), Some(first));
    window.keys("shift-down shift-down");
    assert_eq!(chosen(&mut window), 3);
    window.keys("ctrl-a");
    assert_eq!(chosen(&mut window), paths(&mut window).len());
    window.keys("escape");
    assert_eq!(chosen(&mut window), 0);
    window.keys("end");
    let last = paths(&mut window).last().cloned();
    assert_eq!(current(&mut window), last);
    // src is still open.
    window.click("folders.row.src/tide.rs");
    window.keys("enter");
    window.wait(500);
    assert!(
        window
            .titles()
            .iter()
            .any(|title| title == "tide.rs - tide.rs")
    );
}

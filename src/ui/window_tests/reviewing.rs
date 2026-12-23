//! Going through the changes: what a comparison leaves out, files marked as
//! viewed, and branches beside each other (spec 8.3, 8.8 and 8.9).

use super::*;
use crate::ui::reviewing::Stop;
use gpui_kit::component::diff::{DiffLineRange, DiffSide};

const OLD: &str = "fn tide() {\n    rise();\n    turn();\n    fall();\n}\n\nfn ebb() {}\n";
/// The body stands further in, one line of it is another, and a blank line
/// more is at the end.
const NEW: &str = "fn tide() {\n    if moon() {\n        rise();\n        turn(2);\n        fall();\n    }\n}\n\n\nfn ebb() {}\n";

impl Window {
    /// A repository of one commit, with other texts on the disk.
    fn changed(name: &str, files: &[(&str, &str, &str)]) -> Window {
        let old: Vec<(&str, &str)> = files.iter().map(|(file, old, _)| (*file, *old)).collect();
        let mut window = Window::plain(name, &old);
        make_repository(&window.folder);
        window.git(&["add", "."]);
        window.git(&["commit", "--quiet", "--message", "One"]);
        for (file, _, new) in files {
            std::fs::write(window.path(file), new).unwrap();
        }
        window.update(|this, _, cx| this.find_repositories(cx));
        window.wait(500);
        window
    }
}

#[test]
fn spaces_are_left_out_and_stay_out_of_the_index() {
    let files = [("tide.rs", OLD, NEW), ("same.rs", "a\n  b\n", "a\n    b\n")];
    let mut window = Window::changed("overlook", &files);
    window.act(Act::ShowChange("tide.rs".into()));
    let all = diff(&mut window, |diff| diff.changes.len());
    assert!(!window.is_drawn("diff.hidden"));
    window.click("diff.spaces");
    window.click("diff.blank");
    let (left, hidden) = diff(&mut window, |diff| {
        (diff.changes.clone(), diff.hidden.clone().unwrap())
    });
    assert!(all <= left.len(), "{all} runs of lines, {left:?}");
    // The new condition, the line that is another one, the closing brace.
    let lines: usize = left.iter().map(|change| change.new.len()).sum();
    // One of the two closing braces is the old one, further in.
    assert_eq!((lines, hidden.lines), (3, 4));
    assert!(window.is_drawn("diff.hidden") && window.is_drawn("diff.map"));
    // Staging takes what is seen, with the lines around it as they were.
    window.keys("alt-f5");
    assert!(diff(&mut window, |diff| diff.changes[diff.current]
        .new
        .contains(&3)));
    window.click("Stage change");
    let staged = window.git(&["show", ":tide.rs"]);
    let only = OLD.replace("    turn();\n", "        turn(2);\n");
    assert_eq!(staged, only.trim_end());
    // Reverting puts that back and leaves the new indent of the others.
    window.git(&["reset", "--quiet"]);
    window.update(|this, window, cx| this.refresh_diffs(window, cx));
    window.click("Revert change");
    let now = window.file("tide.rs");
    assert_eq!(now, NEW.replace("        turn(2);\n", "    turn();\n"));
    // It is one setting: the next file is looked at the same way.
    window.act(Act::ShowChange("same.rs".into()));
    assert_eq!(
        diff(&mut window, |diff| diff.nothing.clone()).unwrap(),
        "Only spaces and blank lines differ"
    );
    window.click("diff.spaces");
    assert_eq!(diff(&mut window, |diff| diff.changes.len()), 1);
}

#[test]
fn blocks_that_moved_have_a_color_in_a_diff_and_in_the_history() {
    let (first, second) = ("one();\ntwo();\n", "three();\nfour();\nfive();\n");
    let (old, new) = (format!("{first}{second}"), format!("{second}{first}"));
    let mut window = Window::changed("moved", &[("a.js", &old, &new)]);
    window.act(Act::ShowChange("a.js".into()));
    window.click("diff.moved");
    let moved = diff(&mut window, |diff| diff.hidden.clone().unwrap().moved);
    assert_eq!(moved, [true, true]);
    assert!(!window.is_drawn("diff.hidden"), "nothing is left out");
    window.git(&["commit", "--quiet", "--all", "--message", "Turn it round"]);
    window.act(Act::FileHistory("a.js".into()));
    window.wait(300);
    let hidden = |window: &mut Window| {
        window.read(|this| match &this.active_tab().unwrap().content {
            Content::Versions(versions) => versions.hidden.clone(),
            _ => panic!("the history of the file"),
        })
    };
    assert_eq!(hidden(&mut window).unwrap().moved, [true, true]);
    window.click("versions.moved");
    assert_eq!(hidden(&mut window), None);
}

const FILES: [(&str, &str, &str); 3] = [
    (
        "a.rs",
        "1\n2\n3\n4\n5\n6\n7\n8\n9\n",
        "one\n2\n3\n4\n5\n6\n7\n8\nnine\n",
    ),
    ("src/b.rs", "b\n", "B\n"),
    ("z.rs", "z\n", "Z\n"),
];

impl Window {
    fn shown_diff(&mut self) -> (String, usize) {
        self.read(|this| {
            let diff = this.active_tab().and_then(|tab| tab.diff());
            diff.map(|diff| (diff.name.clone(), diff.current))
                .expect("a comparison of git")
        })
    }

    fn viewed(&mut self, name: &str) -> bool {
        let stop = Stop::Change {
            root: self.read(|this| this.root()),
            staged: false,
            name: name.into(),
        };
        self.read(|this| this.is_viewed(&stop))
    }
}

#[test]
fn one_goes_from_file_to_file_and_marks_what_was_viewed() {
    let mut window = Window::changed("review", &FILES);
    window.keys("ctrl-3");
    assert!(!window.is_drawn("git.viewed"));
    // From anywhere this is how one begins: the folders stand first.
    window.keys("f8");
    assert_eq!(window.shown_diff(), ("src/b.rs".into(), 0));
    assert!(!window.viewed("src/b.rs"), "opening is not viewing");
    // Past the last change comes the next file, shown the same way.
    window.click("diff.inline");
    window.keys("alt-f5");
    assert_eq!(window.shown_diff(), ("a.rs".into(), 0));
    assert!(diff(&mut window, |diff| diff.inline));
    window.keys("alt-f5");
    assert_eq!(window.shown_diff(), ("a.rs".into(), 1));
    window.keys("alt-f5");
    assert_eq!(window.shown_diff(), ("z.rs".into(), 0));
    assert_eq!(window.titles().len(), 1, "one tab for all of them");
    // Back comes the last change of the file before.
    window.keys("alt-shift-f5");
    assert_eq!(window.shown_diff(), ("a.rs".into(), 1));
    window.keys("f8");
    assert!(window.viewed("a.rs"));
    assert_eq!(window.shown_diff().0, "z.rs");
    window.keys("shift-f8");
    assert!(window.viewed("z.rs"));
    window.keys("shift-f8");
    assert!(!window.viewed("z.rs"));
    window.keys("alt-f5");
    assert!(window.notice().contains("At the first file again. 1 of 3"));
    window.keys("f8");
    window.keys("f8");
    assert!(window.notice().contains("All 3 files are viewed"));
    assert!(window.is_drawn("git.viewed") && window.is_drawn("viewed.a.rs"));
    // The mark of a file goes when the file changes.
    std::fs::write(window.path("a.rs"), "another text\n").unwrap();
    window.update(|this, _, cx| this.look_all(cx));
    assert_eq!(
        FILES.map(|(name, ..)| window.viewed(name)),
        [false, true, true]
    );
    window.keys("f8");
    assert_eq!(window.shown_diff().0, "a.rs");
}

#[test]
fn the_marks_are_there_after_a_restart_and_go_with_a_commit() {
    let mut window = Window::changed("review-restart", &FILES);
    window.act(Act::ShowChange("z.rs".into()));
    window.click("review.viewed");
    assert!(window.viewed("z.rs"));
    let (data, folder) = (window.data.clone(), window.folder.clone());
    let place = std::mem::take(&mut window.place);
    drop(window);
    let mut window = Window::open_on(data, place, Some(folder), false);
    window.wait(500);
    assert!(window.viewed("z.rs") && !window.viewed("a.rs"));
    // What is staged is the text that was viewed.
    window.act(Act::Stage(vec!["z.rs".into()]));
    let staged = Stop::Change {
        root: window.read(|this| this.root()),
        staged: true,
        name: "z.rs".into(),
    };
    assert!(window.read(|this| this.is_viewed(&staged)));
    // The last change that was staged leaves the file; one goes on from there.
    window.act(Act::ShowChange("src/b.rs".into()));
    window.click("Stage change");
    window.keys("alt-f5");
    assert_eq!(window.shown_diff().0, "a.rs");
    // What is typed and not saved is not what the mark would stand for.
    window.open("a.rs");
    window.type_in("x");
    window.act(Act::ShowChange("a.rs".into()));
    window.keys("shift-f8");
    assert!(!window.viewed("a.rs"));
    assert!(window.notice().contains("Save a.rs first"));
}

fn between<R>(window: &mut Window, read: impl FnOnce(&crate::ui::between::BetweenTab) -> R) -> R {
    window.read(|this| match &this.active_tab().unwrap().content {
        Content::Between(between) => read(between),
        _ => panic!("a comparison of branches"),
    })
}

/// "side" has two commits more than "main", which has one of its own.
fn branches(name: &str) -> Window {
    let same = |file: (&'static str, &'static str, &'static str)| (file.0, file.1, file.1);
    let mut window = Window::changed(name, &FILES.map(same));
    window.git(&["switch", "--quiet", "--create", "side"]);
    std::fs::write(window.path("a.rs"), FILES[0].2).unwrap();
    window.git(&["commit", "--quiet", "--all", "--message", "Side"]);
    std::fs::write(window.path("src/new.rs"), "new\n").unwrap();
    window.git(&["add", "."]);
    window.git(&["commit", "--quiet", "--message", "Side again"]);
    window.git(&["switch", "--quiet", "main"]);
    std::fs::write(window.path("z.rs"), "main\n").unwrap();
    window.git(&["commit", "--quiet", "--all", "--message", "Main"]);
    window.git(&["switch", "--quiet", "side"]);
    window.update(|this, _, cx| this.look_all(cx));
    window
}

#[test]
fn a_branch_is_compared_with_another_one() {
    let mut window = branches("between");
    window.run(Cmd::CompareBranches);
    window.type_in("main");
    window.keys("enter");
    assert_eq!(window.titles(), ["side against main"]);
    assert_eq!(
        between(&mut window, |tab| tab.order.clone()),
        ["src/new.rs", "a.rs"],
        "only what the branch added"
    );
    assert_eq!(window.shown_diff().0, "src/new.rs");
    window.keys("alt-f5");
    window.keys("alt-f5");
    assert_eq!(window.shown_diff(), ("a.rs".into(), 1));
    window.keys("up");
    assert_eq!(window.shown_diff().0, "src/new.rs");
    window.click("touched.a.rs");
    assert_eq!(window.shown_diff().0, "a.rs");
    window.keys("f8");
    assert!(between(&mut window, |tab| tab.viewed.contains("a.rs")));
    // Everything that differs, and the other way round.
    window.click("between.whole");
    assert_eq!(between(&mut window, |tab| tab.files.len()), 3);
    assert!(
        between(&mut window, |tab| tab.viewed.contains("a.rs")),
        "it is the same change"
    );
    window.click("between.since");
    window.click("between.swap");
    assert_eq!(between(&mut window, |tab| tab.order.clone()), ["z.rs"]);
    window.click("between.swap");
    // A commit is in it at once; what is not committed is told to be not.
    std::fs::write(window.path("more.rs"), "more\n").unwrap();
    window.update(|this, _, cx| this.look_all(cx));
    assert!(window.is_drawn("between.uncommitted"));
    window.git(&["add", "."]);
    window.git(&["commit", "--quiet", "--message", "More"]);
    window.update(|this, _, cx| this.look_all(cx));
    assert_eq!(between(&mut window, |tab| tab.files.len()), 3);
    assert!(!window.is_drawn("between.uncommitted"));
    // It is there again after a restart.
    window.wait(800);
    let (data, folder) = (window.data.clone(), window.folder.clone());
    let place = std::mem::take(&mut window.place);
    drop(window);
    let mut window = Window::open_on(data, place, Some(folder), true);
    window.wait(500);
    assert_eq!(window.titles(), ["side against main"]);
    assert_eq!(between(&mut window, |tab| tab.files.len()), 3);
}

#[test]
fn branches_that_are_gone_or_the_same_say_so() {
    let mut window = branches("between-odd");
    window.act(Act::CompareWithBranch("side".into()));
    assert!(between(&mut window, |tab| tab.is_read() && tab.files.is_empty()));
    let id = window.read(|this| this.active_tab().unwrap().id);
    window.act(Act::BetweenFrom(id, "nowhere".into()));
    assert!(between(&mut window, |tab| tab.wrong.is_some()));
    window.act(Act::BetweenFrom(id, "main".into()));
    window.act(Act::BetweenTo(id, "side".into()));
    assert_eq!(between(&mut window, |tab| tab.files.len()), 2);
    // The same branches are one tab.
    window.act(Act::CompareWithBranch("main".into()));
    assert_eq!(window.titles().len(), 1);
    window.act(Act::View(
        vec![Stop::Between {
            tab: id,
            name: "a.rs".into(),
        }],
        true,
    ));
    window.act(Act::View(
        vec![Stop::Between {
            tab: id,
            name: "a.rs".into(),
        }],
        false,
    ));
    assert!(between(&mut window, |tab| tab.viewed.is_empty()));
}

#[test]
fn a_file_takes_a_change_from_another_branch() {
    let mut window = branches("between-file");
    window.open("z.rs");
    window.run(Cmd::CompareFileWithBranch);
    window.type_in("main");
    window.keys("enter");
    assert_eq!(window.titles(), ["z.rs", "z.rs (main)"]);
    window.click("Take change");
    assert_eq!(window.text_of("z.rs"), "main\n");
    assert_eq!(
        diff(&mut window, |diff| diff.nothing.clone()).unwrap(),
        "No differences"
    );
    // What is in no repository has no branch.
    window.run(Cmd::NewFile);
    window.run(Cmd::CompareFileWithBranch);
    assert!(window.notice().contains("in no repository"));
}

#[test]
fn compared_folders_are_gone_through_file_by_file() {
    let files = [
        ("left/a.txt", "1\n2\n3\n"),
        ("right/a.txt", "one\n2\nthree\n"),
        ("left/in/b.txt", "b\n"),
        ("right/in/b.txt", "B\n"),
        ("left/only.txt", "x\n"),
    ];
    let mut window = Window::plain("review-folders", &files);
    let sides = vec![window.path("left"), window.path("right")];
    window.act(Act::Compare(sides.clone()));
    let wait = |window: &mut Window| {
        for _ in 0..200 {
            std::thread::sleep(Duration::from_millis(10));
            window.wait(250);
            let is_read = window.read(|this| {
                this.tabs().all(|tab| match &tab.content {
                    Content::Folders(folders) => !folders.is_reading(),
                    _ => true,
                })
            });
            if is_read {
                return;
            }
        }
        panic!("the comparison never ended");
    };
    wait(&mut window);
    let front = |window: &mut Window| window.read(|this| this.active_tab().unwrap().title());
    window.keys("alt-f5");
    let id = window.read(|this| this.active_tab().unwrap().id);
    window.act(Act::CompareOpen(id));
    assert_eq!(front(&mut window), "b.txt - b.txt");
    window.keys("alt-f5");
    assert_eq!(front(&mut window), "a.txt - a.txt", "past the only change");
    window.keys("alt-f5");
    assert_eq!(front(&mut window), "a.txt - a.txt", "it has another one");
    window.keys("f8");
    assert_eq!(front(&mut window), "only.txt");
    let viewed = |window: &mut Window, path: &str| {
        window.read(|this| {
            let stop = Stop::Beside {
                tab: id,
                path: path.into(),
            };
            this.is_viewed(&stop)
        })
    };
    assert!(viewed(&mut window, "a.txt") && !viewed(&mut window, "in/b.txt"));
    // The marks are kept with the folders.
    let (data, folder) = (window.data.clone(), window.folder.clone());
    let place = std::mem::take(&mut window.place);
    drop(window);
    let mut window = Window::open_on(data, place, Some(folder), false);
    window.act(Act::Compare(sides));
    wait(&mut window);
    let id = window.read(|this| this.active_tab().unwrap().id);
    let stop = |path: &str| Stop::Beside {
        tab: id,
        path: path.into(),
    };
    assert!(window.read(|this| this.is_viewed(&stop("a.txt"))));
    window.act(Act::View(vec![stop("a.txt"), stop("in/b.txt")], true));
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(window.path("right/a.txt"), "changed again\n").unwrap();
    window.update(|this, _, cx| this.read_folders(id, cx));
    wait(&mut window);
    assert!(!window.read(|this| this.is_viewed(&stop("a.txt"))));
    assert!(window.read(|this| this.is_viewed(&stop("in/b.txt"))));
}

impl Window {
    /// The bytes of a file as the index has them.
    fn staged(&self, repository: &str, name: &str) -> Vec<u8> {
        let git = crate::git::Git::discover(&self.path(repository)).unwrap();
        git.file_at("", name).unwrap()
    }

    fn put(&mut self, name: &str, bytes: &[u8]) {
        std::fs::write(self.path(name), bytes).unwrap();
        self.update(|this, window, cx| {
            this.look_all(cx);
            this.refresh_diffs(window, cx);
        });
        self.wait(500);
    }

    fn selects(&mut self, range: DiffLineRange) {
        let state = self.read(|this| this.active_tab().unwrap().diff().unwrap().state.clone());
        state.update(&mut self.cx, |state, cx| {
            state.set_selected_lines(Some(range), cx);
        });
        self.settle();
    }
}

fn cyrillic(text: &str) -> Vec<u8> {
    encoding_rs::WINDOWS_1251.encode(text).0.into_owned()
}

#[test]
fn lines_of_a_file_in_another_encoding_are_staged_and_reverted_in_it() {
    let old = "Перший рядок журналу\r\nдругий рядок журналу\r\nтретій рядок журналу\r\n";
    let edited = old.replace("другий", "інший");
    let new = format!("{edited}четвертий рядок журналу\r\n");
    let mut window = Window::plain("cp1251", &[("a.txt", "")]);
    std::fs::write(window.path("a.txt"), cyrillic(old)).unwrap();
    make_repository(&window.folder);
    window.git(&["add", "."]);
    window.git(&["commit", "--quiet", "--message", "One"]);
    window.update(|this, _, cx| this.find_repositories(cx));
    window.put("a.txt", &cyrillic(&new));
    window.act(Act::ShowChange("a.txt".into()));
    window.click("Stage change");
    assert_eq!(window.staged("", "a.txt"), cyrillic(&edited));
    window.wait(500);
    window.click("Revert change");
    assert_eq!(
        std::fs::read(window.path("a.txt")).unwrap(),
        cyrillic(&edited)
    );
    // The same text in another encoding can't be mixed into the file.
    window.put("a.txt", new.as_bytes());
    window.click("Stage change");
    assert!(window.notice().contains("differ in encoding"));
    assert_eq!(window.staged("", "a.txt"), cyrillic(&edited));
}

#[test]
fn a_new_and_a_deleted_file_are_added_and_removed_as_a_whole() {
    let files = [("old.txt", "one\r\ntwo\r\n", "one\r\ntwo\r\n")];
    let mut window = Window::changed("whole", &files);
    std::fs::remove_file(window.path("old.txt")).unwrap();
    window.put("new.txt", b"fresh\n");
    let staged = |window: &mut Window| window.git(&["diff", "--cached", "--name-status"]);
    window.act(Act::ShowChange("new.txt".into()));
    window.click("Stage change");
    assert_eq!(staged(&mut window), "A\tnew.txt");
    window.act(Act::ShowStaged("new.txt".into()));
    window.click("Unstage change");
    assert_eq!(staged(&mut window), "");
    window.act(Act::ShowChange("old.txt".into()));
    window.click("Stage change");
    assert_eq!(staged(&mut window), "D\told.txt");
    window.act(Act::ShowStaged("old.txt".into()));
    window.click("Unstage change");
    assert_eq!(staged(&mut window), "");
    window.act(Act::ShowChange("old.txt".into()));
    window.click("Revert change");
    assert_eq!(window.file("old.txt"), "one\r\ntwo\r\n");
}

#[test]
fn a_comparison_stages_into_its_own_repository() {
    let files = [("one/a.txt", "a\n"), ("two/a.txt", "a\n")];
    let mut window = Window::plain("own-repository", &files);
    for name in ["one", "two"] {
        let folder = window.path(name);
        make_repository(&folder);
        git(&folder, &["add", "."]);
        git(&folder, &["commit", "--quiet", "--message", "One"]);
        std::fs::write(folder.join("a.txt"), "b\n").unwrap();
    }
    window.update(|this, _, cx| this.find_repositories(cx));
    window.wait(500);
    window.act(Act::ShowChange("a.txt".into()));
    window.update(|this, _, cx| this.turn_to(1, cx));
    window.click("Stage change");
    assert_eq!(window.staged("one", "a.txt"), b"b\n");
    assert_eq!(window.staged("two", "a.txt"), b"a\n");
}

#[test]
fn lines_selected_over_both_sides_of_the_inline_view_are_staged() {
    let files = [("a.txt", "a\nb\nc\n", "a\nB\nc\n")];
    let mut window = Window::changed("inline-selection", &files);
    window.act(Act::ShowChange("a.txt".into()));
    window.click("diff.inline");
    let from_removed_to_added =
        DiffLineRange::new("a.txt", DiffSide::Original, 2, 2).with_end_side(DiffSide::Modified);
    window.selects(from_removed_to_added);
    window.click("Stage lines");
    assert_eq!(window.staged("", "a.txt"), b"a\nB\nc\n");
}

#[test]
fn lines_ended_by_a_lone_return_are_not_taken_apart() {
    let files = [("a.log", "x\ry\nz\n", "x\ry\nZ\n")];
    let mut window = Window::changed("lone-return", &files);
    window.act(Act::ShowChange("a.log".into()));
    window.click("Stage change");
    assert!(window.notice().contains("can't be told apart"));
    window.click("Revert change");
    assert_eq!(window.file("a.log"), "x\ry\nZ\n");
}

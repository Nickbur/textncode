//! Files that are read in parts: their editor, saving, searching, and what
//! other programs do with them.

use super::*;
use crate::huge::document::Selection;
use crate::text::columns::Way;
use crate::ui::huge_tab::HugeTab;
use std::ops::Range;

/// A line with letters that make the file one that is read in parts.
fn heavy() -> String {
    "\u{437}\u{430}\u{442}\u{43e}\u{43a}\u{430} ".repeat(8_000)
}

/// Lines with numbers, and the heavy one at the end.
fn lines(count: usize) -> String {
    let mut text: String = (1..=count)
        .map(|line| format!("line {line} of the log\n"))
        .collect();
    text.push_str(&heavy());
    text
}

impl Window {
    fn huge<R>(&mut self, read: impl FnOnce(&HugeTab, &gpui_kit::App) -> R) -> R {
        self.workbench.read_with(&self.cx, |this, cx| {
            read(this.huge().expect("a large file"), cx)
        })
    }

    /// A part of the text by its lines, from 1.
    fn part(&mut self, lines: Range<u64>) -> String {
        self.huge(|huge, cx| {
            let text = huge.editor.read(cx).text();
            text.read(text.line_start(lines.start - 1)..text.line_start(lines.end - 1))
        })
    }

    fn far_chosen(&mut self) -> Vec<String> {
        self.huge(|huge, cx| {
            let editor = huge.editor.read(cx);
            let ranges = editor.selections.iter().map(Selection::range);
            ranges.map(|range| editor.text().read(range)).collect()
        })
    }

    /// The line and the column of the caret, from 1.
    fn at(&mut self) -> (u64, u64) {
        self.huge(|huge, cx| {
            let (line, column) = huge.editor.read(cx).position();
            (line + 1, column + 1)
        })
    }

    /// The first line on the screen, from 1.
    fn top(&mut self) -> u64 {
        self.huge(|huge, cx| {
            let editor = huge.editor.read(cx);
            editor.text().line_of(editor.top) + 1
        })
    }
}

#[test]
fn a_file_in_parts_is_typed_into_like_any_other() {
    let mut window = Window::plain("huge-type", &[("big.log", &lines(3000))]);
    window.open("big.log");
    assert_eq!(window.at(), (1, 1));
    assert!(window.is_drawn("huge") && window.is_drawn("status.tier"));
    window.type_in("new ");
    window.keys("enter end");
    window.type_in(" (x");
    assert_eq!(window.part(1..3), "new \nline 1 of the log (x)\n");
    window.keys("backspace backspace");
    assert_eq!(window.part(1..3), "new \nline 1 of the log \n");
    assert!(window.read(|this| this.active_tab().unwrap().is_dirty()));
    window.keys("ctrl-z ctrl-z ctrl-z ctrl-z");
    assert_eq!(window.part(1..2), "line 1 of the log\n");
    assert!(!window.read(|this| this.active_tab().unwrap().is_dirty()));
    window.keys("ctrl-shift-z");
    assert_ne!(window.part(1..2), "line 1 of the log\n");
}

#[test]
fn a_pause_in_typing_begins_a_step_of_undo() {
    let mut window = Window::plain("huge-pause", &[("big.log", &lines(3000))]);
    window.open("big.log");
    window.type_in("one ");
    std::thread::sleep(Duration::from_millis(450));
    window.type_in("two ");
    window.keys("ctrl-z");
    assert_eq!(window.part(1..2), "one line 1 of the log\n");
    window.keys("ctrl-z");
    assert_eq!(window.part(1..2), "line 1 of the log\n");
}

#[test]
fn the_keys_move_and_select() {
    let mut window = Window::plain("huge-move", &[("big.log", &lines(3000))]);
    window.open("big.log");
    window.keys("down down right right");
    assert_eq!(window.at(), (3, 3));
    window.keys("end");
    assert_eq!(window.at(), (3, 18));
    window.keys("shift-home");
    assert_eq!(window.far_chosen(), ["line 3 of the log"]);
    window.keys("left ctrl-right ctrl-shift-right");
    assert_eq!(window.at().0, 3);
    assert_eq!(window.far_chosen().len(), 1);
    window.keys("pagedown pagedown");
    let (line, _) = window.at();
    assert!(line > 30 && window.top() > 3, "{line}");
    window.keys("ctrl-end");
    assert_eq!(window.at().0, 3001);
    assert!(window.top() > 2900);
    window.keys("ctrl-home");
    assert_eq!((window.at(), window.top()), ((1, 1), 1));
    window.keys("ctrl-a");
    assert_eq!(window.far_chosen()[0].len(), lines(3000).len());
    window.keys("escape");
    assert_eq!(window.far_chosen(), [""]);
}

#[test]
fn the_mouse_selects_scrolls_and_drags_the_bar() {
    let mut window = Window::plain("huge-mouse", &[("big.log", &lines(3000))]);
    window.open("big.log");
    let place = window.place("huge");
    let row = |line: f32| point(place.left() + px(150.), place.top() + px(26. * line - 13.));
    window.cx.simulate_click(row(5.), Modifiers::none());
    window.settle();
    assert_eq!(window.at().0, 5);
    window.drag(row(5.), row(7.));
    assert_eq!(window.far_chosen()[0].lines().count(), 3);
    window.cx.simulate_click(row(9.), Modifiers::shift());
    window.settle();
    assert_eq!(window.far_chosen()[0].lines().count(), 5);
    window.cx.simulate_click(row(2.), Modifiers::alt());
    window.settle();
    assert_eq!(window.far_chosen().len(), 2);
    let bar = point(place.right() - px(5.), place.top() + px(5.));
    window.drag(bar, point(bar.x, place.center().y));
    assert!(window.top() > 1000, "{}", window.top());
    window.drag(
        point(bar.x, place.bottom() - px(3.)),
        point(bar.x, place.top()),
    );
    assert_eq!(window.top(), 1);
}

#[test]
fn commands_work_on_lines_words_and_columns() {
    let mut window = Window::plain("huge-commands", &[("big.log", &lines(3000))]);
    window.open("big.log");
    window.run(Cmd::Line(LineCommand::Duplicate));
    assert_eq!(window.part(1..3), "line 1 of the log\n".repeat(2));
    window.run(Cmd::SelectLine);
    window.run(Cmd::Cut);
    assert_eq!(window.part(1..3), "line 1 of the log\nline 2 of the log\n");
    window.run(Cmd::Paste);
    assert_eq!(window.part(1..3), "line 1 of the log\n".repeat(2));
    window.run(Cmd::Undo);
    window.keys("ctrl-home");
    window.run(Cmd::AddNext);
    window.run(Cmd::AddNext);
    window.run(Cmd::AddNext);
    assert_eq!(window.far_chosen(), ["line", "line", "line"]);
    window.type_in("row");
    assert_eq!(
        window.part(1..4),
        "row 1 of the log\nrow 2 of the log\nrow 3 of the log\n"
    );
    window.keys("escape ctrl-home");
    (0..2).for_each(|_| window.run(Cmd::Columns(Way::Down)));
    (0..3).for_each(|_| window.run(Cmd::Columns(Way::Right)));
    assert_eq!(window.far_chosen(), ["row", "row", "row"]);
    window.run(Cmd::SplitSelection);
    window.run(Cmd::AddAll);
    let (line, _) = window.at();
    assert!(line >= 1);
}

#[test]
fn a_place_is_found_by_its_line() {
    let mut window = Window::plain("huge-line", &[("big.log", &lines(3000))]);
    window.open("big.log");
    window.run(Cmd::GoToLine);
    window.type_in("2500");
    assert_eq!(window.at().0, 2500);
    window.keys("escape");
    assert_eq!(window.at().0, 1);
    window.run(Cmd::GoToLine);
    window.type_in("99999");
    window.keys("enter");
    assert_eq!(window.at().0, 3001);
    let path = window.path("big.log");
    window.update(|this, window, cx| {
        let target = crate::ui::tabs::Target {
            line: 99,
            columns: 5..8,
        };
        this.open_at(&path, false, Some(target), window, cx);
    });
    assert_eq!(window.far_chosen(), ["100"]);
}

#[test]
fn saving_keeps_everything_but_the_change() {
    let text = lines(3000).replace('\n', "\r\n");
    let mut window = Window::plain("huge-save", &[("big.log", &text)]);
    window.open("big.log");
    window.type_in("first\n");
    window.run(Cmd::Save);
    window.wait(300);
    assert_eq!(window.file("big.log"), format!("first\r\n{text}"));
    assert!(!window.read(|this| this.active_tab().unwrap().is_dirty()));
    // The old places are undone on the new file.
    window.keys("ctrl-z");
    assert!(window.read(|this| this.active_tab().unwrap().is_dirty()));
    window.act(Act::Ending(LineEnding::Lf));
    window.act(Act::SaveWith(Charset::named("UTF-16LE").unwrap()));
    window.wait(300);
    let bytes = std::fs::read(window.path("big.log")).unwrap();
    let units: Vec<u16> = bytes
        .chunks(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    assert!(String::from_utf16(&units).unwrap() == lines(3000));
}

#[test]
fn a_file_that_grows_is_followed_and_a_new_one_is_read_again() {
    let mut window = Window::plain("huge-outside", &[("big.log", &lines(3000))]);
    window.open("big.log");
    window.caret(2000, 0);
    let path = window.path("big.log");
    let add = |text: &str| {
        use std::io::Write as _;
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
    };
    add("\nadded by another program\n");
    window.update(|this, _, cx| this.reread_files(cx));
    assert_eq!(window.part(3002..3003), "added by another program\n");
    assert_eq!(window.at().0, 2000);
    // Also with something unsaved in it.
    window.type_in("mine ");
    add("and once more\n");
    window.update(|this, _, cx| this.reread_files(cx));
    assert_eq!(window.part(3003..3004), "and once more\n");
    assert_eq!(window.part(2000..2001), "mine line 2000 of the log\n");
    assert!(!window.is_drawn("trouble"));
    // What came just before saving is in the file afterwards.
    add("the last one\n");
    window.run(Cmd::Save);
    window.wait(300);
    let saved = window.file("big.log");
    assert!(saved.ends_with("and once more\nthe last one\n"));
    assert_eq!(saved.matches("mine line 2000").count(), 1);
    assert_eq!(window.part(3004..3005), "the last one\n");
    std::fs::write(&path, lines(2500)).unwrap();
    window.update(|this, _, cx| this.reread_files(cx));
    assert_eq!(window.at().0, 2000);
    assert_eq!(
        window.huge(|huge, cx| huge.editor.read(cx).text().lines()),
        2501
    );
}

#[test]
fn a_large_file_is_saved_as_over_another_one() {
    let big = lines(3000);
    let mut window = Window::plain(
        "huge-save-as",
        &[("big.log", &big), ("other.log", "other\n")],
    );
    window.open("big.log");
    window.type_in("first ");
    files::answer(window.path("other.log"));
    window.keys("ctrl-shift-s");
    window.wait(500);
    assert_eq!(window.file("other.log"), format!("first {}", lines(3000)));
    assert_eq!(window.file("big.log"), lines(3000));
    assert!(!window.read(|this| this.active_tab().unwrap().is_dirty()));
}

#[test]
fn a_file_that_was_written_over_gives_back_what_was_typed() {
    let mut window = Window::plain("huge-over", &[("big.log", &lines(3000))]);
    window.open("big.log");
    window.type_in("my own words");
    let path = window.path("big.log");
    std::fs::write(&path, lines(100)).unwrap();
    window.update(|this, _, cx| this.reread_files(cx));
    let trouble = |window: &mut Window| window.huge(|huge, _| huge.trouble.clone());
    assert_eq!(trouble(&mut window), Some(Trouble::Overwritten));
    window.run(Cmd::Save);
    window.wait(300);
    assert_eq!(window.file("big.log"), lines(100), "nothing was written");
    assert_eq!(trouble(&mut window), Some(Trouble::Overwritten));
    let id = window.read(|this| this.active_tab().unwrap().id);
    window.update(|this, window, cx| {
        this.fix(id, crate::ui::editing::Fix::Typed, window, cx);
    });
    assert_eq!(window.text(), "my own words");
    window.update(|this, window, cx| {
        this.show_tab(id, window, cx);
        this.fix(id, crate::ui::editing::Fix::Reload, window, cx);
    });
    assert_eq!(trouble(&mut window), None);
    assert_eq!(window.part(100..101), "line 100 of the log\n");
    std::fs::remove_file(&path).unwrap();
    window.update(|this, _, cx| this.reread_files(cx));
    assert_eq!(trouble(&mut window), Some(Trouble::Deleted));
}

#[test]
fn a_large_file_that_another_one_took_the_place_of_is_not_written_over() {
    let mut window = Window::plain("huge-place", &[("big.log", &lines(3000))]);
    window.open("big.log");
    window.type_in("mine ");
    let path = window.path("big.log");
    let put = |text: &str| {
        // Another file gets the name, as programs save; the old one is still
        // there for the text that was read from it.
        let beside = path.with_extension("new");
        std::fs::write(&beside, text).unwrap();
        std::fs::rename(&beside, &path).unwrap();
    };
    put("a new log\n");
    window.run(Cmd::Save);
    window.wait(300);
    assert_eq!(window.file("big.log"), "a new log\n");
    let trouble = |window: &mut Window| window.huge(|huge, _| huge.trouble.clone());
    assert_eq!(trouble(&mut window), Some(Trouble::ChangedOnDisk));
    window.run(Cmd::Save);
    window.wait(300);
    assert_eq!(window.file("big.log"), "a new log\n");
    window.click("Keep mine");
    window.run(Cmd::Save);
    window.wait(300);
    assert!(window.file("big.log").starts_with("mine line 1 of"));
    assert_eq!(trouble(&mut window), None);
}

#[test]
fn the_search_counts_and_goes_from_match_to_match() {
    let mut window = Window::plain("huge-find", &[("big.log", &lines(3000))]);
    window.open("big.log");
    window.caret(1500, 0);
    window.run(Cmd::Find);
    window.type_in("line 2");
    window.wait(200);
    let found = |window: &mut Window| window.huge(|huge, cx| huge.found(cx));
    assert_eq!(found(&mut window), "112 of 1 111");
    assert_eq!(window.at().0, 2000);
    window.run(Cmd::FindPrevious);
    assert_eq!(
        (window.at().0, found(&mut window)),
        (299, "111 of 1 111".into())
    );
    window.run(Cmd::FindNext);
    window.run(Cmd::FindNext);
    assert_eq!(window.at().0, 2001);
    window.run(Cmd::FindAll);
    assert_eq!(window.far_chosen().len(), 1111);
    window.keys("escape");
    window.run(Cmd::Find);
    window.type_in("nowhere");
    window.wait(200);
    assert_eq!(found(&mut window), "No matches");
}

#[test]
fn everything_is_replaced_after_a_question() {
    let mut window = Window::plain("huge-replace", &[("big.log", &lines(3000))]);
    window.open("big.log");
    window.run(Cmd::Replace);
    window.type_in("line");
    window.update(|this, window, cx| {
        let with = this.find.with.clone();
        with.update(cx, |input, cx| input.set_value("row", window, cx));
    });
    window.run(Cmd::ReplaceOne);
    assert_eq!(window.part(1..3), "row 1 of the log\nline 2 of the log\n");
    window.run(Cmd::ReplaceAll);
    window.wait(200);
    window.update(|this, window, cx| this.accept(window, cx));
    assert_eq!(window.part(3000..3001), "row 3000 of the log\n");
    assert_eq!(window.notice(), "Replaced in 2 999 places");
    window.keys("escape ctrl-z");
    assert_eq!(window.part(1..3), "row 1 of the log\nline 2 of the log\n");
}

#[test]
fn a_tab_with_a_large_file_closes_once_it_is_saved() {
    let mut window = Window::plain("huge-close", &[("big.log", &lines(3000))]);
    window.open("big.log");
    window.type_in("kept ");
    window.run(Cmd::CloseTab);
    window.update(|this, window, cx| this.accept(window, cx));
    window.wait(300);
    assert!(window.titles().is_empty());
    assert!(window.file("big.log").starts_with("kept line 1"));
}

#[test]
fn the_project_is_searched_and_changed_with_its_large_files() {
    let log = format!(
        "{}the key is here\n",
        "a quiet line of the log\n".repeat(1_450_000)
    );
    let files = [
        ("big.log", log.as_str()),
        ("open.log", &format!("key\n{}", heavy())),
        ("small.txt", "key and key\n"),
    ];
    let mut window = Window::plain("huge-project", &files);
    window.open("open.log");
    window.type_in("key ");
    window.run(Cmd::ReplaceInProject);
    window.update(|this, window, cx| this.type_search("key", window, cx));
    window.wait(1000);
    let found = |window: &mut Window| {
        window.read(|this| {
            let files = this.search.found.iter();
            files
                .map(|file| (file.name.clone(), file.count, file.unsaved))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        found(&mut window),
        [
            ("big.log".into(), 1, false),
            ("open.log".into(), 2, true),
            ("small.txt".into(), 2, false)
        ]
    );
    let hit = window.read(|this| this.search.found[0].hits[0].clone());
    assert_eq!((hit.line, hit.column), (1_450_000, 4));
    window.update(|this, window, cx| {
        let with = this.search.with.clone();
        with.update(cx, |input, cx| input.set_value("lock", window, cx));
        this.replace_in_files(window, cx);
    });
    window.wait(1000);
    assert_eq!(window.notice(), "Replaced in 5 places of 3 files");
    assert_eq!(window.file("small.txt"), "lock and lock\n");
    assert!(window.file("big.log") == log.replace("key", "lock"));
    assert_eq!(window.part(1..2), "lock lock\n");
    window.update(|this, _, cx| this.undo_replace(cx));
    window.wait(1000);
    assert_eq!(window.file("small.txt"), "key and key\n");
    assert!(window.file("big.log") == log);
    window.keys("ctrl-z");
    assert!(window.read(|this| this.active_tab().is_some()));
}

/// What is waiting for the next run in the folder of the session.
fn kept_files(window: &Window) -> Vec<String> {
    let sessions = crate::config::sessions_dir(&window.data);
    let folder = std::fs::read_dir(sessions)
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let files = std::fs::read_dir(folder.path()).unwrap().flatten();
    let mut names: Vec<_> = files
        .map(|file| file.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn unsaved_changes_of_a_large_file_come_back() {
    let mut window = Window::plain("huge-again", &[("big.log", &lines(3000))]);
    window.open("big.log");
    window.type_in("first ");
    window.wait(500);
    assert_eq!(kept_files(&window), ["1.pieces", "session.json"]);
    window.caret(2000, 0);
    window.run(Cmd::Line(LineCommand::MoveUp));
    window.type_in("moved ");
    window.wait(500);
    let before = window.part(1..3002);
    let (at, top) = (window.at(), window.top());
    let mut window = window.again();
    assert!(window.part(1..3002) == before);
    assert_eq!((window.at(), window.top()), (at, top));
    assert!(window.read(|this| this.active_tab().unwrap().is_dirty()));
    assert_eq!(window.notice(), "Brought back 1 unsaved tab");
    window.type_in("again ");
    let mut window = window.again();
    assert!(window.part(1990..2003).contains("moved again line 2000"));
    window.run(Cmd::Save);
    window.wait(500);
    assert_eq!(window.file("big.log").matches("again").count(), 1);
    assert_eq!(kept_files(&window), ["session.json"]);
    let mut window = window.again();
    assert!(!window.read(|this| this.active_tab().unwrap().is_dirty()));
    assert_eq!(window.at().0, 1999);
}

#[test]
fn a_large_file_comes_back_read_as_it_was_and_saved_as_chosen() {
    let mut window = Window::plain("huge-encoding", &[("big.log", &lines(3000))]);
    window.open("big.log");
    window.type_in("first ");
    // windows-1252 has none of the letters of the last line: nothing is saved,
    // and the choice waits.
    let western = Charset::named("windows-1252").unwrap();
    window.act(Act::SaveWith(western));
    window.wait(500);
    let chosen = window.huge(|huge, _| huge.format.charset);
    let before = window.part(1..3002);
    let mut window = window.again();
    assert!(window.part(1..3002) == before, "read as UTF-8 again");
    assert_eq!(window.huge(|huge, _| huge.format.charset), chosen);
    assert!(window.read(|this| this.active_tab().unwrap().is_dirty()));
}

#[test]
fn a_small_file_that_became_large_keeps_what_was_typed_and_is_not_read_whole() {
    let mut window = Window::plain("huge-became", &[("a.txt", "small\n")]);
    window.open("a.txt");
    window.type_in("typed ");
    window.wait(500);
    std::fs::write(window.path("a.txt"), lines(100)).unwrap();
    let mut window = window.again();
    assert_eq!(window.text(), "typed small\n");
    let trouble = window.read(|this| {
        let tab = this.active_tab().unwrap();
        tab.text_tab().unwrap().trouble.clone()
    });
    assert_eq!(trouble, Some(Trouble::ChangedOnDisk));
}

#[test]
fn what_was_typed_outlives_the_file() {
    let mut window = Window::plain("huge-lost", &[("big.log", &lines(3000))]);
    window.open("big.log");
    window.type_in("my own words");
    window.wait(500);
    std::fs::write(window.path("big.log"), lines(10)).unwrap();
    let mut window = window.again();
    assert_eq!(window.titles(), ["big.log", "my own words"]);
    assert_eq!(window.part(1..2), "line 1 of the log\n");
    let id = window.read(|this| this.tabs().nth(1).unwrap().id);
    window.update(|this, window, cx| this.show_tab(id, window, cx));
    assert_eq!(window.text(), "my own words");
    assert!(window.read(|this| this.active_tab().unwrap().is_dirty()));
}

#[test]
fn a_large_tab_goes_to_another_window_with_its_history() {
    let mut window = Window::plain("huge-carry", &[("big.log", &lines(3000)), ("a.txt", "a")]);
    window.open("a.txt");
    window.open("big.log");
    window.type_in("typed ");
    window.run(Cmd::TabToWindow);
    assert_eq!(window.titles(), ["a.txt"]);
    let other = window.app.update(|cx| {
        let mut windows = super::super::workbenches(cx);
        windows.retain(|other| other.entity_id() != window.workbench.entity_id());
        windows.remove(0)
    });
    window.app.run_until_parked();
    window.app.update(|cx| {
        let editor = other.read(cx).huge().unwrap().editor.clone();
        editor.update(cx, |editor, cx| {
            assert_eq!(editor.text().read(0..12), "typed line 1");
            editor.undo(cx);
            assert_eq!(editor.text().read(0..6), "line 1");
        });
    });
}

#[test]
fn the_comparison_with_git_takes_what_is_typed() {
    let mut window = Window::project("");
    let text = lines(3000);
    std::fs::write(window.path("big.log"), &text).unwrap();
    window.git(&["add", "--force", "big.log"]);
    window.git(&["commit", "--quiet", "--message", "A log"]);
    window.open("big.log");
    window.caret(100, 0);
    window.type_in("mine ");
    window.run(Cmd::DiffFile);
    window.wait(500);
    let changes = diff(&mut window, |diff| (diff.changes.clone(), diff.is_huge));
    assert!(changes.1);
    assert_eq!(changes.0.len(), 1);
    assert_eq!(changes.0[0].old, 99..100);
    assert!(!window.is_drawn("diff.whole"));
    window.run(Cmd::FileHistory);
    window.wait(500);
    assert!(window.titles().contains(&"big.log (history)".into()));
    window.act(Act::OpenVersion("HEAD".into(), "big.log".into()));
    window.wait(500);
    let text_of = window.read(|this| this.active_tab().unwrap().title());
    assert!(text_of.starts_with("big.log at "), "{text_of}");
}

#[test]
fn git_changes_a_file_that_is_open_in_parts() {
    let mut window = Window::project("");
    let path = window.path("big.log");
    std::fs::write(&path, lines(3000)).unwrap();
    window.git(&["add", "--force", "big.log"]);
    window.git(&["commit", "--quiet", "--message", "A log"]);
    let changed = lines(3000).replace("line 7 of", "line seven of");
    std::fs::write(&path, &changed).unwrap();
    window.git(&["commit", "--quiet", "--message", "Seven", "big.log"]);
    window.open("big.log");
    assert_eq!(window.part(7..8), "line seven of the log\n");
    // The file is held open, and git has to be able to replace it.
    window.git(&["checkout", "--quiet", "HEAD~1", "--", "big.log"]);
    window.update(|this, _, cx| this.reread_files(cx));
    assert_eq!(window.part(7..8), "line 7 of the log\n");
    window.git(&["rm", "--quiet", "--force", "big.log"]);
    assert!(!path.exists());
    window.update(|this, _, cx| this.reread_files(cx));
    assert_eq!(
        window.huge(|huge, _| huge.trouble.clone()),
        Some(Trouble::Deleted)
    );
    assert_eq!(
        window.part(7..8),
        "line 7 of the log\n",
        "it is still there"
    );
    window.git(&["reset", "--quiet", "--hard"]);
    window.act(Act::RestoreVersion("HEAD~1".into(), "big.log".into()));
    window.update(|this, window, cx| this.accept(window, cx));
    window.wait(500);
    assert!(window.file("big.log") == lines(3000));
}

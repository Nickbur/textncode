//! From a name to its definition and its uses, back and forward, and the words
//! that are offered while one types (spec 4.8 and 6.4).

use super::*;
use crate::ui::palette::Offer;
use gpui_kit::NavigationDirection;

const STORE_TS: &str = "export class Store {
    async save(id: string) {
        const row = find(id);
        return row;
    }
}
";
const FIND_TS: &str = "export function find(id: string) {
    return id;
}
";
const MAIN_TS: &str = "import { Store } from './store';
const store = new Store();
store.save('a');
open();
";

const PROJECT: [(&str, &str); 5] = [
    ("src/store.ts", STORE_TS),
    ("src/find.ts", FIND_TS),
    ("src/main.ts", MAIN_TS),
    ("a/open.ts", "export function open() {}\n"),
    ("b/open.ts", "export function open() {}\n"),
];

impl Window {
    /// The files of the folder are listed beside the window.
    fn listed(name: &str) -> Window {
        let mut window = Window::plain(name, &PROJECT);
        window.wait(100);
        window
    }

    fn here(&mut self) -> (String, u32) {
        let name = self.read(|this| this.active_tab().unwrap().title());
        (name, self.line())
    }

    /// Back and Forward by the keys they have here. On macOS those are Ctrl+-
    /// and Ctrl+Shift+-, which `keys` cannot write the Windows way: Alt with an
    /// arrow there carries across a comparison.
    fn walk(&mut self, way: Cmd) {
        let keys = way.keys().expect("Back and Forward have keys");
        self.cx.simulate_keystrokes(&keys);
        self.settle();
    }

    fn side_button(&mut self, way: NavigationDirection) {
        let at = self.place("editor").center();
        let button = MouseButton::Navigate(way);
        self.cx.simulate_mouse_down(at, button, Modifiers::none());
        self.cx.simulate_mouse_up(at, button, Modifiers::none());
        self.settle();
    }
}

#[test]
fn a_name_leads_to_its_definition_and_back_again() {
    let mut window = Window::listed("definition");
    window.open("src/main.ts");
    window.caret(3, 8);
    window.keys("f12");
    window.wait(400);
    assert_eq!(window.here(), ("store.ts".into(), 2));
    assert_eq!(window.selected(), "save");
    window.caret(3, 21);
    window.keys("f12");
    window.wait(400);
    assert_eq!(window.here(), ("find.ts".into(), 1));
    // The variable of the function goes before anything outside.
    window.walk(Cmd::Back);
    assert_eq!(window.here(), ("store.ts".into(), 3));
    window.caret(4, 16);
    window.keys("f12");
    window.wait(400);
    assert_eq!(window.here(), ("store.ts".into(), 3));
    assert_eq!(window.selected(), "row");
    window.walk(Cmd::Back);
    assert_eq!(window.here(), ("main.ts".into(), 3));
    window.walk(Cmd::Forward);
    assert_eq!(window.here().0, "store.ts");
    window.walk(Cmd::Back);
    window.walk(Cmd::Back);
    assert_eq!(window.here().0, "main.ts", "there is nothing before it");
}

#[test]
fn several_definitions_are_a_list_and_none_is_told() {
    let mut window = Window::listed("definitions");
    window.open("src/main.ts");
    window.caret(4, 1);
    window.keys("f12");
    window.wait(400);
    assert!(window.read(|this| this.offers(Offer::Definitions)));
    let rows = window.read(|this| {
        let first = this.offered(0).unwrap();
        (this.palette.as_ref().unwrap().rows.len(), first.text)
    });
    assert_eq!(rows, (2, "a/open.ts".into()));
    window.keys("down enter");
    assert_eq!(window.here(), ("open.ts".into(), 1));
    assert!(window.read(|this| {
        let path = this.active_tab().and_then(|tab| tab.path()).unwrap();
        path.parent().is_some_and(|folder| folder.ends_with("b"))
    }));
    window.open("src/main.ts");
    window.caret(1, 2);
    window.keys("f12");
    window.wait(400);
    assert!(window.notice().contains("Nothing here defines"));
    window.run(Cmd::NewFile);
    window.keys("f12");
    window.wait(400);
    assert!(window.notice().contains("no name at the caret"));
}

#[test]
fn uses_are_found_in_the_whole_project() {
    let mut window = Window::listed("uses");
    window.open("src/store.ts");
    // On the definition itself one goes on to the uses.
    window.caret(2, 11);
    window.keys("f12");
    window.wait(400);
    let found = |window: &mut Window| {
        window.wait(300);
        window.read(|this| {
            let files = this.search.found.iter();
            files
                .map(|file| (file.name.clone(), file.count))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        found(&mut window),
        [("src/main.ts".to_string(), 1), ("src/store.ts".into(), 1)]
    );
    assert_eq!(window.read(|this| this.section), Section::Search);
    window.open("src/find.ts");
    window.caret(1, 22);
    window.keys("shift-f12");
    let files = found(&mut window);
    let ids: usize = files.iter().map(|file| file.1).sum();
    assert_eq!(
        (files.len(), ids),
        (2, 4),
        "id, and not inside of other words"
    );
    window.keys("ctrl-end");
    window.keys("shift-f12");
    assert!(window.notice().contains("Put the caret on a name"));
}

#[test]
fn a_click_with_ctrl_follows_a_name() {
    let mut window = Window::listed("ctrl-click");
    window.open("src/main.ts");
    window.wait(400);
    let at = window.tab(|tab, cx| {
        let offset = MAIN_TS.find("save").unwrap();
        let editor = tab.editor.read(cx);
        editor.range_to_bounds(&(offset..offset + 4)).unwrap()
    });
    let secondary = if cfg!(target_os = "macos") {
        Modifiers::command()
    } else {
        Modifiers::control()
    };
    // The files are read when the name is pointed at for the first time.
    window.cx.simulate_mouse_move(at.center(), None, secondary);
    window.wait(400);
    window.cx.simulate_click(at.center(), secondary);
    window.settle();
    window.wait(400);
    assert_eq!(window.here(), ("store.ts".into(), 2));
}

#[test]
fn words_are_offered_and_only_tab_takes_them() {
    let files = [
        (
            "a.ts",
            "const harborMaster = 1;\nconst harborMouth = 2;\n\n",
        ),
        ("b.ts", "const harborLight = harborMaster;\n"),
        ("notes.md", "harborMaster\n\n"),
    ];
    let mut window = Window::plain("words", &files);
    window.open("b.ts");
    window.open("a.ts");
    window.wait(500);
    let offered = |window: &mut Window| {
        window.read(|this| this.word_menu.as_ref().map(|menu| menu.words.clone()))
    };
    window.caret(4, 0);
    window.type_in("ha");
    assert_eq!(offered(&mut window), None, "two letters are too few");
    window.type_in("r");
    assert_eq!(
        offered(&mut window).unwrap(),
        ["harborMaster", "harborMouth", "harborLight"],
        "those of the file itself stand first"
    );
    assert!(window.is_drawn("words") && window.is_drawn("word.harborLight"));
    // Enter is a new line and nothing else.
    window.keys("enter");
    assert!(window.text().ends_with("har\n"));
    assert_eq!(offered(&mut window), None);
    window.type_in("har");
    window.keys("down tab");
    assert!(window.text().ends_with("har\nharborMouth"));
    assert_eq!(offered(&mut window), None);
    window.type_in(" har");
    window.keys("escape");
    assert_eq!(offered(&mut window), None);
    // The caret stays: Escape was for the list.
    window.keys("ctrl-space");
    window.click("word.harborLight");
    assert!(window.text().ends_with("harborMouth harborLight"));
    // A comment and a text of sentences are left alone.
    window.type_in("\n// har");
    assert_eq!(offered(&mut window), None);
    window.open("notes.md");
    window.caret(2, 0);
    window.type_in("harb");
    assert_eq!(offered(&mut window), None);
    window.wait(500);
    window.keys("ctrl-space");
    assert_eq!(offered(&mut window).unwrap()[0], "harborMaster");
    window.keys("left");
    assert_eq!(offered(&mut window), None, "the caret has left the word");
    window.set(|settings| settings.offer_words = false);
    window.open("a.ts");
    window.type_in("\nharb");
    assert_eq!(offered(&mut window), None);
}

#[test]
fn a_word_nobody_else_has_is_told_when_asked() {
    let mut window = Window::plain("no-words", &[("a.ts", "let a;\n")]);
    window.open("a.ts");
    window.wait(500);
    window.caret(2, 0);
    window.type_in("zeb");
    window.keys("ctrl-space");
    assert!(window.notice().contains("No other word begins with zeb"));
    // Tab indents as always.
    window.keys("tab");
    assert!(window.text().contains("zeb "));
}

#[test]
fn the_way_back_goes_over_files_and_far_lines() {
    let long: String = (1..=200).map(|line| format!("line {line}\n")).collect();
    let files = [("a.txt", long.as_str()), ("b.txt", "b\n")];
    let mut window = Window::plain("trail", &files);
    window.open("a.txt");
    window.update(|this, window, cx| {
        this.go_to(
            Some(crate::ui::tabs::Target {
                line: 149,
                columns: 0..4,
            }),
            window,
            cx,
        );
    });
    window.open("b.txt");
    window.run(Cmd::NewFile);
    window.walk(Cmd::Back);
    assert_eq!(window.here(), ("b.txt".into(), 1));
    window.walk(Cmd::Back);
    assert_eq!(window.here(), ("a.txt".into(), 150));
    window.walk(Cmd::Back);
    assert_eq!(window.here(), ("a.txt".into(), 1));
    // The side buttons of the mouse do the same.
    window.side_button(NavigationDirection::Forward);
    assert_eq!(window.here(), ("a.txt".into(), 150));
    window.side_button(NavigationDirection::Back);
    assert_eq!(window.here(), ("a.txt".into(), 1));
    // A file that is gone is passed over.
    let id = window.read(|this| {
        let mut tabs = this.tabs();
        tabs.find(|tab| tab.title() == "b.txt").unwrap().id
    });
    window.update(|this, window, cx| this.close_tabs(vec![id], window, cx));
    std::fs::remove_file(window.path("b.txt")).unwrap();
    window.walk(Cmd::Forward);
    assert_eq!(window.here(), ("a.txt".into(), 150));
    window.walk(Cmd::Forward);
    assert!(window.read(|this| this.active_tab().unwrap().path().is_none()));
}

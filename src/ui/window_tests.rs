//! The window off screen: GPUI's test platform opens the real one, the tests
//! press its keys and buttons where they are drawn and look at the files, the
//! repository and what the window shows. The menus and the file dialogs of the
//! system have no screen here and are never opened.

use super::act::{Act, Reset};
use super::command::{Cmd, Run};
use super::commit::How;
use super::dialogs::Dialog;
use super::history_filter::Narrow;
use super::tabs::Content;
use super::text_tab::{TextTab, Trouble};
use super::{Section, Workbench, config, files, settings_window};
use crate::scenario::{self, Stage};
use crate::session::Store;
use crate::settings::Settings;
use crate::testing::{Folder, git, make_repository};
use crate::text::encoding::{Charset, LineEnding};
use crate::text::lines::LineCommand;
use gpui_kit::base::Root;
use gpui_kit::{
    AppContext as _, Bounds, Context, Entity, Modifiers, MouseButton, MouseMoveEvent, Pixels,
    Point, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px, size,
};
use std::path::{Path, PathBuf};
use std::time::Duration;

mod caret;
mod choosing;
mod comparing;
mod copies;
mod git_work;
mod graph;
mod huge;
mod keeping;
mod lists;
mod moving;
mod moving_parts;
mod navigating;
mod nesting;
mod noting;
mod outskirts;
mod pages;
mod pasting;
mod picturing;
mod rebasing;
mod receiving;
mod refusing;
mod reviewing;
mod rows_keys;
mod searching;
mod several;
mod tree_keys;
mod updates;

const STORE: &str = "src/ledger/store.rs";

struct Window {
    workbench: Entity<Workbench>,
    cx: VisualTestContext,
    app: TestAppContext,
    /// The project.
    folder: PathBuf,
    data: PathBuf,
    /// Deleted at the end.
    place: PathBuf,
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.place);
    }
}

/// The key that does on this system what `stroke` does on Windows.
fn here(stroke: &str) -> String {
    // Option and an arrow go by words there, so a comparison copies with Ctrl.
    if cfg!(target_os = "macos") && matches!(stroke, "alt-left" | "alt-right") {
        return format!("ctrl-{stroke}");
    }
    let Some(rest) = stroke.strip_prefix("ctrl-") else {
        return stroke.to_string();
    };
    if !cfg!(target_os = "macos") {
        return stroke.to_string();
    }
    match rest {
        // Cmd+Tab and Cmd+Space belong to the system, so tabs turn and words
        // are offered with Ctrl there too.
        "tab" | "shift-tab" | "space" => stroke.to_string(),
        "home" => "cmd-up".into(),
        "end" => "cmd-down".into(),
        "h" => "cmd-alt-f".into(),
        "left" | "right" | "shift-left" | "shift-right" => format!("alt-{rest}"),
        _ => format!("cmd-{rest}"),
    }
}

impl Window {
    fn open_on(data: PathBuf, place: PathBuf, folder: Option<PathBuf>, restore: bool) -> Window {
        let mut app = TestAppContext::single();
        app.update(|cx| {
            gpui_kit::init(cx);
            config::install(data.clone(), cx);
            config::update(cx, |settings| settings.fetch_seconds = 0);
            // Everything stands at its end at once; the tests of motion turn
            // it on.
            cx.set_reduce_motion(true);
        });
        let sessions = crate::config::sessions_dir(&data);
        let store = match Store::all(&sessions).into_iter().next() {
            Some(store) if restore => store,
            _ => Store::new(&sessions).unwrap(),
        };
        let built = std::rc::Rc::new(std::cell::RefCell::new(None));
        let slot = built.clone();
        let handle = app.add_window(move |window, cx| {
            let workbench = cx.new(|cx| Workbench::new(Some(store), window, cx));
            *slot.borrow_mut() = Some(workbench.clone());
            Root::new(workbench, window, cx)
        });
        let cx = VisualTestContext::from_window(*handle, &app);
        cx.simulate_resize(size(px(1280.), px(820.)));
        let workbench = built.borrow_mut().take().unwrap();
        let mut window = Window {
            workbench,
            cx,
            app,
            folder: folder.clone().unwrap_or_default(),
            data,
            place,
        };
        window.settle();
        if restore {
            window.update(|this, window, cx| this.restore(window, cx));
        } else if let Some(folder) = folder {
            window.update(|this, window, cx| this.open_paths(vec![folder], window, cx));
        }
        window
    }

    /// A window on the project of a scenario, with its files open and its
    /// steps done.
    fn scenario(name: &str) -> Window {
        let args = ["textncode", "--scenario", name, "--theme", "dark"];
        let stage = scenario::from_args(args.map(String::from))
            .unwrap()
            .unwrap();
        let Stage {
            data,
            folder,
            files,
            steps,
        } = stage;
        let place = data.parent().unwrap().to_path_buf();
        let mut window = Window::open_on(data, place, folder, false);
        for file in files {
            window.update(|this, window, cx| this.open_paths(vec![file], window, cx));
        }
        for step in steps {
            window.wait(400);
            window.update(step);
        }
        window.wait(800);
        window
    }

    /// The project with changes, and one of its files open.
    fn project(file: &str) -> Window {
        let mut window = Window::scenario("welcome-folder");
        if !file.is_empty() {
            window.open(file);
        }
        window
    }

    /// A plain folder with these files.
    fn plain(name: &str, files: &[(&str, &str)]) -> Window {
        let folder = Folder::new(&format!("window-{name}"));
        for (file, text) in files {
            folder.write(&format!("project/{file}"), text);
        }
        let place = folder.0.clone();
        std::mem::forget(folder);
        let data = place.join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(place.join("project")).unwrap();
        let project = place.join("project");
        Window::open_on(data, place, Some(project), false)
    }

    fn settle(&mut self) {
        self.cx.run_until_parked();
        self.workbench.update(&mut self.cx, |_, cx| cx.notify());
        self.cx.run_until_parked();
    }

    /// Let the clock of the window go on.
    fn wait(&mut self, milliseconds: u64) {
        self.cx
            .executor()
            .advance_clock(Duration::from_millis(milliseconds));
        self.settle();
    }

    fn read<R>(&mut self, read: impl FnOnce(&Workbench) -> R) -> R {
        self.workbench.read_with(&self.cx, |this, _| read(this))
    }

    fn update<R>(
        &mut self,
        update: impl FnOnce(&mut Workbench, &mut gpui_kit::Window, &mut Context<Workbench>) -> R,
    ) -> R {
        let result = self.workbench.update_in(&mut self.cx, update);
        self.settle();
        result
    }

    fn run(&mut self, cmd: Cmd) {
        self.cx.dispatch_action(Run(cmd));
        self.settle();
    }

    fn act(&mut self, act: Act) {
        self.update(|this, window, cx| this.act(act, window, cx));
    }

    fn open(&mut self, name: &str) {
        let path = self.path(name);
        self.update(|this, window, cx| this.open(&path, false, window, cx));
    }

    fn path(&self, name: &str) -> PathBuf {
        name.split('/')
            .fold(self.folder.clone(), |path, part| path.join(part))
    }

    fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).unwrap()
    }

    fn git(&self, args: &[&str]) -> String {
        git(&self.folder, args)
    }

    /// Press keys, written as they are on Windows.
    fn keys(&mut self, keys: &str) {
        let keys: Vec<String> = keys.split(' ').map(here).collect();
        self.cx.simulate_keystrokes(&keys.join(" "));
        self.settle();
    }

    fn type_in(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.settle();
    }

    fn place(&mut self, selector: &'static str) -> Bounds<Pixels> {
        self.cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is not drawn"))
    }

    fn is_drawn(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }

    /// What the pointer looks like over a place: an arrow when nobody says.
    fn pointer(&mut self, selector: &'static str) -> String {
        let at = self.place(selector).center();
        self.cx.simulate_mouse_move(at, None, Modifiers::none());
        self.settle();
        let state = self.app.read(gpui_kit::App::debug_state);
        state["windows"][0]["cursor_style"]
            .as_str()
            .unwrap_or("Arrow")
            .to_string()
    }

    fn click(&mut self, selector: &'static str) {
        let at = self.place(selector).center();
        self.cx.simulate_click(at, Modifiers::none());
        self.settle();
    }

    /// Turn the wheel down by ten lines.
    fn wheel(&mut self, at: Point<Pixels>, modifiers: Modifiers) {
        self.cx.simulate_mouse_move(at, None, modifiers);
        self.cx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Lines(point(0., -10.)),
            modifiers,
            ..Default::default()
        });
        self.settle();
    }

    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.cx
            .simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        self.cx.simulate_event(MouseMoveEvent {
            position: to,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::none(),
        });
        self.cx
            .simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        self.settle();
    }

    // What the window shows

    fn tab<R>(&mut self, read: impl FnOnce(&TextTab, &gpui_kit::App) -> R) -> R {
        self.workbench
            .read_with(&self.cx, |this, cx| read(this.text().expect("a file"), cx))
    }

    fn text(&mut self) -> String {
        self.tab(TextTab::text)
    }

    fn selected(&mut self) -> String {
        self.tab(|tab, cx| {
            let range = tab.editor.read(cx).selected_range();
            tab.text(cx)[range].to_string()
        })
    }

    fn cursors(&mut self) -> usize {
        self.tab(|tab, cx| tab.editor.read(cx).selections().len())
    }

    /// The line of the caret, from 1.
    fn line(&mut self) -> u32 {
        self.tab(|tab, cx| tab.editor.read(cx).cursor_position().line) + 1
    }

    fn caret(&mut self, line: u32, column: u32) {
        self.update(|this, window, cx| this.put_caret(line - 1, column, window, cx));
    }

    fn titles(&mut self) -> Vec<String> {
        self.read(|this| this.tabs().map(super::tabs::Tab::title).collect())
    }

    /// What the taskbar calls the window.
    fn title(&mut self) -> String {
        self.workbench
            .read_with(&self.cx, |this, cx| this.window_title(cx))
    }

    /// The message that waits in the field of the only repository.
    fn message(&mut self) -> String {
        self.workbench.read_with(&self.cx, |this, cx| {
            let form = &this.here().expect("a repository").form;
            form.message.read(cx).value().to_string()
        })
    }

    fn notice(&mut self) -> String {
        self.read(|this| {
            this.notices
                .last()
                .map(|notice| notice.text.to_string())
                .unwrap_or_default()
        })
    }

    fn settings(&mut self) -> Settings {
        self.app.read(|cx| config::settings(cx).clone())
    }

    fn set(&mut self, change: impl FnOnce(&mut Settings)) {
        self.app.update(|cx| config::update(cx, change));
        self.settle();
    }

    fn names(
        &mut self,
        list: fn(&crate::git::status::Status) -> &Vec<crate::git::status::Entry>,
    ) -> Vec<String> {
        self.read(|this| {
            list(this.status().expect("a repository"))
                .iter()
                .map(|entry| entry.name.clone())
                .collect()
        })
    }

    fn failure(&mut self) -> Option<String> {
        self.read(|this| match &this.dialog {
            Some(Dialog::Failure(error)) => Some(error.to_string()),
            _ => None,
        })
    }
}

// Every state

/// The scenarios take longest of all tests, so they run side by side.
const PARTS: usize = 8;

/// Draw a share of the scenarios in both themes and at another scale.
fn draw_scenarios(part: usize, of: usize) {
    for (index, name) in scenario::names().enumerate() {
        if index % of != part {
            continue;
        }
        let mut window = Window::scenario(name);
        window.set(|settings| {
            settings.appearance = crate::settings::Appearance::Light;
            settings.scale = 1.5;
        });
        assert!(window.is_drawn("sidebar"), "{name}");
        if name == "git-error" {
            assert!(window.failure().unwrap().contains("overwritten"));
        } else {
            assert_eq!(window.failure().is_some(), name == "sign-in", "{name}");
        }
    }
}

#[test]
fn scenarios_are_drawn_1() {
    draw_scenarios(0, PARTS);
}

#[test]
fn scenarios_are_drawn_2() {
    draw_scenarios(1, PARTS);
}

#[test]
fn scenarios_are_drawn_3() {
    draw_scenarios(2, PARTS);
}

#[test]
fn scenarios_are_drawn_4() {
    draw_scenarios(3, PARTS);
}

#[test]
fn scenarios_are_drawn_5() {
    draw_scenarios(4, PARTS);
}

#[test]
fn scenarios_are_drawn_6() {
    draw_scenarios(5, PARTS);
}

#[test]
fn scenarios_are_drawn_7() {
    draw_scenarios(6, PARTS);
}

#[test]
fn scenarios_are_drawn_8() {
    draw_scenarios(7, PARTS);
}

// Tabs and files

#[test]
fn a_single_click_previews_and_typing_keeps_the_tab() {
    let mut window = Window::project("");
    window.click("tree.src");
    window.click("tree.main.rs");
    window.click("tree.tide.rs");
    assert_eq!(window.titles(), ["tide.rs"]);
    window.type_in("x");
    window.click("tree.berth.rs");
    assert_eq!(window.titles(), ["tide.rs", "berth.rs"]);
    window.click("tree.main.rs");
    assert_eq!(window.titles(), ["tide.rs", "main.rs"]);
    assert_eq!(
        window.title(),
        r"harbor: main.rs | src/main.rs - text\ncode"
    );
}

#[test]
fn a_changed_file_is_saved_or_asked_about() {
    let mut window = Window::plain("save", &[("a.txt", "one\r\ntwo\r\n")]);
    window.open("a.txt");
    window.type_in("zero ");
    assert!(window.is_drawn("status.unsaved"));
    window.keys("ctrl-s");
    assert_eq!(window.file("a.txt"), "zero one\r\ntwo\r\n");
    assert!(!window.is_drawn("status.unsaved"));
    window.type_in("x");
    window.keys("ctrl-w");
    assert!(window.is_drawn("dialog"));
    window.keys("escape");
    assert_eq!(window.titles(), ["a.txt"]);
    window.keys("ctrl-w");
    window.click("Don't save");
    assert!(window.titles().is_empty());
    assert_eq!(window.file("a.txt"), "zero one\r\ntwo\r\n");
    window.keys("ctrl-shift-t");
    assert_eq!(window.titles(), ["a.txt"]);
    window.type_in("y");
    window.keys("ctrl-w");
    window.click("Save");
    assert!(window.titles().is_empty());
    assert!(window.file("a.txt").starts_with('y'));
}

#[test]
fn a_new_file_gets_its_name_when_it_is_saved() {
    let mut window = Window::plain(
        "save-as",
        &[(
            ".editorconfig",
            "root=true\n[*]\ntrim_trailing_whitespace=true\ninsert_final_newline=true\n",
        )],
    );
    window.keys("ctrl-n");
    assert_eq!(window.titles(), ["Untitled-1"]);
    window.type_in("fn main() {}  ");
    assert_eq!(window.titles(), ["fn main() {}"], "the first line names it");
    files::answer(window.path("new.rs"));
    window.keys("ctrl-s");
    assert_eq!(window.titles(), ["new.rs"]);
    assert_eq!(window.tab(|tab, _| tab.language.name), "Rust");
    assert_eq!(window.file("new.rs"), "fn main() {}");
    // The rules of the project hold from the next opening on.
    window.keys("ctrl-w");
    window.open("new.rs");
    window.type_in(" ");
    window.keys("ctrl-s");
    assert_eq!(window.file("new.rs"), " fn main() {}\n");
    files::answer(window.path("copy.rs"));
    window.keys("ctrl-shift-s");
    assert_eq!(window.file("copy.rs"), " fn main() {}\n");
    files::answer(window.path("new.rs"));
    window.keys("ctrl-o");
    assert_eq!(window.titles(), ["copy.rs", "new.rs"]);
}

#[test]
fn files_of_the_tree_are_made_renamed_and_deleted() {
    let mut window = Window::project("src/tide.rs");
    window.click("tree.new-file");
    window.type_in("a?b");
    window.keys("enter");
    assert!(window.is_drawn("dialog"), "the name has a question mark");
    window.keys("ctrl-a backspace");
    window.type_in("docs/quay.md");
    window.keys("enter");
    assert!(window.path("docs/quay.md").is_file());
    assert_eq!(window.titles(), ["tide.rs", "quay.md"]);
    window.click("tree.new-folder");
    window.type_in("maps");
    window.click("Create");
    assert!(window.path("maps").is_dir());
    let path = window.path("src/tide.rs");
    window.act(Act::Rename(path.clone()));
    window.type_in("water");
    window.keys("enter");
    assert!(window.path("src/water.rs").is_file());
    assert_eq!(window.titles(), ["water.rs", "quay.md"]);
    // A folder takes its open files along.
    window.act(Act::Rename(window.path("src")));
    window.type_in("source");
    window.keys("enter");
    let moved = window.path("source/water.rs");
    assert!(window.read(|this| this.tabs().any(|tab| tab.path() == Some(moved.as_path()))));
    window.set(|settings| settings.confirm_delete = true);
    window.act(Act::Delete(vec![window.path("docs/quay.md")]));
    window.keys("escape");
    assert!(window.path("docs/quay.md").exists());
    window.set(|settings| settings.confirm_delete = false);
    window.act(Act::Delete(vec![window.path("docs/quay.md")]));
    assert!(!window.path("docs/quay.md").exists());
    assert_eq!(
        window.tab(|tab, _| tab.trouble.clone()),
        Some(Trouble::Deleted)
    );
}

#[test]
fn the_tree_shows_ignored_files_when_asked() {
    let mut window = Window::project("");
    std::fs::write(window.path("build.log"), "x").unwrap();
    let rows =
        |window: &mut Window| window.read(|this| this.project.as_ref().unwrap().tree.rows().len());
    window.update(|this, _, _| this.project.as_mut().unwrap().tree.refresh());
    let before = rows(&mut window);
    window.act(Act::ShowIgnored);
    assert_eq!(rows(&mut window), before - 1, "they are shown at first");
    window.act(Act::ShowIgnored);
    assert_eq!(rows(&mut window), before);
    window.click("tree.src");
    assert!(rows(&mut window) > before);
    window.click("tree.collapse");
    assert_eq!(rows(&mut window), before);
}

#[test]
fn tabs_turn_move_and_close() {
    let mut window = Window::plain("tabs", &[("a/mod.rs", ""), ("b/mod.rs", ""), ("c.rs", "")]);
    for name in ["a/mod.rs", "b/mod.rs", "c.rs"] {
        window.open(name);
    }
    window.keys("ctrl-tab");
    assert_eq!(window.read(|this| this.groups[0].active), 0);
    window.keys("ctrl-shift-tab");
    assert_eq!(window.read(|this| this.groups[0].active), 2);
    window.run(Cmd::Split);
    assert_eq!(window.read(|this| (this.groups.len(), this.group)), (2, 1));
    let edge = window.place("split-grip").center();
    window.drag(edge, edge + point(px(-150.), px(0.)));
    assert!(window.read(|this| this.ratio) < 0.45);
    window.click("tab.c.rs");
    window.run(Cmd::MoveToOther);
    assert_eq!(window.read(|this| this.groups.len()), 1);
    window.run(Cmd::SplitDown);
    assert!(window.read(|this| this.stacked && this.groups.len() == 2));
    window.act(Act::OpenAside(window.path("a/mod.rs")));
    assert_eq!(window.titles().len(), 3, "a file has one tab");
    window.run(Cmd::MoveToOther);
    let first = window.read(|this| this.groups[0].tabs[0].id);
    window.act(Act::CloseRight(first));
    window.act(Act::CloseOthers(first));
    assert_eq!(window.read(|this| this.groups[0].tabs.len()), 1);
    while !window.titles().is_empty() {
        window.keys("ctrl-w");
    }
    assert!(window.is_drawn("welcome"));
}

#[test]
fn a_tab_is_dragged_before_another() {
    let mut window = Window::plain("drag", &[("a.rs", ""), ("b.rs", "")]);
    window.open("a.rs");
    window.open("b.rs");
    let (from, to) = (
        window.place("tab.b.rs").center(),
        window.place("tab.a.rs").center(),
    );
    window
        .cx
        .simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    for at in [from - point(px(8.), px(0.)), to] {
        window.cx.simulate_event(MouseMoveEvent {
            position: at,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::none(),
        });
        window.settle();
    }
    window
        .cx
        .simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    window.settle();
    assert_eq!(window.titles(), ["b.rs", "a.rs"]);
}

#[test]
fn a_file_that_is_not_text_opens_when_asked() {
    let mut window = Window::plain("binary", &[]);
    std::fs::write(window.path("a.bin"), b"PK\x03\x04\0\0\x08").unwrap();
    window.open("a.bin");
    assert!(window.read(|this| this.text().is_none()));
    window.click("Open as text");
    assert!(window.text().starts_with("PK"));
    window.open("gone.txt");
    let why = window.read(|this| match &this.active_tab().unwrap().content {
        Content::Refused(refused) => (refused.why.clone(), refused.can_open),
        _ => panic!("there is no such file"),
    });
    assert!(!why.0.is_empty() && !why.1);
}

#[test]
fn the_welcome_screen_leads_back() {
    let mut window = Window::plain("recent", &[("a.txt", "a")]);
    window.open("a.txt");
    window.keys("ctrl-w");
    window.click("recent.a.txt");
    assert_eq!(window.titles(), ["a.txt"]);
    window.keys("ctrl-w");
    std::fs::remove_file(window.path("a.txt")).unwrap();
    window.click("recent.a.txt");
    assert!(window.notice().contains("not there any more"));
    assert!(!window.is_drawn("recent.a.txt"));
    window.run(Cmd::CloseFolder);
    assert!(window.read(|this| this.project.is_none()));
    window.click("recent.project");
    assert!(window.read(|this| this.project.is_some()));
}

// The text

#[test]
fn line_commands_have_their_keys() {
    let mut window = Window::plain("lines", &[("a.rs", "one\ntwo\nthree\n")]);
    window.open("a.rs");
    window.keys("alt-down");
    assert_eq!(window.text(), "two\none\nthree\n");
    window.keys("ctrl-shift-d");
    assert_eq!(window.text(), "two\none\none\nthree\n");
    window.keys("ctrl-/");
    assert_eq!(window.text(), "two\none\n// one\nthree\n");
    window.keys("ctrl-shift-k");
    assert_eq!(window.text(), "two\none\nthree\n");
    window.keys("ctrl-z");
    assert_eq!(window.text(), "two\none\n// one\nthree\n");
    window.keys("ctrl-a");
    window.run(Cmd::Line(LineCommand::Sort));
    assert!(window.text().contains("// one\none\nthree\ntwo"));
}

#[test]
fn cursors_are_added_by_word() {
    let mut window = Window::plain("cursors", &[("a.rs", "port = 1;\nports;\nport + port\n")]);
    window.open("a.rs");
    window.keys("ctrl-d");
    assert_eq!(window.selected(), "port");
    window.keys("ctrl-d");
    assert_eq!(window.cursors(), 2);
    window.keys("ctrl-k ctrl-d");
    assert_eq!(window.cursors(), 2);
    window.type_in("pier");
    assert_eq!(window.text(), "pier = 1;\nports;\nport + pier\n");
    window.keys("escape");
    assert_eq!(window.cursors(), 1);
    window.caret(3, 1);
    window.keys("ctrl-shift-l");
    assert_eq!(window.cursors(), 1);
    window.keys("ctrl-a");
    window.run(Cmd::SplitSelection);
    assert!(window.cursors() >= 3);
}

#[test]
fn a_line_is_copied_without_a_selection() {
    let mut window = Window::plain("copy", &[("a.rs", "fn a() {\n    b();\n}\n")]);
    window.open("a.rs");
    window.caret(2, 6);
    window.keys("ctrl-c");
    let copied = |window: &mut Window| {
        window
            .cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap()
    };
    assert_eq!(copied(&mut window), "    b();\n");
    window.keys("ctrl-x");
    assert_eq!(window.text(), "fn a() {\n}\n");
    window.keys("ctrl-z");
    window.caret(2, 4);
    window
        .cx
        .write_to_clipboard(gpui_kit::ClipboardItem::new_string(
            "if c {\n    d();\n}".into(),
        ));
    window.keys("ctrl-shift-v");
    assert_eq!(
        window.text(),
        "fn a() {\n    if c {\n        d();\n    }b();\n}\n"
    );
    window.keys("ctrl-l");
    assert_eq!(window.selected(), "    }b();\n");
    window.keys("ctrl-c");
    assert_eq!(copied(&mut window), "    }b();\n");
    window.caret(1, 7);
    window.run(Cmd::ExpandToBracket);
    assert_eq!(window.line(), 5);
    window.run(Cmd::SelectBlock);
    assert_eq!(window.selected().lines().count(), 5);
}

#[test]
fn finding_goes_around_and_replaces() {
    let mut window = Window::plain("find", &[("a.txt", "Port port\nport\nport\n")]);
    window.open("a.txt");
    window.keys("ctrl-f");
    window.type_in("port");
    let place = |window: &mut Window| {
        window.read(|this| (this.find.current.map(|at| at + 1), this.find.matches.len()))
    };
    assert_eq!(place(&mut window), (Some(1), 4));
    window.keys("enter enter");
    assert_eq!(place(&mut window), (Some(3), 4));
    window.keys("shift-f3");
    assert_eq!(place(&mut window), (Some(2), 4));
    window.click("find.case");
    assert_eq!(place(&mut window).1, 3);
    window.click("find.regex");
    window.keys("ctrl-a");
    window.type_in("p(o");
    assert!(window.read(|this| this.find.wrong.is_some()));
    window.type_in("rt)");
    window.keys("ctrl-h");
    window.update(|this, window, cx| {
        let with = this.find.with.clone();
        with.update(cx, |input, cx| input.set_value("b$1", window, cx));
    });
    window.click("Replace");
    assert_eq!(window.text(), "Port bort\nport\nport\n");
    window.click("Replace all");
    assert_eq!(window.text(), "Port bort\nbort\nbort\n");
    assert!(window.notice().contains("2 places"));
    window.keys("escape");
    assert!(!window.is_drawn("find"));
    window.keys("ctrl-z");
    assert_eq!(window.text(), "Port bort\nport\nport\n");
}

#[test]
fn finding_stays_inside_a_selection_and_makes_cursors() {
    let mut window = Window::plain("find-in", &[("a.txt", "a a\na a\na a\n")]);
    window.open("a.txt");
    window.update(|this, _, cx| {
        let editor = this.text().unwrap().editor.clone();
        editor.update(cx, |editor, cx| editor.set_selected_range(0..7, cx));
    });
    window.keys("ctrl-f");
    window.type_in("a");
    assert_eq!(window.read(|this| this.find.matches.len()), 4);
    window.click("find.within");
    assert_eq!(window.read(|this| this.find.matches.len()), 6);
    window.click("find.word");
    window.keys("alt-enter");
    assert_eq!(window.cursors(), 6);
    assert!(!window.is_drawn("find"));
    window.keys("f3");
    assert!(window.is_drawn("find"));
    window.click("find.close");
    assert!(!window.is_drawn("find"));
}

#[test]
fn the_minimap_ends_where_the_scrollbar_ends() {
    // Every line wraps on the screen, so it has more rows than the file lines.
    let line = format!("{}\n", "words of a long line ".repeat(16));
    let mut window = Window::plain("wrapped", &[("a.txt", &line.repeat(200))]);
    window.open("a.txt");
    assert!(window.settings().word_wrap);
    let height = f32::from(window.place("minimap").size.height);
    let scroll_to = |window: &mut Window, share: f64| {
        window.update(|this, _, cx| {
            let editor = this.text().unwrap().editor.clone();
            editor.update(cx, |editor, cx| {
                let row = f64::from(f32::from(editor.line_height().unwrap()));
                let rows = editor.display_map().display_row_count() as f64;
                let shown = f64::from(f32::from(editor.input_bounds().size.height)) / row;
                editor.set_scroll_y_f64(-(rows - shown) * share * row, cx);
            });
        });
        window.tab(|tab, cx| {
            let (map, rows) = super::minimap::map_of(tab.editor.read(cx), height).unwrap();
            (map.view + map.view_height, rows)
        })
    };
    let (_, rows) = scroll_to(&mut window, 0.);
    assert!(rows > 400, "the lines are wrapped: {rows} rows");
    let (half, _) = scroll_to(&mut window, 0.5);
    assert!(
        half < height - 20.,
        "halfway the map is not at its end: {half} of {height}"
    );
    let (end, _) = scroll_to(&mut window, 1.);
    // The first row on the map is a whole one, so the end is within a row.
    let line = super::minimap::LINE;
    assert!(
        (end - height).abs() < line,
        "at the end the map is: {end} of {height}"
    );
}

#[test]
fn the_view_of_the_text_follows_the_settings() {
    let mut window = Window::plain("view", &[("a.rs", &"fn a() {\n    b();\n}\n".repeat(80))]);
    window.open("a.rs");
    window.keys("alt-z");
    window.keys("ctrl-=");
    window.run(Cmd::Whitespace);
    let settings = window.settings();
    assert!(!settings.word_wrap && !settings.show_whitespace);
    assert_eq!((settings.font_size, settings.line_height), (19, 27));
    window.keys("ctrl-- ctrl--");
    window.keys("ctrl-0");
    assert_eq!(window.settings().font_size, 18);
    assert!(window.is_drawn("minimap"));
    let map = window.place("minimap");
    let scroll = |window: &mut Window| window.tab(|tab, cx| tab.editor.read(cx).scroll_y_f64());
    let before = scroll(&mut window);
    window.drag(map.center(), map.center() + point(px(0.), px(100.)));
    assert!(scroll(&mut window) < before);
    window.run(Cmd::Minimap);
    assert!(!window.is_drawn("minimap"));
    window.run(Cmd::FoldAll);
    window.run(Cmd::UnfoldAll);
    window.keys("ctrl-b");
    assert!(!window.is_drawn("sidebar"));
    window.keys("ctrl-1");
    let edge = window.place("sidebar-grip").center();
    window.drag(edge, edge + point(px(60.), px(0.)));
    let width = window.settings().sidebar_width;
    assert!((width - 320.).abs() < 4., "{width}");
}

#[test]
fn a_long_text_is_shown_first_and_wrapped_then() {
    let line = format!("{}\n", "word ".repeat(80));
    let mut window = Window::plain("long-text", &[("a.txt", &line.repeat(1500))]);
    window.open("a.txt");
    let height =
        |window: &mut Window| window.tab(|tab, cx| tab.editor.read(cx).content_height_f64());
    window.wait(50);
    let wrapped = height(&mut window);
    window.keys("alt-z");
    assert!(height(&mut window) < wrapped / 2., "{wrapped}");
    window.keys("alt-z");
    assert_eq!(height(&mut window), wrapped);
}

// The palette

#[test]
fn the_palette_finds_files_commands_lines_and_symbols() {
    let mut window = Window::project(STORE);
    window.keys("ctrl-p");
    window.type_in("tide.rs");
    window.keys("enter");
    assert_eq!(window.titles(), ["store.rs", "tide.rs"]);
    window.keys("ctrl-shift-p");
    window.type_in("word wrap");
    window.keys("enter");
    assert!(!window.settings().word_wrap);
    window.keys("ctrl-g");
    window.type_in("12");
    window.keys("enter");
    assert_eq!(window.line(), 12);
    window.keys("ctrl-r");
    window.keys("down down");
    let peeked = window.line();
    assert_ne!(peeked, 12);
    window.keys("escape");
    assert_eq!(window.line(), 12, "Escape goes back");
    window.keys("ctrl-r");
    window.type_in("lowest");
    window.keys("enter");
    assert_eq!(window.selected(), "");
    assert_eq!(window.line(), 27);
    window.keys("ctrl-p");
    window.type_in("no such file anywhere");
    window.keys("down enter");
    assert!(window.read(|this| this.palette.is_none()));
    window.keys("ctrl-p down");
    window.click("palette.0");
    assert!(window.read(|this| this.palette.is_none()));
}

#[test]
fn the_status_bar_changes_how_a_file_is_written() {
    let mut window = Window::plain("status", &[("a.txt", "Привіт\n")]);
    window.open("a.txt");
    window.click("status.language");
    window.type_in("python");
    window.keys("enter");
    assert_eq!(window.tab(|tab, _| tab.language.name), "Python");
    window.click("status.indent");
    window.type_in("tabs, 8");
    window.keys("enter");
    assert_eq!(window.tab(|tab, _| (tab.spaces, tab.width)), (false, 8));
    window.act(Act::Ending(LineEnding::Crlf));
    assert!(window.is_drawn("status.unsaved"));
    window.keys("ctrl-s");
    assert_eq!(window.file("a.txt"), "Привіт\r\n");
    window.act(Act::SaveWith(Charset::named("windows-1251").unwrap()));
    assert_eq!(std::fs::read(window.path("a.txt")).unwrap().len(), 8);
    window.click("status.encoding");
    window.type_in("866");
    window.keys("enter");
    assert_ne!(window.text(), "Привіт\n");
    window.click("status.encoding");
    window.type_in("1251");
    window.keys("enter");
    assert_eq!(window.text(), "Привіт\n");
    window.type_in("漢");
    window.keys("ctrl-s");
    assert_eq!(
        window.tab(|tab, _| tab.trouble.clone()),
        Some(Trouble::Unencodable('漢'))
    );
    window.click("Save as UTF-8");
    assert_eq!(window.file("a.txt"), "漢Привіт\r\n");
    window.click("status.position");
    assert!(window.is_drawn("palette"));
}

// The project search

#[test]
fn the_search_finds_replaces_and_takes_it_back() {
    let files = [
        ("a.rs", "let port = 1;\n"),
        ("b/c.rs", "port();\n// port\n"),
        ("d.txt", "port"),
    ];
    let mut window = Window::plain("search", &files);
    window.open("a.rs");
    window.keys("ctrl-shift-f");
    window.type_in("port");
    window.wait(300);
    window.wait(100);
    let found = |window: &mut Window| {
        window.read(|this| {
            let found = &this.search.found;
            (
                found.len(),
                found.iter().map(|file| file.count).sum::<usize>(),
            )
        })
    };
    assert_eq!(found(&mut window), (3, 4));
    window.click("hit.b/c.rs.2");
    assert_eq!(
        (window.titles(), window.line()),
        (vec!["a.rs".into(), "c.rs".into()], 2)
    );
    assert_eq!(window.selected(), "port");
    window.click("found.b/c.rs");
    assert!(!window.is_drawn("hit.b/c.rs.2"));
    window.click("search.replace");
    window.update(|this, window, cx| {
        let with = this.search.with.clone();
        with.update(cx, |input, cx| input.set_value("pier", window, cx));
    });
    window.click("Replace all...");
    assert!(window.is_drawn("dialog"));
    window.click("Replace");
    assert_eq!(window.file("d.txt"), "pier");
    assert_eq!(
        window.file("a.rs"),
        "let port = 1;\n",
        "open files wait for a save"
    );
    assert!(window.read(|this| this.tabs().all(super::tabs::Tab::is_dirty)));
    window.click("Undo");
    assert_eq!(window.file("d.txt"), "port");
    window.run(Cmd::SaveAll);
    assert_eq!(window.file("a.rs"), "let pier = 1;\n");
}

#[test]
fn what_the_bin_does_not_take_is_deleted_for_good_after_a_question() {
    use crate::files::removal::Kept;
    let files = [("ladybird/.git/HEAD", "ref"), ("ladybird/README.md", "")];
    let mut window = Window::plain("for-good", &files);
    let folder = window.path("ladybird");
    let refuse = |window: &mut Window, why: Kept| {
        let folder = window.path("ladybird");
        window.update(|this, _, cx| this.not_in_the_bin(vec![(folder, why)], cx));
    };
    refuse(&mut window, Kept::Forbidden);
    assert_eq!(
        window.notice(),
        "Couldn't delete ladybird: you have no rights to it"
    );
    assert!(!window.is_drawn("dialog"));
    refuse(&mut window, Kept::TooLarge);
    assert!(!window.is_drawn("Try again"), "it will not get smaller");
    window.click("Cancel");
    assert!(folder.exists());
    refuse(&mut window, Kept::InUse);
    assert!(window.is_drawn("Try again"));
    window.click("Delete for good");
    assert!(!folder.exists());
    assert!(!window.is_drawn("dialog") && !window.is_drawn("tree.ladybird"));
    window.act(Act::DeleteForGood(vec![folder]));
    window.wait(2000);
    assert!(window.notice().starts_with("Couldn't delete ladybird: "));
}

#[test]
fn the_rail_goes_from_the_search_to_the_scripts() {
    let mut window = Window::project("web/package.json");
    let tops =
        ["rail.Search", "rail.Files", "rail.Git", "rail.npm"].map(|item| window.place(item).top());
    assert!(tops.is_sorted(), "{tops:?}");
    // Settings closes the rail; About is a page of the Settings window.
    assert!(window.place("rail.Settings").top() > tops[3]);
    assert!(!window.is_drawn("rail.About"));
}

#[test]
fn the_pointer_is_a_hand_over_what_can_be_pressed() {
    const HAND: &str = "PointingHand";
    let mut window = Window::project(STORE);
    for place in [
        "rail.Search",
        "rail.Settings",
        "tree.collapse",
        "tree.src",
        "tree.README.md",
        "tab.store.rs",
        "path.store.rs",
        "status.position",
        "status.branch",
    ] {
        assert_eq!(window.pointer(place), HAND, "{place}");
    }
    // macOS draws these two itself.
    if !cfg!(target_os = "macos") {
        assert_eq!(window.pointer("menu"), HAND);
        assert_eq!(window.pointer("window.close"), "Arrow");
    }
    assert_eq!(window.pointer("strip-free.0"), "Arrow");
    assert_eq!(window.pointer("sidebar-grip"), "ResizeColumn");

    window.keys("ctrl-3");
    assert_eq!(window.pointer("git.ways.harbor"), HAND);
    assert_eq!(window.pointer("git.button.harbor"), HAND);

    window.keys("ctrl-shift-f");
    window.type_in("impl Store");
    window.wait(300);
    window.wait(100);
    assert_eq!(window.pointer("search.case"), HAND);
    assert_eq!(window.pointer("found.src/ledger/store.rs"), HAND);
    window.keys("ctrl-shift-p");
    assert_eq!(window.pointer("palette.1"), HAND);

    let mut window = Window::scenario("conflict");
    for waits in ["git.button.harbor", "Mark as resolved"] {
        assert_eq!(
            window.pointer(waits),
            "Arrow",
            "{waits} waits for an answer"
        );
    }
}

#[test]
fn a_folder_of_the_tree_is_searched_on_its_own() {
    let files = [
        ("src/a.rs", "port"),
        ("src/deep/b.rs", "port"),
        ("web/src/c.rs", "port"),
    ];
    let mut window = Window::plain("search-in", &files);
    let found = |window: &mut Window| {
        window.wait(300);
        window.wait(100);
        window.read(|this| {
            let names = this.search.found.iter().map(|file| file.name.clone());
            names.collect::<Vec<_>>()
        })
    };
    window.act(Act::SearchIn(vec![window.path("src")]));
    assert!(window.is_drawn("search-results"));
    window.type_in("port");
    assert_eq!(found(&mut window), ["src/a.rs", "src/deep/b.rs"]);
    window.act(Act::SearchIn(vec![window.path("web")]));
    assert_eq!(found(&mut window), ["web/src/c.rs"], "the query stays");
    window.act(Act::SearchIn(vec![window.folder.clone()]));
    assert_eq!(found(&mut window).len(), 3, "the project is all of it");
    let places = ["web", "src/a.rs"].map(|name| window.path(name));
    window.act(Act::SearchIn(places.into()));
    assert_eq!(found(&mut window), ["src/a.rs", "web/src/c.rs"]);
}

#[test]
fn a_search_that_finds_nothing_offers_a_way_on() {
    let mut window = Window::plain("search-nothing", &[("a.rs", "Port\n")]);
    window.keys("ctrl-shift-f");
    window.type_in("port");
    window.click("search.case");
    window.wait(300);
    window.wait(100);
    assert!(window.is_drawn("search.nothing"));
    window.click("Clear filters");
    window.wait(300);
    window.wait(100);
    assert_eq!(window.read(|this| this.search.found.len()), 1);
    window.click("search.regex");
    window.keys("ctrl-a");
    window.type_in("(");
    window.wait(300);
    assert!(window.read(|this| this.search.wrong.is_some()));
    window.set(|settings| settings.search_cap = 1);
    window.click("search.word");
    window.click("search.regex");
}

// git

#[test]
fn files_are_staged_and_committed() {
    let mut window = Window::project(STORE);
    window.keys("ctrl-3");
    assert_eq!(window.names(|status| &status.staged), ["src/tide.rs"]);
    window.act(Act::Stage(vec!["README.md".into()]));
    window.act(Act::Unstage(vec!["src/tide.rs".into()]));
    assert_eq!(window.names(|status| &status.staged), ["README.md"]);
    window.click("git.button.harbor");
    assert_eq!(window.notice(), "Write a message");
    window.click("git.message.harbor");
    window.type_in("Say that the ledger can be searched");
    window.click("git.button.harbor");
    assert_eq!(
        window.git(&["log", "-1", "--format=%s"]),
        "Say that the ledger can be searched"
    );
    assert_eq!(window.names(|status| &status.changed).len(), 2);
    let count = window.git(&["rev-list", "--count", "HEAD"]);
    window.run(Cmd::StageAll);
    window.run(Cmd::UnstageAll);
    window.run(Cmd::StageAll);
    window.act(Act::Commit(How {
        amend: true,
        ..How::default()
    }));
    assert_eq!(window.git(&["rev-list", "--count", "HEAD"]), count);
    assert_eq!(
        window.git(&["log", "-1", "--format=%s"]),
        "Say that the ledger can be searched",
        "an amended commit keeps its message"
    );
    assert!(window.read(|this| this.status().unwrap().is_clean()));
}

#[test]
fn with_nothing_staged_everything_is_committed() {
    let mut window = Window::plain("first-commit", &[("a.txt", "a")]);
    window.keys("ctrl-3");
    window.click("Make it one");
    window.git(&["config", "user.name", "Tom Hale"]);
    window.git(&["config", "user.email", "tom@example.com"]);
    window.act(Act::Stage(vec!["a.txt".into()]));
    window.act(Act::Unstage(vec!["a.txt".into()]));
    assert_eq!(window.names(|status| &status.untracked), ["a.txt"]);
    window.click("git.message.project");
    window.type_in("First");
    window.click("git.button.project");
    assert_eq!(
        window.git(&["show", "--format=%s", "--name-only"]),
        "First\n\na.txt"
    );
}

#[test]
fn discarded_files_come_back() {
    let mut window = Window::project("notes/todo.md");
    let before = window.file("README.md");
    window.act(Act::Discard(vec![
        "README.md".into(),
        "notes/todo.md".into(),
    ]));
    window.click("Discard");
    assert_ne!(window.file("README.md"), before);
    assert!(!window.path("notes/todo.md").exists());
    window.click("Undo");
    assert_eq!(window.file("README.md"), before);
    assert!(window.path("notes/todo.md").exists());
    assert_eq!(window.tab(|tab, _| tab.trouble.clone()), None);
}

#[test]
fn a_folder_git_does_not_know_goes_and_comes_back_as_a_whole() {
    let mut window = Window::project("notes/todo.md");
    std::fs::create_dir_all(window.path("notes/old")).unwrap();
    std::fs::write(window.path("notes/old/[1].md"), "one").unwrap();
    window.update(|this, _, cx| this.look(cx));
    let names = window.names(|status| &status.untracked);
    assert_eq!(names, ["notes/old/[1].md", "notes/todo.md"]);
    window.act(Act::Stage(names.clone()));
    assert!(window.names(|status| &status.untracked).is_empty());
    window.act(Act::Unstage(names.clone()));
    window.act(Act::Discard(names.clone()));
    window.click("Delete");
    assert_eq!(window.notice(), "Deleted 2 files");
    assert!(!window.path("notes").exists());
    window.click("Undo");
    assert_eq!(window.file("notes/old/[1].md"), "one");
    assert_eq!(window.names(|status| &status.untracked), names);
    window.act(Act::Ignore("notes/".into()));
    assert!(window.file(".gitignore").ends_with("\n/notes/\n"));
    assert!(window.names(|status| &status.untracked).is_empty());
}

#[test]
fn a_long_list_in_a_question_scrolls() {
    let mut window = Window::project("notes/todo.md");
    for index in 10..60 {
        std::fs::write(window.path(&format!("notes/{index}.md")), "a").unwrap();
    }
    window.update(|this, _, cx| this.look(cx));
    let names = window.names(|status| &status.untracked);
    window.act(Act::Discard(names));
    let first = window.place("item.notes/10.md");
    window.wheel(first.center(), Modifiers::none());
    assert!(window.place("item.notes/10.md").top() < first.top());
    let size = window.cx.read(|cx| super::config::settings(cx).font_size);
    let secondary = window.cx.read(Modifiers::secondary_key);
    window.wheel(first.center(), secondary);
    let zoomed = |window: &mut Window| {
        let now = window.cx.read(|cx| super::config::settings(cx).font_size);
        now != size
    };
    assert!(!zoomed(&mut window), "the text lies below the question");
    window.click("Cancel");
    assert!(window.path("notes/10.md").exists());
    window.wheel(first.center(), secondary);
    assert!(zoomed(&mut window));
}

fn diff<R>(window: &mut Window, read: impl FnOnce(&super::diff_tab::DiffTab) -> R) -> R {
    window.read(|this| match &this.active_tab().unwrap().content {
        Content::Diff(diff) => read(diff),
        _ => panic!("no diff is open"),
    })
}

#[test]
fn one_change_is_staged_unstaged_and_reverted() {
    let mut window = Window::project(STORE);
    window.act(Act::ShowChange(STORE.into()));
    assert_eq!(diff(&mut window, |diff| diff.changes.len()), 2);
    window.keys("alt-f5");
    assert_eq!(diff(&mut window, |diff| diff.current), 1);
    window.click("Stage change");
    let staged = window.git(&["diff", "--cached", "--", STORE]);
    assert!(staged.contains("is_waiting") && !staged.contains("saturating_add"));
    assert_eq!(diff(&mut window, |diff| diff.changes.len()), 1);
    window.act(Act::ShowStaged(STORE.into()));
    window.click("Unstage change");
    assert_eq!(window.git(&["diff", "--cached", "--", STORE]), "");
    assert_eq!(
        diff(&mut window, |diff| diff.nothing.clone()).unwrap(),
        "No differences"
    );
    window.keys("ctrl-w");
    window.act(Act::ShowChange(STORE.into()));
    window.click("diff.previous");
    window.click("diff.next");
    window.click("diff.next");
    window.click("Revert change");
    assert!(
        !window.text_of(STORE).contains("saturating_add")
            || !window.text_of(STORE).contains("is_waiting")
    );
    window.click("diff.inline");
    window.click("diff.whole");
    assert!(diff(&mut window, |diff| diff.inline && diff.whole));
    window.click("Open file");
    assert_eq!(
        window.read(|this| this.text().map(|tab| tab.name.clone())),
        Some("store.rs".into())
    );
}

impl Window {
    /// The text of a file in its tab, wherever the tab is.
    fn text_of(&mut self, name: &str) -> String {
        let path = self.path(name);
        self.workbench.read_with(&self.cx, |this, cx| {
            this.text_tabs()
                .find(|tab| tab.path.as_ref() == Some(&path))
                .map(|tab| tab.text(cx))
                .expect("an open file")
        })
    }
}

#[test]
fn a_closed_file_is_reverted_on_the_disk_and_comes_back() {
    let mut window = Window::project("");
    let before = window.file("README.md");
    window.act(Act::ShowChange("README.md".into()));
    window.click("Revert change");
    assert_ne!(window.file("README.md"), before);
    window.click("Undo");
    assert_eq!(window.file("README.md"), before);
    window.act(Act::ShowChange("notes/todo.md".into()));
    window.click("Stage change");
    assert!(
        window
            .names(|status| &status.staged)
            .contains(&"notes/todo.md".to_string())
    );
}

#[test]
fn the_map_of_a_diff_leads_to_its_changes() {
    let old: String = (0..400).map(|line| format!("line {line}\n")).collect();
    let mut window = Window::plain("diff-map", &[("long.txt", &old)]);
    make_repository(&window.folder);
    window.git(&["add", "."]);
    window.git(&["commit", "--quiet", "--message", "Long"]);
    let new = old
        .replace("line 20\n", "line twenty\nand one more\n")
        .replace("line 380\n", "");
    std::fs::write(window.path("long.txt"), &new).unwrap();
    window.update(|this, _, cx| this.find_repositories(cx));
    window.wait(500);
    window.act(Act::ShowChange("long.txt".into()));
    let top = |window: &mut Window| {
        use gpui_kit::component::diff::DiffSide;
        window.workbench.read_with(&window.cx, |this, cx| {
            let Content::Diff(diff) = &this.active_tab().unwrap().content else {
                panic!("no diff is open");
            };
            let line = diff.state.read(cx).top_visible_line(DiffSide::Modified);
            line.map_or(0, |line| line.line())
        })
    };
    window.click("diff.whole");
    assert_eq!(top(&mut window), 1);
    let map = window.place("diff.map");
    let press = |window: &mut Window, part: f32| {
        let at = point(map.center().x, map.top() + map.size.height * part);
        window.cx.simulate_click(at, Modifiers::none());
        window.settle();
        top(window)
    };
    let near = press(&mut window, 0.95);
    assert!(near > 340, "{near}");
    let middle = press(&mut window, 0.5);
    assert!((150..250).contains(&middle), "{middle}");
    // The comparison is done again all the time; that moves nothing, and a
    // change elsewhere in the file doesn't either.
    window.keys("ctrl-3");
    window.wait(500);
    assert_eq!(top(&mut window), middle);
    std::fs::write(window.path("long.txt"), format!("{new}the end\n")).unwrap();
    window.update(|this, window, cx| this.refresh_diffs(window, cx));
    assert_eq!(diff(&mut window, |diff| diff.changes.len()), 3);
    assert_eq!(top(&mut window), middle);
    // Dragged on, the way back to the top.
    let (from, to) = (map.center(), point(map.center().x, map.top()));
    window.drag(from, to);
    assert!(top(&mut window) < 5);
    // Both changes fit on the screen once the lines between them are folded,
    // and a press on those doesn't open them.
    window.click("diff.whole");
    let first = press(&mut window, 0.8);
    assert_eq!(first, 18, "three lines above the first change");
    window.keys("pagedown");
    assert_eq!(top(&mut window), first, "there is nowhere to go");
    window.click("diff.inline");
    assert!(window.is_drawn("diff.map"));
    window.run(Cmd::Minimap);
    assert!(!window.is_drawn("diff.map"), "the setting is for both maps");
}

#[test]
fn a_diff_follows_the_typing() {
    let mut window = Window::project("src/berth.rs");
    window.run(Cmd::DiffFile);
    assert_eq!(
        diff(&mut window, |diff| diff.nothing.clone()).unwrap(),
        "No differences"
    );
    window.keys("ctrl-tab");
    window.type_in("// a");
    window.wait(500);
    window.keys("ctrl-tab");
    assert_eq!(
        diff(&mut window, |diff| diff.changes.len()),
        1,
        "{:?}",
        window.titles()
    );
    window.keys("ctrl-tab");
    assert_eq!(window.tab(|tab, _| tab.tints.get().len()), 1);
    window.caret(20, 0);
    window.run(Cmd::NextChange);
    assert_eq!(window.line(), 1);
    window.run(Cmd::PreviousChange);
    assert_eq!(window.line(), 1);
}

fn history<R>(window: &mut Window, read: impl FnOnce(&super::history::HistoryTab) -> R) -> R {
    window.read(|this| match &this.active_tab().unwrap().content {
        Content::History(history) => read(history),
        _ => panic!("no history is open"),
    })
}

#[test]
fn the_history_shows_compares_and_filters() {
    let mut window = Window::project("");
    window.run(Cmd::History);
    assert!(history(&mut window, |history| history.done
        && history.commits.len() == 16));
    window.click("commit.Restore the ledger after a crash");
    let files = history(&mut window, |history| {
        let details = history.details.as_ref().unwrap();
        assert!(details.message.contains("torn line"));
        details.files.len()
    });
    assert_eq!(files, 2);
    let edge = window.place("details-grip").center();
    window.drag(edge, edge - point(px(0.), px(80.)));
    window.click("touched.src/main.rs");
    assert_eq!(window.titles().len(), 2);
    assert!(diff(&mut window, |diff| !diff.changes.is_empty()));
    window.keys("ctrl-shift-tab");
    let hash = history(&mut window, |history| history.commits[0].hash.clone());
    let id = window.read(|this| this.active_tab().unwrap().id);
    window.update(|this, _, cx| this.choose_commit(id, &hash, true, cx));
    assert!(history(&mut window, |history| history
        .details
        .as_ref()
        .unwrap()
        .files
        .len()
        > 2));
    window.act(Act::Narrow(Narrow::Branch(Some("feature/mail".into()))));
    assert!(history(&mut window, |history| history.commits.len() < 16));
    window.act(Act::Narrow(Narrow::Branch(None)));
    window.update(|this, window, cx| this.type_in_history("marek", window, cx));
    window.wait(300);
    assert!(history(&mut window, |history| {
        history
            .commits
            .iter()
            .all(|commit| commit.author == "Marek Dvorak")
    }));
    window.update(|this, window, cx| this.type_in_history("zzz", window, cx));
    window.wait(300);
    assert!(history(&mut window, |history| history.commits.is_empty()));
    window.run(Cmd::History);
    assert_eq!(window.titles().len(), 2, "one history is enough");
    window.open("src/tide.rs");
    window.run(Cmd::FileHistory);
    assert_eq!(versions(&mut window, |tab| tab.versions.len()), 2);
}

fn versions<R>(window: &mut Window, read: impl FnOnce(&super::versions::VersionsTab) -> R) -> R {
    window.read(|this| match &this.active_tab().unwrap().content {
        Content::Versions(versions) => read(versions),
        _ => panic!("no history of a file is open"),
    })
}

#[test]
fn uncommitted_changes_stand_above_the_history() {
    let mut window = Window::project("");
    window.run(Cmd::History);
    window.click("history.waiting");
    assert_eq!(window.read(|this| this.section), Section::Changes);
}

#[test]
fn branches_are_made_switched_renamed_and_deleted() {
    let mut window = Window::scenario("clean");
    window.run(Cmd::NewBranch);
    window.type_in("a b");
    window.keys("enter");
    assert!(window.is_drawn("dialog"), "a name has no spaces");
    window.keys("ctrl-a");
    window.type_in("quay/lights");
    window.keys("enter");
    let on = |window: &mut Window| window.read(|this| this.status().unwrap().head());
    assert_eq!(on(&mut window), "quay/lights");
    window.act(Act::RenameBranch("quay/lights".into()));
    window.keys("ctrl-a");
    window.type_in("quay/lamps");
    window.keys("enter");
    assert_eq!(on(&mut window), "quay/lamps");
    window.run(Cmd::SwitchBranch);
    window.type_in("main");
    window.keys("enter");
    assert_eq!(on(&mut window), "main");
    window.act(Act::DeleteBranch("quay/lamps".into()));
    window.click("Delete");
    assert!(!window.git(&["branch"]).contains("quay"));
    window.act(Act::DeleteBranch("feature/mail".into()));
    // The box is ticked at first: such branches are deleted at once.
    window.click("dialog.tick");
    window.click("Delete");
    assert!(
        window.git(&["branch"]).contains("feature/mail"),
        "it is not merged"
    );
    window.click("Delete anyway");
    assert!(!window.git(&["branch"]).contains("feature/mail"));
    window.act(Act::Switch("origin/feature/mail".into()));
    assert_eq!(on(&mut window), "feature/mail");
    window.run(Cmd::MergeBranch);
    window.type_in("rework/store");
    window.keys("enter");
    assert!(window.notice().starts_with("Merged"));
}

#[test]
fn commits_are_picked_reverted_tagged_and_left_behind() {
    let mut window = Window::scenario("clean");
    let of = |window: &Window, words: &str| {
        window.git(&["log", "--all", "--format=%H", &format!("--grep={words}")])
    };
    let count = |window: &Window| window.git(&["rev-list", "--count", "HEAD"]);
    let before = count(&window);
    let mail = of(&window, "Send the booking by mail");
    window.act(Act::CherryPick(mail.clone()));
    assert!(window.path("src/mail.rs").exists());
    let picked = window.git(&["rev-parse", "HEAD"]);
    window.act(Act::Revert(picked));
    assert!(!window.path("src/mail.rs").exists());
    window.act(Act::TagAt(mail.clone()));
    window.type_in("mail-1");
    window.keys("enter");
    assert!(window.git(&["tag"]).contains("mail-1"));
    window.act(Act::PushTag("mail-1".into()));
    assert!(window.notice().contains("Pushed mail-1"));
    window.act(Act::DeleteTag("mail-1".into()));
    window.click("Delete");
    assert!(!window.git(&["tag"]).contains("mail-1"));
    let back = window.git(&["rev-parse", "HEAD~2"]);
    window.act(Act::Reset(back.clone(), Reset::Soft));
    window.act(Act::Reset("ORIG_HEAD".into(), Reset::Mixed));
    window.act(Act::Reset(back, Reset::Hard));
    window.click("Reset");
    assert!(window.is_drawn("dialog"), "the branch has to be typed");
    window.type_in("main");
    window.click("Reset");
    assert_eq!(count(&window), before);
    window.run(Cmd::Reflog);
    assert!(window.is_drawn("HEAD@{0}"));
    window.act(Act::CheckOut(mail));
    assert!(window.read(|this| this.status().unwrap().branch.is_none()));
    window.run(Cmd::Push);
    assert!(window.notice().contains("no branch"));
    window.act(Act::BranchFrom("HEAD".into()));
    window.type_in("from-here");
    window.keys("enter");
    window.act(Act::RebaseOnto("main".into()));
    window.click("Rebase");
    assert!(window.notice().starts_with("Rebased"));
}

#[test]
fn changes_are_set_aside_and_taken_back() {
    let mut window = Window::project("");
    let stashes = |window: &mut Window| window.read(|this| this.refs().unwrap().stash.len());
    assert_eq!(stashes(&mut window), 1);
    window.run(Cmd::Stash);
    window.type_in("the ledger");
    window.keys("enter");
    assert_eq!(stashes(&mut window), 2);
    assert!(window.read(|this| this.status().unwrap().is_clean()));
    window.run(Cmd::Stash);
    assert!(window.notice().contains("Nothing is changed"));
    window.run(Cmd::StashPop);
    assert_eq!(stashes(&mut window), 1);
    window.act(Act::StashApply(0));
    window.act(Act::StashDrop(0));
    window.click("Drop");
    assert_eq!(stashes(&mut window), 0);
}

#[test]
fn the_remote_is_fetched_pulled_and_pushed() {
    let mut window = Window::scenario("clean");
    let far = |window: &mut Window| {
        window.read(|this| {
            let status = this.status().unwrap();
            (status.ahead, status.behind)
        })
    };
    assert_eq!(far(&mut window), (1, 0));
    window.set(|settings| settings.fetch_seconds = 60);
    window.run(Cmd::Fetch);
    assert_eq!(far(&mut window), (1, 1));
    window.run(Cmd::Push);
    assert!(window.failure().unwrap().contains("rejected"));
    window.click("Close");
    window.run(Cmd::Pull);
    assert_eq!(far(&mut window), (2, 0));
    window.run(Cmd::Push);
    assert_eq!(
        (far(&mut window), window.notice()),
        ((0, 0), "Pushed 2 commits".into())
    );
    window.act(Act::ForcePush);
    window.click("Force push");
    window.run(Cmd::NewBranch);
    window.type_in("alone");
    window.keys("enter");
    window.run(Cmd::Pull);
    assert!(window.notice().contains("follows no branch"));
    window.run(Cmd::Push);
    assert_eq!(
        window
            .read(|this| this.status().unwrap().upstream.clone())
            .as_deref(),
        Some("origin/alone")
    );
}

#[test]
fn a_repository_without_a_remote_says_so() {
    let mut window = Window::plain("no-remote", &[("a.txt", "a")]);
    window.run(Cmd::History);
    assert!(
        window.read(|this| this.tabs().next().is_none()),
        "there is no repository"
    );
    window.keys("ctrl-3");
    window.click("Make it one");
    window.run(Cmd::Fetch);
    assert!(window.notice().contains("no remote"));
    window.run(Cmd::History);
    assert!(history(&mut window, |history| history.commits.is_empty()));
}

#[test]
fn a_clean_repository_has_no_field_for_a_message() {
    let mut window = Window::project(STORE);
    window.keys("ctrl-3");
    assert!(window.is_drawn("git.message.harbor") && window.is_drawn("git.button.harbor"));
    window.run(Cmd::StageAll);
    window.click("git.message.harbor");
    window.type_in("Search the ledger");
    window.keys("ctrl-enter");
    assert!(window.read(|this| this.status().unwrap().is_clean()));
    assert!(!window.is_drawn("git.message.harbor"));
    assert!(
        window.is_drawn("git.button.harbor"),
        "the commits wait for their way to the server"
    );
    window.click("git.button.harbor");
    assert_eq!(window.notice(), "Synced");
    assert!(!window.is_drawn("git.button.harbor") && window.is_drawn("git.head.harbor"));
    // The field is gone, and the keys go on working.
    window.keys("ctrl-shift-p");
    assert!(window.is_drawn("palette.1"));
    window.keys("escape");
    std::fs::write(window.path("README.md"), "# Harbor\n").unwrap();
    window.update(|this, _, cx| this.look_all(cx));
    assert!(window.is_drawn("git.message.harbor"));
}

#[test]
fn a_conflict_is_resolved_and_the_merge_ends_with_a_commit() {
    let mut window = Window::scenario("conflict");
    let left = |window: &mut Window| {
        window.read(|this| match &this.active_tab().unwrap().content {
            Content::Merge(merge) => merge.conflicts.len(),
            _ => panic!("no merge is open"),
        })
    };
    assert_eq!(left(&mut window), 1);
    window.click("merge.base");
    window.click("merge.next");
    window.click("merge.previous");
    window.click("Mark as resolved");
    assert!(window.notice().contains("left"));
    window.click("Take both");
    assert_eq!(left(&mut window), 0);
    window.keys("ctrl-z");
    assert_eq!(left(&mut window), 1);
    window.click("Take theirs");
    window.click("Mark as resolved");
    assert!(window.file(STORE).contains("self.pending >= 10"));
    assert!(window.names(|status| &status.conflicts).is_empty());
    assert!(window.titles().is_empty());
    window.click("git.button.harbor");
    assert_eq!(
        window.git(&["log", "-1", "--format=%s"]),
        "Merge branch 'rework/store'"
    );
    assert!(window.read(|this| this.status().unwrap().operation.is_none()));
}

#[test]
fn a_side_is_taken_whole_or_the_merge_is_called_off() {
    let mut window = Window::scenario("conflict");
    window.act(Act::ResolveOurs(vec![STORE.into()]));
    assert!(window.file(STORE).contains("self.pending > 50"));
    assert!(window.titles().is_empty(), "nothing is left to merge");
    window.run(Cmd::AbortOperation);
    window.click("Abort");
    assert!(window.read(|this| this.status().unwrap().operation.is_none()));
    window.act(Act::MergeBranch("rework/store".into()));
    assert!(window.notice().contains("in conflict"));
    window.act(Act::ResolveTheirs(vec![STORE.into()]));
    assert!(window.file(STORE).contains("self.pending >= 10"));
    window.act(Act::Merge("gone.rs".into()));
    assert!(window.notice().contains("deleted this file"));
}

#[test]
fn the_result_of_a_merge_asks_before_it_goes_over_a_changed_file() {
    let mut window = Window::scenario("conflict");
    let path = window.read(|this| match &this.active_tab().unwrap().content {
        Content::Merge(merge) => super::project::under(&merge.root, &merge.name),
        _ => panic!("the merge editor"),
    });
    std::fs::write(&path, "the agent solved it\n").unwrap();
    window.keys("ctrl-s");
    assert!(window.is_drawn("dialog"));
    window.keys("escape");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "the agent solved it\n"
    );
    window.keys("ctrl-s enter");
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(
        written.contains("<<<<<<<"),
        "the result as it is: {written}"
    );
    window.type_in("x");
    window.keys("ctrl-s");
    assert!(!window.is_drawn("dialog"), "its own file is no surprise");
}

#[test]
fn a_rebase_goes_on_after_its_conflict() {
    let mut window = Window::scenario("conflict");
    window.run(Cmd::AbortOperation);
    window.click("Abort");
    window.act(Act::RebaseOnto("rework/store".into()));
    window.click("Rebase");
    assert!(window.is_drawn("git.operation"));
    window.act(Act::ResolveTheirs(vec![STORE.into()]));
    window.click("Continue");
    window.until_idle();
    assert!(
        window.read(|this| this.status().unwrap().operation.is_none()),
        "{:?}",
        window.failure()
    );
}

#[test]
fn blame_tells_who_wrote_the_lines() {
    let mut window = Window::project("src/berth.rs");
    window.keys("ctrl-alt-b");
    assert!(window.is_drawn("blame"));
    window.type_in("// new\n");
    window.wait(500);
    let first = window.tab(|tab, _| {
        let blame = tab.blame.as_ref().unwrap();
        (blame[0].is_uncommitted(), blame[2].author.clone())
    });
    assert_eq!(first, (true, "Iryna Kovalenko".into()));
    window.keys("ctrl-alt-b");
    assert!(!window.is_drawn("blame"));
    window.open("notes/todo.md");
    window.run(Cmd::Blame);
    assert!(window.notice().starts_with("No blame"));
}

// Others change the files

#[test]
fn a_clean_file_is_read_again_and_a_changed_one_asks() {
    let mut window = Window::plain("outside", &[("a.txt", "one\n")]);
    window.open("a.txt");
    let touch = |window: &mut Window, line: &str| {
        let line = line.to_string();
        window.update(|this, _, cx| this.touch_outside(&line, cx));
    };
    touch(&mut window, "two\n");
    assert_eq!(window.text(), "one\ntwo\n");
    window.type_in("mine ");
    touch(&mut window, "three\n");
    assert_eq!(
        window.tab(|tab, _| tab.trouble.clone()),
        Some(Trouble::ChangedOnDisk)
    );
    window.click("Compare");
    assert!(diff(&mut window, |diff| !diff.changes.is_empty()));
    window.keys("ctrl-w");
    window.click("Keep mine");
    assert_eq!(window.tab(|tab, _| tab.trouble.clone()), None);
    touch(&mut window, "four\n");
    window.click("Take the file");
    assert_eq!(window.text(), "one\ntwo\nthree\nfour\n");
    assert!(!window.is_drawn("status.unsaved"));
    window.update(|this, _, cx| this.lose_outside(cx));
    assert_eq!(
        window.tab(|tab, _| tab.trouble.clone()),
        Some(Trouble::Deleted)
    );
    files::answer(window.path("b.txt"));
    window.click("Save as...");
    assert_eq!(window.file("b.txt"), "one\ntwo\nthree\nfour\n");
}

#[test]
fn saving_never_loses_what_another_program_wrote() {
    let files = [("a.txt", "one\n"), ("b.txt", "one\n"), ("c.txt", "one\n")];
    let mut window = Window::plain("overtaken", &files);
    window.open("a.txt");
    window.type_in("mine ");
    // Written a moment before the key: nobody has looked at the disk since.
    std::fs::write(window.path("a.txt"), "the agent was here\n").unwrap();
    window.keys("ctrl-s");
    assert_eq!(window.file("a.txt"), "the agent was here\n");
    assert!(window.is_drawn("trouble"));
    assert!(window.notice().contains("a.txt was not saved"));
    // It stays so until something is chosen.
    window.keys("ctrl-s");
    assert_eq!(window.file("a.txt"), "the agent was here\n");
    window.open("b.txt");
    window.type_in("b ");
    window.keys("ctrl-alt-s");
    assert_eq!(
        window.read(|this| this.active_tab().unwrap().title()),
        "a.txt"
    );
    assert_eq!(window.file("b.txt"), "one\n");
    window.click("Keep mine");
    window.keys("ctrl-alt-s");
    assert_eq!(window.file("a.txt"), "mine one\n");
    assert_eq!(window.file("b.txt"), "b one\n");
    // A file nobody typed into takes the news instead of writing over them.
    window.open("c.txt");
    std::fs::write(window.path("c.txt"), "news\n").unwrap();
    window.keys("ctrl-s");
    assert_eq!(
        (window.file("c.txt"), window.text()),
        ("news\n".into(), "news\n".into())
    );
    // The same words with another date are no change.
    window.type_in("c ");
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(window.path("c.txt"), "news\n").unwrap();
    window.keys("ctrl-s");
    assert_eq!(window.file("c.txt"), "c news\n");
}

#[test]
fn a_file_that_came_back_is_not_written_over() {
    let mut window = Window::plain("came-back", &[("a.txt", "one\n")]);
    window.open("a.txt");
    window.type_in("mine ");
    window.update(|this, _, cx| this.lose_outside(cx));
    window.keys("ctrl-s");
    assert_eq!(window.file("a.txt"), "mine one\n", "nothing was there");
    window.type_in("more ");
    window.update(|this, _, cx| this.lose_outside(cx));
    window.wait(800);
    let (data, folder) = (window.data.clone(), window.folder.clone());
    let place = std::mem::take(&mut window.place);
    drop(window);
    let mut window = Window::open_on(data, place, Some(folder), true);
    assert_eq!(
        window.tab(|tab, _| tab.trouble.clone()),
        Some(Trouble::Deleted)
    );
    std::fs::write(window.path("a.txt"), "another one\n").unwrap();
    window.keys("ctrl-s");
    assert_eq!(window.file("a.txt"), "another one\n");
    window.click("Take the file");
    assert_eq!(window.text(), "another one\n");
}

#[test]
fn a_question_about_closing_shows_the_file_that_stays() {
    let files = [("a.txt", "one\n"), ("b.txt", "one\n")];
    let mut window = Window::plain("stays", &files);
    window.open("a.txt");
    window.type_in("mine ");
    window.open("b.txt");
    std::fs::write(window.path("a.txt"), "another\n").unwrap();
    window.update(|this, window, cx| {
        let ids = this.tabs().map(|tab| tab.id).collect();
        this.close_tabs(ids, window, cx);
    });
    window.keys("enter");
    assert_eq!(window.titles(), ["a.txt", "b.txt"]);
    assert_eq!(
        window.read(|this| this.active_tab().unwrap().title()),
        "a.txt"
    );
    assert_eq!(window.file("a.txt"), "another\n");
}

#[test]
fn saving_tidies_only_the_lines_that_were_changed() {
    let text = "fn a() {}  \n    let b;\t\n\tlet c;\n    let d;\n";
    let words = "one  \ntwo\nthree \n";
    let files = [("a.rs", text), ("a.md", words), ("asked/b.rs", text)];
    let mut window = Window::plain("tidy", &files);
    let asks = "root=true\n[*]\nindent_style=space\ntrim_trailing_whitespace=true\n";
    std::fs::write(window.path("asked/.editorconfig"), asks).unwrap();
    window.open("a.rs");
    window.caret(4, 10);
    window.type_in(" // now \t");
    window.keys("ctrl-s");
    let tidy = "fn a() {}  \n    let b;\t\n\tlet c;\n    let d; // now\n";
    assert_eq!(window.file("a.rs"), tidy);
    window.caret(3, 0);
    window.type_in(" ");
    window.keys("ctrl-s");
    assert!(
        window.file("a.rs").contains("\n    let c;\n"),
        "{}",
        window.file("a.rs")
    );
    // Two spaces break a line there.
    window.open("a.md");
    window.caret(1, 0);
    window.type_in("x");
    window.caret(2, 3);
    window.type_in(" ");
    window.keys("ctrl-s");
    assert_eq!(window.file("a.md"), "xone  \ntwo\nthree \n");
    // The project asks for all of the file.
    window.open("asked/b.rs");
    window.type_in(" ");
    window.keys("backspace ctrl-s");
    let whole = "fn a() {}\n    let b;\n    let c;\n    let d;\n";
    assert_eq!(window.file("asked/b.rs"), whole);
}

#[test]
fn a_read_only_file_is_made_writable_when_asked() {
    let mut window = Window::plain("read-only", &[("a.txt", "one\n")]);
    let path = window.path("a.txt");
    let mut permissions = std::fs::metadata(&path).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&path, permissions).unwrap();
    window.open("a.txt");
    window.type_in("x");
    window.keys("ctrl-s");
    assert_eq!(
        window.tab(|tab, _| tab.trouble.clone()),
        Some(Trouble::ReadOnly)
    );
    window.click("Make writable");
    assert_eq!(window.file("a.txt"), "xone\n");
    std::fs::write(
        &path,
        b"\xd0\x9f\xd1\x80\xd0\xb8\xd0\xb2\xd1\x96\xd1\x82 \xd0",
    )
    .unwrap();
    window.keys("ctrl-w");
    window.open("a.txt");
    assert_eq!(
        window.tab(|tab, _| tab.trouble.clone()),
        Some(Trouble::Lossy)
    );
    window.click("Choose an encoding...");
    assert!(window.is_drawn("palette"));
    window.keys("escape");
    window.click("Dismiss");
    assert_eq!(window.tab(|tab, _| tab.trouble.clone()), None);
}

// Coming back

#[test]
fn unsaved_text_survives_the_end_of_the_program() {
    let mut window = Window::project("src/berth.rs");
    window.type_in("// typed, not saved\n");
    window.open("README.md");
    window.keys("ctrl-n");
    window.type_in("a thought");
    window.run(Cmd::Split);
    window.wait(500);
    let (data, folder) = (window.data.clone(), window.folder.clone());
    // The berths change while nobody looks.
    let berths = window.path("src/berth.rs");
    let place = std::mem::take(&mut window.place);
    drop(window);
    std::fs::write(&berths, "// another program\n").unwrap();
    let mut window = Window::open_on(data, place, Some(folder), true);
    assert_eq!(window.titles(), ["berth.rs", "README.md", "a thought"]);
    assert!(window.notice().contains("2 unsaved tabs"));
    assert_eq!(window.text(), "a thought");
    assert!(
        window
            .text_of("src/berth.rs")
            .starts_with("// typed, not saved\n")
    );
    window.click("Show");
    assert_eq!(
        window.tab(|tab, _| tab.trouble.clone()),
        Some(Trouble::ChangedOnDisk)
    );
    assert!(window.read(|this| this.project.as_ref().unwrap().tree.opened().count() > 0));
}

#[test]
fn a_window_begins_with_an_empty_tab_or_with_what_it_was_given() {
    let mut window = Window::plain("begin", &[("a.txt", "a")]);
    let (folder, file) = (window.folder.clone(), window.path("a.txt"));
    let begin = |window: &mut Window, paths: Vec<PathBuf>| {
        window.update(|this, window, cx| this.begin(paths, None, window, cx));
        window.titles()
    };
    assert_eq!(begin(&mut window, vec![folder.clone()]), ["Untitled-1"]);
    window.keys("ctrl-w");
    assert_eq!(begin(&mut window, vec![folder, file]), ["a.txt"]);
    window.keys("ctrl-w");
    window.set(|settings| settings.start_empty = false);
    assert!(begin(&mut window, Vec::new()).is_empty());
}

#[test]
fn a_window_asks_before_it_takes_unsaved_text_along() {
    let mut window = Window::plain("leave", &[("a.txt", "a")]);
    window.open("a.txt");
    window.type_in("b");
    window.set(|settings| settings.restore_unsaved = false);
    let closes = window.update(|this, _, cx| this.may_close(cx));
    assert!(!closes && window.is_drawn("dialog"));
    window.keys("escape");
    window.keys("ctrl-s");
    assert!(window.update(|this, _, cx| this.may_close(cx)));
    assert!(Store::all(&crate::config::sessions_dir(&window.data)).is_empty());
}

// The settings window

struct SettingsOf {
    cx: VisualTestContext,
    app: TestAppContext,
    _folder: Folder,
}

impl SettingsOf {
    fn new(name: &str) -> SettingsOf {
        let folder = Folder::new(name);
        let data = folder.0.clone();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            gpui_kit::init(cx);
            config::install(data, cx);
        });
        let handle = app.add_window(move |window, cx| {
            let view = cx.new(|cx| {
                settings_window::SettingsWindow::new(settings_window::Page::Appearance, window, cx)
            });
            Root::new(view, window, cx)
        });
        let cx = VisualTestContext::from_window(*handle, &app);
        cx.simulate_resize(size(px(760.), px(9000.)));
        cx.run_until_parked();
        SettingsOf {
            cx,
            app,
            _folder: folder,
        }
    }

    fn click(&mut self, selector: &'static str) {
        let at = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is not drawn"))
            .center();
        self.cx.simulate_click(at, Modifiers::none());
        self.cx.run_until_parked();
    }

    fn now(&mut self) -> Settings {
        self.app.read(|cx| config::settings(cx).clone())
    }
}

#[test]
fn settings_work_at_once_and_are_written_down() {
    let mut settings = SettingsOf::new("settings-window");
    settings.click("Word wrap");
    settings.click("theme.Light");
    let now = settings.now();
    assert!(!now.word_wrap);
    assert_eq!(now.appearance, crate::settings::Appearance::Light);
    let path = crate::config::settings_path(&settings._folder.0);
    assert_eq!(Settings::load(&path).0, now);
    settings.cx.simulate_input("minimap");
    settings.cx.run_until_parked();
    assert!(settings.cx.debug_bounds("Word wrap").is_none());
    settings.click("Minimap");
    assert!(!settings.now().minimap);
    settings.cx.simulate_input(" and nothing else");
    settings.cx.run_until_parked();
    assert!(settings.cx.debug_bounds("Minimap").is_none());
}

#[test]
fn git_is_told_to_compare_and_merge_here_after_a_second_press() {
    let mut settings = SettingsOf::new("settings-git-tool");
    let file = settings._folder.0.join("gitconfig");
    settings.click("git.Tool");
    assert!(settings.cx.debug_bounds("git-tool.lines").is_some());
    assert!(!file.exists(), "the first press only shows the lines");
    settings.click("git.Tool");
    let written = std::fs::read_to_string(&file).unwrap();
    assert!(written.contains("[difftool \"textncode\"]"), "{written}");
    assert!(written.contains("--merge --wait"));
    assert!(settings.cx.debug_bounds("git-tool.lines").is_none());
    assert!(settings.cx.debug_bounds("settings.said").is_some());
    // The same for the editor of messages. A press on the other one only shows
    // its lines.
    settings.click("git.Tool");
    settings.click("git.Editor");
    settings.click("git.Editor");
    let written = std::fs::read_to_string(&file).unwrap();
    assert!(written.contains("editor = "), "{written}");
    assert!(written.contains("--wait"));
}

#[test]
fn a_command_takes_new_keys_from_another() {
    let mut settings = SettingsOf::new("settings-keys");
    let press = |settings: &mut SettingsOf, keys: &str| {
        settings.cx.simulate_keystrokes(keys);
        settings.cx.run_until_parked();
    };
    settings.click("keys.Push");
    press(&mut settings, "enter");
    assert!(settings.cx.debug_bounds("settings.said").is_some());
    settings.click("keys.Push");
    let save = if cfg!(target_os = "macos") {
        "cmd-s"
    } else {
        "ctrl-s"
    };
    press(&mut settings, save);
    let keys = settings.now().keys;
    assert_eq!((keys["Push"].as_str(), keys["Save"].as_str()), (save, ""));
    assert_eq!(Cmd::Save.key(), None);
    settings.click("keys.Push");
    press(&mut settings, "backspace");
    assert_eq!(Cmd::Push.key(), None);
    settings.click("keys.Push");
    press(&mut settings, "escape");
    settings
        .app
        .update(|cx| config::update(cx, |settings| settings.keys.clear()));
    assert!(Cmd::Save.key().is_some());
}

#[test]
fn a_section_goes_back_to_standard_by_a_second_press() {
    let mut settings = SettingsOf::new("settings-reset");
    settings.click("Minimap");
    settings.click("theme.Light");
    settings.click("reset.Editor");
    assert!(!settings.now().minimap, "the first press only asks");
    settings.click("reset.Files");
    settings.click("reset.Editor");
    assert!(
        !settings.now().minimap,
        "another section was pressed between"
    );
    settings.click("reset.Editor");
    let now = settings.now();
    assert!(now.minimap);
    assert_eq!(now.appearance, crate::settings::Appearance::Light);
}

#[test]
fn what_is_kept_is_cleared_by_a_second_press() {
    let mut settings = SettingsOf::new("settings-clear");
    let data = settings._folder.0.clone();
    crate::remembered::change(&data, &data, |notes| notes.searched("berth"));
    settings.click("Clear");
    assert!(crate::config::folders_path(&data).exists());
    settings.click("Press again to clear");
    assert!(!crate::config::folders_path(&data).exists());
    assert!(settings.cx.debug_bounds("Clear").is_some());
}

#[test]
fn keys_go_to_a_file_and_come_back() {
    let mut settings = SettingsOf::new("settings-key-file");
    let file = settings._folder.0.join("keys.json");
    settings.app.update(|cx| {
        config::update(cx, |settings| {
            settings.keys.insert("Push".into(), "ctrl-alt-p".into());
            settings.keys.insert("Save".into(), String::new());
        });
    });
    files::answer(file.clone());
    settings.click("Export...");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"Push\": \"ctrl-alt-p\"") && text.contains("\"Save\": \"\""));
    let kept = settings.now().keys;
    settings
        .app
        .update(|cx| config::update(cx, |settings| settings.keys.clear()));
    files::answer(file.clone());
    settings.click("Import...");
    assert_eq!(settings.now().keys, kept, "only what is not standard");
    std::fs::write(
        &file,
        r#"{"Push": "what is-this-", "Fly": "f2", "Pull": "f9"}"#,
    )
    .unwrap();
    files::answer(file.clone());
    settings.click("Import...");
    let keys = settings.now().keys;
    assert_eq!((keys.len(), keys["Pull"].as_str()), (1, "f9"));
    std::fs::write(&file, "[").unwrap();
    files::answer(file);
    settings.click("Import...");
    assert_eq!(settings.now().keys, keys, "a broken file changes nothing");
    settings
        .app
        .update(|cx| config::update(cx, |settings| settings.keys.clear()));
}

#[test]
fn repaired_settings_are_told() {
    let folder = Folder::new("repaired");
    let data = folder.0.clone();
    std::fs::write(crate::config::settings_path(&data), r#"{"font_size":400}"#).unwrap();
    let mut window = Window::open_on(data, Path::new("nowhere").into(), None, false);
    assert_eq!(window.notice(), "Set back to standard: font size");
    window.click("notice");
    window.wait(9000);
    assert_eq!(window.notice(), "");
}

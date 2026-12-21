//! Markdown files as they read, and npm scripts.

use super::*;
use crate::ui::preview::PreviewTab;

const PAGE: &str = "docs/berths.md";

fn page<R>(window: &mut Window, read: impl FnOnce(&PreviewTab) -> R) -> R {
    window.read(|this| {
        let mut tabs = this.tabs().filter_map(|tab| match &tab.content {
            Content::Preview(preview) => Some(preview),
            _ => None,
        });
        read(tabs.next().expect("a preview is open"))
    })
}

#[test]
fn a_markdown_file_turns_into_its_preview_and_back() {
    let mut window = Window::project(PAGE);
    window.keys("ctrl-shift-v");
    assert_eq!(window.titles(), ["berths.md", "Preview berths.md"]);
    assert!(window.is_drawn("preview"));
    assert!(window.title().contains("Preview berths.md"));
    window.keys("ctrl-shift-v");
    assert!(window.read(|this| this.text().is_some()));
    window.keys("ctrl-shift-v");
    assert_eq!(window.titles().len(), 2, "a file has one preview");
    window.click("Preview");
    assert!(window.read(|this| this.text().is_some()));
    // Elsewhere the key puts the clipboard in.
    window.open("src/main.rs");
    window
        .cx
        .write_to_clipboard(gpui_kit::ClipboardItem::new_string("// pasted ".into()));
    window.keys("ctrl-shift-v");
    assert!(window.text().starts_with("// pasted "));
}

#[test]
fn a_preview_follows_the_typing_and_the_disk() {
    let mut window = Window::project(PAGE);
    window.keys("ctrl-k v");
    assert_eq!(window.read(|this| (this.groups.len(), this.group)), (2, 0));
    window.type_in("Typed here. ");
    assert!(page(&mut window, |page| page
        .text
        .starts_with("Typed here. ")));
    window.keys("ctrl-s");
    window.keys("ctrl-w");
    std::fs::write(window.path(PAGE), "# Written by others\n").unwrap();
    window.update(|this, _, cx| this.refresh_previews(cx));
    assert_eq!(
        page(&mut window, |page| page.text.clone()),
        "# Written by others\n"
    );
}

#[test]
fn the_text_and_the_preview_scroll_together() {
    let mut window = Window::scenario("markdown-aside");
    let offset = |window: &mut Window| {
        window.workbench.read_with(&window.cx, |this, cx| {
            let preview = this.tabs().find_map(|tab| match &tab.content {
                Content::Preview(preview) => Some(preview.state.clone()),
                _ => None,
            });
            let state = preview.unwrap();
            f32::from(
                state
                    .read(cx)
                    .list_state()
                    .scroll_px_offset_for_scrollbar()
                    .y,
            )
        })
    };
    let top = |window: &mut Window| {
        window.tab(|tab, cx| tab.editor.read(cx).visible_row_range().unwrap().start)
    };
    let scroll = |window: &mut Window, way: f64| {
        window.update(|this, _, cx| {
            let editor = this.text().unwrap().editor.clone();
            editor.update(cx, |editor, cx| editor.set_scroll_y_f64(way, cx));
        });
        for _ in 0..6 {
            window.settle();
        }
    };
    scroll(&mut window, 0.);
    assert_eq!(offset(&mut window), 0.);
    scroll(&mut window, -600.);
    assert!(offset(&mut window) < -100., "{}", offset(&mut window));
    // With the pointer over it the preview leads.
    let at = window.place("preview").center();
    let before = top(&mut window);
    window.cx.simulate_mouse_move(at, None, Modifiers::none());
    window.cx.simulate_event(gpui_kit::ScrollEvent {
        position: at,
        delta: gpui_kit::ScrollDelta::Pixels(point(px(0.), px(5000.))),
        ..Default::default()
    });
    for _ in 0..6 {
        window.settle();
    }
    assert_eq!(offset(&mut window), 0.);
    assert!(top(&mut window) < before, "{before}");
}

#[test]
fn links_and_boxes_of_a_preview_work() {
    let mut window = Window::project(PAGE);
    window.keys("ctrl-shift-v");
    let path = window.path(PAGE);
    let id = window.read(|this| this.active_tab().unwrap().id);
    let follow = |window: &mut Window, address: &str| {
        let (path, address) = (path.clone(), address.to_string());
        window.update(|this, window, cx| this.follow_link(&path, &address, window, cx));
    };
    follow(&mut window, "#before-the-season");
    assert_eq!(window.notice(), "");
    follow(&mut window, "#nowhere");
    assert_eq!(window.notice(), "There is no heading nowhere");
    follow(&mut window, "../notes/todo.md#nowhere");
    assert!(window.titles().contains(&"Preview todo.md".to_string()));
    follow(&mut window, "../src/tide.rs");
    assert_eq!(window.tab(|tab, _| tab.name.clone()), "tide.rs");
    follow(&mut window, "../src");
    assert_eq!(window.read(|this| this.section), Section::Files);
    follow(&mut window, "../gone.txt");
    assert_eq!(window.notice(), "There is no gone.txt");
    follow(&mut window, "https://example.com/port");
    assert_eq!(
        window.cx.opened_url().as_deref(),
        Some("https://example.com/port")
    );
    // A box is ticked in the open text, or in the file when none is open.
    let tick = |window: &mut Window, words: &str, on: bool| {
        let words = words.to_string();
        window.update(|this, window, cx| {
            let Some(Content::Preview(page)) = this.tab(id).map(|tab| &tab.content) else {
                panic!("the preview is gone");
            };
            let at = page.shown.find(&words).unwrap();
            this.tick_task(id, at, on, window, cx);
        });
    };
    tick(&mut window, "[ ] Renew the power", true);
    assert!(window.text_of(PAGE).contains("- [x] Renew the power"));
    assert!(window.file(PAGE).contains("- [ ] Renew the power"));
    window.run(Cmd::SaveAll);
    let text = window.read(|this| {
        let mut tabs = this.tabs();
        tabs.find(|tab| tab.path() == Some(path.as_path()))
            .unwrap()
            .id
    });
    window.update(|this, window, cx| this.close_now(&[text], window, cx));
    tick(&mut window, "[x] Dredge", false);
    assert!(window.file(PAGE).contains("- [ ] Dredge"));
}

#[test]
fn a_double_click_opens_the_text_at_that_line() {
    let mut window = Window::project(PAGE);
    window.keys("ctrl-shift-v");
    let place = window.place("preview");
    let at = point(place.left() + px(120.), place.top() + px(230.));
    for count in [1, 2] {
        window.cx.simulate_event(gpui_kit::MouseDownEvent {
            position: at,
            button: MouseButton::Left,
            click_count: count,
            ..Default::default()
        });
        window
            .cx
            .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        window.settle();
    }
    assert!(window.read(|this| this.text().is_some()));
    assert!(window.line() > 1, "line {}", window.line());
}

#[test]
fn previews_come_back_with_the_tabs() {
    let mut window = Window::project(PAGE);
    window.keys("ctrl-shift-v");
    window.run(Cmd::History);
    window.keys("ctrl-shift-tab");
    window.wait(500);
    let (data, folder) = (window.data.clone(), window.folder.clone());
    let place = std::mem::take(&mut window.place);
    drop(window);
    let mut window = Window::open_on(data, place, Some(folder), true);
    assert_eq!(window.titles(), ["berths.md", "Preview berths.md"]);
    assert_eq!(window.read(|this| this.groups[0].active), 1);
    assert!(window.is_drawn("preview"));
}

// npm

impl Window {
    /// What was started in the terminal: the folder and the command.
    fn started(&mut self) -> Vec<(String, String)> {
        let folder = self.folder.clone();
        self.read(|this| {
            this.started
                .iter()
                .map(|(place, command)| (crate::files::relative(&folder, place), command.clone()))
                .collect()
        })
    }
}

#[test]
fn scripts_run_from_the_sidebar_the_file_and_the_palette() {
    let mut window = Window::project("web/package.json");
    let run = |name: &str| ("web".to_string(), format!("npm run {name}"));
    window.click("margin.build");
    assert_eq!(window.started(), [run("build")]);
    window.keys("ctrl-4");
    window.click("run.web.serve");
    assert_eq!(window.started().last(), Some(&run("serve")));
    window.click("script.web.fix");
    assert_eq!(window.line(), 8, "the name leads to its line");
    window.click("package.web");
    assert!(!window.is_drawn("script.web.fix"));
    window.update(|this, window, cx| {
        let filter = this.scripts.filter.clone();
        filter.update(cx, |input, cx| input.set_value("bld", window, cx));
    });
    assert!(window.is_drawn("script.web.build") && !window.is_drawn("script.web.fix"));
    window.update(|this, window, cx| {
        let filter = this.scripts.filter.clone();
        filter.update(cx, |input, cx| input.set_value("zzz", window, cx));
    });
    assert!(window.is_drawn("scripts.empty"));
    window.run(Cmd::RunScript);
    window.type_in("berths");
    window.keys("enter");
    assert_eq!(window.started().last(), Some(&run("berths:today")));
    window.act(Act::Terminal(window.path("src")));
    assert_eq!(
        window.started().last(),
        Some(&("src".into(), String::new()))
    );
    window.act(Act::RunScript(window.path("web"), "a\" & calc".into()));
    assert!(window.notice().contains("command line can't carry"));
    assert_eq!(window.started().len(), 4);
}

#[test]
fn the_list_of_scripts_follows_the_files() {
    let many: Vec<(String, String)> = (0..5)
        .map(|n| {
            let name = format!("app_{n}/package.json");
            (
                name,
                format!("{{\"scripts\": {{\"serve\": \"vite --port {n}\"}}}}"),
            )
        })
        .collect();
    let files: Vec<(&str, &str)> = many.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let mut window = Window::plain("scripts", &files);
    window.settle();
    window.keys("ctrl-4");
    assert!(window.is_drawn("package.app_0"));
    assert!(
        !window.is_drawn("script.app_0.serve"),
        "many are closed at first"
    );
    window.click("package.app_0");
    assert!(window.is_drawn("script.app_0.serve"));
    std::fs::write(
        window.path("app_0/package.json"),
        "{\"scripts\": {\"build\": \"vite build\"}}",
    )
    .unwrap();
    window.update(|this, _, cx| this.read_packages(cx));
    assert!(window.is_drawn("script.app_0.build"));
    let mut without = Window::plain("no-scripts", &[("a.txt", "")]);
    assert!(!without.is_drawn("rail.npm"));
    without.run(Cmd::RunScript);
    assert!(without.read(|this| this.palette.is_none()));
    without.keys("ctrl-4");
    assert!(without.is_drawn("scripts.empty"));
}

#[test]
fn the_name_of_a_script_offers_to_run_it() {
    let mut window = Window::project("web/package.json");
    let name = window.place("script-name.fix").center();
    window.cx.simulate_mouse_move(name, None, Modifiers::none());
    window.wait(700);
    window.click("Run script");
    assert_eq!(
        window.started(),
        [("web".to_string(), "npm run fix".to_string())]
    );
}

#[test]
fn a_symbol_is_found_in_every_file_of_the_project() {
    let mut window = Window::plain(
        "project-symbols",
        &[
            (
                "src/berth.rs",
                "pub struct Berth;\n\nimpl Berth {\n    pub fn release(&self) {}\n}\n",
            ),
            ("web/app.ts", "export class HarborWindow {}\n"),
        ],
    );
    window.keys("ctrl-t");
    let names = |window: &mut Window| {
        window.read(|this| {
            let count = this.palette.as_ref().expect("the list").rows.len();
            (0..count)
                .filter_map(|index| Some(this.offered(index)?.text))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        names(&mut window),
        ["Berth", "Berth", "release", "HarborWindow"],
        "all of them before anything is typed"
    );
    window.type_in("hwin");
    assert_eq!(names(&mut window), ["HarborWindow"]);
    window.keys("ctrl-a");
    window.type_in("#release");
    window.keys("enter");
    assert_eq!(
        (window.titles(), window.line()),
        (vec!["berth.rs".to_string()], 4)
    );
}

//! The caret and what is around it: columns, paragraphs, folds, colours.

use super::*;

impl Window {
    fn folded(&mut self) -> Vec<usize> {
        self.tab(|tab, cx| tab.folded(cx))
    }

    fn scroll(&mut self) -> f64 {
        self.tab(|tab, cx| tab.editor.read(cx).scroll_y_f64())
    }
}

#[test]
fn columns_are_selected_and_typed_into_with_the_keyboard() {
    let mut window = Window::plain("columns", &[("a.txt", "alpha\nbeta\nc\ndelta\n")]);
    window.open("a.txt");
    window.caret(1, 2);
    window.keys("ctrl-alt-shift-down ctrl-alt-shift-right ctrl-alt-shift-right");
    assert_eq!(window.cursors(), 2);
    window.type_in("-");
    assert_eq!(window.text(), "al-a\nbe-\nc\ndelta\n");
    // The caret moved, so another block begins.
    window.caret(1, 0);
    for _ in 0..3 {
        window.keys("ctrl-alt-shift-down");
    }
    window.keys("ctrl-alt-shift-right");
    window.keys("backspace");
    assert_eq!(window.text(), "l-a\ne-\n\nelta\n");
    window.caret(2, 1);
    window.keys("ctrl-alt-shift-up ctrl-alt-shift-left");
    window.type_in("x");
    assert_eq!(window.text(), "x-a\nx-\n\nelta\n");
}

#[test]
fn a_block_goes_on_below_the_window() {
    let long = "one line\n".repeat(300);
    let mut window = Window::plain("columns-long", &[("a.txt", &long)]);
    window.open("a.txt");
    window.caret(1, 0);
    for _ in 0..80 {
        window.keys("ctrl-alt-shift-down");
    }
    assert_eq!(window.cursors(), 81);
    assert!(window.scroll() < 0., "the corner that moves stays in view");
}

#[test]
#[cfg(windows)]
fn the_caret_goes_by_paragraphs() {
    let mut window = Window::plain(
        "paragraphs",
        &[("a.txt", "one\ntwo\n\nthree\nfour\n\nfive\n")],
    );
    window.open("a.txt");
    window.caret(1, 1);
    window.keys("ctrl-down");
    assert_eq!(window.line(), 3);
    window.keys("ctrl-shift-down");
    assert_eq!(window.selected(), "\nthree\nfour\n");
    window.keys("ctrl-shift-up");
    assert_eq!(window.selected(), "");
    window.keys("ctrl-up");
    assert_eq!(window.line(), 1);
}

const HARBOR: &str = "\
struct Berth {
    number: u32,
    free: bool,
}

impl Berth {
    fn take(&mut self) {
        self.free = false;
        self.log();
    }
}
";

#[test]
fn blocks_fold_at_the_caret_and_stay_so_after_a_restart() {
    let mut window = Window::plain("folds", &[("berth.rs", HARBOR)]);
    window.open("berth.rs");
    window.caret(8, 10);
    window.keys("ctrl-shift-[");
    assert_eq!((window.folded(), window.line()), (vec![6], 7));
    window.keys("ctrl-shift-[");
    assert_eq!((window.folded(), window.line()), (vec![5, 6], 6));
    window.keys("ctrl-shift-]");
    assert_eq!(window.folded(), [6]);
    let mut window = window.again();
    window.wait(300);
    assert_eq!(window.folded(), [6]);
    // Somebody else changed the file meanwhile: its lines are others now.
    let path = window.path("berth.rs");
    let data = window.data.clone();
    window.wait(500);
    assert!(data.exists());
    std::fs::write(path, format!("// new\n{HARBOR}")).unwrap();
    let mut window = window.again();
    window.wait(300);
    assert!(window.folded().is_empty());
}

#[test]
fn regions_fold_under_their_name() {
    let text = "// #region Berths\nlet a;\nlet b;\n// #endregion\nlet c;\n";
    let mut window = Window::plain("regions", &[("a.ts", text)]);
    window.open("a.ts");
    window.caret(2, 0);
    window.keys("ctrl-shift-[");
    assert_eq!(window.folded(), [0]);
}

#[test]
fn code_is_copied_with_its_colours() {
    let mut window = Window::plain("styled", &[("a.rs", "fn a() -> &'static str {}\nlet b;\n")]);
    window.open("a.rs");
    let copied = |window: &mut Window| {
        window.run(Cmd::CopyStyled);
        super::super::styled::COPIED.take()
    };
    let (html, plain) = copied(&mut window);
    assert_eq!(plain, "fn a() -> &'static str {}", "the line of the caret");
    assert!(
        html.starts_with("<pre style=\"background-color:#"),
        "{html}"
    );
    assert!(html.contains("&amp;") && html.contains("&gt;") && html.contains("color:#"));
    window.keys("ctrl-a");
    assert_eq!(copied(&mut window).1, "fn a() -> &'static str {}\nlet b;\n");
    assert_eq!(window.notice(), "Copied with its colors");
}

#[test]
fn a_pasted_text_gets_the_line_ends_of_the_buffer() {
    let mut window = Window::plain("paste-returns", &[("a.txt", "")]);
    window.open("a.txt");
    let pasted = gpui_kit::ClipboardItem::new_string("one\r\ntwo\rthree".into());
    window.update(|_, _, cx| cx.write_to_clipboard(pasted));
    window.keys("ctrl-v");
    assert_eq!(window.text(), "one\ntwo\nthree");
}

#[test]
fn attributes_of_a_file_indented_with_tabs_get_tabs() {
    let page = "<div>\n\t<a href=\"x\">y</a>\n\t<b>z</b>\n</div>\n";
    let mut window = Window::plain("split-tabs", &[("a.html", page)]);
    window.open("a.html");
    window.caret(2, 2);
    window.run(Cmd::SplitTag);
    assert!(window.text().contains("\n\t<a\n\t\thref=\"x\"\n\t>y</a>"));
}

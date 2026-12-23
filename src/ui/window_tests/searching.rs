//! The lines around a match of the project search (spec 6.2).

use super::*;

const TIDE: &str =
    "fn tide() {\n    let height = 1;\n    let port = 2;\n    height\n}\n\nfn far() {}\n";

fn searched(name: &str) -> Window {
    let mut window = Window::plain(name, &[("tide.rs", TIDE)]);
    window.keys("ctrl-shift-f");
    window.type_in("port");
    window.wait(400);
    window
}

#[test]
fn lines_around_a_match_stand_in_the_results() {
    let mut window = searched("search-lines");
    assert!(window.is_drawn("hit.tide.rs.3") && !window.is_drawn("near.tide.rs.2"));
    window.click("search.around");
    assert!(window.settings().search_around);
    for line in ["near.tide.rs.1", "near.tide.rs.2", "near.tide.rs.5"] {
        assert!(window.is_drawn(line), "{line}");
    }
    assert!(!window.is_drawn("near.tide.rs.6"), "two on each side");
    // Such a line leads into the file as well.
    window.click("near.tide.rs.5");
    assert_eq!(
        (window.titles(), window.line()),
        (vec!["tide.rs".into()], 5)
    );
    window.click("search.around");
    assert!(!window.is_drawn("near.tide.rs.2"));
}

#[test]
fn a_match_shows_what_is_around_it_under_the_pointer() {
    let mut window = searched("search-card");
    let at = window.place("hit.tide.rs.3").center();
    window.cx.simulate_mouse_move(at, None, Modifiers::none());
    window.wait(1500);
    assert!(window.is_drawn("search.card"));
    window.click("search.around");
    let at = window.place("hit.tide.rs.3").center();
    window.cx.simulate_mouse_move(at, None, Modifiers::none());
    window.wait(1500);
    assert!(!window.is_drawn("search.card"), "they are there already");
}

#[test]
fn a_file_that_is_no_text_any_more_is_not_replaced_in() {
    let mut window = Window::plain("replace-binary", &[("small.txt", "key and key\n")]);
    window.update(|this, window, cx| this.type_search("key", window, cx));
    window.wait(1000);
    // Since the search another program made it a file that isn't text.
    let binary: &[u8] = b"key\0\x01\x02";
    std::fs::write(window.path("small.txt"), binary).unwrap();
    window.update(|this, window, cx| {
        let with = this.search.with.clone();
        with.update(cx, |input, cx| input.set_value("lock", window, cx));
        this.replace_in_files(window, cx);
    });
    window.wait(1000);
    assert_eq!(std::fs::read(window.path("small.txt")).unwrap(), binary);
}

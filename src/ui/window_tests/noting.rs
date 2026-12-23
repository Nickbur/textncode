//! Notes on lines in a window (spec 8.11): written in a comparison and in the
//! editor, followed while the text changes, handed over to an agent.

use super::*;
use crate::notes::asks::{Fix, Lines, Listed, Outcome, Want};
use crate::notes::{Book, Note, State};
use crate::ui::Section;

const TEXT: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\n";

impl Window {
    fn book(&mut self) -> Book {
        self.update(|_, _, cx| config::notes(cx))
    }

    fn note(&mut self, id: u64) -> Note {
        let notes = self.book().notes();
        let note = notes.iter().find(|note| note.id == id);
        note.expect("it is there").clone()
    }

    /// Another program writes the file.
    fn overwrite(&mut self, name: &str, text: &str) {
        std::fs::write(self.path(name), text).unwrap();
        self.update(|this, _, cx| {
            this.reread_files(cx);
            this.refresh_note_places(cx);
        });
        self.wait(300);
    }

    /// Write a note with the keys on the line of the caret or the change.
    fn write_note(&mut self, text: &str) {
        self.run(Cmd::AddNote);
        assert!(self.is_drawn("note.field"));
        self.type_in(text);
        self.keys("ctrl-enter");
        self.wait(300);
        assert!(!self.is_drawn("note.field"));
    }

    fn wait_as(&mut self, who: &str) -> std::thread::JoinHandle<Outcome<Listed>> {
        let want = Want {
            folder: self.folder.clone(),
            who: who.into(),
        };
        let waiting = self.book().ask_wait(want);
        self.settle();
        std::thread::spawn(move || waiting.answer())
    }

    fn fix(&mut self, id: u64) {
        let fix = Fix {
            id,
            who: "Claude".into(),
            text: Some("Done".into()),
        };
        assert!(matches!(self.book().ask_fix(&fix), Outcome::Done(_)));
        self.settle();
    }
}

/// A repository with one commit of `a.txt`, and the change of a line.
fn repository(name: &str) -> Window {
    let mut window = Window::plain(name, &[("a.txt", TEXT), ("sub/b.txt", TEXT)]);
    make_repository(&window.folder);
    window.git(&["add", "."]);
    window.git(&["commit", "--quiet", "--message", "One"]);
    std::fs::write(
        window.path("a.txt"),
        TEXT.replace("four\n", "FOUR\n").replace("eight\n", ""),
    )
    .unwrap();
    window.update(|this, _, cx| this.find_repositories(cx));
    window.wait(500);
    window
}

#[test]
fn a_note_is_written_below_a_change_and_stays() {
    let mut window = repository("note-diff");
    assert!(!window.is_drawn("rail.Notes"), "there is nothing to list");
    window.act(Act::ShowChange("a.txt".into()));
    window.wait(300);
    window.write_note("Why in capitals?");
    assert!(window.is_drawn("note.1") && window.is_drawn("rail.Notes"));
    assert_eq!(window.note(1).quote(), ["FOUR"]);
    // Not taken yet, it can be put in other words.
    window.click("note.edit.1");
    window.keys("ctrl-a");
    window.type_in("Small letters");
    window.keys("ctrl-enter");
    assert_eq!(window.note(1).text, "Small letters");
    // The second change removes a line: the note stands beside it.
    window.run(Cmd::NextChange);
    window.write_note("Keep it");
    let removed = window.note(2);
    assert_eq!(removed.quote(), ["eight"]);
    assert_eq!(removed.version.as_deref(), Some("index"));
    let (one, two) = (window.place("note.1"), window.place("note.2"));
    assert!(two.left() < one.left(), "on the old side");
    // An answer makes it new again, and it is there after a restart.
    window.click("note.answer.2");
    window.type_in("Both lines");
    window.click("Answer");
    assert_eq!(window.note(2).answers.len(), 1);
    let mut window = window.again();
    assert_eq!(window.note(1).text, "Small letters");
    window.run(Cmd::ShowNotes);
    assert!(window.is_drawn("notes.row.1") && window.is_drawn("notes.row.2"));
}

#[test]
fn the_plus_beside_a_line_opens_the_field_there() {
    let mut window = repository("note-plus");
    window.act(Act::ShowChange("a.txt".into()));
    window.wait(300);
    // Between the number and the text of the second line, on the old side:
    // nothing of the text is covered.
    let at = window.place("note.plus.old.2");
    let text = window.place("diff");
    assert!(at.right() < text.left() + px(120.));
    let at = at.center();
    window.cx.simulate_mouse_move(at, None, Modifiers::none());
    window.cx.simulate_click(at, Modifiers::none());
    window.settle();
    assert!(window.is_drawn("note.field"));
    window.type_in("Here");
    // Escape keeps the words for the next time.
    window.keys("escape");
    assert!(!window.is_drawn("note.field"));
    assert!(window.book().notes().is_empty());
    window.cx.simulate_mouse_move(at, None, Modifiers::none());
    window.cx.simulate_click(at, Modifiers::none());
    window.settle();
    window.click("Add note");
    let note = window.note(1);
    assert_eq!(
        (note.text.as_str(), note.quote()),
        ("Here", &["two".to_string()][..])
    );
    assert_eq!(note.removed, None, "the line is the same on both sides");
    // The line of the note has its mark there. An unchanged line is that of
    // the new side.
    assert!(window.is_drawn("note.has.new.2") && !window.is_drawn("note.has.old.2"));
}

#[test]
fn the_editor_marks_the_line_and_the_mark_goes_along() {
    let mut window = repository("note-editor");
    window.open("sub/b.txt");
    window.caret(5, 0);
    window.write_note("Shorter");
    assert!(window.is_drawn("note.mark.5") && window.is_drawn("note.card"));
    window.keys("escape");
    assert!(!window.is_drawn("note.card"));
    // The text is typed into above the line and in it.
    window.caret(1, 0);
    window.type_in("zero");
    window.keys("enter");
    assert!(window.is_drawn("note.mark.6") && !window.is_drawn("note.mark.5"));
    window.caret(6, 0);
    window.type_in("High ");
    window.keys("ctrl-s");
    window.wait(500);
    assert_eq!(window.file("sub/b.txt").lines().nth(5), Some("High five"));
    window.click("note.mark.6");
    assert!(window.is_drawn("note.1") && window.is_drawn("note.place.1"));
    assert!(window.is_drawn("note.quote"), "it shows what stood there");
    // Another program rewrites the line, takes it out, and puts it back.
    let text = window.file("sub/b.txt");
    window.overwrite(
        "sub/b.txt",
        &format!("new\n{}", text.replace("High five", "5")),
    );
    assert!(window.is_drawn("note.mark.7"));
    window.overwrite("sub/b.txt", &text.replace("High five\n", ""));
    let place = window.read(|this| this.notes.places[&1].clone());
    assert_eq!(place, crate::notes::place::Place::Gone(Some(5)));
    window.overwrite("sub/b.txt", TEXT);
    assert!(window.is_drawn("note.mark.5"));
    let place = window.read(|this| this.notes.places[&1].clone());
    assert_eq!(place, crate::notes::place::Place::Same(4..5));
    // The same card is closed by its mark.
    assert!(window.is_drawn("note.card"));
    window.click("note.mark.5");
    assert!(!window.is_drawn("note.card"));
}

#[test]
fn a_new_note_in_the_editor_has_its_field_below_the_line() {
    let mut window = repository("note-field");
    window.run(Cmd::NewFile);
    window.run(Cmd::AddNote);
    assert!(window.notice().starts_with("Save the file first"));
    window.open("sub/b.txt");
    // Three lines, the last one only up to its start.
    window.caret(2, 0);
    window.keys("shift-down shift-down");
    window.run(Cmd::AddNote);
    assert!(window.is_drawn("note.card") && window.is_drawn("note.field"));
    window.keys("ctrl-enter");
    assert!(window.is_drawn("note.field"), "it is empty");
    window.keys("escape");
    assert!(!window.is_drawn("note.card"));
    window.write_note("Both");
    assert_eq!(window.note(1).quote(), ["two", "three"]);
    assert!(window.is_drawn("note.mark.3"));
}

#[test]
fn an_agent_gets_the_notes_with_the_button_and_marks_them() {
    let mut window = repository("note-agent");
    window.open("sub/b.txt");
    window.write_note("Shorter");
    window.update(|this, _, cx| this.hand_over_notes(cx));
    assert_eq!(window.notice(), "No agent waits for notes");
    assert!(
        !window.read(|this| this.can(Cmd::HandOverNotes)),
        "not in the palette"
    );
    window.run(Cmd::ToggleStatusBar);
    assert!(!window.is_drawn("status.notes"));
    let agent = window.wait_as("Claude");
    assert!(window.read(|this| this.can(Cmd::HandOverNotes)));
    assert!(window.is_drawn("status.notes"), "the bar comes back for it");
    window.click("Claude waits for notes");
    assert!(window.is_drawn("notes.waiting"));
    window.click("Hand over 1 note");
    let Outcome::Done(listed) = agent.join().unwrap() else {
        panic!("the notes were handed over");
    };
    assert_eq!(listed.notes[0].lines, Lines::Same { first: 1, last: 1 });
    assert_eq!(window.notice(), "Handed 1 note over to Claude");
    assert!(!window.is_drawn("status.notes") && window.is_drawn("notes.state.1"));
    // It is done: one line in the card, until that is clicked.
    window.fix(1);
    window.click("note.mark.1");
    window.click("note.mark.1");
    assert!(window.is_drawn("note.head.1") && !window.is_drawn("note.answer.1"));
    window.click("note.head.1");
    assert!(window.is_drawn("note.answer.1"));
    window.click("Close the fixed ones (1)");
    assert!(matches!(window.note(1).state, State::Closed { .. }));
    assert!(window.is_drawn("notes.empty") && !window.is_drawn("note.card"));
    assert!(!window.is_drawn("note.mark.1"));
    window.click("Undo");
    assert!(window.is_drawn("notes.row.1"));
    // Every notice takes back what it closed itself: the second and the third
    // one of this window.
    window.write_note("Second");
    window.click("notes.close.1");
    window.click("notes.close.2");
    window.update(|this, _, cx| this.undo_closing(2, cx));
    assert_eq!(window.note(1).state, State::New);
    assert!(matches!(window.note(2).state, State::Closed { .. }));
    window.update(|this, _, cx| this.undo_closing(3, cx));
    // And by the list of the closed ones.
    window.click("notes.close.1");
    window.click("notes.closed");
    window.click("notes.reopen.1");
    assert_eq!(window.note(1).state, State::New);
    assert!(window.is_drawn("notes.empty"));
    // Nobody waits for ever.
    let agent = window.wait_as("Claude");
    window.run(Cmd::CloseFolder);
    window.settle();
    let refused = agent.join().unwrap();
    assert!(matches!(refused, Outcome::Refused { why } if why.contains("closed")));
}

#[test]
fn a_window_that_closes_keeps_half_a_note() {
    let mut window = repository("note-half");
    window.open("sub/b.txt");
    window.run(Cmd::AddNote);
    window.type_in("Half a");
    window.update(|this, _, cx| this.may_close(cx));
    assert_eq!(window.note(1).text, "Half a");
    // An answer to a note that was closed in the meantime has no place.
    window.click("note.answer.1");
    window.type_in("More");
    window.book().close(1, 1).unwrap();
    window.keys("ctrl-enter");
    assert_eq!(window.notice(), "Note 1 is closed");
}

#[test]
fn the_list_leads_to_the_lines() {
    let mut window = repository("note-list");
    window.open("a.txt");
    window.caret(7, 0);
    window.write_note("In the change");
    window.open("sub/b.txt");
    window.caret(9, 0);
    window.write_note("In the file");
    window.run(Cmd::CloseTab);
    window.run(Cmd::CloseTab);
    window.run(Cmd::ShowNotes);
    window.click("notes.row.1");
    window.wait(500);
    assert!(window.title().contains("a.txt (changes)"));
    assert!(window.is_drawn("note.1"));
    window.click("notes.row.2");
    window.wait(500);
    assert!(window.title().contains("b.txt"));
    assert_eq!(window.line(), 9);
    assert!(window.is_drawn("note.card"));
    // The notes of a renamed folder go with it.
    let (old, new) = (window.path("sub"), window.path("lib"));
    std::fs::rename(&old, &new).unwrap();
    window.update(|this, _, cx| this.after_renaming(&[(old, new.clone())], cx));
    assert_eq!(window.note(2).file, new.join("b.txt"));
    std::fs::remove_file(new.join("b.txt")).unwrap();
    window.update(|this, _, cx| this.refresh_note_places(cx));
    window.wait(300);
    assert!(window.is_drawn("notes.place.2"));
    window.click("notes.row.2");
    assert_eq!(window.notice(), "b.txt is gone");
    window.run(Cmd::ShowNotes);
    assert!(!window.read(|this| this.sidebar && this.section == Section::Notes));
}

#[test]
fn lines_chosen_upwards_are_all_meant() {
    use gpui_kit::component::diff::{DiffLineRange, DiffSide};
    let mut window = repository("note-upwards");
    window.act(Act::ShowChange("a.txt".into()));
    window.wait(300);
    let range = DiffLineRange::new("a.txt", DiffSide::Modified, 6, 4);
    let chosen = crate::ui::notes::chosen_lines(&range);
    assert_eq!(chosen, (DiffSide::Modified, 3..6));
    let across = DiffLineRange::new("a.txt", DiffSide::Original, 2, 7);
    let across = across.with_end_side(DiffSide::Modified);
    assert_eq!(
        crate::ui::notes::chosen_lines(&across),
        (DiffSide::Modified, 6..7)
    );
    window.update(|this, _, cx| {
        let Content::Diff(diff) = &this.active_tab().unwrap().content else {
            panic!("no diff is open");
        };
        diff.state
            .update(cx, |state, cx| state.set_selected_lines(Some(range), cx));
    });
    window.write_note("All three");
    assert_eq!(window.note(1).quote(), ["FOUR", "five", "six"]);
}

#[test]
fn a_comparison_without_notes_says_so() {
    let mut window = repository("note-none");
    window.open("a.txt");
    window.type_in("x");
    window.update(|this, window, cx| {
        let id = this.active_tab().unwrap().id;
        this.compare_with_disk(id, window, cx);
    });
    window.wait(300);
    window.run(Cmd::AddNote);
    assert!(window.notice().starts_with("This comparison has no notes"));
    window.act(Act::FileHistory("a.txt".into()));
    window.wait(500);
    window.run(Cmd::AddNote);
    assert_eq!(window.notice(), "Choose the lines first");
}

#[test]
fn a_comparison_tells_of_notes_without_a_line() {
    let mut window = repository("note-lost");
    window.act(Act::ShowChange("a.txt".into()));
    window.wait(300);
    window.write_note("Why?");
    window.overwrite("a.txt", "all\nof it\nis new\n");
    window.update(|this, window, cx| this.refresh_diffs(window, cx));
    window.wait(300);
    assert!(!window.is_drawn("note.1"));
    window.click("1 note without its line");
    assert!(window.is_drawn("notes.row.1") && window.is_drawn("notes.place.1"));
}

#[test]
fn versions_and_two_files_have_notes_too() {
    let mut window = repository("note-others");
    window.git(&["commit", "--quiet", "--all", "--message", "Two"]);
    window.update(|this, _, cx| this.find_repositories(cx));
    window.wait(500);
    window.act(Act::FileHistory("a.txt".into()));
    window.wait(500);
    window.run(Cmd::AddNote);
    assert!(!window.is_drawn("note.field"), "no line is chosen");
    let select = |window: &mut Window, line: usize| {
        window.update(|this, _, cx| {
            let Content::Versions(tab) = &this.active_tab().unwrap().content else {
                panic!("no history is open");
            };
            let side = gpui_kit::component::diff::DiffSide::Modified;
            let range = gpui_kit::component::diff::DiffLineRange::new("a.txt", side, line, line);
            tab.state
                .update(cx, |state, cx| state.set_selected_lines(Some(range), cx));
        });
    };
    select(&mut window, 4);
    window.write_note("In a commit");
    assert!(window.is_drawn("note.1"));
    let last = window.git(&["rev-parse", "HEAD"]);
    assert_eq!(window.note(1).version, Some(last));
    // Two files beside each other are editors, each with its own marks.
    let (left, right) = (window.path("a.txt"), window.path("sub/b.txt"));
    window.act(Act::Compare(vec![left, right]));
    window.wait(500);
    assert!(window.is_drawn("note.mark.4"), "the line is the same");
    window.click("note.mark.4");
    assert!(window.is_drawn("note.card") && window.is_drawn("note.1"));
}

#[test]
fn a_note_below_the_last_line_break_is_on_the_last_line() {
    let mut window = repository("note-end");
    window.open("sub/b.txt");
    window.caret(10, 0);
    window.write_note("Ten");
    assert_eq!(window.note(1).quote(), ["nine"]);
    assert!(window.is_drawn("note.mark.9"));
    let place = window.read(|this| this.notes.places[&1].clone());
    assert_eq!(place, crate::notes::place::Place::Same(8..9));
}

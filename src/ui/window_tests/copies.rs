//! Earlier versions of files nobody has committed yet (spec 8.10).

use super::*;
use crate::files::picture::sample;
use crate::ui::versions::Against;

impl Window {
    /// Another program writes the file, and git is asked again.
    fn rewritten(&mut self, name: &str, text: &str) {
        std::fs::write(self.path(name), text).unwrap();
        self.update(|this, _, cx| this.look(cx));
        self.wait(300);
    }

    /// The texts of the copies in the list.
    fn copies(&mut self) -> Vec<String> {
        let numbers: Vec<u64> = versions(self, |tab| {
            tab.copies.iter().map(|copy| copy.number).collect()
        });
        numbers
            .into_iter()
            .map(|number| {
                self.update(|_, _, cx| {
                    let bytes = crate::ui::config::shelf(cx).open().read(number).unwrap();
                    String::from_utf8(bytes).unwrap()
                })
            })
            .collect()
    }

    /// What is said in place of a comparison.
    fn nothing(&mut self) -> Option<String> {
        self.wait(200);
        versions(self, |tab| tab.nothing.clone())
    }
}

/// A repository with one commit of `a.txt`, and an ignored file.
fn repository(name: &str) -> Window {
    let files = [
        ("a.txt", "one\n"),
        (".gitignore", "*.env\n"),
        ("b.env", "x\n"),
    ];
    let mut window = Window::plain(name, &files);
    make_repository(&window.folder);
    window.git(&["add", "."]);
    window.git(&["commit", "--quiet", "--message", "One"]);
    window.update(|this, _, cx| this.find_repositories(cx));
    window.wait(500);
    window
}

#[test]
fn what_nobody_committed_is_in_the_history_of_the_file() {
    let mut window = repository("keep");
    window.rewritten("a.txt", "two\n");
    window.rewritten("a.txt", "three\n");
    window.rewritten("b.env", "secret\n");
    window.rewritten("a.txt", "four\n");
    window.act(Act::FileHistory("a.txt".into()));
    window.wait(300);
    assert_eq!(
        window.copies(),
        ["three\n", "two\n"],
        "the last one is the file"
    );
    assert_eq!(versions(&mut window, |tab| tab.versions.len()), 1);
    assert!(window.is_drawn("version.2") && !window.is_drawn("version.3"));
    assert_eq!(window.nothing(), None, "a copy against the one below it");
    // The list follows the file while it is open, and the choice stays.
    window.click("version.1");
    window.rewritten("a.txt", "five\n");
    assert_eq!(window.copies(), ["four\n", "three\n", "two\n"]);
    assert_eq!(versions(&mut window, |tab| tab.chosen), 2);
    window.click("Compare with now");
    window.wait(200);
    assert_eq!(
        versions(&mut window, |tab| tab.against.clone()),
        Against::Now
    );
    // Back to what it was, and to what it was before that.
    let (number, path) = (
        versions(&mut window, |tab| tab.copies[2].number),
        window.path("a.txt"),
    );
    window.act(Act::OpenEarlier(number, path.clone()));
    window.wait(200);
    assert_eq!(window.text(), "two\n");
    assert_eq!(window.titles().last().unwrap(), "a.txt (kept copy)");
    window.act(Act::RestoreEarlier(number, path));
    assert!(window.is_drawn("dialog"), "it writes over the file");
    window.keys("enter");
    window.wait(300);
    assert_eq!(window.file("a.txt"), "two\n");
    window.click("Undo");
    assert_eq!(window.file("a.txt"), "five\n");
    // What git leaves out is not copied.
    window.act(Act::FileHistory("b.env".into()));
    window.wait(300);
    assert!(window.copies().is_empty());
}

#[test]
fn a_copy_and_a_commit_are_compared() {
    let mut window = repository("keep-beside");
    window.rewritten("a.txt", "two\n");
    window.rewritten("a.txt", "one\n");
    window.rewritten("a.txt", "three\n");
    window.act(Act::FileHistory("a.txt".into()));
    window.wait(300);
    assert_eq!(
        window.copies(),
        ["two\n"],
        "a file as it was committed is no copy"
    );
    let commit = versions(&mut window, |tab| tab.versions[0].commit.hash.clone());
    let ctrl = window.ctrl();
    window.click_with("version.1", ctrl);
    window.wait(200);
    let against = versions(&mut window, |tab| tab.against.clone());
    assert_eq!(against, Against::Version(commit));
    assert_eq!(window.nothing(), None);
    // The other way round.
    window.click("version.1");
    let ctrl = window.ctrl();
    window.click_with("version.0", ctrl);
    window.wait(200);
    let against = versions(&mut window, |tab| tab.against.clone());
    assert!(matches!(against, Against::Version(id) if id.starts_with("copy ")));
    assert!(window.is_drawn("versions.graph"), "a commit is chosen");
}

#[test]
fn files_in_no_repository_have_a_history_as_well() {
    let mut window = Window::plain("keep-outside", &[("a.txt", "one\n")]);
    window.open("a.txt");
    window.run(Cmd::FileHistory);
    window.wait(200);
    assert!(window.copies().is_empty() && !window.is_drawn("version.0"));
    window.run(Cmd::CloseTab);
    window.type_in("two ");
    window.keys("ctrl-s");
    std::fs::write(window.path("a.txt"), "by another\n").unwrap();
    window.update(|this, _, cx| this.reread_files(cx));
    window.wait(200);
    window.run(Cmd::FileHistory);
    window.wait(200);
    assert_eq!(window.copies(), ["two one\n", "one\n"]);
    assert!(!window.is_drawn("versions.graph"), "there is no commit");
    // The copies go with the file.
    let (old, new) = (window.path("a.txt"), window.path("b.txt"));
    window.update(|this, _, cx| this.move_earlier(&[(old, new.clone())], cx));
    std::fs::write(&new, "by another\n").unwrap();
    window.act(Act::HistoryOf(new));
    window.wait(200);
    assert_eq!(window.copies().len(), 2);
    // It can be switched off, and all of it cleared.
    window.update(|_, _, cx| {
        crate::ui::config::update(cx, |settings| settings.keep_versions = false);
        crate::ui::clear_kept(cx);
    });
    window.open("b.txt");
    window.type_in("three ");
    window.keys("ctrl-s");
    window.run(Cmd::NewFile);
    window.act(Act::HistoryOf(window.path("b.txt")));
    window.wait(200);
    let kept = window.update(|_, _, cx| crate::ui::config::shelf(cx).open().size());
    assert_eq!(kept, 0);
}

#[test]
fn what_gitignore_names_is_not_copied_without_a_repository() {
    let files = [(".gitignore", "*.env\n"), ("sub/b.env", "x\n")];
    let mut window = Window::plain("keep-ignored", &files);
    window.open("sub/b.env");
    window.type_in("secret ");
    window.keys("ctrl-s");
    window.wait(200);
    assert_eq!(window.file("sub/b.env"), "secret x\n");
    let kept = window.update(|_, _, cx| crate::ui::config::shelf(cx).open().size());
    assert_eq!(kept, 0);
}

#[test]
fn nothing_is_copied_from_a_repository_nobody_opened() {
    let mut window = Window::plain("keep-unopened", &[("a.txt", "one\n")]);
    let elsewhere = Folder::new("keep-unopened-other");
    let secret = elsewhere.write("inner/b.env", "x\n");
    std::fs::create_dir(elsewhere.0.join(".git")).unwrap();
    window.act(Act::Open(secret.clone()));
    window.type_in("two ");
    window.keys("ctrl-s");
    assert_eq!(std::fs::read_to_string(&secret).unwrap(), "two x\n");
    window.act(Act::HistoryOf(secret));
    window.wait(200);
    assert!(window.copies().is_empty());
}

#[test]
fn an_old_picture_opens_and_goes_back() {
    let mut window = repository("keep-picture");
    let draw = |window: &mut Window, side: u32| {
        let bytes = sample(side, side, [9, 9, 9, 255]);
        std::fs::write(window.path("logo.png"), bytes).unwrap();
        window.update(|this, _, cx| this.look(cx));
        window.wait(300);
    };
    draw(&mut window, 10);
    draw(&mut window, 20);
    window.act(Act::FileHistory("logo.png".into()));
    window.wait(300);
    let number = versions(&mut window, |tab| tab.copies[0].number);
    window.act(Act::OpenEarlier(number, window.path("logo.png")));
    window.wait(200);
    assert!(window.is_drawn("picture"));
    assert_eq!(window.titles().last().unwrap(), "logo.png (kept copy)");
    window.act(Act::RestoreEarlier(number, window.path("logo.png")));
    window.keys("enter");
    window.wait(200);
    let now = std::fs::read(window.path("logo.png")).unwrap();
    assert_eq!(now, sample(10, 10, [9, 9, 9, 255]));
    // A file that is neither is told.
    for byte in [1, 2] {
        std::fs::write(window.path("a.bin"), [0, byte]).unwrap();
        window.update(|this, _, cx| this.look(cx));
        window.wait(300);
    }
    window.act(Act::FileHistory("a.bin".into()));
    window.wait(300);
    let number = versions(&mut window, |tab| tab.copies[0].number);
    window.act(Act::OpenEarlier(number, window.path("a.bin")));
    window.wait(200);
    assert_eq!(window.notice(), "Not a text file");
    window.act(Act::OpenEarlier(999, window.path("a.bin")));
    window.wait(200);
    assert_eq!(window.notice(), "This version is not there any more");
}

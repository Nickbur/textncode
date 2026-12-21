//! What is open in the tree and what hides in it: folders, and tests under the
//! file they are about, also among the changes and the files of a commit.

use super::*;

const FILES: [(&str, &str); 4] = [
    ("src/app.ts", "export const app = 1;\n"),
    ("src/app.test.ts", "test('app');\n"),
    ("src/app.sync.test.ts", "test('sync');\n"),
    ("src/lonely.test.ts", "test('lonely');\n"),
];

/// A committed project whose files are all changed again.
fn changed(name: &str) -> Window {
    let mut window = Window::plain(name, &FILES);
    make_repository(&window.folder);
    window.git(&["add", "."]);
    window.git(&["commit", "--quiet", "--message", "Start"]);
    for (file, text) in FILES {
        std::fs::write(window.path(file), format!("{text}// more\n")).unwrap();
    }
    window.update(|this, _, cx| this.find_repositories(cx));
    window.wait(500);
    window
}

#[test]
fn a_closed_file_of_the_tree_tells_of_changes_under_it() {
    let mut window = changed("nesting-tree");
    window.click("tree.src");
    assert!(window.is_drawn("tree.app.ts") && window.is_drawn("tree.lonely.test.ts"));
    assert!(!window.is_drawn("tree.app.test.ts"));
    assert!(window.is_drawn("hidden.app.ts"));
    window.click("arrow.app.ts");
    assert!(window.is_drawn("tree.app.test.ts") && window.is_drawn("tree.app.sync.test.ts"));
    assert!(!window.is_drawn("hidden.app.ts"), "it shows now");
    assert!(window.titles().iter().all(|title| title != "app.ts"));
    window.click("tree.app.test.ts");
    assert!(window.titles().contains(&"app.test.ts".to_string()));
    window.set(|settings| settings.nest_tests = false);
    assert!(!window.is_drawn("arrow.app.ts") && window.is_drawn("tree.app.test.ts"));
}

#[test]
fn a_folder_opened_once_more_keeps_its_tree() {
    let mut window = Window::plain("nesting-again", &FILES);
    window.click("tree.src");
    window.run(Cmd::ShowSearch);
    let folder = window.folder.clone();
    window.update(|this, window, cx| this.open_paths(vec![folder], window, cx));
    assert!(window.is_drawn("tree.app.ts"), "src is still open");
}

#[test]
fn changed_tests_wait_under_their_file() {
    let mut window = changed("nesting-changes");
    window.run(Cmd::ShowChanges);
    let is_out = |window: &mut Window| {
        window.is_drawn("Changes.src/app.test.ts")
            || window.is_drawn("Changes.src/app.sync.test.ts")
    };
    assert!(window.is_drawn("Changes.src/app.ts") && window.is_drawn("Changes.src/lonely.test.ts"));
    assert!(!is_out(&mut window));
    for _ in 0..2 {
        window.click("arrow.Changes.src/app.ts");
        assert!(is_out(&mut window));
        assert!(window.titles().iter().all(|title| !title.contains("app")));
        window.click("arrow.Changes.src/app.ts");
        assert!(!is_out(&mut window));
        // Once more as a list without folders.
        window.click("git.layout");
    }
    // Only what was asked for is staged, and the tests come out by themselves.
    window.act(Act::Stage(vec!["src/app.ts".into()]));
    window.wait(500);
    assert_eq!(window.names(|status| &status.staged), ["src/app.ts"]);
    assert!(is_out(&mut window));
    assert!(!window.is_drawn("arrow.Staged changes.src/app.ts"));
}

#[test]
fn files_in_conflict_never_hide() {
    let mut window = changed("nesting-conflicts");
    window.git(&["commit", "--quiet", "--all", "--message", "More"]);
    window.git(&["switch", "--quiet", "--create", "other", "HEAD~1"]);
    for (file, text) in FILES {
        std::fs::write(window.path(file), format!("{text}// other\n")).unwrap();
    }
    window.git(&["commit", "--quiet", "--all", "--message", "Other"]);
    let merge = std::process::Command::new("git")
        .current_dir(&window.folder)
        .args(["merge", "main"])
        .output()
        .unwrap();
    assert!(!merge.status.success(), "both changed the same lines");
    window.update(|this, _, cx| this.look_all(cx));
    window.wait(500);
    window.run(Cmd::ShowChanges);
    assert!(window.is_drawn("Merge changes.src/app.ts"));
    assert!(window.is_drawn("Merge changes.src/app.test.ts"));
    assert!(!window.is_drawn("arrow.Merge changes.src/app.ts"));
}

#[test]
fn committed_tests_wait_under_their_file() {
    let mut window = changed("nesting-commit");
    window.run(Cmd::History);
    window.click("commit.Start");
    assert!(window.is_drawn("touched.src/app.ts"));
    assert!(!window.is_drawn("touched.src/app.test.ts"));
    window.click("arrow.touched.src/app.ts");
    assert!(window.is_drawn("touched.src/app.test.ts"));
    assert_eq!(window.titles().len(), 1, "no comparison was opened");
    window.click("arrow.touched.src/app.ts");
    assert!(!window.is_drawn("touched.src/app.test.ts"));
}

impl Window {
    /// The names in the tree, each with its depth.
    fn tree(&mut self) -> Vec<String> {
        self.read(|this| {
            let rows = this.project.as_ref().unwrap().tree.rows();
            rows.iter()
                .map(|row| format!("{}{}", "  ".repeat(row.depth), row.name))
                .collect()
        })
    }
}

const DEEP: [(&str, &str); 5] = [
    ("kit/src/views/app.ts", ""),
    ("kit/src/views/app.test.ts", ""),
    ("kit/readme.txt", ""),
    ("lone/a.txt", ""),
    ("shut/inner/b.txt", ""),
];

#[test]
fn the_tree_is_open_after_a_restart_just_as_it_was() {
    let mut window = Window::plain("tree-again", &DEEP);
    for part in [
        "tree.kit",
        "tree.src",
        "tree.views",
        "arrow.app.ts",
        "tree.lone",
        "tree.shut",
        "tree.inner",
        // Closed again, with an open folder inside.
        "tree.shut",
    ] {
        window.click(part);
    }
    let before = window.tree();
    assert_eq!(
        before,
        [
            "kit",
            "  src",
            "    views",
            "      app.ts",
            "        app.test.ts",
            "  readme.txt",
            "lone",
            "  a.txt",
            "shut"
        ]
    );
    let mut window = window.again();
    assert_eq!(window.tree(), before);
    window.click("tree.shut");
    assert!(
        window.is_drawn("tree.b.txt"),
        "the one inside is still open"
    );
}

#[test]
fn a_folder_that_is_shown_in_the_tree_is_open() {
    let mut window = Window::plain("tree-shown", &DEEP);
    window.act(Act::ShowInTree(window.path("kit/src/views")));
    assert!(window.is_drawn("tree.app.ts"));
    assert!(
        !window.is_drawn("tree.app.test.ts"),
        "only what was asked for"
    );
    window.act(Act::ShowInTree(window.path("lone")));
    window.act(Act::ShowInTree(window.path("lone")));
    assert!(
        window.is_drawn("tree.a.txt"),
        "it doesn't close the second time"
    );
    let folder = window.folder.clone();
    let before = window.tree();
    window.act(Act::ShowInTree(folder));
    assert_eq!(window.tree(), before);
    window.act(Act::ShowInTree(window.path("kit/src/views/app.test.ts")));
    assert!(window.is_drawn("tree.app.test.ts"));
}

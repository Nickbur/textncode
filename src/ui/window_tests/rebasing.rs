//! An interactive rebase in a window, with the real git asking for its list.

use super::*;
use crate::git::Operation;

impl Window {
    /// A repository with a commit for each of `subjects`, every one with a
    /// file of its own.
    fn with_commits(name: &str, subjects: &[&str]) -> Window {
        let mut window = Window::plain(name, &[("README.md", "# Harbor\n")]);
        window.git(&["init", "--quiet", "--initial-branch=main"]);
        window.git(&["config", "user.name", "Iryna Kovalenko"]);
        window.git(&["config", "user.email", "iryna@example.com"]);
        for subject in subjects {
            std::fs::write(window.folder.join(format!("{subject}.txt")), subject).unwrap();
            window.git(&["add", "--all"]);
            window.git(&["commit", "--quiet", "--message", subject]);
        }
        window.update(|this, _, cx| this.find_repositories(cx));
        window
    }

    /// git runs beside the window here, so real time has to pass.
    pub(super) fn until(&mut self, what: &str, done: impl Fn(&Workbench) -> bool) {
        for _ in 0..400 {
            self.wait(60);
            if self.read(&done) {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("it never happened: {what}; {:?}", self.notice());
    }

    fn until_asked(&mut self, name: &'static str) {
        self.until(name, |this| {
            this.active_tab()
                .is_some_and(|tab| tab.title().starts_with(name))
                && this.text().is_some_and(|text| text.waiting.is_some())
        });
    }

    pub(super) fn until_idle(&mut self) {
        self.until("git is done", |this| this.working.is_none());
        self.settle();
    }

    fn subjects(&self) -> Vec<String> {
        let log = self.git(&["log", "--format=%s"]);
        log.lines().map(str::to_string).collect()
    }
}

#[test]
fn commits_are_rearranged_by_their_list() {
    let mut window = Window::with_commits("rebase-list", &["one", "two", "three", "four"]);
    window.run(Cmd::RebaseList);
    window.type_in("two");
    window.keys("enter");
    window.until_asked("Rebase");
    assert!(window.is_drawn("git.waiting"));
    let first = window.text().lines().next().unwrap().to_string();
    assert!(
        first.starts_with("pick ") && first.ends_with(" two"),
        "{first}"
    );
    // "two" has nothing above it in the list.
    window.click("fixup");
    window.click("Start the rebase");
    assert!(window.notice().contains("none above it"));
    window.click("reword");
    window.caret(2, 1);
    window.click("drop");
    window.caret(3, 1);
    window.keys("alt-up");
    let commands: Vec<String> = window
        .text()
        .lines()
        .take(3)
        .map(|line| line.split(' ').next().unwrap().to_string())
        .collect();
    assert_eq!(commands, ["reword", "pick", "drop"]);
    window.click("Start the rebase");
    window.until_asked("Message");
    window.keys("ctrl-home shift-end");
    window.type_in("two, told better");
    window.keys("ctrl-s");
    window.until_idle();
    assert_eq!(window.notice(), "Rebased");
    assert_eq!(window.subjects(), ["four", "two, told better", "one"]);
    assert!(window.titles().is_empty());
    assert!(
        window.read(|this| this.closed.is_empty()),
        "nothing to open again"
    );
}

#[test]
fn a_list_that_is_closed_changes_nothing() {
    let mut window = Window::with_commits("rebase-closed", &["one", "two"]);
    let first = window.git(&["rev-parse", "HEAD~1"]);
    window.act(Act::RebaseFrom(first.clone()));
    window.until_asked("Rebase");
    // Everything else waits for the list.
    window.run(Cmd::StageAll);
    assert!(window.notice().contains("waits for this tab"));
    window.act(Act::ShowInTree(window.path("README.md")));
    window.run(Cmd::NewFile);
    window.keys("ctrl-3");
    window.click("Show the tab");
    window.click("Cancel");
    window.until_idle();
    assert_eq!(window.notice(), "The rebase was not started");
    window.act(Act::RebaseFrom(first));
    window.until_asked("Rebase");
    window.keys("ctrl-w");
    window.until_idle();
    assert_eq!(window.subjects(), ["two", "one"]);
    let elsewhere = window.git(&["commit-tree", "HEAD^{tree}", "-m", "Nobody's"]);
    window.act(Act::RebaseFrom(elsewhere));
    window.until_idle();
    assert!(window.notice().contains("not on this branch"));
}

#[test]
fn a_rebase_stops_where_the_list_says_and_goes_on() {
    let mut window = Window::with_commits("rebase-edit", &["one", "two", "three", "four"]);
    window.act(Act::RebaseAsking("HEAD~3".into()));
    window.until_asked("Rebase");
    window.click("edit");
    window.click("Start the rebase");
    window.until_idle();
    assert!(window.notice().starts_with("Stopped at commit 1 of 3"));
    assert!(window.is_drawn("git.operation") && window.is_drawn("status.operation"));
    let step = window
        .read(|this| this.status().unwrap().step.clone())
        .unwrap();
    assert!(step.is_to_edit() && step.has_list);

    window.click("List");
    window.until_asked("Rebase");
    window.click("drop");
    window.click("Use this list");
    window.until_idle();
    assert_eq!(window.notice(), "The list is changed");
    window.click("List");
    window.until_asked("Rebase");
    window.click("Cancel");
    window.until_idle();
    assert_eq!(window.notice(), "The list stays as it was");

    window.click("Continue");
    window.until_idle();
    assert_eq!(window.subjects(), ["four", "two", "one"]);
    assert_eq!(window.read(|this| this.status().unwrap().operation), None);
}

#[test]
fn a_message_that_is_not_wanted_stays_as_it_was() {
    let mut window = Window::with_commits("rebase-message", &["one", "two", "three"]);
    window.act(Act::RebaseAsking("HEAD~2".into()));
    window.until_asked("Rebase");
    window.caret(2, 1);
    window.click("squash");
    window.click("Start the rebase");
    window.until_asked("Message");
    window.keys("ctrl-a");
    window.type_in("# only a comment");
    window.click("Use this message");
    assert_eq!(window.notice(), "The message is empty");
    window.click("Keep the old one");
    window.until_idle();
    assert_eq!(window.subjects(), ["two", "one"]);
    let body = window.git(&["log", "-1", "--format=%B"]);
    assert!(body.contains("three"), "{body}");
}

#[test]
fn a_conflict_in_a_rebase_is_skipped_or_solved() {
    let mut window = Window::with_commits("rebase-conflict", &["one", "two", "three"]);
    for text in ["first", "second"] {
        std::fs::write(window.folder.join("berths.txt"), text).unwrap();
        window.git(&["add", "--all"]);
        window.git(&["commit", "--quiet", "--message", text]);
    }
    window.act(Act::RebaseAsking("HEAD~2".into()));
    window.until_asked("Rebase");
    window.keys("alt-down");
    window.click("Start the rebase");
    window.until_idle();
    assert_eq!(window.notice(), "Some files are in conflict");
    let operation = window.read(|this| this.status().unwrap().operation);
    assert_eq!(operation, Some(Operation::Rebase));
    window.click("Skip");
    window.until_idle();
    if window.read(|this| this.status().unwrap().operation.is_some()) {
        window.act(Act::ResolveTheirs(vec!["berths.txt".into()]));
        window.click("Continue");
        window.until_idle();
    }
    assert_eq!(window.read(|this| this.status().unwrap().operation), None);
    assert!(!window.subjects().contains(&"second".to_string()));
}

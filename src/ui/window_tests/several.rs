//! Several repositories in one folder, taking commits back, and the history of
//! files and lines.

use super::*;
use crate::ui::versions::{Against, Subject};

impl Window {
    /// git in one of the repositories of the folder.
    fn git_in(&self, repository: &str, args: &[&str]) -> String {
        git(&self.folder.join(repository), args)
    }

    /// Click the name of a row: its buttons take the rest.
    pub(super) fn choose(&mut self, selector: &'static str) {
        let row = self.place(selector);
        let at = point(row.left() + px(40.), row.center().y);
        self.cx.simulate_click(at, Modifiers::none());
        self.settle();
    }

    pub(super) fn current(&mut self) -> String {
        self.read(|this| this.here().expect("a repository").name.clone())
    }

    fn branch(&mut self) -> String {
        self.read(|this| this.status().expect("a repository").head())
    }

    /// The names of the repositories whose changes are shown.
    fn chosen(&mut self) -> Vec<String> {
        self.read(|this| {
            let project = this.project.as_ref().unwrap();
            let names = project
                .chosen
                .iter()
                .map(|root| crate::files::name_of(root));
            names.collect()
        })
    }
}

#[test]
fn every_repository_has_a_message_and_a_branch_of_its_own() {
    let mut window = Window::scenario("several");
    let names: Vec<String> =
        window.read(|this| this.repositories().iter().map(|r| r.name.clone()).collect());
    assert_eq!(names, ["harbor", "mail", "pilots", "tides", "website"]);
    assert_eq!(window.chosen().len(), 5);
    assert_eq!(window.current(), "harbor", "the open file lies there");
    window.click("status.repository");
    window.type_in("tides");
    window.keys("enter");
    assert_eq!(
        (window.current(), window.branch()),
        ("tides".into(), "main".into())
    );
    let harbor = window.git_in("harbor", &["rev-parse", "HEAD"]);
    window.choose("repository.tides");
    assert_eq!(window.chosen(), ["tides"]);
    window.click("git.message.tides");
    window.type_in("Add the tides of 2027");
    window.keys("ctrl-enter");
    assert_eq!(
        window.git_in("tides", &["show", "--format=%s", "--name-only"]),
        "Add the tides of 2027\n\n2027.csv"
    );
    assert_eq!(window.git_in("harbor", &["rev-parse", "HEAD"]), harbor);
    // A file of another repository brings that one back.
    window.open("mail/README.md");
    assert_eq!(
        (window.current(), window.branch()),
        ("mail".into(), "develop".into())
    );
    window.run(Cmd::NewBranch);
    window.type_in("letters");
    window.keys("enter");
    assert_eq!(
        window.git_in("mail", &["branch", "--show-current"]),
        "letters"
    );
    assert_eq!(
        window.git_in("tides", &["branch", "--show-current"]),
        "main"
    );
}

#[test]
fn the_button_offers_what_comes_next() {
    let mut window = Window::scenario("several");
    window.open("mail/README.md");
    let far = |window: &mut Window| {
        window.read(|this| {
            let status = this.status().unwrap();
            (status.behind, status.ahead)
        })
    };
    assert_eq!(far(&mut window), (2, 0));
    assert!(window.is_drawn("way.down") && window.is_drawn("way.up"));
    window.choose("repository.mail");
    window.click("git.button.mail");
    assert!(!window.is_drawn("way.down"), "nobody else is behind");
    assert_eq!(
        (far(&mut window), window.notice()),
        ((0, 0), "Synced".into())
    );
    // Nobody knows this branch yet.
    window.open("pilots/README.md");
    assert!(window.read(|this| this.status().unwrap().upstream.is_none()));
    window.choose("repository.pilots");
    window.click("git.button.pilots");
    assert!(window.read(|this| this.status().unwrap().upstream.is_some()));
    window.click("status.graph");
    let root = history(&mut window, |history| history.root.clone());
    assert_eq!(root, window.path("pilots"));
    // One graph is turned to whatever repository is asked for.
    window.open("mail/README.md");
    window.click("status.graph");
    let graphs = window.titles();
    assert_eq!(
        graphs.iter().filter(|title| *title == "Git Graph").count(),
        1
    );
    let root = history(&mut window, |history| history.root.clone());
    assert_eq!(root, window.path("mail"));
}

#[test]
fn the_last_commit_is_taken_back_with_its_message() {
    let mut window = Window::scenario("clean");
    let before = window.git(&["rev-parse", "HEAD~1"]);
    let message = window.git(&["log", "-1", "--format=%s"]);
    window.run(Cmd::ShowChanges);
    window.run(Cmd::UndoCommit);
    assert!(!window.is_drawn("dialog"), "nobody else has it");
    assert_eq!(window.git(&["rev-parse", "HEAD"]), before);
    assert_eq!(window.message(), message);
    assert!(!window.names(|status| &status.staged).is_empty());
    // The one before is on the server.
    window.run(Cmd::UndoCommit);
    assert!(window.is_drawn("dialog"));
    window.keys("escape");
    assert_eq!(window.git(&["rev-parse", "HEAD"]), before);
    let mut first = Window::plain("undo-first", &[("a.txt", "a")]);
    first.git(&["init", "--quiet", "--initial-branch=main"]);
    first.git(&["config", "user.name", "Tom Hale"]);
    first.git(&["config", "user.email", "tom@example.com"]);
    first.git(&["add", "--all"]);
    first.git(&["commit", "--quiet", "-m", "First"]);
    first.update(|this, _, cx| this.find_repositories(cx));
    first.run(Cmd::UndoCommit);
    assert_eq!(first.names(|status| &status.staged), ["a.txt"]);
    first.run(Cmd::UndoCommit);
    assert!(first.notice().contains("no commit"));
}

#[test]
fn a_blocked_switch_offers_to_take_the_changes_along() {
    let mut window = Window::scenario("switch-blocked");
    assert!(window.is_drawn("dialog"));
    window.click("Leave them in the stash");
    assert_eq!(window.branch(), "rework/store");
    assert!(window.read(|this| this.status().unwrap().is_clean()));
    let stashes = window.git(&["stash", "list"]);
    assert!(
        stashes.contains("Before switching to rework/store"),
        "{stashes}"
    );
}

#[test]
fn a_file_tells_its_versions_and_goes_back_to_one() {
    let mut window = Window::scenario("clean");
    window.open(STORE);
    window.run(Cmd::FileHistory);
    let count = versions(&mut window, |tab| tab.versions.len());
    assert!(count >= 2, "{count}");
    assert!(window.titles().contains(&"store.rs (history)".to_string()));
    window.keys("down");
    assert_eq!(versions(&mut window, |tab| tab.chosen), 1);
    window.keys("up");
    window.click("version.1");
    assert_eq!(versions(&mut window, |tab| tab.chosen), 1);
    assert!(versions(&mut window, |tab| tab.files.len()) >= 1);
    window.click("Compare with now");
    assert!(versions(&mut window, |tab| tab.against == Against::Now
        && tab.nothing.is_none()));
    window.click("Compare with the one before");
    window.click("versions.inline");
    window.click("versions.inline");
    let hash = versions(&mut window, |tab| tab.versions[1].commit.hash.clone());
    let then = window.git(&["show", &format!("{hash}:{STORE}")]);
    window.act(Act::OpenVersion(hash.clone(), STORE.into()));
    assert_eq!(window.text().trim_end(), then);
    assert!(window.tab(|tab, _| tab.read_only));
    window.act(Act::RestoreVersion(hash, STORE.into()));
    assert!(window.is_drawn("dialog"), "it writes over the file");
    window.keys("enter");
    assert_eq!(window.text_of(STORE).trim_end(), then);
    window.run(Cmd::FileHistory);
    window.click("versions.graph");
    let shown = history(&mut window, |history| history.details.is_some());
    assert!(shown);
}

#[test]
fn lines_and_folders_have_versions_too() {
    let mut window = Window::scenario("clean");
    window.open(STORE);
    window.caret(13, 0);
    window.keys("alt-h");
    let told = versions(&mut window, |tab| (tab.subject.clone(), tab.versions.len()));
    assert!(matches!(&told.0, Subject::Lines(name, lines) if name == STORE && *lines == (13..=13)));
    assert!(told.1 >= 1);
    window.open(STORE);
    window.type_in("// a line of today\n");
    window.caret(13, 0);
    window.run(Cmd::LineHistory);
    assert!(
        window.notice().contains("not committed"),
        "{}",
        window.notice()
    );
    window.act(Act::FolderHistory(window.path("src/ledger")));
    let folder = versions(&mut window, |tab| (tab.subject.clone(), tab.files.len()));
    assert_eq!(folder.0, Subject::Folder("src/ledger".into()));
    assert!(folder.1 >= 1);
}

#[test]
fn the_author_stands_behind_the_line_of_the_caret() {
    let mut window = Window::scenario("clean");
    window.open("src/tide.rs");
    window.wait(400);
    let told = |window: &mut Window| {
        window.workbench.read_with(&window.cx, |this, cx| {
            let tab = this.text().unwrap();
            this.line_author(tab, cx).map(|words| words.to_string())
        })
    };
    let first = told(&mut window).expect("an author");
    assert!(first.contains(" ago, "), "{first}");
    window.settle();
    assert!(window.is_drawn("line-author"));
    window.type_in("// mine\n");
    window.caret(1, 0);
    window.wait(500);
    assert_eq!(told(&mut window).as_deref(), Some("Not committed yet"));
    window.set(|settings| settings.line_author = false);
    assert_eq!(told(&mut window), None);
}

/// A window with the card of the author open.
fn author_card() -> Window {
    let mut window = Window::scenario("clean");
    window.open("src/tide.rs");
    window.wait(400);
    window.settle();
    let words = window.place("line-author").center();
    window
        .cx
        .simulate_mouse_move(words, None, Modifiers::none());
    window.wait(700);
    assert!(window.is_drawn("author-card"));
    window
}

#[test]
fn the_card_of_the_author_opens_under_the_pointer() {
    let mut window = author_card();
    window.click("Copy hash");
    let item = window.cx.read_from_clipboard().unwrap();
    let hash = item.text().unwrap();
    assert_eq!(hash.len(), 40);
    let mut window = author_card();
    window.click("Git Graph");
    let chosen = history(&mut window, |history| history.selected.clone());
    let known = window.git(&["log", "--format=%H", "--", "src/tide.rs"]);
    assert!(chosen.is_some_and(|hash| known.contains(&hash)));
    let mut window = author_card();
    window.click("Line history");
    assert!(versions(&mut window, |tab| !tab.versions.is_empty()));
}

#[test]
fn remotes_are_added_used_and_removed() {
    let mut window = Window::scenario("clean");
    let mirror = window.place.join("mirror.git");
    git(&window.place, &["init", "--quiet", "--bare", "mirror.git"]);
    window.act(Act::AddRemote);
    window.type_in(&format!("mirror {}", mirror.display()));
    window.keys("enter");
    assert_eq!(window.notice(), "Added mirror");
    window.act(Act::PushTo("mirror".into()));
    assert_eq!(window.notice(), "Pushed to mirror");
    assert_eq!(
        git(&mirror, &["rev-parse", "main"]),
        window.git(&["rev-parse", "HEAD"])
    );
    window.act(Act::FetchFrom("mirror".into()));
    assert_eq!(window.notice(), "Fetched from mirror");
    window.act(Act::PushTags);
    assert_eq!(window.notice(), "Pushed the tags");
    window.act(Act::RemoveRemote("mirror".into()));
    window.click("Remove");
    assert_eq!(window.notice(), "Removed mirror");
    assert_eq!(window.git(&["remote"]), "origin");
    window.act(Act::PushBranch("feature/mail".into()));
    assert!(window.notice().starts_with("Pushed feature/mail"));
    window.act(Act::PullRebase);
    assert_eq!(window.notice(), "Pulled");
}

#[test]
fn a_repository_is_cloned_into_the_folder() {
    let mut window = Window::scenario("several");
    let address = window.folder.with_file_name("port-mail.git");
    let copy = window.folder.with_file_name("letters.git");
    std::fs::rename(address, &copy).unwrap();
    window.run(Cmd::Clone);
    window.type_in(&copy.display().to_string().replace('\\', "/"));
    window.keys("enter");
    assert_eq!(window.notice(), "Cloned letters");
    assert!(window.read(|this| this.repositories().iter().any(|r| r.name == "letters")));
    assert!(window.path("letters/src/send.ts").is_file());
    window.run(Cmd::GitOutput);
    assert!(window.text().contains("clone"));
}

#[test]
fn a_file_is_put_on_the_list_of_those_git_leaves_out() {
    let mut window = Window::project("");
    std::fs::write(window.path(".gitignore"), b"/target\n# \xe0\xe1").unwrap();
    window.act(Act::Ignore("notes/todo.md".into()));
    let bytes = std::fs::read(window.path(".gitignore")).unwrap();
    assert_eq!(bytes, b"/target\n# \xe0\xe1\n/notes/todo.md\n");
    assert!(
        !window
            .names(|status| &status.untracked)
            .contains(&"notes/todo.md".to_string())
    );
}

#[test]
fn only_what_is_staged_goes_into_the_stash() {
    let mut window = Window::project("");
    assert_eq!(window.names(|status| &status.staged), ["src/tide.rs"]);
    window.act(Act::StashStaged);
    window.keys("enter");
    assert!(window.names(|status| &status.staged).is_empty());
    assert!(!window.names(|status| &status.changed).is_empty());
    window.act(Act::StashStaged);
    assert!(window.notice().contains("nothing to stash"));
}

#[test]
fn a_repository_with_changes_counts_its_files_after_its_name() {
    use crate::git::status::Tally;
    let mut window = Window::scenario("several");
    let tally = |window: &mut Window, name: &str| {
        window.read(|this| {
            let repositories = this.repositories();
            let repository = repositories.iter().find(|known| known.name == name);
            repository.unwrap().status.as_ref().unwrap().tally()
        })
    };
    let one_new = Tally {
        added: 1,
        ..Tally::default()
    };
    assert_eq!(tally(&mut window, "tides"), one_new);
    let name = window.place("repository.tides");
    let mark = window.place("repository.tally.tides");
    let branch = window.place("branch.list.tides");
    assert!(mark.left() > name.left() + px(40.), "after the name");
    assert!(mark.right() <= branch.left(), "before the branch");
    // A clean repository has nothing in brackets until a file changes.
    assert!(!window.is_drawn("repository.tally.mail"));
    std::fs::write(window.path("mail/README.md"), "# Mail and parcels\n").unwrap();
    window.update(|this, _, cx| this.look_all(cx));
    assert!(window.is_drawn("repository.tally.mail"));
    let one_changed = Tally {
        changed: 1,
        ..Tally::default()
    };
    assert_eq!(tally(&mut window, "mail"), one_changed);
}

#[test]
fn the_sync_button_turns_while_git_talks_to_the_server() {
    use crate::ui::working::Busy;
    let mut window = Window::scenario("several");
    window.app.update(|cx| cx.set_reduce_motion(false));
    window.open("mail/README.md");
    let mail = window.path("mail");
    window.update(|this, _, cx| this.begin_busy(Busy::Remote, &mail, cx));
    assert!(
        !window.is_drawn("status-sync-turn"),
        "a short wait would flicker"
    );
    window.wait(400);
    assert!(window.is_drawn("status-sync-turn") && window.is_drawn("sync-turn"));
    window.update(|this, _, cx| this.end_busy(Busy::Remote, &mail, cx));
    assert!(!window.is_drawn("status-sync-turn") && !window.is_drawn("sync-turn"));
    // The refresh button of the section turns while a status is read long.
    window.update(|this, _, cx| this.begin_busy(Busy::Reading, &mail, cx));
    window.wait(400);
    assert!(window.is_drawn("git-refresh-turn"));
    window.update(|this, _, cx| this.end_busy(Busy::Reading, &mail, cx));
    assert!(!window.is_drawn("git-refresh-turn"));
    // A real sync and the look after it leave nothing turning.
    window.choose("repository.mail");
    window.click("git.button.mail");
    window.wait(400);
    assert_eq!(window.notice(), "Synced");
    for turn in ["sync-turn", "status-sync-turn", "git-refresh-turn"] {
        assert!(!window.is_drawn(turn), "{turn}");
    }
}

#[test]
fn chosen_repositories_are_remembered() {
    let mut window = Window::scenario("several");
    window.choose("repository.tides");
    window.wait(500);
    let (data, folder) = (window.data.clone(), window.folder.clone());
    let place = std::mem::take(&mut window.place);
    drop(window);
    let mut window = Window::open_on(data, place, Some(folder), true);
    assert_eq!(window.chosen(), ["tides"]);
}

#[test]
fn a_tag_that_was_never_sent_outlives_a_fetch() {
    let mut window = Window::scenario("clean");
    window.git(&["tag", "mine"]);
    window.run(Cmd::Fetch);
    assert_eq!(window.notice(), "Fetched");
    assert!(window.git(&["tag"]).contains("mine"));
    window.set(|settings| settings.prune_tags = true);
    window.run(Cmd::Fetch);
    assert!(!window.git(&["tag"]).contains("mine"));
}

/// Two repositories with a file of the same name, the second one with a branch
/// that clashes with its main one.
fn two_repositories(name: &str) -> Window {
    let mut window = Window::plain(name, &[("one/a.txt", "one\n"), ("two/a.txt", "base\n")]);
    for repository in ["one", "two"] {
        make_repository(&window.path(repository));
        window.git_in(repository, &["add", "--all"]);
        window.git_in(repository, &["commit", "--quiet", "--message", "First"]);
    }
    for (branch, text) in [("side", "side\n"), ("main", "main\n")] {
        if branch == "side" {
            window.git_in("two", &["switch", "--quiet", "--create", branch]);
        } else {
            window.git_in("two", &["switch", "--quiet", branch]);
        }
        std::fs::write(window.path("two/a.txt"), text).unwrap();
        window.git_in("two", &["commit", "--quiet", "--all", "--message", branch]);
    }
    std::fs::write(window.path("one/a.txt"), "not staged\n").unwrap();
    window.update(|this, _, cx| this.find_repositories(cx));
    window.run(Cmd::ShowChanges);
    window
}

#[test]
fn a_resolved_merge_is_staged_in_its_own_repository() {
    let mut window = two_repositories("merge-elsewhere");
    window.open("one/a.txt");
    window.choose("repository.two");
    window.act(Act::MergeBranch("side".into()));
    window.act(Act::Merge("a.txt".into()));
    window.click("Take theirs");
    window.click("Mark as resolved");
    assert_eq!(
        window.git_in("one", &["diff", "--cached", "--name-only"]),
        ""
    );
    assert_eq!(
        window.git_in("two", &["diff", "--cached", "--name-only"]),
        "a.txt"
    );
}

#[test]
fn what_is_done_in_the_graph_is_done_to_its_repository() {
    let mut window = two_repositories("graph-elsewhere");
    window.choose("repository.two");
    window.run(Cmd::History);
    window.wait(100);
    window.choose("repository.one");
    assert_eq!(window.current(), "one");
    window.click("commit.main");
    assert_eq!(window.current(), "two");
}

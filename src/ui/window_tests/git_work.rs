//! Commands of git in a window: what they ask, what they show meanwhile.

use super::*;
use crate::settings::MergeMode;

#[test]
fn a_tag_can_carry_a_message() {
    let mut window = Window::scenario("clean");
    window.act(Act::TagAt("HEAD".into()));
    window.type_in("v0.4.0");
    window.keys("tab");
    window.type_in("Berths can be booked");
    window.keys("enter");
    let kind = window.git(&["cat-file", "-t", "v0.4.0"]);
    assert_eq!(kind, "tag");
    let text = window.read(|this| {
        let tags = &this.refs().unwrap().tags;
        tags.iter()
            .find(|tag| tag.name == "v0.4.0")
            .unwrap()
            .text
            .clone()
    });
    assert_eq!(text, "Berths can be booked");
    window.act(Act::TagAt("HEAD".into()));
    window.type_in("plain");
    window.keys("enter");
    assert_eq!(window.git(&["cat-file", "-t", "plain"]), "commit");
}

#[test]
fn a_merge_gets_a_commit_of_its_own_when_it_is_wanted() {
    let mut window = Window::plain("merge-commit", &[("a.txt", "a")]);
    window.git(&["init", "--quiet", "--initial-branch=main"]);
    for (name, value) in [
        ("user.name", "Iryna Kovalenko"),
        ("user.email", "iryna@example.com"),
    ] {
        window.git(&["config", name, value]);
    }
    window.git(&["add", "--all"]);
    window.git(&["commit", "--quiet", "--message", "First"]);
    for branch in ["one", "two", "three"] {
        window.git(&["switch", "--quiet", "--create", branch, "main"]);
        window.git(&["commit", "--quiet", "--allow-empty", "--message", branch]);
    }
    window.git(&["switch", "--quiet", "main"]);
    window.update(|this, _, cx| this.find_repositories(cx));
    let parents = |window: &mut Window| {
        let line = window.git(&["log", "-1", "--format=%P"]);
        line.split_whitespace().count()
    };
    window.act(Act::MergeBranch("one".into()));
    assert_eq!(window.git(&["log", "-1", "--format=%s"]), "one");
    window.run(Cmd::MergeCommit);
    window.type_in("two");
    window.keys("enter");
    assert_eq!(
        (window.notice().as_str(), parents(&mut window)),
        ("Merged two", 2)
    );
    window.set(|settings| settings.merge = MergeMode::FastForward);
    window.act(Act::MergeBranch("three".into()));
    assert!(window.failure().is_some(), "it can't just move on");
    window.click("Close");
    window.set(|settings| settings.merge = MergeMode::Commit);
    window.act(Act::MergeBranch("three".into()));
    assert_eq!(parents(&mut window), 2);
}

#[test]
fn a_command_tells_how_far_it_is_and_can_be_stopped() {
    let mut window = Window::scenario("clean");
    let job = window.update(|this, _, cx| this.begin_working("Pushing", cx));
    assert!(window.is_drawn("status.working"));
    assert!(!window.is_drawn("Stop"), "nothing runs yet");
    job.begin(&["push"]);
    window.wait(300);
    window.click("Stop");
    assert!(job.is_stopped());
    window.wait(300);
    assert!(!window.is_drawn("Stop"));
    // A second piece of work keeps its words when the first one ends.
    let next = window.update(|this, _, cx| this.begin_working("Fetching", cx));
    window.update(|this, _, cx| this.done_working(&job, cx));
    assert!(window.is_drawn("status.working"));
    window.update(|this, _, cx| this.done_working(&next, cx));
    assert!(!window.is_drawn("status.working"));
}

#[test]
fn the_graph_is_narrowed_by_author_days_and_path() {
    let mut window = Window::scenario("history");
    window.run(Cmd::History);
    window.wait(100);
    let shown = |window: &mut Window| {
        window.read(|this| {
            this.tabs()
                .find_map(|tab| match &tab.content {
                    Content::History(history) => Some(history.commits.len()),
                    _ => None,
                })
                .expect("the graph")
        })
    };
    let all = shown(&mut window);
    window.act(Act::ChooseAuthor);
    let first = window.read(|this| this.offered(0).expect("an author"));
    assert!(first.note.contains("commit"), "{}", first.note);
    window.keys("enter");
    let of_author = shown(&mut window);
    assert!(of_author > 0 && first.note.starts_with(&of_author.to_string()));
    window.click("history.author");
    assert_eq!(shown(&mut window), all);

    window.act(Act::ChoosePath);
    window.type_in("src/mail.rs");
    window.keys("enter");
    let of_path = shown(&mut window);
    assert!(of_path > 0 && of_path < all);
    assert!(window.is_drawn("history.path"));
    window.act(Act::ChoosePath);
    window.type_in("no/such/*.file");
    window.keys("enter");
    assert_eq!(shown(&mut window), 0);
    window.click("Show everything");
    assert_eq!(shown(&mut window), all);

    window.act(Act::ChooseDays);
    window.type_in("2001-01-01");
    window.keys("tab");
    window.type_in("2000-01-01");
    window.keys("enter");
    assert!(
        window.is_drawn("dialog"),
        "the days are the wrong way round"
    );
    window.keys("ctrl-a");
    window.type_in("2001-12-31");
    window.keys("enter");
    assert_eq!(shown(&mut window), 0);
    window.act(Act::Narrow(Narrow::Nothing));
    assert_eq!(shown(&mut window), all);
}

/// A clone brings the tags of the server, whatever they are called.
#[test]
fn a_tag_called_like_an_option_is_only_a_name() {
    let mut window = Window::scenario("clean");
    let tag = "--exec=touch${IFS}planted";
    window.git(&["update-ref", &format!("refs/tags/{tag}"), "HEAD~1"]);
    window.act(Act::RebaseOnto(tag.into()));
    window.click("Rebase");
    assert!(
        !window.path("planted").exists(),
        "git ran what the name says"
    );
    window.act(Act::DeleteTag(tag.into()));
    window.click("Delete");
    assert_eq!(window.git(&["tag", "--list", "--", tag]), "");

    window.git(&["update-ref", "refs/tags/--discard-changes", "HEAD"]);
    std::fs::write(window.path(STORE), "// not committed\n").unwrap();
    window.act(Act::BranchFrom("--discard-changes".into()));
    window.type_in("aside");
    window.keys("enter");
    assert_eq!(window.git(&["branch", "--show-current"]), "aside");
    assert_eq!(window.file(STORE), "// not committed\n");
}

#[test]
fn a_switch_with_nothing_to_put_aside_leaves_the_older_stash_alone() {
    let mut window = Window::scenario("clean");
    std::fs::write(window.path(STORE), "// for later\n").unwrap();
    window.git(&["stash", "push", "--quiet", "--message", "for later"]);
    window.act(Act::SwitchStashed("feature/mail".into(), true));
    assert_eq!(window.git(&["branch", "--show-current"]), "feature/mail");
    assert!(window.git(&["stash", "list"]).contains("for later"));
    assert_eq!(window.git(&["status", "--porcelain"]), "");
    window.act(Act::SwitchStashed("main".into(), false));
    assert_eq!(window.notice(), "On main");
}

#[test]
fn a_switch_that_fails_leaves_the_staged_files_staged() {
    let mut window = Window::scenario("clean");
    std::fs::write(window.path(STORE), "// staged\n").unwrap();
    window.git(&["add", STORE]);
    window.act(Act::SwitchStashed("nowhere".into(), true));
    assert!(window.failure().is_some());
    assert_eq!(window.git(&["diff", "--cached", "--name-only"]), STORE);
    assert_eq!(window.git(&["stash", "list"]), "");
}

#[test]
fn a_blocked_check_out_of_a_commit_leads_to_that_commit() {
    let mut window = Window::scenario("clean");
    for text in ["one\n", "two\n"] {
        std::fs::write(window.path("note.txt"), text).unwrap();
        window.git(&["add", "note.txt"]);
        window.git(&["commit", "--quiet", "--message", text.trim()]);
    }
    std::fs::write(window.path("note.txt"), "three\n").unwrap();
    let before = window.git(&["rev-parse", "HEAD~1"]);
    window.act(Act::CheckOut(before.clone()));
    window.click("Leave them in the stash");
    assert_eq!(window.failure(), None);
    assert_eq!(window.git(&["rev-parse", "HEAD"]), before);
    assert_eq!(window.git(&["branch", "--show-current"]), "");
}

#[test]
fn a_typed_line_that_begins_with_a_hash_sign_stays_in_the_message() {
    let mut window = Window::project("");
    window.update(|this, _, cx| this.set_message("#42 Fix the berths".into(), cx));
    window.act(Act::Commit(How::default()));
    assert_eq!(
        window.git(&["log", "-1", "--format=%B"]),
        "#42 Fix the berths"
    );
}

#[test]
fn a_staged_rename_is_unstaged_whole() {
    let mut window = Window::scenario("clean");
    window.git(&["mv", STORE, "moved.rs"]);
    window.update(|this, _, cx| this.look_all(cx));
    window.act(Act::Unstage(vec!["moved.rs".into()]));
    assert_eq!(window.git(&["diff", "--cached", "--name-only"]), "");
}

/// A repository in the folder of the window, before its first commit.
fn unborn(name: &str) -> Window {
    let mut window = Window::plain(name, &[("a.txt", "one\n")]);
    make_repository(&window.folder);
    window.update(|this, _, cx| this.find_repositories(cx));
    window
}

#[test]
fn a_file_edited_after_staging_is_unstaged_before_the_first_commit() {
    let mut window = unborn("unborn-unstage");
    window.git(&["add", "a.txt"]);
    std::fs::write(window.path("a.txt"), "two\n").unwrap();
    window.update(|this, _, cx| this.look_all(cx));
    window.act(Act::Unstage(vec!["a.txt".into()]));
    assert_eq!(window.failure(), None);
    assert_eq!(window.git(&["ls-files"]), "");
    assert_eq!(window.file("a.txt"), "two\n");
}

#[test]
fn the_oldest_commit_of_a_shallow_clone_is_not_taken_for_the_first_one() {
    let origin = Folder::repository("shallow-origin");
    origin.commit("First", &[("a.txt", "one\n")]);
    origin.commit("Second", &[("a.txt", "two\n")]);
    let mut window = Window::plain("shallow", &[]);
    let address = format!("file://{}", origin.0.display()).replace('\\', "/");
    window.git(&["clone", "--quiet", "--depth=1", &address, "."]);
    window.update(|this, _, cx| this.find_repositories(cx));
    let head = window.git(&["rev-parse", "HEAD"]);
    window.run(Cmd::UndoCommit);
    window.click("Undo it");
    assert!(window.failure().is_some(), "git has no commit to go to");
    assert_eq!(window.git(&["rev-parse", "HEAD"]), head);
}

#[test]
fn a_file_with_brackets_is_ignored_by_its_own_name() {
    let mut window = Window::project("");
    for name in ["[a].md", "a.md"] {
        std::fs::write(window.path(name), "x").unwrap();
    }
    window.act(Act::Ignore("[a].md".into()));
    let untracked = window.names(|status| &status.untracked);
    assert!(untracked.contains(&"a.md".to_string()), "{untracked:?}");
    assert!(!untracked.contains(&"[a].md".to_string()), "{untracked:?}");
}

/// A merge of `side` into `main` that stops at a file both changed.
fn in_conflict(name: &str, file: &str, texts: [&[u8]; 3]) -> Window {
    let mut window = unborn(name);
    let path = window.path(file);
    let commit = |window: &mut Window, bytes: &[u8]| {
        std::fs::write(&path, bytes).unwrap();
        window.git(&["add", "--all"]);
        window.git(&["commit", "--quiet", "--message", "Change"]);
    };
    commit(&mut window, texts[0]);
    window.git(&["switch", "--quiet", "--create", "side"]);
    commit(&mut window, texts[1]);
    window.git(&["switch", "--quiet", "main"]);
    commit(&mut window, texts[2]);
    window.update(|this, _, cx| this.find_repositories(cx));
    window.act(Act::MergeBranch("side".into()));
    window
}

#[test]
fn a_side_that_cannot_be_checked_out_does_not_remove_the_file() {
    let mut window = in_conflict("resolve-filter", "b.txt", [b"0\n", b"1\n", b"2\n"]);
    for (key, value) in [("smudge", "false"), ("clean", "cat"), ("required", "true")] {
        window.git(&["config", &format!("filter.broken.{key}"), value]);
    }
    std::fs::write(window.path(".git/info/attributes"), "b.txt filter=broken\n").unwrap();
    window.act(Act::ResolveTheirs(vec!["b.txt".into()]));
    assert_eq!(window.names(|status| &status.conflicts), ["b.txt"]);
}

#[test]
fn a_side_is_taken_of_a_conflict_that_is_the_whole_file() {
    let mut window = in_conflict("merge-whole", "b.txt", [b"0\n", b"1\n", b"2\n"]);
    window.act(Act::Merge("b.txt".into()));
    window.click("Take theirs");
    window.click("Mark as resolved");
    assert_eq!(window.file("b.txt"), "1\n");
    assert!(window.names(|status| &status.conflicts).is_empty());
}

#[test]
fn a_file_that_is_no_text_stays_out_of_the_merge_editor() {
    let sides: [&[u8]; 3] = [
        b"\x89PNG\r\n\x00 0",
        b"\x89PNG\r\n\x00 1",
        b"\x89PNG\r\n\x00 2",
    ];
    let mut window = in_conflict("merge-binary", "b.png", sides);
    window.act(Act::Merge("b.png".into()));
    assert_eq!(
        window.notice(),
        "Not a text file: choose Ours or Theirs in the list"
    );
    assert!(!window.titles().iter().any(|title| title.contains("b.png")));
}

#[test]
fn a_force_push_writes_over_only_what_the_question_showed() {
    let mut window = Window::scenario("clean");
    window.run(Cmd::Fetch);
    let remote = PathBuf::from(window.git(&["remote", "get-url", "origin"]));
    window.act(Act::ForcePush);
    // Somebody pushes while the question stands, and a fetch hears of it.
    let who = [
        "-c",
        "user.name=Iryna",
        "-c",
        "user.email=iryna@example.com",
    ];
    let commit = ["commit-tree", "main^{tree}", "-p", "main", "-m", "Unseen"];
    let unseen = git(&remote, &[&who[..], &commit[..]].concat());
    git(&remote, &["update-ref", "refs/heads/main", &unseen]);
    window.git(&["fetch", "--quiet"]);
    window.click("Force push");
    assert!(window.failure().unwrap().contains("stale info"));
    assert_eq!(git(&remote, &["rev-parse", "main"]), unseen);
}

#[test]
fn a_blocked_new_branch_is_still_made() {
    let mut window = Window::scenario("clean");
    let differs = window.git(&["diff", "--name-only", "HEAD", "rework/store"]);
    let file = differs.lines().next().unwrap().to_string();
    std::fs::write(window.path(&file), "// mine\n").unwrap();
    window.act(Act::BranchFrom("rework/store".into()));
    window.type_in("aside");
    window.keys("enter");
    window.click("Leave them in the stash");
    assert_eq!(window.git(&["branch", "--show-current"]), "aside");
    assert_eq!(
        window.git(&["rev-parse", "HEAD"]),
        window.git(&["rev-parse", "rework/store"])
    );
    assert!(window.git(&["stash", "list"]).contains("aside"));
}

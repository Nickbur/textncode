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
    let first = window.read(|this| this.palette.as_ref().unwrap().items[0].clone());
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

//! What git refuses and why: a git that is too old, a server that asks who it
//! is, a commit that can't be signed. And a repository inside another one.

use super::*;
use crate::git::Unfit;
use crate::git::status::Change;

/// A repository with one commit and something changed.
fn repository(name: &str) -> Window {
    let mut window = Window::plain(name, &[("a.txt", "one\n")]);
    make_repository(&window.folder);
    window.git(&["add", "."]);
    window.git(&["commit", "--quiet", "--message", "One"]);
    std::fs::write(window.path("a.txt"), "two\n").unwrap();
    window.update(|this, _, cx| this.find_repositories(cx));
    window.wait(500);
    window
}

#[test]
fn a_git_that_is_too_old_is_told_and_left_alone() {
    let mut window = Window::plain("refuse-old", &[("a.txt", "one\n")]);
    make_repository(&window.folder);
    window.update(|this, _, cx| {
        this.git_unfit = Some(Unfit::Old("2.17.1".into()));
        this.find_repositories(cx);
    });
    window.run(Cmd::ShowChanges);
    window.wait(300);
    assert!(window.is_drawn("git.old") && !window.is_drawn("git.missing"));
    assert!(window.read(|this| this.repositories().is_empty()));
    assert!(!window.read(|this| this.can(Cmd::Clone)));
    window.update(|this, _, cx| {
        this.git_unfit = Some(Unfit::Missing);
        cx.notify();
    });
    assert!(window.is_drawn("git.missing") && !window.is_drawn("git.old"));
    // The editor works without it.
    window.open("a.txt");
    window.type_in("x");
    window.keys("ctrl-s");
    assert_eq!(window.file("a.txt"), "xone\n");
}

#[test]
fn a_server_that_asks_who_it_is_leads_to_the_guide() {
    let mut window = repository("refuse-sign-in");
    let refuse = |window: &mut Window, said: &str| {
        let error = crate::git::GitError {
            command: "git push".into(),
            code: Some(128),
            said: said.into(),
        };
        window.update(|this, _, cx| this.refused(error, cx));
    };
    refuse(
        &mut window,
        "fatal: could not read Username for 'https://example.com': terminal prompts disabled",
    );
    assert!(window.failure().is_some() && window.is_drawn("Set up credentials"));
    window.click("Set up credentials");
    assert_eq!(
        window.cx.opened_url().as_deref(),
        Some(crate::config::SIGN_IN_GUIDE)
    );
    window.keys("escape");
    refuse(&mut window, "fatal: refusing to merge unrelated histories");
    assert!(window.failure().is_some() && !window.is_drawn("Set up credentials"));
}

#[test]
fn a_commit_that_cannot_be_signed_keeps_its_message() {
    let mut window = repository("refuse-signing");
    let nothing = window.path("no such program");
    window.git(&["config", "gpg.program", nothing.to_str().unwrap()]);
    window.git(&["config", "commit.gpgsign", "true"]);
    window.run(Cmd::ShowChanges);
    window.type_in("Two");
    window.keys("ctrl-enter");
    window.wait(1500);
    let told = window.failure().expect("git refused");
    assert!(told.contains("gpg") && told.contains("commit"), "{told}");
    assert_eq!(window.message(), "Two");
    assert_eq!(window.git(&["log", "--format=%s"]), "One");
    // With a program that signs nothing asked for, the same message goes.
    window.keys("escape");
    window.git(&["config", "commit.gpgsign", "false"]);
    window.run(Cmd::Commit);
    window.wait(1500);
    assert_eq!(window.failure(), None);
    assert_eq!(window.git(&["log", "-1", "--format=%s"]), "Two");
}

#[test]
fn a_repository_inside_another_one_is_a_single_entry() {
    let mut window = repository("refuse-submodule");
    let part = window.folder.with_file_name("part");
    std::fs::create_dir_all(&part).unwrap();
    std::fs::write(part.join("part.txt"), "part\n").unwrap();
    make_repository(&part);
    let at = |folder: &Path, args: &[&str]| crate::testing::git(folder, args);
    at(&part, &["add", "."]);
    at(&part, &["commit", "--quiet", "--message", "Part"]);
    window.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "--quiet",
        "add",
        part.to_str().unwrap(),
        "part",
    ]);
    window.git(&["commit", "--quiet", "--message", "With a part"]);
    let inside = window.path("part");
    std::fs::write(inside.join("part.txt"), "newer\n").unwrap();
    at(&inside, &["config", "user.name", "Iryna Kovalenko"]);
    at(&inside, &["config", "user.email", "iryna@example.com"]);
    at(
        &inside,
        &["commit", "--quiet", "--all", "--message", "Newer"],
    );
    window.update(|this, _, cx| this.find_repositories(cx));
    window.wait(800);
    // One entry for all of it, which can be looked at, viewed and staged.
    let names = window.read(|this| {
        let status = this.status().unwrap();
        let entry = |entry: &crate::git::status::Entry| (entry.name.clone(), entry.change);
        status.changed.iter().map(entry).collect::<Vec<_>>()
    });
    assert!(
        names.contains(&("part".into(), Change::Modified)),
        "{names:?}"
    );
    window.act(Act::ShowChange("part".into()));
    window.wait(300);
    assert_eq!(window.failure(), None);
    assert_eq!(diff(&mut window, |diff| diff.changes.len()), 1);
    assert!(!window.is_drawn("Stage change") && !window.is_drawn("Open file"));
    let commit = at(&inside, &["rev-parse", "HEAD"]);
    let on_disk = || crate::git::module_on_disk(&inside).unwrap();
    assert_eq!(
        on_disk().trim(),
        format!("Subproject commit {}", commit.trim())
    );
    std::fs::write(inside.join("part.txt"), "newest\n").unwrap();
    assert!(on_disk().trim().ends_with("-dirty"));
    at(&inside, &["checkout", "--", "part.txt"]);
    window.act(Act::Stage(vec!["part".into()]));
    window.wait(500);
    let staged = window.git(&["diff", "--cached", "--name-only"]);
    assert_eq!(staged, "part");
    let git = window.read(|this| this.repository().unwrap().clone());
    let (index, last) = (git.module_at("", "part"), git.module_at("HEAD", "part"));
    assert_eq!(index, Some(on_disk()));
    assert!(last.is_some() && last != index);
    assert_eq!(git.module_at("HEAD", "a.txt"), None);
    // Opened by itself it is a repository of its own.
    let git = crate::git::Git::discover(&inside).unwrap();
    assert_eq!(git.root, inside);
}

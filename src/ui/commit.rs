//! Committing and what comes after it (spec 8.2 and 8.7): taking the last
//! commit back, syncing with the remote, throwing changes away.

use super::act::Act;
use super::branches::push_arguments;
use super::changes::CommitForm;
use super::notices::Offered;
use super::{Workbench, config};
use crate::files::disk::Kept;
use crate::files::logged;
use crate::git::log;
use crate::git::status::Status;
use gpui_kit::*;
use std::path::PathBuf;

/// What goes into a commit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Takes {
    /// What is staged, or everything when nothing is.
    #[default]
    Usual,
    Staged,
    All,
}

/// What follows a commit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum After {
    #[default]
    Nothing,
    Push,
    Sync,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct How {
    pub takes: Takes,
    /// Put it into the last commit instead of a new one.
    pub amend: bool,
    pub sign_off: bool,
    pub after: After,
}

/// What the button of a repository offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Offers {
    Commit { ready: bool },
    Sync { behind: usize, ahead: usize },
    Publish,
}

/// With nothing to commit the button turns to what else waits.
pub(super) fn offers(status: &Status, has_remote: bool) -> Offers {
    let idle = status.is_clean() && status.operation.is_none();
    if idle && status.upstream.is_some() && status.ahead + status.behind > 0 {
        return Offers::Sync {
            behind: status.behind,
            ahead: status.ahead,
        };
    }
    let unpublished = status.upstream.is_none() && status.branch.is_some();
    if idle && unpublished && has_remote && status.commit.is_some() {
        return Offers::Publish;
    }
    Offers::Commit {
        ready: !idle && status.conflicts.is_empty(),
    }
}

/// The length of the first line that shows whole everywhere, and the one no
/// line should pass: git's own manual says so.
const SUBJECT: usize = 50;
const LINE: usize = 72;

/// What is too long in a message: the words for it, and whether it is past
/// the last limit.
pub(super) fn too_long(message: &str) -> Option<(String, bool)> {
    let subject = message.lines().next().unwrap_or_default().chars().count();
    if subject > SUBJECT {
        let limit = if subject > LINE { LINE } else { SUBJECT };
        return Some((
            format!("First line: {subject} characters of {limit}"),
            subject > LINE,
        ));
    }
    let long = |line: &str| line.chars().count() > LINE && !line.contains("://");
    let (index, line) = message
        .lines()
        .enumerate()
        .skip(1)
        .find(|(_, line)| long(line))?;
    let count = line.chars().count();
    Some((
        format!("Line {}: {count} characters of {LINE}", index + 1),
        true,
    ))
}

/// "1 down, 2 up" for the sync button.
pub(super) fn ways(behind: usize, ahead: usize) -> String {
    [(behind, "down"), (ahead, "up")]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, way)| format!("{count} {way}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Whether everything is meant: git is told to add all files first.
fn takes_all(how: How, status: &Status, commit_all: bool) -> bool {
    match how.takes {
        Takes::All => true,
        Takes::Staged => false,
        Takes::Usual => {
            commit_all && status.staged.is_empty() && !how.amend && status.operation.is_none()
        }
    }
}

/// Why a commit can't be made.
fn obstacle(how: How, status: &Status, written: bool, commit_all: bool) -> Option<&'static str> {
    let all = takes_all(how, status, commit_all);
    if !status.conflicts.is_empty() {
        Some("Resolve the conflicts first")
    } else if status.is_clean() && !how.amend && status.operation.is_none() {
        Some("Nothing is changed")
    } else if !all && status.staged.is_empty() && !how.amend && status.operation.is_none() {
        Some("Nothing is staged")
    } else if !written && !how.amend {
        Some("Write a message")
    } else {
        None
    }
}

impl Workbench {
    fn form(&self) -> Option<&CommitForm> {
        self.here().map(|repository| &repository.form)
    }

    pub(super) fn set_message(&self, text: String, cx: &mut Context<Self>) {
        let Some(message) = self.form().map(|form| form.message.clone()) else {
            return;
        };
        self.in_window(cx, move |this, window, cx| {
            message.update(cx, |message, cx| message.set_value(text, window, cx));
            this.settle(window, cx);
        });
    }

    /// The notes about folders were deleted; what this window still shows is
    /// written down again.
    pub(super) fn keep_again(&mut self, cx: &mut Context<Self>) {
        self.search.recent.clear();
        for repository in self
            .project
            .iter_mut()
            .flat_map(|project| &mut project.repositories)
        {
            repository.form.kept.clear();
        }
        self.keep_drafts(cx);
        self.keep_session(cx);
    }

    /// Write down the messages that were typed and not used yet, for the next
    /// run. What git prepared for a merge comes again by itself.
    pub(super) fn keep_drafts(&mut self, cx: &App) {
        let data = config::shared(cx).read(cx).data.clone();
        let Some(project) = &mut self.project else {
            return;
        };
        for repository in &mut project.repositories {
            let waits = repository
                .status
                .as_ref()
                .is_some_and(|status| status.operation.is_some());
            let now = repository.form.message.read(cx).value();
            if waits || *now == *repository.form.kept {
                continue;
            }
            repository.form.kept = now.to_string();
            let draft = repository.form.kept.clone();
            crate::remembered::change(&data, &repository.git.root, |notes| notes.draft = draft);
        }
    }

    fn written(&self, cx: &App) -> String {
        self.form()
            .map(|form| form.message.read(cx).value().to_string())
            .unwrap_or_default()
    }

    /// A merge brings its own message; it is offered once, when the field is
    /// empty.
    pub(super) fn take_prepared_message(&mut self, cx: &mut Context<Self>) {
        let waits = self
            .status()
            .is_some_and(|status| status.operation.is_some());
        let empty = self.written(cx).is_empty();
        let prepared = self.repository().and_then(|git| git.prepared_message());
        let Some(project) = &mut self.project else {
            return;
        };
        let Some(repository) = project.repositories.get_mut(project.current) else {
            return;
        };
        if !waits {
            repository.form.prepared = false;
        } else if empty
            && !repository.form.prepared
            && let Some(message) = prepared
        {
            repository.form.prepared = true;
            self.set_message(message, cx);
        }
    }

    pub(super) fn commit(&mut self, how: How, cx: &mut Context<Self>) {
        let Some(status) = self.status() else {
            return;
        };
        let commit_all = config::settings(cx).commit_all;
        let message = self.written(cx);
        let written = !message.trim().is_empty();
        if let Some(why) = obstacle(how, status, written, commit_all) {
            self.notify(why, None, cx);
            return;
        }
        let all = takes_all(how, status, commit_all);
        self.change(
            Some("Committing"),
            move |git| {
                if all {
                    git.change(&["add", "--all"])?;
                }
                let mut args = vec!["commit"];
                if how.amend {
                    args.push("--amend");
                }
                if how.sign_off {
                    args.push("--signoff");
                }
                if !written {
                    // An amended commit keeps its message.
                    args.push("--no-edit");
                    return git.change(&args);
                }
                args.extend(["--file=-", "--cleanup=strip"]);
                git.change_with(&args, Some(message.as_bytes()))
            },
            move |this, cx| {
                this.set_message(String::new(), cx);
                this.notify("Committed", None, cx);
                match how.after {
                    After::Nothing => {}
                    After::Push => this.push(cx),
                    After::Sync => this.sync(cx),
                }
            },
            cx,
        );
    }

    /// What has to be said before the last commit is taken back: that others
    /// may have it, or that it is a merge.
    pub(super) fn undo_commit_warning(&self) -> Option<String> {
        let status = self.status()?;
        let published = status.upstream.is_some() && status.ahead == 0;
        let merge = self
            .repository()
            .and_then(|git| {
                git.read(&["rev-parse", "--verify", "--quiet", "HEAD^2"])
                    .ok()
            })
            .is_some();
        match (published, merge) {
            (true, _) => Some(
                "The last commit is on the server already. Taken back here, it comes again with the next pull, or has to be pushed over by force.".into(),
            ),
            (_, true) => Some(
                "The last commit is a merge. Taking it back leaves the changes of the other branch staged.".into(),
            ),
            _ => None,
        }
    }

    /// Take the last commit back: its files stay staged, its message goes into
    /// the field.
    pub(super) fn undo_commit(&mut self, cx: &mut Context<Self>) {
        if self.status().is_none_or(|status| status.commit.is_none()) {
            self.notify("There is no commit to take back", None, cx);
            return;
        }
        let message = self
            .repository()
            .and_then(|git| log::message(git, "HEAD").ok())
            .unwrap_or_default();
        self.change(
            None,
            |git| {
                let first = git
                    .read(&["rev-parse", "--verify", "--quiet", "HEAD~1"])
                    .is_err();
                if first {
                    git.change(&["update-ref", "-d", "HEAD"])
                } else {
                    git.change(&["reset", "--soft", "HEAD~1"])
                }
            },
            move |this, cx| {
                this.set_message(message.trim_end().to_string(), cx);
                this.notify("Took the last commit back", None, cx);
            },
            cx,
        );
    }

    /// Pull and then push. A branch the server doesn't have is published.
    pub(super) fn sync(&mut self, cx: &mut Context<Self>) {
        if !self.has_remote(cx) {
            return;
        }
        let Some(status) = self.status() else {
            return;
        };
        if status.upstream.is_none() {
            self.push(cx);
            return;
        }
        let settings = config::settings(cx);
        let flag = settings.pull.flag();
        let push = push_arguments(settings);
        self.change(
            Some("Syncing"),
            move |git| {
                git.change(&["pull", "--no-edit", flag])?;
                git.change(&push)
            },
            |this, cx| this.notify("Synced", None, cx),
            cx,
        );
    }

    pub(super) fn stage_everything(&mut self, stage: bool, cx: &mut Context<Self>) {
        self.change(
            None,
            move |git| {
                if stage {
                    git.change(&["add", "--all"])
                } else {
                    git.change(&["reset", "--quiet"])
                }
            },
            |_, _| {},
            cx,
        );
    }

    /// Stage or unstage several files, such as those of a folder.
    pub(super) fn stage_files(&mut self, names: Vec<String>, stage: bool, cx: &mut Context<Self>) {
        // Before the first commit there is nothing to restore from.
        let born = self.status().is_some_and(|status| status.commit.is_some());
        self.change(
            None,
            move |git| {
                let mut args = match (stage, born) {
                    (true, _) => vec!["add", "--"],
                    (false, true) => vec!["restore", "--staged", "--"],
                    (false, false) => vec!["rm", "--cached", "--quiet", "--"],
                };
                args.extend(names.iter().map(String::as_str));
                git.change(&args)
            },
            |_, _| {},
            cx,
        );
    }

    /// Put files back as they are in the index; untracked ones are deleted.
    /// What was there is kept until the window is closed.
    pub(super) fn discard(&mut self, names: Vec<String>, cx: &mut Context<Self>) {
        let Some(status) = self.status() else {
            return;
        };
        let (untracked, tracked): (Vec<String>, Vec<String>) =
            names.iter().cloned().partition(|name| {
                let untracked = &status.untracked;
                untracked.iter().any(|entry| entry.name == *name)
            });
        let kept: Vec<(PathBuf, Kept)> = names
            .iter()
            .filter_map(|name| self.path_in_repository(name))
            .map(|path| {
                let kept = Kept::of(&path);
                (path, kept)
            })
            .collect();
        let gone: Vec<PathBuf> = untracked
            .iter()
            .filter_map(|name| self.path_in_repository(name))
            .collect();
        if let Some(project) = &mut self.project {
            project.discarded.push(kept);
        }
        let count = names.len();
        self.change(
            None,
            move |git| {
                for path in gone {
                    if let Err(e) = std::fs::remove_file(&path) {
                        ::log::warn!("cannot delete {}: {e}", logged(&path));
                    }
                }
                if tracked.is_empty() {
                    return Ok(String::new());
                }
                let mut args = vec!["restore", "--worktree", "--"];
                args.extend(tracked.iter().map(String::as_str));
                git.change(&args)
            },
            move |this, cx| {
                let what = if count == 1 {
                    "Discarded the changes of 1 file".to_string()
                } else {
                    format!("Discarded the changes of {count} files")
                };
                this.notify(what, Some(Offered::UndoDiscard), cx);
            },
            cx,
        );
    }

    /// Every change that is not staged, for "Discard all changes".
    pub(super) fn discard_everything(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let names: Vec<String> = self
            .status()
            .map(|status| {
                let lists = status.changed.iter().chain(&status.untracked);
                lists.map(|entry| entry.name.clone()).collect()
            })
            .unwrap_or_default();
        if names.is_empty() {
            self.notify("Nothing is changed", None, cx);
        } else {
            self.act(Act::Discard(names), window, cx);
        }
    }

    pub(super) fn undo_discard(&mut self, cx: &mut Context<Self>) {
        let kept = self
            .project
            .as_mut()
            .and_then(|project| project.discarded.pop());
        for (path, kept) in kept.into_iter().flatten() {
            if let Err(e) = kept.put_back(&path) {
                ::log::warn!("cannot put {} back: {e:?}", logged(&path));
            }
        }
        self.reread_files(cx);
        self.look_all(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::Operation;
    use crate::git::status::{Change, Entry};
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    fn entry() -> Vec<Entry> {
        vec![Entry {
            name: "a.txt".into(),
            old_name: None,
            change: Change::Modified,
        }]
    }

    fn status(upstream: bool, ahead: usize, behind: usize) -> Status {
        Status {
            branch: Some("main".into()),
            commit: Some("c".repeat(40)),
            upstream: upstream.then(|| "origin/main".into()),
            ahead,
            behind,
            ..Status::default()
        }
    }

    #[test]
    fn the_button_offers_what_comes_next() {
        let busy = Status {
            changed: entry(),
            ..status(true, 1, 0)
        };
        assert_eq!(offers(&busy, true), Offers::Commit { ready: true });
        let sync = Offers::Sync {
            behind: 2,
            ahead: 1,
        };
        assert_eq!(offers(&status(true, 1, 2), true), sync);
        assert_eq!(offers(&status(false, 0, 0), true), Offers::Publish);
        let idle = Offers::Commit { ready: false };
        assert_eq!(offers(&status(false, 0, 0), false), idle);
        assert_eq!(offers(&status(true, 0, 0), true), idle);
        assert_eq!(ways(2, 1), "2 down, 1 up");
        assert_eq!(ways(0, 3), "3 up");
    }

    #[test]
    fn a_commit_tells_what_stands_in_its_way() {
        let usual = How::default();
        let staged = How {
            takes: Takes::Staged,
            ..usual
        };
        let amend = How {
            amend: true,
            ..usual
        };
        let busy = Status {
            changed: entry(),
            ..status(true, 0, 0)
        };
        assert_eq!(obstacle(usual, &busy, true, true), None);
        assert_eq!(obstacle(usual, &busy, false, true), Some("Write a message"));
        assert_eq!(
            obstacle(usual, &busy, true, false),
            Some("Nothing is staged")
        );
        assert_eq!(
            obstacle(staged, &busy, true, true),
            Some("Nothing is staged")
        );
        let clean = status(true, 0, 0);
        assert_eq!(
            obstacle(usual, &clean, true, true),
            Some("Nothing is changed")
        );
        assert_eq!(obstacle(amend, &clean, false, true), None);
        let clash = Status {
            conflicts: entry(),
            ..clean.clone()
        };
        assert!(
            obstacle(usual, &clash, true, true)
                .unwrap()
                .contains("conflicts")
        );
        let merge = Status {
            operation: Some(Operation::Merge),
            ..clean
        };
        assert_eq!(obstacle(usual, &merge, true, true), None);
        assert!(!takes_all(usual, &merge, true));
    }

    #[test]
    fn a_message_tells_which_line_is_too_long() {
        assert_eq!(too_long(""), None);
        assert_eq!(too_long(&"a".repeat(50)), None);
        let (said, far) = too_long(&"a".repeat(61)).unwrap();
        assert_eq!(
            (said.as_str(), far),
            ("First line: 61 characters of 50", false)
        );
        assert!(too_long(&"a".repeat(80)).unwrap().1);
        let body = format!("Short\n\nfine\n{}", "b".repeat(73));
        assert_eq!(too_long(&body).unwrap().0, "Line 4: 73 characters of 72");
        let link = format!("Short\n\nhttps://example.com/{}", "b".repeat(73));
        assert_eq!(too_long(&link), None, "an address can't be broken");
    }
}

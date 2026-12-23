//! Committing and what comes after it (spec 8.2 and 8.7): taking the last
//! commit back, syncing with the remote, throwing changes away.

use super::act::Act;
use super::branches::push_arguments;
use super::changes::CommitForm;
use super::notices::Offered;
use super::project::under;
use super::{Workbench, config};
use crate::files::disk::Kept;
use crate::files::{logged, removal};
use crate::git::job::Job;
use crate::git::log;
use crate::git::status::Status;
use gpui_kit::*;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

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
    Sync,
    Publish,
}

/// Nothing is changed and nothing is halfway.
pub(super) fn is_idle(status: &Status) -> bool {
    status.is_clean() && status.operation.is_none()
}

/// With nothing to commit the button turns to what else waits.
pub(super) fn offers(status: &Status, has_remote: bool) -> Offers {
    let idle = is_idle(status);
    if idle && status.upstream.is_some() && status.ahead + status.behind > 0 {
        return Offers::Sync;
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

/// What the sync button does, in words.
pub(super) fn sync_hint(status: &Status) -> String {
    let commits = |count: usize| match count {
        1 => "1 commit".to_string(),
        count => format!("{count} commits"),
    };
    match (status.behind, status.ahead) {
        _ if status.upstream.is_none() => "Publish the branch".into(),
        (0, 0) => "Pull and push".into(),
        (behind, 0) => format!("Pull {}", commits(behind)),
        (0, ahead) => format!("Push {}", commits(ahead)),
        (behind, ahead) => format!("Pull {}, push {ahead}", commits(behind)),
    }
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
        self.keep_viewed(cx);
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
                // Not "strip": a typed line that begins with "#" is no comment.
                args.extend(["--file=-", "--cleanup=whitespace"]);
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
                // The commit as it was written. A shallow clone hides the parent
                // of its oldest one, and that must not delete the branch.
                let written = git.read(&["cat-file", "commit", "HEAD"])?;
                let mut head = written.lines().take_while(|line| !line.is_empty());
                if !head.any(|line| line.starts_with("parent ")) {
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
        self.change_as(
            Some("Syncing"),
            true,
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
    pub(super) fn stage_files(
        &mut self,
        mut names: Vec<String>,
        stage: bool,
        cx: &mut Context<Self>,
    ) {
        if !stage {
            let old = self.renamed_from(&names);
            names.extend(old);
        }
        // Before the first commit there is nothing to restore from.
        let born = self.status().is_some_and(|status| status.commit.is_some());
        self.change(
            None,
            move |git| {
                let args: &[&str] = match (stage, born) {
                    (true, _) => &["add"],
                    (false, true) => &["restore", "--staged"],
                    // Forced, it still leaves the files alone; without that
                    // git refuses one that was edited after it was staged.
                    (false, false) => &["rm", "--cached", "--force", "--quiet"],
                };
                git.change_files(args, &names)
            },
            |_, _| {},
            cx,
        );
    }

    /// The names staged renames had before. Unstaging only the new one would
    /// leave the old file staged as deleted.
    fn renamed_from(&self, names: &[String]) -> Vec<String> {
        let staged = self.status().map(|status| status.staged.as_slice());
        let staged = staged.unwrap_or_default();
        // The source of a copy has a row of its own when it changed.
        let has_row = |name: &str| staged.iter().any(|entry| entry.name == name);
        staged
            .iter()
            .filter(|entry| names.contains(&entry.name))
            .filter_map(|entry| entry.old_name.clone())
            .filter(|old| !has_row(old))
            .collect()
    }

    /// Files that git has no copy of.
    pub(super) fn untracked(&self) -> HashSet<&str> {
        let status = self.status().into_iter();
        let entries = status.flat_map(|status| &status.untracked);
        entries.map(|entry| entry.name.as_str()).collect()
    }

    /// Put files back as they are in the index; untracked ones are deleted,
    /// and folders that had nothing else. What was there is kept until the
    /// window is closed.
    pub(super) fn discard(&mut self, names: Vec<String>, cx: &mut Context<Self>) {
        let Some(open) = self.project.as_ref().map(|project| project.folder.clone()) else {
            return;
        };
        let known = self.untracked();
        let (untracked, tracked): (Vec<String>, Vec<String>) = names
            .into_iter()
            .partition(|name| known.contains(name.as_str()));
        let said = match (untracked.len(), tracked.len()) {
            (1, 0) => "Deleted 1 file".to_string(),
            (count, 0) => format!("Deleted {count} files"),
            (0, 1) => "Discarded the changes of 1 file".to_string(),
            (new, old) => format!("Discarded the changes of {} files", new + old),
        };
        let kept = Arc::new(Mutex::new(Vec::new()));
        let keeping = kept.clone();
        self.change(
            None,
            move |git| {
                let before: Vec<(PathBuf, Kept)> = untracked
                    .iter()
                    .chain(&tracked)
                    .map(|name| under(&git.root, name))
                    .map(|path| (path.clone(), Kept::of(&path)))
                    .collect();
                if !tracked.is_empty() {
                    git.change_files(&["restore", "--worktree"], &tracked)?;
                }
                for (path, kept) in &before[..untracked.len()] {
                    // What can't be read can't come back with Undo: it stays.
                    if let Kept::Unreadable(why) = kept {
                        ::log::warn!("not deleted, it can't be read: {}: {why}", logged(path));
                        continue;
                    }
                    match std::fs::remove_file(path) {
                        Ok(()) => removal::empty_folders(path, &[&git.root, &open]),
                        Err(e) => ::log::warn!("cannot delete {}: {e}", logged(path)),
                    }
                }
                *keeping.lock().unwrap_or_else(PoisonError::into_inner) = before;
                Ok(String::new())
            },
            move |this, cx| {
                if let Some(project) = &mut this.project {
                    let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
                    project.discarded.push(std::mem::take(&mut kept));
                }
                this.notify(said, Some(Offered::UndoDiscard), cx);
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
        let last = self.project.as_mut().and_then(|p| p.discarded.pop());
        let Some(kept) = last else {
            return;
        };
        let putting = cx.background_spawn(async move {
            for (path, kept) in kept {
                if let Err(e) = kept.put_back(&path) {
                    ::log::warn!("cannot put {} back: {e:?}", logged(&path));
                }
            }
        });
        let job = Arc::new(Job::default());
        self.show_slow_work("Bringing the files back".into(), &job, cx);
        cx.spawn(async move |this, cx| {
            putting.await;
            let _ = this.update(cx, |this, cx| {
                this.done_working(&job, cx);
                this.reread_files(cx);
                this.look_all(cx);
            });
        })
        .detach();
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
        assert_eq!(offers(&status(true, 1, 2), true), Offers::Sync);
        assert_eq!(offers(&status(false, 0, 0), true), Offers::Publish);
        let idle = Offers::Commit { ready: false };
        assert_eq!(offers(&status(false, 0, 0), false), idle);
        assert_eq!(offers(&status(true, 0, 0), true), idle);
        assert_eq!(sync_hint(&status(true, 0, 0)), "Pull and push");
        assert_eq!(sync_hint(&status(true, 1, 0)), "Push 1 commit");
        assert_eq!(sync_hint(&status(true, 0, 3)), "Pull 3 commits");
        assert_eq!(sync_hint(&status(true, 2, 1)), "Pull 1 commit, push 2");
        assert_eq!(sync_hint(&status(false, 0, 0)), "Publish the branch");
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

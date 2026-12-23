//! Commands of git on branches, tags, commits, the stash and the remotes
//! (spec 8.4 and 9).

use super::act::{Act, Reset};
use super::dialogs::{Dialog, Naming, Purpose, Question};
use super::working::Busy;
use super::{Workbench, config};
use crate::git::job::Job;
use crate::git::{END_OF_OPTIONS, Git, GitError, Operation};
use crate::settings::Settings;
use gpui_kit::*;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

impl Workbench {
    /// git refused. Some answers lead on to a question, the rest is shown as
    /// it is.
    pub(super) fn refused(&mut self, error: GitError, cx: &mut Context<Self>) {
        let unmerged = error
            .command
            .strip_prefix("git branch --delete --end-of-options ")
            .filter(|_| error.said.contains("not fully merged"));
        if let Some(name) = unmerged {
            let act = Act::ForceDeleteBranch(name.to_string());
            self.in_window(cx, |this, window, cx| this.act(act, window, cx));
            return;
        }
        let blocked = error.said.contains("would be overwritten by checkout");
        let asked = blocked.then(|| way_out(&error.command)).flatten();
        if let Some((title, then, other)) = asked {
            let question = Question {
                title,
                text: "Some changed files are different there. The changes can come along, or wait in the stash until you are back.".into(),
                items: overwritten(&error.said),
                accept: "Bring them along",
                typed: None,
                danger: false,
                tick: None,
                other: Some(("Leave them in the stash", other)),
                then,
            };
            self.show_dialog(Dialog::Ask(Box::new(question)), cx);
            return;
        }
        self.show_dialog(Dialog::Failure(error), cx);
    }

    /// One command of git and the words for when it worked.
    fn plain(
        &mut self,
        label: Option<&'static str>,
        args: &[&str],
        said: String,
        cx: &mut Context<Self>,
    ) {
        let remote = args.first().is_some_and(|name| REMOTE.contains(name));
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
        self.change_as(
            label,
            remote,
            move |git| git.change(&args.iter().map(String::as_str).collect::<Vec<_>>()),
            move |this, cx| {
                if !said.is_empty() {
                    this.notify(said, None, cx);
                }
            },
            cx,
        );
    }

    pub(super) fn run_git_act(&mut self, act: Act, cx: &mut Context<Self>) {
        match act {
            Act::ResolveOurs(names) => self.resolve(names, "--ours", cx),
            Act::ResolveTheirs(names) => self.resolve(names, "--theirs", cx),
            Act::PushTags => {
                self.plain(
                    Some("Pushing"),
                    &["push", "--tags"],
                    "Pushed the tags".into(),
                    cx,
                );
            }
            Act::PushTo(remote) => {
                let said = format!("Pushed to {remote}");
                self.plain(Some("Pushing"), &["push", &remote, "HEAD"], said, cx);
            }
            Act::FetchFrom(remote) => {
                let said = format!("Fetched from {remote}");
                self.plain(Some("Fetching"), &["fetch", &remote], said, cx);
            }
            Act::PullRebase => {
                self.plain(Some("Pulling"), &["pull", "--rebase"], "Pulled".into(), cx);
            }
            Act::RemoveRemote(name) => {
                let said = format!("Removed {name}");
                self.plain(None, &["remote", "remove", &name], said, cx);
            }
            Act::SwitchStashed(name, bring) => self.switch_stashed(&name, bring, cx),
            Act::Switch(name) => self.switch(&name, cx),
            Act::DeleteBranch(name) => {
                let said = format!("Deleted {name}");
                let args = ["branch", "--delete", END_OF_OPTIONS, &name];
                self.plain(None, &args, said, cx);
            }
            Act::ForceDeleteBranch(name) => {
                let said = format!("Deleted {name}");
                let args = ["branch", "--delete", "--force", END_OF_OPTIONS, &name];
                self.plain(None, &args, said, cx);
            }
            Act::MergeBranch(name) => {
                let said = format!("Merged {name}");
                let mut args = vec!["merge", "--no-edit"];
                args.extend(config::settings(cx).merge.flag());
                args.extend([END_OF_OPTIONS, &name]);
                self.plain(Some("Merging"), &args, said, cx);
            }
            Act::MergeCommit(name) => {
                let said = format!("Merged {name}");
                let args = ["merge", "--no-edit", "--no-ff", END_OF_OPTIONS, &name];
                self.plain(Some("Merging"), &args, said, cx);
            }
            Act::RebaseOnto(name) => {
                let said = format!("Rebased onto {}", super::act::short(&name));
                let args = ["rebase", END_OF_OPTIONS, &name];
                self.plain(Some("Rebasing"), &args, said, cx);
            }
            Act::DeleteTag(name) => {
                let said = format!("Deleted {name}");
                let args = ["tag", "--delete", END_OF_OPTIONS, &name];
                self.plain(None, &args, said, cx);
            }
            Act::PushTag(name) => {
                let remote = self.main_remote();
                let said = format!("Pushed {name} to {remote}");
                let tag = format!("refs/tags/{name}");
                self.plain(Some("Pushing"), &["push", &remote, &tag], said, cx);
            }
            Act::PushBranch(name) => {
                let remote = self.main_remote();
                let said = format!("Pushed {name} to {remote}");
                let mut args = push_arguments(config::settings(cx));
                args.extend(["--set-upstream", END_OF_OPTIONS, &remote, &name]);
                self.plain(Some("Pushing"), &args, said, cx);
            }
            Act::ForcePushOver(lease) => {
                let mut args = vec!["push"];
                args.extend(lease.as_deref());
                self.plain(Some("Pushing"), &args, "Pushed".into(), cx);
            }
            Act::CreateStashed(name, from, bring) => {
                let args = ["switch", "--create", &name, END_OF_OPTIONS, &from]
                    .map(String::from)
                    .to_vec();
                self.stashed_around(args, &name, format!("On {name}"), bring, cx);
            }
            Act::StashApply(index) => self.on_stash("apply", index, "Applied the stash", cx),
            Act::StashPop(index) => self.on_stash("pop", index, "Popped the stash", cx),
            Act::StashDrop(index) => self.on_stash("drop", index, "Dropped the stash", cx),
            Act::CherryPick(hash) => {
                let said = format!("Picked {}", super::act::short(&hash));
                self.plain(Some("Cherry-picking"), &["cherry-pick", &hash], said, cx);
            }
            Act::Revert(hash) => {
                let said = format!("Reverted {}", super::act::short(&hash));
                self.plain(Some("Reverting"), &["revert", "--no-edit", &hash], said, cx);
            }
            Act::Reset(hash, how) => self.reset(&hash, how, cx),
            Act::CheckOut(hash) => {
                let said = format!("HEAD is at {} now, on no branch", super::act::short(&hash));
                let args = ["switch", "--detach", END_OF_OPTIONS, &hash];
                self.plain(None, &args, said, cx);
            }
            Act::AbortOperation => self.end_operation("--abort", cx),
            // The rest runs in the window and never comes here.
            _ => {}
        }
    }

    fn on_stash(&mut self, what: &str, index: usize, said: &str, cx: &mut Context<Self>) {
        let name = format!("stash@{{{index}}}");
        self.plain(None, &["stash", what, &name], said.to_string(), cx);
    }

    fn reset(&mut self, hash: &str, how: Reset, cx: &mut Context<Self>) {
        let said = format!("The branch is at {} now", super::act::short(hash));
        self.plain(None, &["reset", "--quiet", how.flag(), hash], said, cx);
    }

    /// Take files in conflict whole from one side.
    fn resolve(&mut self, names: Vec<String>, side: &'static str, cx: &mut Context<Self>) {
        self.change(
            None,
            move |git| {
                // "Ours" is stage 2 of the index and "theirs" stage 3.
                let stage = if side == "--ours" { " 2" } else { " 3" };
                let listed = git.read(&["ls-files", "--unmerged", "-z"])?;
                for name in &names {
                    let stages: Vec<&str> = listed
                        .split('\0')
                        .filter_map(|record| record.split_once('\t'))
                        .filter(|(_, path)| path == name)
                        .map(|(info, _)| info)
                        .collect();
                    // Resolved in the meantime, by another program.
                    if stages.is_empty() {
                        continue;
                    }
                    let name = std::slice::from_ref(name);
                    if stages.iter().any(|info| info.ends_with(stage)) {
                        // A checkout that fails here, at a filter for one, must
                        // not end with the file removed.
                        git.change_files(&["checkout", side], name)?;
                        git.change_files(&["add"], name)?;
                    } else {
                        // Deleted on that side: there is nothing to take.
                        git.change_files(&["rm", "--quiet"], name)?;
                    }
                }
                Ok(String::new())
            },
            |_, _| {},
            cx,
        );
    }

    pub(super) fn end_operation(&mut self, how: &'static str, cx: &mut Context<Self>) {
        let Some(operation) = self.status().and_then(|status| status.operation) else {
            return;
        };
        let said = match how {
            "--abort" => format!("The {} is called off", operation.name()),
            _ => format!("The {} went on", operation.name()),
        };
        if how != "--abort" && operation == Operation::Rebase {
            self.go_on_rebasing(how, cx);
            return;
        }
        if how == "--abort" {
            // The message of a merge that was called off says nothing more.
            self.set_message(String::new(), cx);
        }
        self.plain(Some("Working"), &[operation.name(), how], said, cx);
    }

    /// A remote branch is switched to by making a local one that follows it.
    fn switch_arguments(&self, name: &str) -> (Vec<String>, String) {
        let (mut remote, mut tag, mut own) = (false, false, None);
        if let Some(refs) = self.refs() {
            let branches = &refs.branches;
            remote = branches.iter().any(|b| b.remote && b.name == name);
            own = refs.here_as(name).filter(|_| remote);
            tag = !branches.iter().any(|b| b.name == name)
                && refs.tags.iter().any(|tag| tag.name == name);
        }
        let local = name.split_once('/').map_or(name, |(_, local)| local);
        let words = |words: &[&str]| words.iter().map(ToString::to_string).collect();
        // A blocked "Check out" of a commit comes here with its whole hash.
        let commit = super::act::short(name) != name;
        if let Some(own) = own {
            let args = ["switch", END_OF_OPTIONS, &own.name];
            (words(&args), format!("On {}", own.name))
        } else if remote {
            let args = ["switch", "--create", local, "--track", END_OF_OPTIONS, name];
            (words(&args), format!("On {local}"))
        } else if tag || commit {
            let said = format!("HEAD is at {} now, on no branch", super::act::short(name));
            (words(&["switch", "--detach", END_OF_OPTIONS, name]), said)
        } else {
            (
                words(&["switch", END_OF_OPTIONS, name]),
                format!("On {name}"),
            )
        }
    }

    fn switch(&mut self, name: &str, cx: &mut Context<Self>) {
        let (args, said) = self.switch_arguments(name);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        self.plain(Some("Switching"), &args, said, cx);
    }

    /// Put the changes aside, switch, and bring them along when asked to.
    fn switch_stashed(&mut self, name: &str, bring: bool, cx: &mut Context<Self>) {
        let (args, said) = self.switch_arguments(name);
        self.stashed_around(args, name, said, bring, cx);
    }

    /// Run a switch with the changes put aside first.
    fn stashed_around(
        &mut self,
        args: Vec<String>,
        name: &str,
        said: String,
        bring: bool,
        cx: &mut Context<Self>,
    ) {
        let note = format!("Before switching to {name}");
        let stashed = Arc::new(AtomicBool::new(false));
        let stashing = stashed.clone();
        self.change(
            Some("Switching"),
            move |git| {
                // git succeeds also with nothing to put aside, and popping then
                // would take an older entry.
                let top = || git.read(&["rev-parse", "--verify", "--quiet", "refs/stash"]);
                let before = top().ok();
                git.change(&["stash", "push", "--include-untracked", "--message", &note])?;
                let put_aside = top().ok() != before;
                stashing.store(put_aside, Ordering::Relaxed);
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                if let Err(error) = git.change(&args) {
                    // Nothing happened, so all goes back as it was, the staged
                    // files too.
                    if put_aside {
                        git.change(&["stash", "pop", "--index"])?;
                    }
                    return Err(error);
                }
                if bring && put_aside {
                    git.change(&["stash", "pop"])?;
                }
                Ok(String::new())
            },
            move |this, cx| {
                let said = if bring || !stashed.load(Ordering::Relaxed) {
                    said
                } else {
                    format!("{said}. The changes are in the stash")
                };
                this.notify(said, None, cx);
            },
            cx,
        );
    }

    // Names

    pub(super) fn name_branch(
        &mut self,
        from: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.repository().is_none() {
            return;
        }
        let purpose = Purpose::Branch { from };
        let naming = Naming::new("New branch", "Create and switch", "", purpose, window, cx);
        self.show_dialog(Dialog::Name(Box::new(naming)), cx);
    }

    pub(super) fn name_branch_again(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let purpose = Purpose::RenameBranch(name.clone());
        let naming = Naming::new("Rename branch", "Rename", &name, purpose, window, cx);
        self.show_dialog(Dialog::Name(Box::new(naming)), cx);
    }

    pub(super) fn name_tag(&mut self, at: String, window: &mut Window, cx: &mut Context<Self>) {
        let naming = Naming::new("New tag", "Create", "", Purpose::Tag { at }, window, cx)
            .with_note("What it stands for, optional", window, cx);
        self.show_dialog(Dialog::Name(Box::new(naming)), cx);
    }

    pub(super) fn name_stash(&mut self, staged: bool, window: &mut Window, cx: &mut Context<Self>) {
        let nothing = self
            .status()
            .is_none_or(|status| status.is_clean() || (staged && status.staged.is_empty()));
        if nothing {
            self.notify("Nothing is changed, so there is nothing to stash", None, cx);
            return;
        }
        let naming = Naming::new(
            "Stash changes",
            "Stash",
            "",
            Purpose::Stash { staged },
            window,
            cx,
        );
        self.show_dialog(Dialog::Name(Box::new(naming)), cx);
    }

    pub(super) fn make_branch(
        &mut self,
        name: String,
        from: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let mut args = vec!["switch", "--create", &name];
        if let Some(from) = &from {
            args.extend([END_OF_OPTIONS, from]);
        }
        self.plain(None, &args, format!("On {name}"), cx);
    }

    pub(super) fn rename_branch(&mut self, old: String, new: String, cx: &mut Context<Self>) {
        let said = format!("{old} is called {new} now");
        let args = ["branch", "--move", END_OF_OPTIONS, &old, &new];
        self.plain(None, &args, said, cx);
    }

    /// With a message it is a tag that knows who made it and when.
    pub(super) fn make_tag(&mut self, name: &str, message: &str, at: &str, cx: &mut Context<Self>) {
        let said = format!("Tagged {} as {name}", super::act::short(at));
        let mut args = vec!["tag"];
        if !message.is_empty() {
            args.extend(["--annotate", "--message", message]);
        }
        args.extend([name, at]);
        self.plain(None, &args, said, cx);
    }

    pub(super) fn stash(&mut self, message: String, staged: bool, cx: &mut Context<Self>) {
        let what = if staged {
            "--staged"
        } else {
            "--include-untracked"
        };
        let mut args = vec!["stash", "push", what];
        if !message.is_empty() {
            args.extend(["--message", &message]);
        }
        self.plain(Some("Stashing"), &args, "Stashed the changes".into(), cx);
    }

    pub(super) fn name_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let naming = Naming::new("Add remote", "Add", "", Purpose::Remote, window, cx);
        self.show_dialog(Dialog::Name(Box::new(naming)), cx);
    }

    /// "origin https://..." as the dialog takes it.
    pub(super) fn add_remote(&mut self, typed: &str, cx: &mut Context<Self>) {
        if let Some((name, address)) = typed.split_once(char::is_whitespace) {
            let said = format!("Added {name}");
            self.plain(None, &["remote", "add", name, address.trim()], said, cx);
        }
    }

    pub(super) fn name_clone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = "Clone a repository";
        let naming = Naming::new(title, "Clone", "", Purpose::Clone, window, cx);
        self.show_dialog(Dialog::Name(Box::new(naming)), cx);
    }

    /// Copy a repository into the open folder, or into one that is asked for.
    pub(super) fn clone_repository(
        &mut self,
        address: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = cloned_name(&address) else {
            return;
        };
        let open = self.project.as_ref().map(|project| project.folder.clone());
        // Inside a repository another one is seldom wanted.
        let place = open.filter(|folder| !folder.join(".git").exists());
        let asking = place.is_none().then(|| self.ask_folder(window));
        let job = self.begin_working(format!("Cloning {name}"), cx);
        cx.spawn_in(window, async move |this, cx| {
            let place = match asking {
                Some(asking) => asking.await,
                None => place,
            };
            let cloned = match place {
                Some(place) => {
                    let folder = place.join(&name);
                    let watched = job.clone();
                    let work = cx.background_spawn(async move {
                        watched.run(|| Git::clone_into(&place, &address, &name))
                    });
                    Some((folder, work.await))
                }
                None => None,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.done_working(&job, cx);
                match cloned {
                    None => {}
                    Some((_, Err(_))) if job.is_stopped() => {
                        this.notify("Stopped cloning", None, cx);
                    }
                    Some((_, Err(error))) => this.refused(error, cx),
                    Some((folder, Ok(_))) => this.cloned(folder, window, cx),
                }
            });
        })
        .detach();
    }

    fn cloned(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let here = self
            .project
            .as_ref()
            .is_some_and(|project| folder.starts_with(&project.folder));
        if !here {
            self.open_folder(folder, window, cx);
            return;
        }
        if let Some(project) = &mut self.project {
            project.tree.refresh();
        }
        self.find_repositories(cx);
        self.list_files(cx);
        let name = crate::files::name_of(&folder);
        self.notify(format!("Cloned {name}"), None, cx);
    }

    /// Add a file to the `.gitignore` of its repository.
    pub(super) fn ignore(&mut self, name: &str, cx: &mut Context<Self>) {
        let path = self.root().join(".gitignore");
        // As bytes: the file may be in any encoding.
        let written = match std::fs::read(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            known => {
                let mut bytes = known.unwrap_or_default();
                if bytes.last().is_some_and(|last| *last != b'\n') {
                    bytes.push(b'\n');
                }
                bytes.extend(format!("/{}\n", ignore_pattern(name)).bytes());
                std::fs::write(&path, bytes)
            }
        };
        if let Err(e) = written {
            let why = crate::files::disk::reason(&e);
            self.notify(format!("Couldn't write .gitignore: {why}"), None, cx);
        }
        self.reread_files(cx);
        self.look(cx);
    }

    // Remotes

    /// The remote of the current branch, or the only one there is.
    fn main_remote(&self) -> String {
        let of_branch = self
            .status()
            .and_then(|status| status.upstream.as_deref())
            .and_then(|upstream| upstream.split_once('/'))
            .map(|(remote, _)| remote.to_string());
        of_branch
            .or_else(|| self.refs()?.remotes.first().cloned())
            .unwrap_or_else(|| "origin".into())
    }

    pub(super) fn has_remote(&mut self, cx: &mut Context<Self>) -> bool {
        let has = self.refs().is_some_and(|refs| !refs.remotes.is_empty());
        if !has && self.repository().is_some() {
            self.notify("This repository has no remote", None, cx);
        }
        has
    }

    pub(super) fn fetch(&mut self, cx: &mut Context<Self>) {
        if self.has_remote(cx) {
            self.last_fetch = Instant::now();
            let args = fetch_arguments(config::settings(cx));
            self.plain(Some("Fetching"), &args, "Fetched".into(), cx);
        }
    }

    /// Fetch every repository without being asked, as often as the settings
    /// say. A failure is only logged: without a network it would come back
    /// every few minutes.
    pub(super) fn maybe_fetch(&mut self, cx: &mut Context<Self>) {
        let every = config::settings(cx).fetch_seconds;
        let due = self.last_fetch.elapsed() >= Duration::from_secs(u64::from(every));
        if every == 0 || !due || self.working.is_some() {
            return;
        }
        self.last_fetch = Instant::now();
        let wanted: Vec<Git> = self
            .repositories()
            .iter()
            .filter(|repository| !repository.refs.remotes.is_empty())
            .map(|repository| repository.git.clone())
            .collect();
        let args = fetch_arguments(config::settings(cx));
        let mut turns: Vec<Vec<Git>> = vec![Vec::new(); FETCHES];
        for (index, git) in wanted.into_iter().enumerate() {
            turns[index % FETCHES].push(git);
        }
        for turn in turns.into_iter().filter(|turn| !turn.is_empty()) {
            let args = args.clone();
            cx.spawn(async move |this, cx| {
                for git in turn {
                    let root = git.root.clone();
                    let args = args.clone();
                    let begun = this.update(cx, |this, cx| {
                        this.begin_busy(Busy::Remote, &root, cx);
                    });
                    if begun.is_err() {
                        return;
                    }
                    let fetched = cx
                        .background_spawn(async move {
                            Job::within(FETCH_LIMIT)
                                .run(|| git.change(&args))
                                .inspect_err(|error| log::info!("{}", error.logged()))
                                .is_ok()
                        })
                        .await;
                    let looked = this.update(cx, |this, cx| {
                        this.end_busy(Busy::Remote, &root, cx);
                        if fetched {
                            this.look_at(vec![root], cx);
                        }
                    });
                    if looked.is_err() {
                        return;
                    }
                }
            })
            .detach();
        }
    }

    pub(super) fn pull(&mut self, cx: &mut Context<Self>) {
        if !self.has_remote(cx) {
            return;
        }
        if self
            .status()
            .is_some_and(|status| status.upstream.is_none())
        {
            self.notify("This branch follows no branch on the remote", None, cx);
            return;
        }
        let flag = config::settings(cx).pull.flag();
        self.plain(
            Some("Pulling"),
            &["pull", "--no-edit", flag],
            "Pulled".into(),
            cx,
        );
    }

    pub(super) fn push(&mut self, cx: &mut Context<Self>) {
        if !self.has_remote(cx) {
            return;
        }
        let Some(status) = self.status() else {
            return;
        };
        match (&status.branch, &status.upstream) {
            (None, _) => self.notify(
                "HEAD is on no branch, so there is nothing to push",
                None,
                cx,
            ),
            (Some(branch), None) => {
                let act = Act::PushBranch(branch.clone());
                self.run_git_act(act, cx);
            }
            (Some(_), Some(_)) => {
                let said = match status.ahead {
                    0 => "The remote has everything already".to_string(),
                    1 => "Pushed 1 commit".into(),
                    count => format!("Pushed {count} commits"),
                };
                let args = push_arguments(config::settings(cx));
                self.plain(Some("Pushing"), &args, said, cx);
            }
        }
    }

    /// The branch of the remote that a push writes, and the commit it was at
    /// when it was last heard of.
    pub(super) fn push_target(&self) -> Option<(String, String)> {
        let git = self.repository()?;
        let read = |args: &[&str]| Some(git.read(args).ok()?.trim().to_string());
        let tracking = read(&["rev-parse", "--symbolic-full-name", "@{push}"])?;
        // The name of a remote can have slashes, the longest one that fits is it.
        let branch = self
            .refs()?
            .remotes
            .iter()
            .filter_map(|remote| tracking.strip_prefix(&format!("refs/remotes/{remote}/")))
            .min_by_key(|branch| branch.len())?;
        let commit = read(&["rev-parse", "--verify", &tracking])?;
        Some((format!("refs/heads/{branch}"), commit))
    }

    /// Commits of the remote that a force push would drop.
    pub(super) fn commits_to_overwrite(&self, theirs: &str) -> Vec<String> {
        let Some(git) = self.repository() else {
            return Vec::new();
        };
        let range = format!("HEAD..{theirs}");
        git.read(&["log", "--format=%h %s", "--max-count=200", &range])
            .map(|text| text.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    /// Commits the branch would leave behind by moving to `hash`.
    pub(super) fn commits_after(&self, hash: &str) -> Vec<String> {
        let Some(git) = self.repository() else {
            return Vec::new();
        };
        let count = format!("--max-count={}", crate::git::log::PAGE);
        let range = format!("{hash}..HEAD");
        git.read(&["log", "--format=%h %s", &count, &range])
            .map(|text| text.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }
}

/// Repositories fetched at the same time when nobody asked for it.
const FETCHES: usize = 4;

/// The commands that talk to a server.
const REMOTE: [&str; 3] = ["fetch", "pull", "push"];

/// A server that doesn't answer would keep a quiet fetch waiting for ever.
const FETCH_LIMIT: Duration = Duration::from_secs(600);

/// A name as a pattern of `.gitignore` that means this file and no other:
/// `[id].vue` as it stands would leave out `d.vue`.
fn ignore_pattern(name: &str) -> String {
    let kept = name.trim_end_matches(' ');
    let mut pattern = String::with_capacity(name.len());
    for letter in kept.chars() {
        if matches!(letter, '\\' | '*' | '?' | '[') {
            pattern.push('\\');
        }
        pattern.push(letter);
    }
    pattern.push_str(&"\\ ".repeat(name.len() - kept.len()));
    pattern
}

pub(super) fn push_arguments(settings: &Settings) -> Vec<&'static str> {
    let mut args = vec!["push"];
    args.extend(settings.push_tags.then_some("--follow-tags"));
    args
}

/// Tags that are gone from the server go as well when pruning is on.
fn fetch_arguments(settings: &Settings) -> Vec<&'static str> {
    let mut args = vec!["fetch", "--all", "--quiet"];
    if settings.prune {
        args.push("--prune");
    }
    if settings.prune && settings.prune_tags {
        args.push("--prune-tags");
    }
    args
}

/// The folder a repository is copied to: the last part of its address.
pub(super) fn cloned_name(address: &str) -> Option<String> {
    let address = address.trim().trim_end_matches(['/', '\\']);
    if address.contains(char::is_whitespace) {
        return None;
    }
    let (_, name) = address.rsplit_once(['/', '\\', ':'])?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    (!name.is_empty()).then(|| name.to_string())
}

/// The branch or tag a refused "git switch" was about.
fn switched_to(command: &str) -> Option<String> {
    let rest = command.strip_prefix("git switch ")?;
    rest.rsplit(' ').next().map(str::to_string)
}

/// What a refused "git switch" leads on to: the title of the question and what
/// its two buttons do. A new branch that was to be made is still made.
fn way_out(command: &str) -> Option<(String, Act, Act)> {
    let words: Vec<&str> = command.split(' ').collect();
    if let ["git", "switch", "--create", name, END_OF_OPTIONS, from] = words[..] {
        let create = |bring| Act::CreateStashed(name.into(), from.into(), bring);
        return Some((format!("Create {name}"), create(true), create(false)));
    }
    let name = switched_to(command)?;
    let title = format!("Switch to {}", super::act::short(&name));
    let switch = |bring| Act::SwitchStashed(name.clone(), bring);
    Some((title, switch(true), switch(false)))
}

/// The files git names when a switch would write over them.
fn overwritten(said: &str) -> Vec<String> {
    said.lines()
        .filter_map(|line| line.strip_prefix('\t'))
        .map(|name| name.trim().to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn a_name_on_the_ignore_list_is_no_pattern() {
        assert_eq!(ignore_pattern("pages/[id].vue"), r"pages/\[id].vue");
        assert_eq!(ignore_pattern(r"a*b?c\d"), r"a\*b\?c\\d");
        assert_eq!(ignore_pattern("notes  "), r"notes\ \ ");
        assert_eq!(ignore_pattern("src/"), "src/");
    }

    #[test]
    fn a_copy_is_called_by_the_end_of_its_address() {
        let name = |address: &str| cloned_name(address);
        assert_eq!(
            name("https://github.com/iryna/harbor.git").unwrap(),
            "harbor"
        );
        assert_eq!(name("git@github.com:harbor.git").unwrap(), "harbor");
        assert_eq!(name(r"C:\work\harbor\").unwrap(), "harbor");
        assert_eq!(name("harbor"), None);
        assert_eq!(name("https://a b/c"), None);
        assert_eq!(name("https://x/.git"), None);
    }

    #[test]
    fn tags_go_along_with_a_push_when_the_setting_says_so() {
        let mut settings = Settings::default();
        assert_eq!(push_arguments(&settings), ["push"]);
        settings.push_tags = true;
        assert_eq!(push_arguments(&settings), ["push", "--follow-tags"]);
    }

    #[test]
    fn a_refused_switch_tells_where_to_and_what_is_in_the_way() {
        assert_eq!(
            switched_to("git switch rework/store").unwrap(),
            "rework/store"
        );
        let tracked = "git switch --create store --track origin/store";
        assert_eq!(switched_to(tracked).unwrap(), "origin/store");
        assert_eq!(switched_to("git merge x"), None);
        // unslop-allow: the words are those of git
        let said = "error: Your local changes to the following files would be overwritten by checkout:\n\tsrc/a.rs\n\tb.rs\nPlease commit";
        assert_eq!(overwritten(said), ["src/a.rs", "b.rs"]);
    }

    #[test]
    fn a_refused_new_branch_is_asked_about_as_a_new_one() {
        let refused = "git switch --create aside --end-of-options main";
        let (title, then, other) = way_out(refused).unwrap();
        assert_eq!(title, "Create aside");
        let create = |bring| Act::CreateStashed("aside".into(), "main".into(), bring);
        assert_eq!((then, other), (create(true), create(false)));
        let tracked = "git switch --create store --track --end-of-options origin/store";
        let (title, ..) = way_out(tracked).unwrap();
        assert_eq!(title, "Switch to origin/store");
        assert_eq!(way_out("git merge x"), None);
    }

    #[test]
    fn a_fetch_leaves_tags_alone_until_it_is_told_otherwise() {
        let mut settings = Settings::default();
        assert_eq!(
            fetch_arguments(&settings),
            ["fetch", "--all", "--quiet", "--prune"]
        );
        settings.prune_tags = true;
        assert!(fetch_arguments(&settings).contains(&"--prune-tags"));
        settings.prune = false;
        assert_eq!(fetch_arguments(&settings), ["fetch", "--all", "--quiet"]);
    }
}

//! The menus of a repository (spec 8.7), in the groups of VS Code.

use super::Workbench;
use super::act::Act;
use super::command::{Cmd, Do, Run};
use super::commit::{After, How, Takes};
use super::files_view::{SEARCH_HERE, TERMINAL_HERE};
use super::palette::Offer;
use crate::git::Operation;
use crate::git::refs::Refs;
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::*;

/// More tags than this stand in a list to choose from and not in the menu.
const MOST_TAGS: usize = 25;

fn act(act: Act) -> Box<Do> {
    Box::new(Do(act))
}

fn run(cmd: Cmd) -> Box<Run> {
    Box::new(Run(cmd))
}

/// The ways to commit that belong to the arrow of the button.
pub(super) fn commit_ways() -> NativeMenu {
    let how = How::default();
    let then = |after: After| act(Act::Commit(How { after, ..how }));
    NativeMenu::new()
        .menu("Commit", act(Act::Commit(how)))
        .menu(
            "Commit (amend)",
            act(Act::Commit(How { amend: true, ..how })),
        )
        .menu("Commit and push", then(After::Push))
        .menu("Commit and sync", then(After::Sync))
        .separator()
        .menu("Undo last commit", act(Act::UndoCommit))
}

fn commits(operation: bool) -> NativeMenu {
    let usual = How::default();
    let groups = [
        ("", usual),
        (
            " (amend)",
            How {
                amend: true,
                ..usual
            },
        ),
        (
            " (signed off)",
            How {
                sign_off: true,
                ..usual
            },
        ),
    ];
    let kinds = [
        ("Commit", Takes::Usual),
        ("Commit staged", Takes::Staged),
        ("Commit all", Takes::All),
    ];
    let mut menu = NativeMenu::new();
    for (group, how) in groups {
        for (what, takes) in kinds {
            let how = How { takes, ..how };
            menu = menu.menu(format!("{what}{group}"), act(Act::Commit(how)));
        }
        if group.is_empty() {
            menu = menu
                .menu("Undo last commit", act(Act::UndoCommit))
                .menu_with_disabled("Abort the operation", !operation, run(Cmd::AbortOperation));
        }
        if !group.contains("signed") {
            menu = menu.separator();
        }
    }
    menu
}

fn changes() -> NativeMenu {
    NativeMenu::new()
        .menu("Stage all", run(Cmd::StageAll))
        .menu("Unstage all", run(Cmd::UnstageAll))
        .menu("Discard all", act(Act::DiscardAll))
}

fn ways(refs: &Refs) -> NativeMenu {
    let from = |remote: &String| remote.clone();
    let mut push = NativeMenu::new();
    let mut fetch = NativeMenu::new();
    for remote in &refs.remotes {
        push = push.menu(remote.clone(), act(Act::PushTo(from(remote))));
        fetch = fetch.menu(remote.clone(), act(Act::FetchFrom(from(remote))));
    }
    let menu = NativeMenu::new()
        .menu("Sync", act(Act::Sync))
        .separator()
        .menu("Pull", run(Cmd::Pull))
        .menu("Pull (rebase)", act(Act::PullRebase))
        .separator()
        .menu("Push", run(Cmd::Push))
        .menu("Push (force)...", act(Act::ForcePush))
        .menu("Push the tags", act(Act::PushTags))
        .separator()
        .menu("Fetch", run(Cmd::Fetch));
    if refs.remotes.len() > 1 {
        menu.submenu("Push to", push).submenu("Fetch from", fetch)
    } else {
        menu
    }
}

fn branches(current: Option<&String>) -> NativeMenu {
    let menu = NativeMenu::new()
        .menu("Compare with a branch...", run(Cmd::CompareBranches))
        .separator()
        .menu("Merge into this one...", run(Cmd::MergeBranch))
        .menu("Merge with a merge commit...", run(Cmd::MergeCommit))
        .menu("Rebase this one onto...", run(Cmd::RebaseBranch))
        .menu("Interactive rebase...", run(Cmd::RebaseList))
        .menu("Cherry-pick a commit...", run(Cmd::CherryPick))
        .separator()
        .menu("Create...", run(Cmd::NewBranch))
        .menu("Create from...", run(Cmd::NewBranchFrom));
    let menu = match current {
        Some(branch) => menu
            .menu("Rename this one...", act(Act::RenameBranch(branch.clone())))
            .menu("Publish this one", act(Act::PushBranch(branch.clone()))),
        None => menu,
    };
    menu.menu("Delete...", run(Cmd::DeleteBranch))
}

fn remotes(refs: &Refs) -> NativeMenu {
    let mut remove = NativeMenu::new();
    for remote in &refs.remotes {
        remove = remove.menu(remote.clone(), act(Act::RemoveRemote(remote.clone())));
    }
    let menu = NativeMenu::new().menu("Add...", act(Act::AddRemote));
    if refs.remotes.is_empty() {
        menu
    } else {
        menu.submenu("Remove", remove)
    }
}

fn stashes(refs: &Refs) -> NativeMenu {
    let menu = NativeMenu::new()
        .menu("Stash...", run(Cmd::Stash))
        .menu("Stash what is staged...", act(Act::StashStaged));
    if refs.stash.is_empty() {
        return menu;
    }
    let menu = menu
        .separator()
        .menu("Apply the latest", act(Act::StashApply(0)))
        .menu("Pop the latest", run(Cmd::StashPop))
        .separator();
    let entries = refs.stash.iter().enumerate();
    entries.fold(menu, |menu, (index, point)| {
        let entry = NativeMenu::new()
            .menu("Pop", act(Act::StashPop(index)))
            .menu("Apply and keep", act(Act::StashApply(index)))
            .menu("Drop...", act(Act::StashDrop(index)));
        menu.submenu(point.text.clone(), entry)
    })
}

fn tags(refs: &Refs) -> NativeMenu {
    let menu = NativeMenu::new().menu("Create...", act(Act::TagAt("HEAD".into())));
    if refs.tags.len() > MOST_TAGS {
        return menu
            .separator()
            .menu("Check out...", act(Act::Offer(Offer::CheckOutTags)))
            .menu("Push...", act(Act::Offer(Offer::PushTags)))
            .menu("Delete...", act(Act::Offer(Offer::DeleteTags)));
    }
    let entries = refs.tags.iter().map(|tag| {
        let entry = NativeMenu::new()
            .menu("Check out", act(Act::CheckOut(tag.name.clone())))
            .menu("Push", act(Act::PushTag(tag.name.clone())))
            .menu("Delete...", act(Act::DeleteTag(tag.name.clone())));
        (tag.name.clone(), entry)
    });
    let menu = if refs.tags.is_empty() {
        menu
    } else {
        menu.separator()
    };
    entries.fold(menu, |menu, (name, entry)| menu.submenu(name, entry))
}

impl Workbench {
    /// What can be done about a merge or a rebase that waits.
    pub(super) fn operation_menu(
        &self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(status) = self.status() else {
            return;
        };
        let is_merge = status.operation == Some(Operation::Merge);
        let has_list = status.step.as_ref().is_some_and(|step| step.has_list);
        let menu = NativeMenu::new().menu_with_disabled(
            "Continue",
            !status.conflicts.is_empty(),
            run(Cmd::ContinueOperation),
        );
        let menu = if is_merge {
            menu
        } else {
            menu.menu("Leave this commit out", run(Cmd::SkipOperation))
        };
        let menu = if has_list {
            menu.menu("Edit the rest of the list...", run(Cmd::EditRebase))
        } else {
            menu
        };
        menu.separator()
            .menu("Abort...", run(Cmd::AbortOperation))
            .show(at, window, cx);
    }

    /// Everything about the current repository.
    pub(super) fn repository_menu(
        &self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let refs = self.refs().cloned().unwrap_or_default();
        let status = self.status();
        let current = status.and_then(|status| status.branch.as_ref());
        let waits = status.is_some_and(|status| status.operation.is_some());
        let root = self.root();
        NativeMenu::new()
            .menu("Pull", run(Cmd::Pull))
            .menu("Push", run(Cmd::Push))
            .menu("Fetch", run(Cmd::Fetch))
            .menu("Check out...", run(Cmd::SwitchBranch))
            .menu("Undo last commit", act(Act::UndoCommit))
            .separator()
            .submenu("Commit", commits(waits))
            .submenu("Changes", changes())
            .submenu("Pull, push", ways(&refs))
            .submenu("Branch", branches(current))
            .submenu("Remote", remotes(&refs))
            .submenu("Stash", stashes(&refs))
            .submenu("Tags", tags(&refs))
            .separator()
            .menu("Git Graph", run(Cmd::History))
            .menu("Reflog", run(Cmd::Reflog))
            .menu(SEARCH_HERE, act(Act::SearchIn(vec![root.clone()])))
            .menu(TERMINAL_HERE, act(Act::Terminal(root)))
            .separator()
            .menu("Clone a repository...", run(Cmd::Clone))
            .menu("Show git output", run(Cmd::GitOutput))
            .show(at, window, cx);
    }
}

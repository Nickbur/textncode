//! Commands that are about something: a file of the tree, a branch, a commit.
//! The menus and dialogs send them; [`Workbench::act`] runs them.

use super::Workbench;
use super::commit::How;
use super::compare_view::{Given, Loose};
use super::dialogs::{Dialog, Question};
use super::diff_sides::Source;
use super::history_filter::Narrow;
use super::palette::Offer;
use super::reviewing::Stop;
use super::versions::Subject;
use crate::git::log::PAGE;
use crate::settings::TreeOrder;
use crate::text::encoding::{Charset, LineEnding};
use gpui_kit::*;
use std::path::PathBuf;

/// How far a reset goes (spec 8.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reset {
    Soft,
    Mixed,
    Hard,
}

impl Reset {
    pub fn flag(self) -> &'static str {
        match self {
            Reset::Soft => "--soft",
            Reset::Mixed => "--mixed",
            Reset::Hard => "--hard",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    // Files
    Open(PathBuf),
    OpenAll(Vec<PathBuf>),
    OpenAside(PathBuf),
    OpenFolderAside(PathBuf),
    NewFile(PathBuf),
    NewFolder(PathBuf),
    Rename(PathBuf),
    /// Onto the clipboard of the system.
    CutFiles(Vec<PathBuf>),
    CopyFiles(Vec<PathBuf>),
    /// Into a folder, or into the folder of a file.
    PasteInto(PathBuf),
    /// A copy beside each.
    Duplicate(Vec<PathBuf>),
    /// Two or three files or folders, from the left (spec 18.1).
    Compare(Vec<PathBuf>),
    /// Two sides, one of them a text without a file.
    CompareGiven(Vec<Given>),
    ChooseForComparing(PathBuf),
    CompareWithChosen(PathBuf),
    /// The same for a tab, which may have no file.
    ChooseTab(u64),
    CompareTab(u64),
    CompareWithClipboard(u64),
    /// A side of the section by something else than a path.
    FillSide(usize, Loose),
    // A comparison of folders, by the number of its tab
    CompareOpen(u64),
    /// From one side to another.
    CompareCopy(u64, usize, usize),
    /// Asks first, then makes the second side like the first: the picked
    /// rows, or everything with `true`.
    CompareAlike(u64, usize, usize, bool),
    CompareAlikeNow(u64, usize, usize, bool),
    CompareDelete(u64, usize),
    CompareReveal(u64, usize),
    Delete(Vec<PathBuf>),
    /// Past the bin, which didn't take it.
    DeleteForGood(Vec<PathBuf>),
    /// Into a folder.
    Move(Vec<PathBuf>, PathBuf),
    Reveal(PathBuf),
    Terminal(PathBuf),
    /// Open the search with these folders and files filled in.
    SearchIn(Vec<PathBuf>),
    /// The folder of a `package.json` and one of its scripts.
    RunScript(PathBuf, String),
    /// A Markdown file as it reads; `true` beside its text.
    Preview(PathBuf, bool),
    Copy(String),
    ShowIgnored,
    ShowOpenFiles,
    SortTree(TreeOrder),
    ShowInTree(PathBuf),
    // Tabs, by their number
    CloseOthers(u64),
    CloseRight(u64),
    KeepTab(u64),
    MoveTab(u64),
    TabToWindow(u64),
    /// Put in the replacements that were worked out for a large file.
    ReplaceFar(u64),
    /// The result of a merge, over what another program wrote.
    SaveMergeOver(u64),
    // How the open file is read and saved
    SaveWith(Charset),
    ReopenWith(Charset),
    Ending(LineEnding),
    Language(&'static str),
    Indent(bool, usize),
    // Changes
    ShowChange(String),
    ShowStaged(String),
    Stage(Vec<String>),
    Unstage(Vec<String>),
    Discard(Vec<String>),
    DiscardAll,
    ResolveOurs(Vec<String>),
    ResolveTheirs(Vec<String>),
    /// Mark changed files as viewed, or take the marks away.
    View(Vec<Stop>, bool),
    /// Choose the branch a file of the current repository is compared with.
    ChooseBranchForFile(String),
    /// The file that was asked about, as a branch has it.
    FileInBranch(String),
    /// The branch one is on against another one.
    CompareWithBranch(String),
    /// Another branch on a side of an open comparison, by its tab.
    BetweenFrom(u64, String),
    BetweenTo(u64, String),
    /// Add a file to `.gitignore`.
    Ignore(String),
    Commit(How),
    UndoCommit,
    Sync,
    Merge(String),
    // Branches and tags
    Switch(String),
    /// With the changes put aside first; `true` brings them along.
    SwitchStashed(String, bool),
    BranchFrom(String),
    /// The same for a new branch and where it begins.
    CreateStashed(String, String, bool),
    RenameBranch(String),
    DeleteBranch(String),
    ForceDeleteBranch(String),
    MergeBranch(String),
    /// With a commit of its own even when none is needed.
    MergeCommit(String),
    RebaseOnto(String),
    /// With the list of commits to edit first.
    RebaseAsking(String),
    /// The same from a commit of the branch on, with it.
    RebaseFrom(String),
    TagAt(String),
    DeleteTag(String),
    PushTag(String),
    PushBranch(String),
    PushTags,
    PushTo(String),
    FetchFrom(String),
    PullRebase,
    AddRemote,
    RemoveRemote(String),
    ForcePush,
    /// The same as it was asked about: the lease names the remote branch and
    /// the commit it was at then. `None` without a branch to write over.
    ForcePushOver(Option<String>),
    StashStaged,
    StashApply(usize),
    StashPop(usize),
    StashDrop(usize),
    // Commits
    CherryPick(String),
    Revert(String),
    Reset(String, Reset),
    CheckOut(String),
    /// One of the filters of the graph.
    Narrow(Narrow),
    ChooseAuthor,
    ChooseDays,
    ChoosePath,
    /// Open a list to choose from.
    Offer(Offer),
    ShowInGraph(String),
    /// What a commit did to a file.
    ShowCommitted(String, String),
    FileHistory(String),
    /// The same by the place of the file, which may be in no repository.
    HistoryOf(PathBuf),
    /// A copy by its number, and the file it was taken of.
    OpenEarlier(u64, PathBuf),
    RestoreEarlier(u64, PathBuf),
    FolderHistory(PathBuf),
    /// A commit and the name of a file in it.
    OpenVersion(String, String),
    RestoreVersion(String, String),
    AbortOperation,
}

impl Workbench {
    /// Run `act`. One that loses something asks first; the dialog's button
    /// calls [`Workbench::act_now`].
    pub(super) fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match self.question(&act, cx) {
            Some(question) => self.show_dialog(Dialog::Ask(Box::new(question)), cx),
            None => self.act_now(act, window, cx),
        }
    }

    /// What has to be asked before `act`, with everything it would touch.
    fn question(&self, act: &Act, cx: &App) -> Option<Question> {
        let settings = super::config::settings(cx);
        let ask = |title: &str, text: String, accept: &'static str| Question {
            title: title.to_string(),
            text,
            items: Vec::new(),
            accept,
            typed: None,
            danger: true,
            tick: None,
            other: None,
            then: act.clone(),
        };
        match act {
            Act::CompareAlike(id, from, to, whole) => self.ask_alike(*id, *from, *to, *whole),
            Act::Delete(paths) if settings.confirm_delete => Some(Question {
                items: self.several(paths),
                ..ask(
                    "Delete",
                    format!("{} to the {}.", going(paths), trash_name()),
                    "Delete",
                )
            }),
            Act::Move(paths, folder) if settings.confirm_move => Some(Question {
                danger: false,
                items: self.several(paths),
                ..ask(
                    "Move",
                    format!("{} to {}.", going(paths), crate::files::name_of(folder)),
                    "Move",
                )
            }),
            Act::Discard(names) if settings.confirm_discard => {
                let untracked = self.untracked();
                let only_new = names.iter().all(|name| untracked.contains(name.as_str()));
                let question = if only_new {
                    ask(
                        "Delete files",
                        "git has no copy of these files. Undo brings them back until the window is closed.".into(),
                        "Delete",
                    )
                } else {
                    ask(
                        "Discard changes",
                        "These files go back to how they were staged or committed. Undo brings them back until the window is closed.".into(),
                        "Discard",
                    )
                };
                Some(Question {
                    items: names.clone(),
                    ..question
                })
            }
            Act::Reset(hash, Reset::Hard) => {
                let ahead = self.commits_after(hash);
                let branch = self.status().and_then(|status| status.branch.clone());
                let named = branch.clone().unwrap_or_else(|| "HEAD".into());
                let count = match ahead.len() {
                    PAGE => format!("at least {PAGE} commits"),
                    1 => "1 commit".into(),
                    count => format!("{count} commits"),
                };
                let text = if ahead.is_empty() {
                    format!(
                        "{named} moves to {}. Uncommitted changes are lost.",
                        short(hash)
                    )
                } else {
                    format!(
                        "{named} moves back to {} past {count}. Uncommitted changes are lost; the commits stay reachable from the reflog.",
                        short(hash)
                    )
                };
                Some(Question {
                    typed: branch.filter(|_| settings.typed_reset && !ahead.is_empty()),
                    items: ahead,
                    ..ask("Reset, hard", text, "Reset")
                })
            }
            Act::Sync if settings.confirm_sync => Some(Question {
                danger: false,
                ..ask(
                    "Sync",
                    "The commits of the server come here, and then yours go there.".into(),
                    "Sync",
                )
            }),
            Act::UndoCommit => {
                let warning = self.undo_commit_warning()?;
                Some(ask("Undo last commit", warning, "Undo it"))
            }
            Act::RemoveRemote(name) => Some(ask(
                "Remove remote",
                format!(
                    "{name} and its branches disappear from here. The server keeps everything."
                ),
                "Remove",
            )),
            Act::RestoreVersion(rev, name) => Some(Question {
                danger: false,
                ..ask(
                    "Go back to this version",
                    format!(
                        "{} gets the text it had in {}. Undo brings the present one back.",
                        crate::files::name_of(std::path::Path::new(name)),
                        short(rev)
                    ),
                    "Go back",
                )
            }),
            Act::RestoreEarlier(_, path) => Some(Question {
                danger: false,
                ..ask(
                    "Go back to this version",
                    format!(
                        "{} gets what this copy holds. Undo brings the present text back.",
                        crate::files::name_of(path)
                    ),
                    "Go back",
                )
            }),
            Act::ForcePush => {
                // A fetch in the meantime must not widen what is written over.
                let seen = self.push_target();
                let lost = seen
                    .as_ref()
                    .map(|(_, commit)| self.commits_to_overwrite(commit))
                    .unwrap_or_default();
                let text = match &seen {
                    None => {
                        "git knows no branch on the remote to write over, so this pushes only what takes nothing away."
                    }
                    Some(_) if lost.is_empty() => {
                        "The branch on the remote is replaced with yours, unless somebody pushed to it since the last fetch."
                    }
                    Some(_) => {
                        "These commits disappear from the remote, unless somebody pushed since the last fetch; then nothing happens."
                    }
                };
                let lease =
                    seen.map(|(branch, commit)| format!("--force-with-lease={branch}:{commit}"));
                Some(Question {
                    items: lost,
                    then: Act::ForcePushOver(lease),
                    ..ask("Force push", text.to_string(), "Force push")
                })
            }
            Act::DeleteBranch(name) => Some(Question {
                tick: Some((
                    "Even if its commits are nowhere else",
                    settings.force_branch,
                )),
                ..ask(
                    "Delete branch",
                    format!("{name} is deleted here; a copy on the remote stays."),
                    "Delete",
                )
            }),
            Act::ForceDeleteBranch(name) => Some(ask(
                "Delete unmerged branch",
                format!(
                    "{name} has commits no other branch has. They stay reachable only from the reflog."
                ),
                "Delete anyway",
            )),
            Act::DeleteTag(name) => Some(ask(
                "Delete tag",
                format!("{name} is deleted here; a copy on the remote stays."),
                "Delete",
            )),
            Act::StashDrop(index) => Some(ask(
                "Drop stash",
                format!("stash@{{{index}}} and its changes are deleted."),
                "Drop",
            )),
            Act::RebaseOnto(name) => Some(Question {
                danger: false,
                ..ask(
                    "Rebase",
                    format!(
                        "The commits of {} are written again on top of {}.",
                        self.status()
                            .map(crate::git::status::Status::head)
                            .unwrap_or_default(),
                        short(name)
                    ),
                    "Rebase",
                )
            }),
            Act::AbortOperation => {
                let operation = self.status().and_then(|status| status.operation)?;
                Some(ask(
                    "Abort",
                    format!(
                        "The {} is called off and the files go back to how they were before it.",
                        operation.name()
                    ),
                    "Abort",
                ))
            }
            _ => None,
        }
    }

    /// The names below a question about several files; one is in its text.
    pub(super) fn several(&self, paths: &[PathBuf]) -> Vec<String> {
        if paths.len() < 2 {
            return Vec::new();
        }
        let root = self.project.as_ref().map(|project| &project.folder);
        let name = |path: &PathBuf| match root {
            Some(root) => crate::files::relative(root, path),
            None => crate::files::name_of(path),
        };
        paths.iter().map(name).collect()
    }

    pub(super) fn act_now(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Open(path) => self.open(&path, false, window, cx),
            Act::OpenAll(paths) => self.open_all(&paths, window, cx),
            Act::OpenAside(path) => self.open_aside(&path, window, cx),
            Act::OpenFolderAside(folder) => super::open_window(vec![folder], cx),
            Act::NewFile(folder) => self.name_new(folder, false, window, cx),
            Act::NewFolder(folder) => self.name_new(folder, true, window, cx),
            Act::Rename(path) => self.rename(path, window, cx),
            Act::CutFiles(paths) => self.put_on_clipboard(paths, true, window, cx),
            Act::CopyFiles(paths) => self.put_on_clipboard(paths, false, window, cx),
            Act::PasteInto(place) => self.paste_into(&place, window, cx),
            Act::Duplicate(paths) => self.carry(paths, None, false, cx),
            Act::Compare(sides) => self.start_compare(sides, window, cx),
            Act::CompareGiven(sides) => self.compare_given(sides, window, cx),
            Act::ChooseForComparing(path) => self.choose_for_comparing(Given::Path(path), cx),
            Act::CompareWithChosen(path) => {
                self.compare_with_chosen(Given::Path(path), window, cx);
            }
            Act::ChooseTab(id) => {
                if let Some(side) = self.given_of_tab(id, cx) {
                    self.choose_for_comparing(side, cx);
                }
            }
            Act::CompareTab(id) => {
                if let Some(side) = self.given_of_tab(id, cx) {
                    self.compare_with_chosen(side, window, cx);
                }
            }
            Act::CompareWithClipboard(id) => self.compare_with_clipboard(id, window, cx),
            Act::FillSide(side, loose) => self.fill_loose(side, loose, window, cx),
            Act::CompareOpen(id) => self.open_picked(id, window, cx),
            Act::CompareCopy(id, from, to) => self.copy_across(id, from, to, cx),
            Act::CompareAlike(id, from, to, whole) | Act::CompareAlikeNow(id, from, to, whole) => {
                self.make_alike(id, from, to, whole, cx);
            }
            Act::CompareDelete(id, side) => {
                let paths = self.picked_on(id, side);
                if !paths.is_empty() {
                    self.act(Act::Delete(paths), window, cx);
                }
            }
            Act::CompareReveal(id, side) => {
                if let Some(path) = self.picked_on(id, side).first() {
                    cx.reveal_path(path);
                }
            }
            Act::Delete(paths) => self.delete(paths, cx),
            Act::DeleteForGood(paths) => self.delete_for_good(paths, cx),
            Act::Move(paths, folder) => drop(self.move_all(paths, &folder, cx)),
            Act::Terminal(folder) => self.open_terminal(&folder, None, cx),
            Act::SearchIn(places) => self.search_in(&places, window, cx),
            Act::RunScript(folder, name) => self.run_script(&folder, &name, cx),
            Act::Preview(path, aside) => self.show_preview(&path, aside, window, cx),
            Act::Reveal(path) => cx.reveal_path(&path),
            Act::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Act::ShowIgnored => self.toggle_ignored(cx),
            Act::ShowOpenFiles => {
                super::config::update(cx, |settings| settings.open_files = !settings.open_files);
            }
            Act::SortTree(order) => {
                super::config::update(cx, |settings| settings.tree_order = order);
            }
            Act::ShowInTree(path) => self.show_in_tree(&path, cx),
            Act::CloseOthers(id) => self.close_others(id, window, cx),
            Act::CloseRight(id) => self.close_right(id, window, cx),
            Act::KeepTab(id) => self.keep_tab(id, cx),
            Act::MoveTab(id) => self.move_tab(id, window, cx),
            Act::TabToWindow(id) => self.tab_to_window(id, window, cx),
            Act::ReplaceFar(id) => self.replace_now(id, cx),
            Act::SaveMergeOver(id) => self.save_merge_over(id, cx),
            Act::SaveWith(charset) => self.save_with(charset, window, cx),
            Act::ReopenWith(charset) => self.reopen_with(charset, window, cx),
            Act::Ending(ending) => self.set_ending(ending, cx),
            Act::Language(name) => self.set_language(name, cx),
            Act::Indent(spaces, width) => self.set_indent(spaces, width, cx),
            Act::Narrow(narrow) => self.narrow_history(narrow, cx),
            Act::ChooseAuthor => self.choose_author(window, cx),
            Act::ChooseDays => self.name_days(window, cx),
            Act::ChoosePath => self.offer(Offer::HistoryPaths, window, cx),
            Act::Offer(offer) => self.offer(offer, window, cx),
            Act::ShowCommitted(hash, name) => {
                let source = Source::Commits {
                    from: format!("{hash}^"),
                    to: hash,
                };
                self.show_diff(&name, None, source, false, window, cx);
            }
            Act::ShowInGraph(hash) => self.show_in_graph(hash, window, cx),
            Act::FileHistory(name) => self.show_versions(Subject::File(name), window, cx),
            Act::HistoryOf(path) => self.show_history_of(&path, window, cx),
            Act::OpenEarlier(number, path) => self.open_earlier(number, &path, window, cx),
            Act::RestoreEarlier(number, path) => self.restore_earlier(number, path, window, cx),
            Act::FolderHistory(folder) => self.show_folder_history(&folder, window, cx),
            Act::OpenVersion(rev, name) => self.open_version(&rev, &name, window, cx),
            Act::RestoreVersion(rev, name) => self.restore_version(&rev, &name, window, cx),
            Act::ShowChange(name) => self.show_change(&name, false, false, window, cx),
            Act::ShowStaged(name) => self.show_change(&name, true, false, window, cx),
            Act::Merge(name) => self.open_merge(&name, window, cx),
            Act::View(stops, on) => self.view(stops, on, cx),
            Act::ChooseBranchForFile(name) => {
                self.asked_file = Some((self.root(), name));
                self.offer(Offer::FileBranches, window, cx);
            }
            Act::FileInBranch(rev) => {
                if let Some((root, name)) = self.asked_file.take() {
                    self.aim_at(&root, cx);
                    self.show_diff(&name, None, Source::Branch { rev }, false, window, cx);
                }
            }
            Act::CompareWithBranch(from) => self.compare_with_branch(from, window, cx),
            Act::BetweenFrom(id, name) => {
                self.turn_between(id, |branches| branches.from = name, cx);
            }
            Act::BetweenTo(id, name) => {
                self.turn_between(id, |branches| branches.to = name, cx);
            }
            Act::Discard(names) => self.discard(names, cx),
            Act::DiscardAll => self.discard_everything(window, cx),
            Act::Stage(names) => self.stage_files(names, true, cx),
            Act::Unstage(names) => self.stage_files(names, false, cx),
            Act::Commit(how) => self.commit(how, cx),
            Act::UndoCommit => self.undo_commit(cx),
            Act::Sync => self.sync(cx),
            Act::Ignore(name) => self.ignore(&name, cx),
            Act::RebaseAsking(onto) => self.rebase_asking(onto, cx),
            Act::RebaseFrom(hash) => self.rebase_from(hash, cx),
            Act::AddRemote => self.name_remote(window, cx),
            Act::StashStaged => self.name_stash(true, window, cx),
            Act::BranchFrom(rev) => self.name_branch(Some(rev), window, cx),
            Act::RenameBranch(name) => self.name_branch_again(name, window, cx),
            Act::TagAt(hash) => self.name_tag(hash, window, cx),
            other => self.run_git_act(other, cx),
        }
    }
}

pub(super) fn trash_name() -> &'static str {
    if cfg!(windows) {
        "Recycle Bin"
    } else {
        "Trash"
    }
}

/// How a sentence about files on their way begins: "a.rs goes", "3 files go".
pub(super) fn going(paths: &[PathBuf]) -> String {
    let verb = if paths.len() == 1 { "goes" } else { "go" };
    format!("{} {verb}", crate::files::named(paths))
}

/// A commit as people name it; a branch stays as it is.
pub(super) fn short(rev: &str) -> &str {
    let is_hash = rev.len() == 40 && rev.bytes().all(|digit| digit.is_ascii_hexdigit());
    if is_hash { &rev[..7] } else { rev }
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn only_hashes_are_shortened() {
        assert_eq!(short(&"a1".repeat(20)), "a1a1a1a");
        assert_eq!(short("feature/lanes"), "feature/lanes");
        assert_eq!(
            [Reset::Soft, Reset::Mixed, Reset::Hard].map(Reset::flag),
            ["--soft", "--mixed", "--hard"]
        );
    }
}

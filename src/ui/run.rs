//! One place where every [`Cmd`] is carried out.

use super::act::Act;
use super::command::Cmd;
use super::dialogs::{Dialog, Leave};
use super::list_keys;
use super::palette::Offer;
use super::settings_window::{self, Page};
use super::tabs::Content;
use super::{Section, Workbench, config};
use crate::git::Operation;
use crate::update::Feed;
use gpui_kit::component::input;
use gpui_kit::*;

impl Workbench {
    /// Whether a command would do something now; the palette leaves out the
    /// rest.
    pub(super) fn can(&self, cmd: Cmd) -> bool {
        if let Some(can) = self.can_huge(cmd) {
            return can;
        }
        let text = self.text().is_some();
        let code = self.code().is_some();
        let repository = self.repository().is_some();
        let waits = self.status().and_then(|status| status.operation);
        match cmd {
            Cmd::Save | Cmd::TabToWindow => self.active_tab().is_some(),
            Cmd::SaveAs
            | Cmd::Find
            | Cmd::Replace
            | Cmd::FindNext
            | Cmd::FindPrevious
            | Cmd::GoToLine
            | Cmd::GoToSymbol
            | Cmd::Fold
            | Cmd::Unfold
            | Cmd::CopyStyled
            | Cmd::FoldAll
            | Cmd::UnfoldAll
            | Cmd::CopyPath => text,
            Cmd::Undo
            | Cmd::Redo
            | Cmd::Cut
            | Cmd::Copy
            | Cmd::Paste
            | Cmd::PasteIndented
            | Cmd::SelectAll
            | Cmd::SelectLine
            | Cmd::SelectBlock
            | Cmd::ExpandToBracket
            | Cmd::AddNext
            | Cmd::SkipNext
            | Cmd::AddAll
            | Cmd::SplitSelection
            | Cmd::SplitTag
            | Cmd::Columns(_)
            | Cmd::Paragraph(_)
            | Cmd::Line(_) => code,
            Cmd::FindAll | Cmd::ReplaceOne | Cmd::ReplaceAll => text && self.find.open,
            Cmd::CloseFolder
            | Cmd::GoToProjectSymbol
            | Cmd::CopyRelativePath
            | Cmd::RevealInTree => self.project.is_some(),
            Cmd::DeleteFiles | Cmd::DeleteFilesForGood | Cmd::RenameInTree => {
                !self.tree_targets().is_empty()
            }
            Cmd::ReopenTab => !self.closed.is_empty(),
            Cmd::CopyRight | Cmd::CopyLeft => {
                self.active_folders().is_some() || self.active_pair().is_some()
            }
            Cmd::Blame | Cmd::LineHistory => text && repository,
            Cmd::CompareClipboard => self.text().is_some(),
            Cmd::HandOverNotes => self.notes.agent_waits,
            Cmd::AddNote => {
                let tab = self.active_tab();
                tab.is_some_and(|tab| {
                    let is_history = matches!(tab.content, Content::Versions(_));
                    is_history || tab.diff().is_some() || !tab.texts().is_empty()
                })
            }
            Cmd::DiffFile => repository && self.active_tab().is_some(),
            Cmd::FileHistory => {
                let tab = self.active_tab();
                tab.is_some_and(|tab| repository || tab.path().is_some())
            }
            // Comparisons of files and folders have changes without git.
            Cmd::NextChange | Cmd::PreviousChange => self.active_tab().is_some(),
            Cmd::History
            | Cmd::Reflog
            | Cmd::StageAll
            | Cmd::UnstageAll
            | Cmd::Commit
            | Cmd::Fetch
            | Cmd::Pull
            | Cmd::Push
            | Cmd::NewBranch
            | Cmd::SwitchBranch
            | Cmd::MergeBranch
            | Cmd::MergeCommit
            | Cmd::RebaseBranch
            | Cmd::RebaseList
            | Cmd::CherryPick
            | Cmd::NewBranchFrom
            | Cmd::DeleteBranch
            | Cmd::Sync
            | Cmd::UndoCommit
            | Cmd::Stash => repository,
            Cmd::Repositories => self.repositories().len() > 1,
            Cmd::Preview | Cmd::PreviewAside => self.has_preview(),
            Cmd::RunScript => !self.packages().is_empty(),
            Cmd::Clone | Cmd::GitOutput => self.git_unfit.is_none(),
            Cmd::StashPop => self.refs().is_some_and(|refs| !refs.stash.is_empty()),
            Cmd::ContinueOperation => waits.is_some_and(|waits| waits != Operation::Merge),
            Cmd::AbortOperation => waits.is_some(),
            _ => true,
        }
    }

    pub(crate) fn run(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        // The same keys are about files while the tree has them.
        let shared = matches!(
            cmd,
            Cmd::Cut | Cmd::Copy | Cmd::Paste | Cmd::Undo | Cmd::SelectAll
        );
        let own = matches!(
            cmd,
            Cmd::Tree(_) | Cmd::DeleteFiles | Cmd::DeleteFilesForGood | Cmd::RenameInTree
        );
        if matches!(cmd, Cmd::Tree(_) | Cmd::SelectAll)
            && let Some(keys) = self.list_with_keys(window)
        {
            return self.list_command(keys, cmd, window, cx);
        }
        if own || shared && self.tree_has_keys(window) {
            return self.tree_command(cmd, window, cx);
        }
        match cmd {
            Cmd::Cancel => return self.cancel(window, cx),
            Cmd::Up | Cmd::Down if self.palette.is_none() => {
                return self.recall_search(cmd == Cmd::Up, window, cx);
            }
            Cmd::Up => return self.move_in_palette(false, window, cx),
            Cmd::Down => return self.move_in_palette(true, window, cx),
            Cmd::NextKind => return self.turn_kind(true, window, cx),
            Cmd::PreviousKind => return self.turn_kind(false, window, cx),
            Cmd::Accept => return self.accept_in_palette(window, cx),
            _ => {}
        }
        // A question has to be answered first.
        if self.dialog.is_some() || !self.can(cmd) {
            return;
        }
        if self.palette.is_some() {
            self.close_palette(window, cx);
        }
        match cmd {
            Cmd::NewFile => self.new_file(window, cx),
            Cmd::OpenFile => self.ask_to_open(false, window, cx),
            Cmd::OpenFolder => self.ask_to_open(true, window, cx),
            Cmd::NewWindow => super::open_window(Vec::new(), cx),
            Cmd::OpenFolderAside => self.ask_folder_aside(window, cx),
            Cmd::TabToWindow => {
                if let Some(id) = self.active_tab().map(|tab| tab.id) {
                    self.tab_to_window(id, window, cx);
                }
            }
            Cmd::Save => self.save(window, cx),
            Cmd::SaveAs => {
                if let Some(id) = self.active_tab().map(|tab| tab.id) {
                    self.save_as(id, window, cx);
                }
            }
            Cmd::SaveAll => self.save_all(window, cx),
            Cmd::CloseTab => {
                if let Some(id) = self.active_tab().map(|tab| tab.id) {
                    self.close_tabs(vec![id], window, cx);
                }
            }
            Cmd::ReopenTab => self.reopen(window, cx),
            Cmd::CloseFolder => self.close_folder(window, cx),
            Cmd::Settings => settings_window::open(Page::Appearance, cx),
            Cmd::CheckUpdates => {
                settings_window::open(Page::Updates, cx);
                super::updates::ask(Feed::official(), false, cx);
            }
            Cmd::About => settings_window::open(Page::About, cx),
            // This window is in the middle of an update, and all are asked.
            Cmd::Quit => cx.defer(|cx| {
                super::receiving::quit(cx);
            }),
            _ => self.run_on_text(cmd, window, cx),
        }
    }

    fn run_on_text(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        if self.run_on_huge(cmd, window, cx) {
            return;
        }
        // The component's own commands go to the editor, not to the field that
        // may have the keys now.
        let to_editor = |this: &mut Self,
                         action: Box<dyn Action>,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
            this.focus_active(window, cx);
            window.dispatch_action(action, cx);
        };
        match cmd {
            Cmd::Undo => to_editor(self, Box::new(input::Undo), window, cx),
            Cmd::Redo => to_editor(self, Box::new(input::Redo), window, cx),
            Cmd::Paste => to_editor(self, Box::new(input::Paste), window, cx),
            Cmd::SelectAll => to_editor(self, Box::new(input::SelectAll), window, cx),
            Cmd::Cut => self.copy(true, window, cx),
            Cmd::Copy => self.copy(false, window, cx),
            Cmd::PasteIndented => self.paste_indented(window, cx),
            Cmd::SelectLine => self.select_line(cx),
            Cmd::SelectBlock => self.select_block(cx),
            Cmd::ExpandToBracket => self.go_to_bracket(window, cx),
            Cmd::AddNext => self.add_next(false, window, cx),
            Cmd::SkipNext => self.add_next(true, window, cx),
            Cmd::AddAll => self.add_all(cx),
            Cmd::SplitSelection => self.split_selection(cx),
            Cmd::SplitTag => self.split_tag(window, cx),
            Cmd::Line(command) => self.line_command(command, window, cx),
            Cmd::Find => self.open_find(false, window, cx),
            Cmd::Replace => self.open_find(true, window, cx),
            Cmd::FindNext => self.step(true, window, cx),
            Cmd::FindPrevious => self.step(false, window, cx),
            Cmd::FindAll => self.select_matches(window, cx),
            Cmd::ReplaceOne => self.replace_one(window, cx),
            Cmd::ReplaceAll => self.replace_every(window, cx),
            Cmd::FindInProject => self.find_in_project(false, window, cx),
            Cmd::ReplaceInProject => self.find_in_project(true, window, cx),
            Cmd::GoToFile => self.offer(Offer::Files, window, cx),
            Cmd::GoToLine => self.offer(Offer::Lines, window, cx),
            Cmd::GoToSymbol => self.offer(Offer::Symbols, window, cx),
            Cmd::GoToProjectSymbol => self.offer(Offer::ProjectSymbols, window, cx),
            Cmd::Palette => self.offer(Offer::Commands, window, cx),
            _ => self.run_on_view(cmd, window, cx),
        }
    }

    fn run_on_view(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        match cmd {
            Cmd::GoToDefinition => self.go_to_definition(window, cx),
            Cmd::FindUses => self.find_uses(window, cx),
            Cmd::Back => self.walk(false, window, cx),
            Cmd::Forward => self.walk(true, window, cx),
            Cmd::OfferWords => {
                if let Some(editor) = self.text().map(|text| text.editor.clone()) {
                    self.offer_words(&editor, true, cx);
                }
            }
            Cmd::Word(step) => self.step_in_words(step, window, cx),
            Cmd::ToggleStatusBar => self.toggle_status_bar(cx),
            Cmd::ToggleSidebar => {
                self.sidebar = !self.sidebar;
                if !self.sidebar {
                    self.focus_active(window, cx);
                }
                self.settle(window, cx);
                cx.notify();
            }
            Cmd::ShowFiles => self.show_section(Section::Files, window, cx),
            Cmd::ShowSearch => self.show_section(Section::Search, window, cx),
            Cmd::ShowChanges => self.show_section(Section::Changes, window, cx),
            Cmd::ShowScripts => self.show_section(Section::Scripts, window, cx),
            Cmd::ShowCompare => self.show_section(Section::Compare, window, cx),
            Cmd::ShowNotes => self.show_section(Section::Notes, window, cx),
            Cmd::AddNote => self.add_note(window, cx),
            Cmd::HandOverNotes => self.hand_over_notes(cx),
            Cmd::CopyRight | Cmd::CopyLeft if self.active_pair().is_some() => {
                self.carry_at_caret(cmd == Cmd::CopyRight, window, cx);
            }
            Cmd::CopyRight | Cmd::CopyLeft => self.copy_in_comparison(cmd == Cmd::CopyRight, cx),
            Cmd::RunScript => self.offer(Offer::Scripts, window, cx),
            Cmd::Preview => self.toggle_preview(false, window, cx),
            Cmd::PreviewAside => self.toggle_preview(true, window, cx),
            Cmd::Split => self.split(false, window, cx),
            Cmd::SplitDown => self.split(true, window, cx),
            Cmd::MoveToOther => {
                if let Some(id) = self.active_tab().map(|tab| tab.id) {
                    self.move_tab(id, window, cx);
                }
            }
            Cmd::NextTab => self.turn(true, window, cx),
            Cmd::PreviousTab => self.turn(false, window, cx),
            Cmd::Wrap => config::update(cx, |settings| settings.word_wrap = !settings.word_wrap),
            Cmd::Minimap => config::update(cx, |settings| settings.minimap = !settings.minimap),
            Cmd::Whitespace => config::update(cx, |settings| {
                settings.show_whitespace = !settings.show_whitespace;
            }),
            Cmd::Columns(way) => self.select_columns(way, cx),
            Cmd::Paragraph(way) => self.go_by_paragraph(way, window, cx),
            Cmd::Fold => self.fold_here(true, cx),
            Cmd::Unfold => self.fold_here(false, cx),
            Cmd::CopyStyled => self.copy_styled(cx),
            Cmd::FoldAll | Cmd::UnfoldAll => {
                if let Some(text) = self.text() {
                    text.editor.clone().update(cx, |editor, cx| {
                        if cmd == Cmd::FoldAll {
                            editor.fold_all(cx);
                        } else {
                            editor.unfold_all(cx);
                        }
                    });
                }
            }
            // The size of the text is nothing to a picture in front.
            Cmd::ZoomIn if self.zoom_pictures(|view| view.step(true), cx) => {}
            Cmd::ZoomOut if self.zoom_pictures(|view| view.step(false), cx) => {}
            Cmd::ZoomReset if self.zoom_pictures(|view| view.zoom = None, cx) => {}
            Cmd::ZoomIn => config::update(cx, |settings| settings.zoom(1)),
            Cmd::ZoomOut => config::update(cx, |settings| settings.zoom(-1)),
            Cmd::ZoomReset => config::update(cx, |settings| {
                let standard = crate::settings::Settings::default();
                settings.font_size = standard.font_size;
                settings.line_height = standard.line_height;
            }),
            Cmd::RevealInTree => {
                let path = self.active_tab().and_then(|tab| tab.path());
                if let Some(path) = path.map(std::path::Path::to_path_buf) {
                    self.section = Section::Files;
                    self.sidebar = true;
                    self.follow(&path);
                    cx.notify();
                }
            }
            Cmd::CopyPath | Cmd::CopyRelativePath => {
                let Some(path) = self.active_tab().and_then(|tab| tab.path()) else {
                    return;
                };
                let text = match &self.project {
                    Some(project) if cmd == Cmd::CopyRelativePath => {
                        crate::files::relative(&project.folder, path)
                    }
                    _ => path.to_string_lossy().into_owned(),
                };
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            _ => self.run_on_repository(cmd, window, cx),
        }
    }

    fn run_on_repository(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        match cmd {
            Cmd::History => self.show_history(window, cx),
            Cmd::LineHistory => self.show_line_history(window, cx),
            Cmd::CompareClipboard => {
                if let Some(id) = self.active_tab().map(|tab| tab.id) {
                    self.compare_with_clipboard(id, window, cx);
                }
            }
            Cmd::FileHistory => self.show_file_history(window, cx),
            Cmd::Reflog => self.show_reflog(window, cx),
            Cmd::DiffFile => self.show_own_change(window, cx),
            Cmd::NextChange => self.turn_change(true, window, cx),
            Cmd::PreviousChange => self.turn_change(false, window, cx),
            Cmd::ViewedAndOn => self.viewed_and_on(window, cx),
            Cmd::Viewed => self.turn_viewed(cx),
            Cmd::CompareBranches => self.offer(Offer::CompareBranches, window, cx),
            Cmd::CompareFileWithBranch => {
                let name = self.active_tab().and_then(|tab| {
                    let diff = tab.diff().map(|diff| diff.name.clone());
                    diff.or_else(|| self.name_in_repository(tab.path()?))
                });
                match name {
                    Some(name) => self.act(Act::ChooseBranchForFile(name), window, cx),
                    None => self.notify("This file is in no repository", None, cx),
                }
            }
            Cmd::Blame => self.toggle_blame(cx),
            Cmd::StageAll => self.stage_everything(true, cx),
            Cmd::UnstageAll => self.stage_everything(false, cx),
            Cmd::Commit => self.commit(super::commit::How::default(), cx),
            Cmd::UndoCommit => self.act(Act::UndoCommit, window, cx),
            Cmd::Sync => self.act(Act::Sync, window, cx),
            Cmd::Repositories => self.offer(Offer::Repositories, window, cx),
            Cmd::Fetch => self.fetch(cx),
            Cmd::Pull => self.pull(cx),
            Cmd::Push => self.push(cx),
            Cmd::NewBranch => self.name_branch(None, window, cx),
            Cmd::NewBranchFrom => self.offer(Offer::BranchFrom, window, cx),
            Cmd::DeleteBranch => self.offer(Offer::DeleteBranches, window, cx),
            Cmd::RebaseBranch => self.offer(Offer::RebaseBranches, window, cx),
            Cmd::CherryPick => self.choose_cherry_pick(window, cx),
            Cmd::Clone => self.name_clone(window, cx),
            Cmd::GitOutput => self.show_git_output(window, cx),
            Cmd::SwitchBranch => self.offer(Offer::Branches, window, cx),
            Cmd::MergeBranch => self.offer(Offer::MergeBranches, window, cx),
            Cmd::MergeCommit => self.offer(Offer::MergeCommits, window, cx),
            Cmd::Stash => self.name_stash(false, window, cx),
            Cmd::StashPop => self.act(Act::StashPop(0), window, cx),
            Cmd::ContinueOperation => self.end_operation("--continue", cx),
            Cmd::SkipOperation => self.end_operation("--skip", cx),
            Cmd::EditRebase => self.edit_rebase(cx),
            Cmd::RebaseList => self.choose_rebase(window, cx),
            Cmd::AbortOperation => self.act(Act::AbortOperation, window, cx),
            _ => {}
        }
    }

    /// Escape closes the innermost thing that is open.
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.is_some() {
            self.close_dialog(window, cx);
        } else if self.palette.is_some() {
            self.close_palette(window, cx);
        } else if self.close_notes(window, cx) {
        } else if self.find.open {
            self.close_find(window, cx);
        } else if self.shows_choice() {
            self.tree.choice.end();
            cx.notify();
        } else if !self.changes.chosen.is_empty() && self.changes_keys.is_focused(window) {
            self.changes.chosen.clear();
            cx.notify();
        } else if let Some(list_keys::Keys::Folders(id)) = self.list_with_keys(window)
            && self.folders(id).is_some_and(|tab| !tab.choice.is_empty())
        {
            if let Some(tab) = self.folders_mut(id) {
                tab.choice.end();
            }
            cx.notify();
        } else if self.forget_cut(window, cx) {
        } else if self
            .text()
            .is_some_and(|text| text.editor.read(cx).focus_handle(cx).is_focused(window))
        {
            self.one_cursor(cx);
        } else if let Some(editor) = self.huge().map(|huge| huge.editor.clone())
            && editor.read(cx).focus_handle(cx).is_focused(window)
        {
            editor.update(cx, |editor, cx| editor.one_caret(cx));
        } else {
            self.focus_active(window, cx);
        }
    }

    // Leaving

    /// A file that is written halfway would be left behind as a second one.
    pub(super) fn waits_for_saving(&mut self, cx: &mut Context<Self>) -> bool {
        let is_saving = self.is_saving();
        if is_saving {
            self.notify("A large file is still being saved", None, cx);
        }
        is_saving
    }

    /// Whether the window can close at once. The last one takes its unsaved
    /// text along to the next start; one of several is closed for good.
    pub(super) fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.waits_for_saving(cx) {
            return false;
        }
        self.keep_drafts(cx);
        self.put_down_writing(cx);
        super::frame::write(cx);
        let last = super::receiving::count(cx) <= 1;
        if last && config::settings(cx).restore_unsaved && self.keeper.is_some() {
            if !self.would_lose(cx).is_empty() {
                self.ask_before_quitting(cx);
                return false;
            }
            self.keep_session_now(cx);
            // The Settings window alone keeps no program running.
            cx.quit();
            return true;
        }
        let dirty: Vec<u64> = self
            .tabs()
            .filter(|tab| tab.is_dirty())
            .map(|tab| tab.id)
            .collect();
        if dirty.is_empty() {
            if let Some(keeper) = &self.keeper {
                keeper.forget();
            }
            if last {
                cx.quit();
            }
            return true;
        }
        let close = self.tabs().map(|tab| tab.id).collect();
        let question = Dialog::Unsaved {
            dirty,
            close,
            leave: Leave::Window,
        };
        self.show_dialog(question, cx);
        false
    }
}

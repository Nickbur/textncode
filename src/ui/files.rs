//! Saving, and the files of the tree: new ones, renaming, deleting (spec 3.4
//! and 7.3).

use super::act::Act;
use super::dialogs::{Dialog, Naming, Purpose, Question};
use super::editing::Fix;
use super::tabs::Content;
use super::text_tab::{OnDisk, TextTab, Trouble};
use super::{Workbench, config};
use crate::files::disk::{self, SaveError};
use crate::files::removal::{self, Kept};
use crate::files::tree::{NameError, check_name};
use crate::files::{counted_paths, listed, logged, name_of, named};
use crate::git::job::Job;
use crate::text::encoding::{Charset, Format, LineEnding};
use crate::text::language;
use crate::text::lines::{self, Reach, Tidy};
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

thread_local! {
    static ANSWER: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// Whether a file is on the list of those whose tabs mean something.
fn keeps_tabs(name: &str, list: &str) -> bool {
    crate::settings::items(list)
        .filter_map(|pattern| globset::Glob::new(pattern).ok())
        .any(|pattern| pattern.compile_matcher().is_match(name))
}

/// What the next file dialog of a test returns: tests have no screen to show
/// one on. Without an answer the dialog counts as cancelled.
#[cfg(test)]
pub(super) fn answer(path: PathBuf) {
    ANSWER.set(Some(path));
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Asked {
    File,
    Folder,
    Place,
}

/// What became of a wish to save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Saving {
    Done,
    /// The file is written in the background.
    GoesOn,
    /// It stays unsaved: something is in the way, or a question is open.
    Failed,
}

/// The system's own dialog.
pub(super) fn ask(
    what: Asked,
    folder: Option<PathBuf>,
    name: &str,
    window: &Window,
) -> impl Future<Output = Option<PathBuf>> + use<> {
    let shown = (!cfg!(test)).then(|| {
        let mut dialog = rfd::AsyncFileDialog::new().set_parent(window);
        if let Some(folder) = folder {
            dialog = dialog.set_directory(folder);
        }
        let dialog = match what {
            Asked::Place => dialog.set_file_name(name),
            _ => dialog,
        };
        async move {
            match what {
                Asked::File => dialog.pick_file().await,
                Asked::Folder => dialog.pick_folder().await,
                Asked::Place => dialog.save_file().await,
            }
        }
    });
    async move {
        match shown {
            Some(dialog) => dialog.await.map(|file| file.path().to_path_buf()),
            None => ANSWER.take(),
        }
    }
}

impl Workbench {
    fn start_folder(&self) -> Option<PathBuf> {
        let of_file = self.active_tab().and_then(|tab| tab.path()?.parent());
        of_file
            .map(Path::to_path_buf)
            .or_else(|| self.project.as_ref().map(|project| project.folder.clone()))
    }

    pub(super) fn ask_to_open(
        &mut self,
        folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let what = if folder { Asked::Folder } else { Asked::File };
        let asking = ask(what, self.start_folder(), "", window);
        cx.spawn_in(window, async move |this, cx| {
            if let Some(path) = asking.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.open_paths(vec![path], window, cx);
                });
            }
        })
        .detach();
    }

    /// Another window for another folder.
    pub(super) fn ask_folder_aside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asking = self.ask_folder(window);
        cx.spawn(async move |_, cx| {
            if let Some(folder) = asking.await {
                cx.update(|cx| super::open_window(vec![folder], cx));
            }
        })
        .detach();
    }

    pub(super) fn ask_folder(
        &self,
        window: &Window,
    ) -> impl Future<Output = Option<PathBuf>> + use<> {
        ask(Asked::Folder, self.start_folder(), "", window)
    }

    // Saving

    pub(super) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_tab() {
            Some(tab) if matches!(tab.content, Content::Merge(_)) => {
                let id = tab.id;
                self.save_merge(id, cx);
            }
            Some(tab) if tab.text_tab().is_some() || tab.huge_tab().is_some() => {
                let id = tab.id;
                self.save_tab(id, window, cx);
            }
            _ => {}
        }
    }

    /// Write a tab to its file.
    pub(super) fn save_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Saving {
        let Some(tab) = self.tab_mut(id) else {
            return Saving::Failed;
        };
        tab.preview = false;
        if tab.huge_tab().is_some() {
            return self.save_huge(id, window, cx);
        }
        if let Some(why) = self.obstacle_for_git(id, cx) {
            self.notify(why, None, cx);
            return Saving::Failed;
        }
        let Some(text) = self.tab(id).and_then(|tab| tab.text_tab()) else {
            return Saving::Done;
        };
        let Some(path) = text.path.clone() else {
            self.save_as(id, window, cx);
            return Saving::Failed;
        };
        if let Some(why_not) = self.saved_by_another(id, cx) {
            return why_not;
        }
        self.tidy(id, window, cx);
        let Some(text) = self.tab(id).and_then(|tab| tab.text_tab()) else {
            return Saving::Failed;
        };
        let result = disk::save(&path, &text.text(cx), text.format);
        let saved = self.saved(id, result, cx);
        if !saved {
            return Saving::Failed;
        }
        self.answer_git(id, true, window, cx);
        Saving::Done
    }

    /// Before a file is written: whether another program has put something
    /// there that would be lost. With nothing unsaved here that is taken over,
    /// otherwise the user chooses.
    fn saved_by_another(&mut self, id: u64, cx: &mut Context<Self>) -> Option<Saving> {
        let text = self.tab_mut(id)?.text_tab_mut()?;
        if let Some(OnDisk::Another(now)) = text.look_at_disk() {
            if !text.dirty {
                self.reload(id, cx);
                return Some(Saving::Done);
            }
            text.is_overtaken(now);
        }
        if text.trouble != Some(Trouble::ChangedOnDisk) {
            return None;
        }
        let name = text.name.clone();
        self.tell_overtaken(&name, cx);
        Some(Saving::Failed)
    }

    pub(super) fn tell_overtaken(&mut self, name: &str, cx: &mut Context<Self>) {
        let said = format!(
            "{name} was not saved: another program changed it. Choose above the text what stays"
        );
        self.notify(said, None, cx);
        cx.notify();
    }

    fn saved(
        &mut self,
        id: u64,
        result: Result<disk::Stamp, SaveError>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(text) = self.tab_mut(id).and_then(|tab| tab.text_tab_mut()) else {
            return false;
        };
        let before = (text.saved.clone(), text.saved_format);
        let path = text.path.clone();
        let ok = match result {
            Ok(stamp) => {
                text.saved = text.editor.read(cx).text().clone();
                text.format.mixed = false;
                text.saved_format = text.format;
                text.stamp = Some(stamp);
                text.size = stamp.size;
                text.trouble = None;
                text.dirty = false;
                true
            }
            Err(e) => {
                text.trouble = Some(Trouble::of(e));
                false
            }
        };
        if ok {
            if let Some(path) = path {
                self.keep_outside(&path, &before.0.to_string(), before.1, cx);
            }
            let side = self.tab(id).map_or(0, super::tabs::Tab::side);
            self.follow_notes(id, side, cx);
            self.keep_session(cx);
            self.look(cx);
        }
        cx.notify();
        ok
    }

    /// Trim the ends of lines and end the file with a newline, where the
    /// project or the settings ask for it. What only the settings ask for is
    /// done to the lines that were changed: in a file of somebody else the rest
    /// would drown the change (spec 3.4).
    fn tidy(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let settings = config::settings(cx).clone();
        let Some(tab) = self.tab(id).and_then(|tab| tab.text_tab()) else {
            return;
        };
        let text = tab.text(cx);
        let to_spaces =
            settings.spaces_on_save && tab.spaces && !keeps_tabs(&tab.name, &settings.keep_tabs);
        let wanted = Tidy {
            trim: match tab.trim {
                Some(asked) => asked.then_some(Reach::Whole),
                None => settings.trim_on_save.then_some(Reach::Changed),
            },
            spaces: to_spaces.then_some(if tab.indent_asked {
                Reach::Whole
            } else {
                Reach::Changed
            }),
            width: tab.width,
            breaks: super::preview::is_markdown(tab.language),
        };
        let mut tidy = lines::tidied(&text, &wanted, || {
            crate::git::diff::changed_lines(&tab.saved.to_string(), &text)
        });
        if tab.final_newline == Some(true) && !tidy.is_empty() && !tidy.ends_with('\n') {
            tidy.push('\n');
        }
        if tidy == text {
            return;
        }
        tab.editor.clone().update(cx, |editor, cx| {
            let position = editor.cursor_position();
            let scroll = editor.scroll_y_f64();
            editor.replace_all(tidy, window, cx);
            editor.set_cursor_position(position, window, cx);
            editor.set_scroll_y_f64(scroll, cx);
        });
    }

    pub(super) fn save_as(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tab(id) else {
            return;
        };
        let name = match (tab.text_tab(), tab.huge_tab()) {
            (Some(text), _) if text.path.is_none() => format!("{}.txt", text.name),
            (Some(text), _) => text.name.clone(),
            (_, Some(huge)) => huge.name.clone(),
            _ => return,
        };
        let asking = ask(Asked::Place, self.start_folder(), &name, window);
        cx.spawn_in(window, async move |this, cx| {
            if let Some(path) = asking.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    let there = disk::Stamp::of(&path);
                    this.name_tab(id, path, cx);
                    // What stands there is written over: the dialog of the
                    // system has asked about that.
                    if let Some(text) = this.tab_mut(id).and_then(|tab| tab.text_tab_mut()) {
                        text.stamp = None;
                        text.trouble = None;
                    }
                    // A large text is still read from its old file, which has
                    // to be as it was; only a change of that file is behind.
                    if let Some(huge) = this.huge_tab_mut(id) {
                        if let Some(there) = there {
                            huge.stamp = there;
                        }
                        if huge.trouble == Some(Trouble::ChangedOnDisk) {
                            huge.trouble = None;
                        }
                    }
                    this.save_tab(id, window, cx);
                });
            }
        })
        .detach();
    }

    /// Give a tab another file: after Save as and after renaming.
    fn name_tab(&mut self, id: u64, path: PathBuf, cx: &mut Context<Self>) {
        if let Some(huge) = self.huge_tab_mut(id) {
            huge.name = name_of(&path);
            huge.link = disk::leads_to(&path);
            huge.path = Some(path);
            huge.read_only = false;
            cx.notify();
            return;
        }
        let Some(text) = self.tab_mut(id).and_then(|tab| tab.text_tab_mut()) else {
            return;
        };
        text.name = name_of(&path);
        let language = language::of(
            Some(&path),
            &text.text(cx),
            &config::settings(cx).file_types,
        );
        text.link = disk::leads_to(&path);
        text.path = Some(path);
        text.base = None;
        text.read_only = false;
        if language != text.language {
            text.language = language;
            let id = if text.tier.missing().is_none() {
                language.id
            } else {
                "text"
            };
            super::paint::set_language(&text.editor, language, id, &text.sheet, cx);
        }
        cx.notify();
    }

    /// Save every changed file; the first one that can't be saved stops it and
    /// comes to the front.
    pub(super) fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dirty: Vec<u64> = self
            .tabs()
            .filter(|tab| {
                let is_file = |text: &TextTab| text.dirty && text.path.is_some();
                let is_huge = tab.huge_tab().is_some_and(|huge| huge.path.is_some());
                tab.texts().iter().any(|text| is_file(text)) || (tab.is_dirty() && is_huge)
            })
            .map(|tab| tab.id)
            .collect();
        for id in dirty {
            if self.save_any(id, window, cx) == Saving::Failed {
                self.show_tab(id, window, cx);
                break;
            }
        }
    }

    pub(super) fn show_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.groups.iter().enumerate().find_map(|(group, held)| {
            let index = held.tabs.iter().position(|tab| tab.id == id)?;
            Some((group, index))
        });
        if let Some((group, index)) = place {
            self.activate(group, index, window, cx);
        }
    }

    pub(super) fn save_with(
        &mut self,
        charset: Charset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.active_tab().map(|tab| tab.id) else {
            return;
        };
        if let Some(text) = self.text_mut() {
            text.format.charset = charset;
            text.format.mark &= charset == Charset::UTF8;
            text.look_dirty(cx);
        } else if let Some(huge) = self.huge_mut() {
            huge.format.charset = charset;
            huge.format.mark &= charset == Charset::UTF8;
            huge.look_dirty(cx);
        }
        self.save_tab(id, window, cx);
    }

    pub(super) fn reopen_with(
        &mut self,
        charset: Charset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(huge) = self.huge() {
            if huge.dirty {
                self.notify(
                    "Save or undo the changes first: the file is read anew for another encoding",
                    None,
                    cx,
                );
            } else if let Some(id) = self.active_tab().map(|tab| tab.id) {
                self.read_again(id, Some(charset), cx);
            }
            return;
        }
        let Some(text) = self.text_mut() else {
            return;
        };
        let Some(path) = text.path.clone() else {
            return;
        };
        let loaded = match disk::read(&path, Some(charset), charset, true) {
            Ok(loaded) => loaded,
            Err(e) => {
                log::warn!("cannot read {}: {e:?}", logged(&path));
                return;
            }
        };
        text.saved = gpui_kit::component::input::Rope::from(loaded.decoded.text.as_str());
        text.format = loaded.decoded.format;
        text.saved_format = text.format;
        text.stamp = Some(loaded.stamp);
        text.trouble = loaded.decoded.lossy.then_some(Trouble::Lossy);
        text.base = None;
        text.editor.clone().update(cx, |editor, cx| {
            editor.replace_all(loaded.decoded.text, window, cx);
        });
        self.read_bases(cx);
        cx.notify();
    }

    pub(super) fn fix(&mut self, id: u64, fix: Fix, window: &mut Window, cx: &mut Context<Self>) {
        match fix {
            Fix::Reload => self.reload(id, cx),
            Fix::Typed => self.rescue_typed(id, window, cx),
            Fix::Compare => self.compare_with_disk(id, window, cx),
            Fix::SaveAs => self.save_as(id, window, cx),
            Fix::SaveAgain => {
                self.save_tab(id, window, cx);
            }
            Fix::Close => self.close_tabs(vec![id], window, cx),
            Fix::Encoding => self.pick_encoding(window, cx),
            Fix::SaveAsUtf8 => {
                if let Some(text) = self.tab_mut(id).and_then(|tab| tab.text_tab_mut()) {
                    text.format.charset = Charset::UTF8;
                } else if let Some(huge) = self.huge_tab_mut(id) {
                    huge.format.charset = Charset::UTF8;
                }
                self.save_tab(id, window, cx);
            }
            Fix::MakeWritable => {
                let path = self.tab(id).and_then(|tab| {
                    let text = tab.text_tab().and_then(|text| text.path.as_deref());
                    text.or(tab.path()).map(Path::to_path_buf)
                });
                if let Some(Err(e)) = path.map(|path| disk::make_writable(&path)) {
                    self.notify(
                        format!("Couldn't change it: {}", disk::reason(&e)),
                        None,
                        cx,
                    );
                    return;
                }
                if let Some(text) = self.tab_mut(id).and_then(|tab| tab.text_tab_mut()) {
                    text.read_only = false;
                } else if let Some(huge) = self.huge_tab_mut(id) {
                    huge.read_only = false;
                }
                self.save_tab(id, window, cx);
            }
            Fix::Keep => {
                if let Some(text) = self.tab_mut(id).and_then(|tab| tab.text_tab_mut()) {
                    text.trouble = None;
                } else if let Some(huge) = self.huge_tab_mut(id) {
                    huge.trouble = None;
                }
                cx.notify();
            }
        }
    }

    // The tree

    /// Ask for the name of something new in `folder`.
    pub(super) fn name_new(
        &mut self,
        folder: PathBuf,
        is_folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let naming = Naming::new(
            if is_folder { "New folder" } else { "New file" },
            "Create",
            "",
            Purpose::New { folder, is_folder },
            window,
            cx,
        );
        self.show_dialog(Dialog::Name(Box::new(naming)), cx);
    }

    pub(super) fn rename(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let naming = Naming::new(
            "Rename",
            "Rename",
            &name_of(&path),
            Purpose::Rename(path),
            window,
            cx,
        );
        self.show_dialog(Dialog::Name(Box::new(naming)), cx);
    }

    pub(super) fn create(
        &mut self,
        path: PathBuf,
        is_folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let made = if is_folder {
            std::fs::create_dir_all(&path)
        } else {
            path.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::File::create_new(&path).map(drop))
        };
        if let Err(e) = made {
            self.notify(
                format!("Couldn't create it: {}", disk::reason(&e)),
                None,
                cx,
            );
            return;
        }
        if let Some(project) = &mut self.project {
            project.tree.refresh();
            project.tree.reveal(&path);
        }
        if !is_folder {
            self.open(&path, false, window, cx);
        }
        self.look(cx);
        cx.notify();
    }

    /// Give a file or a folder another name. Open tabs go with it.
    pub(super) fn rename_to(&mut self, old: &Path, new: &Path, cx: &mut Context<Self>) {
        if let Err(e) = std::fs::rename(old, new) {
            self.notify(
                format!("Couldn't rename it: {}", disk::reason(&e)),
                None,
                cx,
            );
            return;
        }
        self.after_renaming(&[(old.to_path_buf(), new.to_path_buf())], cx);
    }

    /// Nothing is ever written over: what has its name taken in the folder
    /// stays where it is, and the rest goes. What lies on another drive is
    /// copied there and then deleted, beside the window. The new places of
    /// what went at once come back.
    pub(super) fn move_all(
        &mut self,
        paths: Vec<PathBuf>,
        folder: &Path,
        cx: &mut Context<Self>,
    ) -> Vec<PathBuf> {
        let (mut moved, mut taken, mut refused) = (Vec::new(), Vec::new(), Vec::new());
        let mut far = Vec::new();
        for path in paths {
            let to = folder.join(name_of(&path));
            if std::fs::symlink_metadata(&to).is_ok() {
                taken.push(path);
                continue;
            }
            match std::fs::rename(&path, &to) {
                Ok(()) => moved.push((path, to)),
                Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => far.push(path),
                Err(e) => refused.push((path, disk::reason(&e))),
            }
        }
        self.carry(far, Some(folder.to_path_buf()), true, cx);
        if !taken.is_empty() {
            let verb = if taken.len() == 1 { "is" } else { "are" };
            self.notify(format!("{} {verb} already there", listed(&taken)), None, cx);
        }
        self.tell_refused("move", refused, cx);
        if !moved.is_empty() {
            self.after_renaming(&moved, cx);
        }
        moved.into_iter().map(|(_, to)| to).collect()
    }

    /// The tabs and the tree follow files that have another place or name.
    pub(super) fn after_renaming(&mut self, moved: &[(PathBuf, PathBuf)], cx: &mut Context<Self>) {
        self.remember_done(super::tree_keys::Done::Moved(moved.to_vec()));
        let renamed: Vec<(u64, PathBuf)> = self
            .tabs()
            .filter_map(|tab| {
                let path = tab.path()?;
                let (old, new) = moved.iter().find(|(old, _)| path.starts_with(old))?;
                let inside = path.strip_prefix(old).ok()?;
                let path = if inside.as_os_str().is_empty() {
                    new.clone()
                } else {
                    new.join(inside)
                };
                Some((tab.id, path))
            })
            .collect();
        for (id, path) in renamed {
            self.name_tab(id, path, cx);
        }
        for (old, new) in moved {
            self.tree.choice.moved(old, new);
            self.trail.moved(old, new);
        }
        self.move_earlier(moved, cx);
        config::notes(cx).moved(moved);
        if let Some(project) = &mut self.project {
            project.tree.refresh();
            for (_, new) in moved {
                project.tree.reveal(new);
            }
        }
        self.read_bases(cx);
        self.look(cx);
        cx.notify();
    }

    /// To the bin. What it doesn't take can be deleted for good, after a
    /// question.
    pub(super) fn delete(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let label = format!("Deleting {}", named(&paths));
        let trying = removing(paths, removal::to_bin, |why| *why == Kept::InUse, cx);
        self.after_removing(label, trying, Self::not_in_the_bin, cx);
    }

    pub(super) fn delete_for_good(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let label = format!("Deleting {}", named(&paths));
        let delete = |path: &Path| removal::for_good(path).map_err(|e| disk::reason(&e));
        let trying = removing(paths, delete, |_| true, cx);
        let failed = |this: &mut Self, refused, cx: &mut Context<Self>| {
            this.tell_refused("delete", refused, cx)
        };
        self.after_removing(label, trying, failed, cx);
    }

    /// Show the work if it takes a while, and then the tree without the files.
    fn after_removing<E: 'static>(
        &mut self,
        label: String,
        trying: Task<Vec<(PathBuf, E)>>,
        failed: impl FnOnce(&mut Self, Vec<(PathBuf, E)>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let job = Arc::new(Job::default());
        self.show_slow_work(label, &job, cx);
        cx.spawn(async move |this, cx| {
            let refused = trying.await;
            let _ = this.update(cx, |this, cx| {
                this.done_working(&job, cx);
                failed(this, refused, cx);
                // A folder that couldn't go whole may have lost some files.
                if let Some(project) = &mut this.project {
                    project.tree.refresh();
                }
                this.reread_files(cx);
                this.look(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn not_in_the_bin(&mut self, kept: Vec<(PathBuf, Kept)>, cx: &mut Context<Self>) {
        let (forbidden, kept): (Vec<_>, Vec<_>) = kept
            .into_iter()
            .partition(|(_, why)| *why == Kept::Forbidden);
        let whose = if forbidden.len() == 1 { "it" } else { "them" };
        let forbidden = forbidden
            .into_iter()
            .map(|(path, _)| (path, format!("you have no rights to {whose}")));
        self.tell_refused("delete", forbidden.collect(), cx);
        if !kept.is_empty() {
            let question = question_for_good(kept);
            self.show_dialog(Dialog::Ask(Box::new(question)), cx);
        }
    }

    /// One message for all files the system refused for the same reason.
    pub(super) fn tell_refused(
        &mut self,
        what: &str,
        refused: Vec<(PathBuf, String)>,
        cx: &mut Context<Self>,
    ) {
        let mut reasons: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
        for (path, why) in refused {
            reasons.entry(why).or_default().push(path);
        }
        for (why, paths) in reasons {
            let names = listed(&paths);
            self.notify(format!("Couldn't {what} {names}: {why}"), None, cx);
        }
    }
}

/// A command of git, this window's own too, has files open for a moment.
const TRIES: usize = 4;
const AGAIN: Duration = Duration::from_millis(300);

/// Delete beside the window, some times over while `passes` says that the
/// reason may be gone in a moment. What stays comes back with its reason.
fn removing<E: Send + 'static>(
    paths: Vec<PathBuf>,
    delete: impl Fn(&Path) -> Result<(), E> + Copy + Send + 'static,
    passes: impl Fn(&E) -> bool + 'static,
    cx: &App,
) -> Task<Vec<(PathBuf, E)>> {
    cx.spawn(async move |cx| {
        let (mut left, mut stays) = (paths, Vec::new());
        for _ in 1..TRIES {
            let refused = cx.background_spawn(alone(left, delete)).await;
            let (again, kept): (Vec<_>, Vec<_>) =
                refused.into_iter().partition(|(_, why)| passes(why));
            stays.extend(kept);
            if again.is_empty() {
                return stays;
            }
            left = again.into_iter().map(|(path, _)| path).collect();
            cx.background_executor().timer(AGAIN).await;
        }
        stays.extend(cx.background_spawn(alone(left, delete)).await);
        stays
    })
}

/// On a thread that ends with it: the Recycle Bin is asked through COM, which
/// settles on the thread it is first used on.
async fn alone<E: Send + 'static>(
    paths: Vec<PathBuf>,
    delete: impl Fn(&Path) -> Result<(), E> + Send + 'static,
) -> Vec<(PathBuf, E)> {
    let each = move |path: PathBuf| delete(&path).err().map(|why| (path, why));
    std::thread::spawn(move || paths.into_iter().filter_map(each).collect())
        .join()
        .expect("deleting doesn't panic")
}

fn question_for_good(kept: Vec<(PathBuf, Kept)>) -> Question {
    let in_use = kept.iter().any(|(_, why)| *why == Kept::InUse);
    let (text, items) = match kept.as_slice() {
        [(path, why)] => why_not_in_the_bin(&name_of(path), why),
        several => why_several_stay(several),
    };
    let paths: Vec<PathBuf> = kept.into_iter().map(|(path, _)| path).collect();
    Question {
        title: "Delete for good".into(),
        text: format!("{text} What is deleted for good doesn't come back."),
        items,
        accept: "Delete for good",
        typed: None,
        danger: true,
        tick: None,
        other: in_use.then(|| ("Try again", Act::Delete(paths.clone()))),
        then: Act::DeleteForGood(paths),
    }
}

/// The reasons stand in a list, each beside its file.
fn why_several_stay(kept: &[(PathBuf, Kept)]) -> (String, Vec<String>) {
    let bin = super::act::trash_name();
    let items = kept
        .iter()
        .map(|(path, why)| format!("{}: {}", name_of(path), why.said(bin)))
        .collect();
    let paths: Vec<PathBuf> = kept.iter().map(|(path, _)| path.clone()).collect();
    (
        format!("{} can't go to the {bin}.", counted_paths(&paths)),
        items,
    )
}

fn why_not_in_the_bin(name: &str, why: &Kept) -> (String, Vec<String>) {
    let bin = super::act::trash_name();
    let text = match why {
        Kept::InUse => format!(
            "{name} can't go to the {bin}: another program has something in it open, an editor that watches it or a terminal. Close it there and try again, or delete {name} for good."
        ),
        Kept::TooLarge => format!("{name} is too large for the {bin}."),
        Kept::NoBin => {
            format!("{name} can't go to the {bin}: this drive has none, or it is turned off.")
        }
        Kept::Forbidden | Kept::Other(_) => format!("{name} can't go to the {bin}."),
    };
    let items = match why {
        Kept::Other(said) => vec![said.clone()],
        _ => Vec::new(),
    };
    (text, items)
}

/// What is wrong with a name typed in a dialog, in words.
pub(super) fn judge_name(
    folder: &Path,
    name: &str,
    keeps: Option<&Path>,
) -> Result<PathBuf, String> {
    check_name(folder, name, keeps).map_err(|error| match error {
        NameError::Empty => "Type a name".to_string(),
        NameError::Taken => "There is one with this name already".to_string(),
        NameError::Character(c) => format!("A name can't have {c} in it"),
    })
}

/// The endings as the menu of the status bar names them.
pub(super) fn ending_name(format: Format) -> &'static str {
    if format.mixed {
        "Mixed"
    } else {
        format.ending.name()
    }
}

/// What an ending is called in its menu.
pub(super) fn ending_label(ending: LineEnding) -> &'static str {
    match ending {
        LineEnding::Lf => "LF, macOS and Linux",
        LineEnding::Crlf => "CRLF, Windows",
        LineEnding::Cr => "CR, old Mac files",
    }
}

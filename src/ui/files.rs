//! Saving, and the files of the tree: new ones, renaming, deleting (spec 3.4
//! and 7.3).

use super::act::Act;
use super::dialogs::{Dialog, Naming, Purpose, Question};
use super::editing::Fix;
use super::tabs::Content;
use super::text_tab::Trouble;
use super::{Workbench, config};
use crate::files::disk::{self, SaveError};
use crate::files::removal::{self, Kept};
use crate::files::tree::{NameError, check_name};
use crate::files::{logged, name_of};
use crate::git::job::Job;
use crate::text::encoding::{Charset, Format, LineEnding};
use crate::text::{language, lines};
use gpui_kit::*;
use std::cell::RefCell;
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

    fn saved(
        &mut self,
        id: u64,
        result: Result<disk::Stamp, SaveError>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(text) = self.tab_mut(id).and_then(|tab| tab.text_tab_mut()) else {
            return false;
        };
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
            self.keep_session(cx);
            self.look(cx);
        }
        cx.notify();
        ok
    }

    /// Trim the ends of lines and end the file with a newline, where the
    /// project or the settings ask for it.
    fn tidy(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let settings = config::settings(cx).clone();
        let Some(tab) = self.tab(id).and_then(|tab| tab.text_tab()) else {
            return;
        };
        let text = tab.text(cx);
        let mut tidy = if tab.trim.unwrap_or(settings.trim_on_save) {
            lines::trim_trailing(&text)
        } else {
            text.clone()
        };
        if settings.spaces_on_save && tab.spaces && !keeps_tabs(&tab.name, &settings.keep_tabs) {
            tidy = lines::spaces_for_tabs(&tidy, tab.width);
        }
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
        let name = match self.tab(id).map(|tab| &tab.content) {
            Some(Content::Text(text)) if text.path.is_none() => format!("{}.txt", text.name),
            Some(Content::Text(text)) => text.name.clone(),
            Some(Content::Huge(huge)) => huge.name.clone(),
            _ => return,
        };
        let asking = ask(Asked::Place, self.start_folder(), &name, window);
        cx.spawn_in(window, async move |this, cx| {
            if let Some(path) = asking.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.name_tab(id, path, cx);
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
                let is_file = tab.text_tab().is_some_and(|text| text.path.is_some());
                let is_huge = tab.huge_tab().is_some_and(|huge| huge.path.is_some());
                tab.is_dirty() && (is_file || is_huge)
            })
            .map(|tab| tab.id)
            .collect();
        for id in dirty {
            if self.save_tab(id, window, cx) == Saving::Failed {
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
                match self.tab_mut(id).map(|tab| &mut tab.content) {
                    Some(Content::Text(text)) => text.format.charset = Charset::UTF8,
                    Some(Content::Huge(huge)) => huge.format.charset = Charset::UTF8,
                    _ => {}
                }
                self.save_tab(id, window, cx);
            }
            Fix::MakeWritable => {
                let path = self
                    .tab(id)
                    .and_then(|tab| tab.path())
                    .map(Path::to_path_buf);
                if let Some(Err(e)) = path.map(|path| disk::make_writable(&path)) {
                    self.notify(
                        format!("Couldn't change it: {}", disk::reason(&e)),
                        None,
                        cx,
                    );
                    return;
                }
                match self.tab_mut(id).map(|tab| &mut tab.content) {
                    Some(Content::Text(text)) => text.read_only = false,
                    Some(Content::Huge(huge)) => huge.read_only = false,
                    _ => {}
                }
                self.save_tab(id, window, cx);
            }
            Fix::Keep => {
                match self.tab_mut(id).map(|tab| &mut tab.content) {
                    Some(Content::Text(text)) => text.trouble = None,
                    Some(Content::Huge(huge)) => huge.trouble = None,
                    _ => {}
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
        let moved: Vec<(u64, PathBuf)> = self
            .tabs()
            .filter_map(|tab| {
                let inside = tab.path()?.strip_prefix(old).ok()?;
                let path = if inside.as_os_str().is_empty() {
                    new.to_path_buf()
                } else {
                    new.join(inside)
                };
                Some((tab.id, path))
            })
            .collect();
        for (id, path) in moved {
            self.name_tab(id, path, cx);
        }
        if let Some(project) = &mut self.project {
            project.tree.refresh();
            project.tree.reveal(new);
        }
        self.read_bases(cx);
        self.look(cx);
        cx.notify();
    }

    /// Nothing is ever written over: a name that is taken stops it.
    pub(super) fn move_path(&mut self, path: &Path, to: &Path, cx: &mut Context<Self>) {
        if to.exists() {
            let name = name_of(to);
            self.notify(format!("{name} is already there"), None, cx);
            return;
        }
        self.rename_to(path, to, cx);
    }

    /// To the bin. What it doesn't take can be deleted for good, after a
    /// question.
    pub(super) fn delete(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let trying = removing(path.clone(), removal::to_bin, |why| *why == Kept::InUse, cx);
        self.after_removing(path, trying, Self::not_in_the_bin, cx);
    }

    pub(super) fn delete_for_good(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let delete = |path: &Path| removal::for_good(path).map_err(|e| disk::reason(&e));
        let trying = removing(path.clone(), delete, |_| true, cx);
        self.after_removing(path, trying, Self::not_deleted, cx);
    }

    /// Show the work if it takes a while, and then the tree without the file.
    fn after_removing<E: 'static>(
        &mut self,
        path: PathBuf,
        trying: Task<Result<(), E>>,
        failed: impl FnOnce(&mut Self, PathBuf, E, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let job = Arc::new(Job::default());
        self.show_slow_work(format!("Deleting {}", name_of(&path)), &job, cx);
        cx.spawn(async move |this, cx| {
            let gone = trying.await;
            let _ = this.update(cx, |this, cx| {
                this.done_working(&job, cx);
                if let Err(why) = gone {
                    failed(this, path, why, cx);
                }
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

    pub(super) fn not_in_the_bin(&mut self, path: PathBuf, why: Kept, cx: &mut Context<Self>) {
        if why == Kept::Forbidden {
            return self.not_deleted(path, "you have no rights to it".into(), cx);
        }
        let question = question_for_good(path, why);
        self.show_dialog(Dialog::Ask(Box::new(question)), cx);
    }

    fn not_deleted(&mut self, path: PathBuf, why: String, cx: &mut Context<Self>) {
        self.notify(
            format!("Couldn't delete {}: {why}", name_of(&path)),
            None,
            cx,
        );
    }
}

/// A command of git, this window's own too, has files open for a moment.
const TRIES: usize = 4;
const AGAIN: Duration = Duration::from_millis(300);

/// Delete beside the window, some times over while `passes` says that the
/// reason may be gone in a moment.
fn removing<E: Send + 'static>(
    path: PathBuf,
    delete: impl Fn(&Path) -> Result<(), E> + Copy + Send + 'static,
    passes: impl Fn(&E) -> bool + 'static,
    cx: &App,
) -> Task<Result<(), E>> {
    cx.spawn(async move |cx| {
        for _ in 1..TRIES {
            match cx.background_spawn(alone(path.clone(), delete)).await {
                Err(why) if passes(&why) => {}
                done => return done,
            }
            cx.background_executor().timer(AGAIN).await;
        }
        cx.background_spawn(alone(path, delete)).await
    })
}

/// On a thread that ends with it: the Recycle Bin is asked through COM, which
/// settles on the thread it is first used on.
async fn alone<E: Send + 'static>(
    path: PathBuf,
    delete: impl Fn(&Path) -> Result<(), E> + Send + 'static,
) -> Result<(), E> {
    std::thread::spawn(move || delete(&path))
        .join()
        .expect("deleting doesn't panic")
}

fn question_for_good(path: PathBuf, why: Kept) -> Question {
    let (name, bin) = (name_of(&path), super::act::trash_name());
    let in_use = why == Kept::InUse;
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
        Kept::Other(said) => vec![said],
        _ => Vec::new(),
    };
    Question {
        title: "Delete for good".into(),
        text: format!("{text} What is deleted for good doesn't come back."),
        items,
        accept: "Delete for good",
        typed: None,
        danger: true,
        tick: None,
        other: in_use.then(|| ("Try again", Act::Delete(path.clone()))),
        then: Act::DeleteForGood(path),
    }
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

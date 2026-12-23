//! A file that is read in parts, in its tab (spec 3.1 and 3.5): how it is
//! opened, read on in the background, saved, and followed when another program
//! writes to it.

use super::command::Cmd;
use super::files::Saving;
use super::huge_editor::{HugeEditor, HugeEvent, Step};
use super::huge_find::Hunt;
use super::moves::Paragraph;
use super::text_tab::{Trouble, indentation};
use super::{Workbench, config};
use crate::files::disk::{self, Stamp};
use crate::files::name_of;
use crate::huge::document::{Document, Selection, Text};
use crate::huge::save::{self, Failure};
use crate::huge::source::Original;
use crate::huge::typing::Habits;
use crate::journal::{self, Base, Entry};
use crate::keeping::Unsaved;
use crate::session::Tab;
use crate::text::editorconfig::Rules;
use crate::text::encoding::{Charset, Format};
use crate::text::language::{self, Language};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::*;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// So much of a file is looked through between two looks at the progress.
const LOOKED: u64 = 64 * 1024 * 1024;

/// What is read of the beginning to tell the language and the indentation.
const SAMPLE: u64 = 256 * 1024;

/// What is done with the whole text in the background.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Busy {
    Saving,
    Replacing,
}

/// A place by its line, both from 0. The columns are bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Place {
    pub line: u64,
    pub columns: Range<u64>,
    /// The line at the top of the window.
    pub top: Option<u64>,
}

enum Wanted {
    Place(Place),
    /// What was selected and what stood at the top, in bytes.
    Offsets(Range<u64>, u64),
}

/// Changes that were not saved, as they were kept.
struct Waiting {
    /// The name of their file, which stays until they are in the text.
    name: String,
    base: Base,
    entries: Vec<Entry>,
}

pub(crate) struct HugeTab {
    /// A version out of git has none.
    pub path: Option<PathBuf>,
    /// Where the file lies, when a link led to it.
    pub link: Option<PathBuf>,
    pub name: String,
    pub editor: Entity<HugeEditor>,
    pub format: Format,
    pub saved_format: Format,
    pub language: &'static Language,
    /// The file as it was when it was looked at last.
    pub stamp: Stamp,
    /// The file as it is now, while it is looked at in the background; `stamp`
    /// takes it once that is done, so a save meanwhile still sees the change.
    looking_at: Option<Stamp>,
    pub read_only: bool,
    pub trouble: Option<Trouble>,
    pub dirty: bool,
    pub busy: Option<Busy>,
    /// Where to go once the file is read that far.
    wanted: Option<Wanted>,
    /// Changes of the last run that are put in once the file is read.
    waiting: Option<Arc<Waiting>>,
    pub(super) hunt: Hunt,
    _subscription: Subscription,
}

/// What of a tab can go to another window.
pub(crate) struct Packed {
    path: Option<PathBuf>,
    name: String,
    format: Format,
    saved_format: Format,
    language: &'static Language,
    habits: Habits,
    stamp: Stamp,
    read_only: bool,
    trouble: Option<Trouble>,
    document: Document,
    selections: Vec<Selection>,
    top: u64,
}

impl Packed {
    pub fn of_file(
        path: PathBuf,
        original: Arc<Original>,
        read_only: bool,
        rules: &Rules,
        cx: &App,
    ) -> Packed {
        let name = name_of(&path);
        let mut packed = Packed::named(name, &path, original, rules, cx);
        packed.path = Some(path);
        packed.read_only = read_only;
        packed
    }

    /// A file as it was in a commit, to read and to copy from.
    pub fn of_version(name: String, of: &Path, original: Arc<Original>, cx: &App) -> Packed {
        let mut packed = Packed::named(name, of, original, &Rules::default(), cx);
        packed.read_only = true;
        packed
    }

    /// `like` tells the language.
    fn named(
        name: String,
        like: &Path,
        original: Arc<Original>,
        rules: &Rules,
        cx: &App,
    ) -> Packed {
        let settings = config::settings(cx);
        let format = original.format();
        let stamp = original.stamp;
        let document = Document::new(original);
        let text = document.text();
        let start = text.read(0..text.floor(SAMPLE));
        let (spaces, width) = indentation(&start, rules, settings);
        Packed {
            language: language::of(Some(like), &start, &settings.file_types),
            path: None,
            name,
            format,
            saved_format: format,
            habits: Habits {
                pairs: settings.auto_close,
                spaces,
                width,
            },
            stamp,
            read_only: false,
            trouble: None,
            document,
            selections: vec![Selection::default()],
            top: 0,
        }
    }
}

impl HugeTab {
    pub fn unpack(packed: Packed, window: &mut Window, cx: &mut Context<Workbench>) -> HugeTab {
        let dirty = packed.document.is_dirty() || packed.format != packed.saved_format;
        let editor = cx.new(|cx| {
            let mut editor =
                HugeEditor::new(packed.document, packed.habits, packed.language, window, cx);
            editor.selections = packed.selections;
            editor.stand_at(packed.top);
            editor
        });
        let events = cx.subscribe_in(&editor, window, Workbench::huge_event);
        HugeTab {
            name: packed.name,
            link: packed.path.as_deref().and_then(disk::leads_to),
            path: packed.path,
            editor,
            format: packed.format,
            saved_format: packed.saved_format,
            language: packed.language,
            stamp: packed.stamp,
            looking_at: None,
            read_only: packed.read_only,
            trouble: packed.trouble,
            dirty,
            busy: None,
            wanted: None,
            waiting: None,
            hunt: Hunt::default(),
            _subscription: events,
        }
    }

    /// Take the text out of the tab, which is about to be closed.
    pub fn pack(&mut self, cx: &mut App) -> Packed {
        self.hunt.stop();
        let (document, habits, selections, top) = self.editor.update(cx, |editor, _| {
            let nothing = Document::new(editor.text().original().clone());
            (
                std::mem::replace(&mut editor.document, nothing),
                editor.habits,
                editor.selections.clone(),
                editor.top,
            )
        });
        self.dirty = false;
        Packed {
            path: self.path.clone(),
            name: self.name.clone(),
            format: self.format,
            saved_format: self.saved_format,
            language: self.language,
            habits,
            stamp: self.stamp,
            read_only: self.read_only,
            trouble: self.trouble.clone(),
            document,
            selections,
            top,
        }
    }

    pub fn original(&self, cx: &App) -> Arc<Original> {
        self.editor.read(cx).text().original().clone()
    }

    /// How much of the file is known, while it is not all of it.
    pub fn reading(&self, cx: &App) -> Option<f32> {
        let original = self.original(cx);
        let is_done = original.index().is_done();
        (!is_done).then(|| original.share())
    }

    pub fn look_dirty(&mut self, cx: &App) {
        self.dirty = self.format != self.saved_format
            || self.waiting.is_some()
            || self.editor.read(cx).document.is_dirty();
    }

    /// Why nothing can be done with the whole text now.
    pub fn is_held_up(&self) -> Option<&'static str> {
        if self.waiting.is_some() {
            Some("Wait until the unsaved changes are brought back")
        } else if self.busy.is_some() {
            Some("Wait until the file is saved")
        } else {
            None
        }
    }

    /// The tab as it is written down, with what was changed.
    pub fn kept(&mut self, keep: bool, cx: &mut App) -> Option<(Tab, Option<Unsaved>)> {
        let path = self.path.clone()?;
        let (text, news) = self.editor.update(cx, |editor, _| {
            (editor.text().clone(), editor.document.take_news())
        });
        let editor = self.editor.read(cx);
        let (selection, top) = match &self.wanted {
            Some(Wanted::Offsets(selection, top)) => (selection.clone(), *top),
            _ => (editor.main().range(), editor.top),
        };
        let name = self.waiting.as_ref().map(|waiting| waiting.name.clone());
        let is_new = self.dirty && keep && name.is_none();
        let tab = Tab {
            path: Some(path),
            name: self.name.clone(),
            unsaved: name.filter(|_| keep),
            size: self.stamp.size,
            modified: self.stamp.modified,
            selection: (selection.start as usize, selection.end as usize),
            top,
            encoding: self.saved_format.charset.name().to_string(),
            save_encoding: (self.format.charset != self.saved_format.charset)
                .then(|| self.format.charset.name().to_string()),
            mark: self.format.mark,
            ending: self.format.ending,
            language: Some(self.language.name.to_string()),
            ..Tab::default()
        };
        Some((tab, is_new.then(|| Unsaved::Parts(text, news))))
    }

    /// Go where the tab was in the last run.
    pub fn look_where(&mut self, kept: &Tab, cx: &mut App) {
        let (start, end) = (kept.selection.0 as u64, kept.selection.1 as u64);
        self.go(Wanted::Offsets(start..end, kept.top), cx);
    }

    /// Put these changes in once the file is looked through. Until then nothing
    /// else can be changed.
    pub fn wait_for(&mut self, kept: &Tab, base: Base, entries: Vec<Entry>, cx: &mut App) {
        let (start, end) = (kept.selection.0 as u64, kept.selection.1 as u64);
        self.wanted = Some(Wanted::Offsets(start..end, kept.top));
        self.waiting = Some(Arc::new(Waiting {
            name: kept.unsaved.clone().unwrap_or_default(),
            base,
            entries,
        }));
        self.format.ending = kept.ending;
        self.format.mark = kept.mark;
        if let Some(charset) = kept.save_encoding.as_deref().and_then(Charset::named) {
            self.format.charset = charset;
        }
        self.dirty = true;
        self.editor.update(cx, |editor, _| editor.is_locked = true);
    }

    /// Everything that was typed, in the order of the text.
    fn typed(&self, cx: &App) -> String {
        match &self.waiting {
            Some(waiting) => journal::typed(waiting.base, &waiting.entries),
            None => self.editor.read(cx).document.typed(),
        }
    }

    /// Where the caret is, and the line at the top.
    fn place(&self, cx: &App) -> Place {
        let editor = self.editor.read(cx);
        let text = editor.text();
        let head = editor.main().head;
        let line = text.line_of(head);
        let column = head - text.line_start(line);
        Place {
            line,
            columns: column..column,
            top: Some(text.line_of(editor.top)),
        }
    }

    /// Go to a place, or wait until the file is read that far.
    pub(super) fn go_to(&mut self, place: Place, cx: &mut App) {
        self.go(Wanted::Place(place), cx);
    }

    fn go(&mut self, wanted: Wanted, cx: &mut App) {
        let is_read = self.reading(cx).is_none();
        let is_there = {
            let text = self.editor.read(cx).text();
            match &wanted {
                Wanted::Place(place) => place.line + 1 < text.lines(),
                Wanted::Offsets(range, top) => range.end.max(*top) < text.len(),
            }
        };
        if self.waiting.is_some() || !is_read && !is_there {
            self.wanted = Some(wanted);
            return;
        }
        self.wanted = None;
        self.editor.update(cx, |editor, cx| match wanted {
            Wanted::Place(place) => editor.show_place(&place, cx),
            Wanted::Offsets(range, top) => editor.show_offsets(range, top, cx),
        });
    }
}

impl Workbench {
    pub(crate) fn huge(&self) -> Option<&HugeTab> {
        self.active_tab().and_then(super::tabs::Tab::huge_tab)
    }

    pub(super) fn huge_mut(&mut self) -> Option<&mut HugeTab> {
        self.active_tab_mut()
            .and_then(super::tabs::Tab::huge_tab_mut)
    }

    pub(super) fn huge_tab(&self, id: u64) -> Option<&HugeTab> {
        self.tab(id).and_then(super::tabs::Tab::huge_tab)
    }

    pub(super) fn huge_tab_mut(&mut self, id: u64) -> Option<&mut HugeTab> {
        self.tab_mut(id).and_then(super::tabs::Tab::huge_tab_mut)
    }

    fn huge_event(
        &mut self,
        editor: &Entity<HugeEditor>,
        event: &HugeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_its = |tab: &super::tabs::Tab| {
            tab.huge_tab()
                .is_some_and(|huge| huge.editor.entity_id() == editor.entity_id())
        };
        match event {
            HugeEvent::Changed => {
                let Some(tab) = self.tabs_mut().find(|tab| is_its(tab)) else {
                    return;
                };
                let id = tab.id;
                if let Some(huge) = tab.huge_tab_mut() {
                    huge.look_dirty(cx);
                }
                // Editing turns a preview into a tab that stays (spec 2.1).
                tab.preview &= !tab.is_dirty();
                self.hunt_again(id, cx);
                self.settle(window, cx);
            }
            HugeEvent::Focused => self.focused_group(is_its, cx),
            HugeEvent::Refused(why) => self.notify(why.clone(), None, cx),
            HugeEvent::Moved => {}
        }
        cx.notify();
    }

    // Reading

    /// Look through the rest of a file; the window goes on meanwhile.
    pub(super) fn read_rest(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(original) = self.huge_tab(id).map(|huge| huge.original(cx)) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            loop {
                let looked = cx
                    .background_spawn({
                        let original = original.clone();
                        async move { original.look_on(LOOKED) }
                    })
                    .await;
                let goes_on = this.update(cx, |this, cx| this.have_read(id, &original, looked, cx));
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    /// Show what was found of the file; whether there is more of it.
    fn have_read(
        &mut self,
        id: u64,
        original: &Arc<Original>,
        looked: std::io::Result<bool>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(huge) = self.huge_tab_mut(id) else {
            return false;
        };
        if !Arc::ptr_eq(&huge.original(cx), original) {
            return false;
        }
        huge.editor.update(cx, |editor, cx| {
            editor.document.grow();
            cx.notify();
        });
        // The encoding and the line ends are sure only at the end.
        let format = original.format();
        if huge.format == huge.saved_format {
            huge.format = format;
        }
        huge.saved_format = format;
        if let Some(wanted) = huge.wanted.take() {
            huge.go(wanted, cx);
        }
        let goes_on = matches!(looked, Ok(false));
        if let Err(e) = looked {
            huge.trouble = Some(Trouble::ReadFailed(disk::reason(&e)));
        } else if !goes_on {
            if original.is_lossy() && huge.trouble.is_none() {
                huge.trouble = Some(Trouble::Lossy);
            }
            self.hunt_again(id, cx);
            self.bring_back(id, cx);
            self.look_at_file(id, cx);
        }
        cx.notify();
        goes_on
    }

    /// Put in the changes of the last run, now that the whole file is known.
    fn bring_back(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(huge) = self.huge_tab(id) else {
            return;
        };
        let Some(waiting) = huge.waiting.clone() else {
            return;
        };
        let original = huge.original(cx);
        let bringing = cx.background_spawn({
            let (original, waiting) = (original.clone(), waiting.clone());
            async move { Document::brought_back(original, &waiting.entries) }
        });
        cx.spawn(async move |this, cx| {
            let document = bringing.await;
            let _ = this.update(cx, |this, cx| {
                let Some(huge) = this.huge_tab_mut(id) else {
                    return;
                };
                // It may have grown meanwhile, and is looked through again.
                let is_same = Arc::ptr_eq(&huge.original(cx), &original);
                if !is_same || huge.waiting.is_none() {
                    return;
                }
                huge.waiting = None;
                huge.editor.update(cx, |editor, cx| {
                    editor.is_locked = false;
                    editor.show(document, cx);
                });
                if let Some(wanted) = huge.wanted.take() {
                    huge.go(wanted, cx);
                }
                huge.look_dirty(cx);
                this.hunt_again(id, cx);
                cx.notify();
            });
        })
        .detach();
    }

    // Other programs

    /// Compare the file with what is shown; whether something is to be told.
    pub(super) fn look_at_file(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(huge) = self.huge_tab_mut(id) else {
            return;
        };
        let Some(path) = huge.path.clone() else {
            return;
        };
        let now = Stamp::of(&path);
        let Some(now) = now else {
            if huge.trouble != Some(Trouble::Deleted) {
                huge.trouble = Some(Trouble::Deleted);
                cx.notify();
            }
            return;
        };
        if huge.trouble == Some(Trouble::Deleted) {
            huge.trouble = None;
            cx.notify();
        }
        // While the file is read or written it is looked at again afterwards.
        let is_known = now == huge.stamp || huge.looking_at == Some(now);
        if is_known || huge.busy.is_some() || huge.reading(cx).is_some() {
            return;
        }
        huge.looking_at = Some(now);
        let original = huge.original(cx);
        let (charset, dirty) = (huge.saved_format.charset, huge.dirty);
        let line = huge.place(cx).line;
        let looking = cx.background_spawn({
            let original = original.clone();
            async move { changed_outside(&original, &path, charset, dirty, line) }
        });
        cx.spawn(async move |this, cx| {
            let found = looking.await;
            let _ = this.update(cx, |this, cx| {
                this.changed_outside(id, &original, now, found, cx)
            });
        })
        .detach();
    }

    fn changed_outside(
        &mut self,
        id: u64,
        original: &Arc<Original>,
        now: Stamp,
        found: std::io::Result<Outside>,
        cx: &mut Context<Self>,
    ) {
        let Some(huge) = self.huge_tab_mut(id) else {
            return;
        };
        huge.looking_at = None;
        if !Arc::ptr_eq(&huge.original(cx), original) {
            return;
        }
        match found {
            Ok(Outside::Longer(grown)) => {
                huge.stamp = grown.stamp;
                huge.editor.update(cx, |editor, cx| {
                    editor.document.follow(Arc::new(grown));
                    cx.notify();
                });
                self.read_rest(id, cx);
            }
            Ok(Outside::Another(new)) if !huge.dirty => self.take_file(id, new, cx),
            Ok(Outside::Overwritten) => {
                huge.stamp = now;
                huge.trouble = Some(Trouble::Overwritten);
            }
            Ok(_) => {
                huge.stamp = now;
                huge.trouble = Some(Trouble::ChangedOnDisk);
            }
            Err(e) => {
                log::warn!("cannot read a large file again: {e}");
                // The other program may still hold it; it is tried again.
                huge.stamp = original.stamp;
            }
        }
        cx.notify();
    }

    /// Show a file that was opened anew in place of the old text; the caret
    /// stays on its line.
    fn take_file(&mut self, id: u64, original: Original, cx: &mut Context<Self>) {
        let Some(huge) = self.huge_tab_mut(id) else {
            return;
        };
        let place = huge.place(cx);
        huge.format = original.format();
        huge.saved_format = huge.format;
        huge.stamp = original.stamp;
        huge.trouble = None;
        huge.waiting = None;
        huge.dirty = false;
        huge.editor.update(cx, |editor, cx| {
            editor.is_locked = false;
            editor.show(Document::new(Arc::new(original)), cx);
        });
        huge.go_to(place, cx);
        self.read_rest(id, cx);
        self.hunt_again(id, cx);
        cx.notify();
    }

    /// Read the file again as it is on the disk, or in another encoding.
    pub(super) fn read_again(&mut self, id: u64, charset: Option<Charset>, cx: &mut Context<Self>) {
        let Some(huge) = self.huge_tab(id) else {
            return;
        };
        let Some(path) = huge.path.clone() else {
            return;
        };
        let charset = charset.unwrap_or(huge.saved_format.charset);
        let line = huge.place(cx).line;
        let reading = cx.background_spawn(async move {
            let new = Original::open(&path, Some(charset), charset)?;
            read_to_line(&new, line)?;
            std::io::Result::Ok(new)
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| match read {
                Ok(new) => this.take_file(id, new, cx),
                Err(e) => {
                    if let Some(huge) = this.huge_tab_mut(id) {
                        huge.trouble = Some(Trouble::ReadFailed(disk::reason(&e)));
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The file was overwritten in place: what was typed is all that is left of
    /// the text. It goes to a tab of its own, and here the file is shown as it
    /// is now.
    pub(super) fn rescue_typed(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(huge) = self.huge_tab(id) else {
            return;
        };
        let typed = huge.typed(cx);
        self.read_again(id, None, cx);
        self.new_file(window, cx);
        if let Some(tab) = self.text() {
            super::editing::replace_text(&tab.editor.clone(), &typed, window.window_handle(), cx);
        }
    }

    // Saving

    /// Write the file in the background. Typing goes on meanwhile and is
    /// unsaved afterwards.
    pub(super) fn save_huge(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Saving {
        let Some(huge) = self.huge_tab_mut(id) else {
            return Saving::Done;
        };
        if huge.busy.is_some() {
            return Saving::GoesOn;
        }
        if let Some(why) = huge.is_held_up() {
            self.notify(why, None, cx);
            return Saving::Failed;
        }
        let Some(path) = huge.path.clone() else {
            self.save_as(id, window, cx);
            return Saving::Failed;
        };
        if huge.trouble == Some(Trouble::ChangedOnDisk) {
            let name = huge.name.clone();
            self.tell_overtaken(&name, cx);
            return Saving::Failed;
        }
        let (original, known) = (huge.original(cx), huge.stamp);
        huge.busy = Some(Busy::Saving);
        let label = format!("Saving {}", huge.name);
        let job = self.begin_working(label, cx);
        cx.spawn_in(window, async move |this, cx| {
            let looking = cx.background_spawn({
                let path = path.clone();
                async move { before_saving(&original, &path, known) }
            });
            let found = looking.await;
            let begun = this.update(cx, |this, cx| this.begin_saving(id, found, cx));
            let saved = match begun {
                Ok(Ok((text, format))) => {
                    let writing = cx.background_spawn({
                        let job = job.clone();
                        async move {
                            save::save(&text, &path, format, &mut |done| {
                                job.reach(done, text.len());
                                !job.is_stopped()
                            })
                        }
                    });
                    writing.await
                }
                Ok(Err(trouble)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.done_working(&job, cx);
                        this.cannot_save(id, trouble, cx);
                    });
                    return;
                }
                Err(_) => return,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.done_working(&job, cx);
                this.have_saved(id, saved, window, cx);
            });
        })
        .detach();
        cx.notify();
        Saving::GoesOn
    }

    fn begin_saving(
        &mut self,
        id: u64,
        found: std::io::Result<Outside>,
        cx: &mut Context<Self>,
    ) -> Result<(Text, Format), Trouble> {
        let grown = match found {
            Ok(Outside::Nothing) => None,
            Ok(Outside::Longer(grown)) => Some(Arc::new(grown)),
            Ok(Outside::Changed) => return Err(Trouble::ChangedOnDisk),
            Ok(_) => return Err(Trouble::Overwritten),
            Err(e) => return Err(Trouble::ReadFailed(disk::reason(&e))),
        };
        let Some(huge) = self.huge_tab_mut(id) else {
            return Err(Trouble::Deleted);
        };
        if let Some(grown) = &grown {
            huge.stamp = grown.stamp;
        }
        let text = huge.editor.update(cx, |editor, _| {
            match grown {
                Some(grown) => editor.document.follow(grown),
                None => editor.document.grow(),
            }
            editor.document.begin_saving()
        });
        Ok((text, huge.format))
    }

    fn cannot_save(&mut self, id: u64, trouble: Trouble, cx: &mut Context<Self>) {
        self.closing = None;
        let is_overtaken = trouble == Trouble::ChangedOnDisk;
        let Some(huge) = self.huge_tab_mut(id) else {
            return;
        };
        huge.busy = None;
        huge.trouble = Some(trouble);
        if is_overtaken {
            let now = huge.path.as_deref().and_then(Stamp::of);
            huge.stamp = now.unwrap_or(huge.stamp);
            let name = huge.name.clone();
            self.tell_overtaken(&name, cx);
        }
        cx.notify();
    }

    fn have_saved(
        &mut self,
        id: u64,
        saved: Result<Original, Failure>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(huge) = self.huge_tab_mut(id) else {
            return;
        };
        huge.busy = None;
        let is_saved = saved.is_ok();
        match saved {
            Ok(original) => {
                huge.saved_format = original.format();
                huge.format.mixed = false;
                huge.stamp = original.stamp;
                huge.trouble = None;
                huge.read_only = false;
                huge.editor.update(cx, |editor, cx| {
                    editor.document.end_saving(Arc::new(original));
                    cx.notify();
                });
            }
            Err(failure) => {
                huge.editor
                    .update(cx, |editor, _| editor.document.fail_saving());
                if let Failure::Save(e) = failure {
                    huge.trouble = Some(Trouble::of(e));
                }
            }
        }
        huge.look_dirty(cx);
        if is_saved {
            self.keep_session(cx);
            self.look(cx);
            self.close_what_is_saved(window, cx);
        } else {
            self.closing = None;
        }
        cx.notify();
    }

    /// Whether some file is being written; the window has to stay until then.
    pub(super) fn is_saving(&self) -> bool {
        self.tabs()
            .filter_map(super::tabs::Tab::huge_tab)
            .any(|huge| huge.busy == Some(Busy::Saving))
    }

    // Commands

    /// Whether a command can be used in a file that is read in parts; `None`
    /// for those that don't ask for its text.
    pub(super) fn can_huge(&self, cmd: Cmd) -> Option<bool> {
        self.huge()?;
        match cmd {
            Cmd::SaveAs
            | Cmd::Find
            | Cmd::Replace
            | Cmd::FindNext
            | Cmd::FindPrevious
            | Cmd::GoToLine
            | Cmd::CopyPath
            | Cmd::Undo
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
            | Cmd::Columns(_)
            | Cmd::Paragraph(_)
            | Cmd::Line(_) => Some(true),
            Cmd::FindAll | Cmd::ReplaceOne | Cmd::ReplaceAll => Some(self.find.open),
            _ => None,
        }
    }

    /// Run a command on a file that is read in parts; `false` for one that is
    /// the same for every tab.
    pub(super) fn run_on_huge(
        &mut self,
        cmd: Cmd,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(editor) = self.huge().map(|huge| huge.editor.clone()) else {
            return false;
        };
        match cmd {
            Cmd::AddNext => self.add_next_far(false, window, cx),
            Cmd::SkipNext => self.add_next_far(true, window, cx),
            Cmd::AddAll => self.add_all_far(window, cx),
            _ => {
                return editor.update(cx, |editor, cx| run_on_editor(editor, cmd, window, cx));
            }
        }
        true
    }

    pub(super) fn huge_view(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let find = self.find_view(id, window, cx);
        let Some(huge) = self.huge_tab(id) else {
            return div();
        };
        let broken = Trouble::ReadFailed("a part of it is not there any more".into());
        let is_broken = huge.original(cx).is_broken();
        let trouble = huge.trouble.as_ref().or(is_broken.then_some(&broken));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children(
                huge.path
                    .as_deref()
                    .map(|path| self.path_line(path, Vec::new(), cx)),
            )
            .children(self.trouble_view(id, 0, trouble, huge.format.charset, cx))
            .children(find)
            .child(
                div()
                    .key_context("Code")
                    .debug_selector(|| "editor".into())
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            let menu = this.editor_menu(NativeMenu::new(), cx);
                            menu.show(event.position, window, cx);
                        }),
                    )
                    .child(huge.editor.clone()),
            )
    }
}

/// What another program did to a file.
enum Outside {
    Nothing,
    /// It wrote something behind what was there, as into a log.
    Longer(Original),
    /// The file is another one, opened and read up to the line of the caret.
    Another(Original),
    /// What the text is made of is still there, also when another file has its
    /// name now.
    Changed,
    /// The file was written over where it lies, and the text is gone.
    Overwritten,
}

fn changed_outside(
    original: &Original,
    path: &Path,
    charset: Charset,
    dirty: bool,
    line: u64,
) -> std::io::Result<Outside> {
    if let Some(grown) = original.grown(path)? {
        // Up to here every place is known again.
        while grown.size().bytes < original.size().bytes && !grown.look_on(LOOKED)? {}
        return Ok(Outside::Longer(grown));
    }
    if !dirty {
        let new = Original::open(path, Some(charset), charset)?;
        read_to_line(&new, line)?;
        return Ok(Outside::Another(new));
    }
    Ok(if original.is_same() {
        Outside::Changed
    } else {
        Outside::Overwritten
    })
}

/// What is not read yet would be lost, and what another program has just put
/// behind it as well. `known` is the file the user has seen or agreed to write
/// over.
fn before_saving(original: &Original, path: &Path, known: Stamp) -> std::io::Result<Outside> {
    read_to_line(original, u64::MAX)?;
    let is_known = Stamp::of(path).is_none_or(|now| now == known);
    if is_known && original.is_same() {
        return Ok(Outside::Nothing);
    }
    if path.exists()
        && let Some(grown) = original.grown(path)?
    {
        read_to_line(&grown, u64::MAX)?;
        return Ok(Outside::Longer(grown));
    }
    Ok(if original.is_same() {
        Outside::Changed
    } else {
        Outside::Overwritten
    })
}

/// Look through a file until a line is known, or to its end.
fn read_to_line(original: &Original, line: u64) -> std::io::Result<()> {
    while original.size().lines <= line && !original.look_on(LOOKED)? {}
    Ok(())
}

fn run_on_editor(
    editor: &mut HugeEditor,
    cmd: Cmd,
    window: &mut Window,
    cx: &mut Context<HugeEditor>,
) -> bool {
    match cmd {
        Cmd::Undo => editor.undo(cx),
        Cmd::Redo => editor.redo(cx),
        Cmd::Cut => editor.copy(true, cx),
        Cmd::Copy => editor.copy(false, cx),
        Cmd::Paste => editor.paste(cx),
        Cmd::PasteIndented => editor.paste_indented(cx),
        Cmd::SelectAll => editor.select_all(cx),
        Cmd::SelectLine => editor.select_line(cx),
        Cmd::SelectBlock => editor.select_block(cx),
        Cmd::ExpandToBracket => editor.go_to_bracket(cx),
        Cmd::SplitSelection => editor.split_selection(cx),
        Cmd::Columns(way) => editor.select_columns(way, cx),
        Cmd::Line(command) => editor.run_on_lines(command, cx),
        Cmd::Paragraph(way) => {
            let (step, selects) = match way {
                Paragraph::Up => (Step::ParagraphUp, false),
                Paragraph::Down => (Step::ParagraphDown, false),
                Paragraph::SelectUp => (Step::ParagraphUp, true),
                Paragraph::SelectDown => (Step::ParagraphDown, true),
            };
            editor.go(step, selects, window, cx);
        }
        _ => return false,
    }
    true
}

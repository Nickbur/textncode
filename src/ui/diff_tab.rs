//! Two versions of a file side by side (spec 8.3): the index against the text
//! in the editor, a commit against its parent, a tab against the disk. The
//! changes can be staged, unstaged and reverted one by one or line by line.

use super::act::short;
use super::controls::{button, chip, hint, icon_button, text_button};
use super::diff_map::{MapView, Shape};
use super::diff_sides::{CONTEXT, Found, Hidden, Known, Raw, Side, Sides, Source, Ways, compare};
use super::note_places::{Compared, Noted, Spots, line_count, spans};
use super::paint::diff_painter;
use super::picture_tab::{Shown, View};
use super::tabs::{Content, Target};
use super::theme::{self, hsla, palette, tabular_numbers, u};
use super::{Workbench, config, editing};
use crate::files::disk::Kept;
use crate::files::{logged, name_of};
use crate::git::EMPTY_TREE;
use crate::git::diff::{self, Change};
use crate::git::job::Job;
use crate::notes::Note;
use crate::text::encoding::{self, Charset, Format};
use crate::text::sameness::Overlooked;
use gpui_kit::base::ElementExt as _;
use gpui_kit::component::diff::{
    Diff, DiffChangeIndicator, DiffDecoration, DiffEvent, DiffFile, DiffHunkSeparator,
    DiffLinePosition, DiffLineRange, DiffMode, DiffSide, DiffState,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

/// Above this the colours and the marks inside lines are left out (spec 8.3).
const PLAIN_ABOVE: usize = 20 * 1024 * 1024;

pub(crate) struct DiffTab {
    /// The repository the file belongs to.
    pub root: PathBuf,
    pub name: String,
    /// The name on the old side, when the file was renamed.
    pub old_name: Option<String>,
    pub source: Source,
    pub state: Entity<DiffState>,
    old: Arc<String>,
    new: Arc<String>,
    raw: [Raw; 2],
    map: MapView,
    pub changes: Vec<Change>,
    /// What the comparison leaves out.
    pub hidden: Option<Hidden>,
    pub current: usize,
    pub inline: bool,
    pub whole: bool,
    /// Why there is nothing to compare.
    pub nothing: Option<String>,
    /// Both versions of a picture, and how they are drawn.
    pictures: Option<[Option<Shown>; 2]>,
    pub view: View,
    /// An SVG shows its texts until its pictures are asked for.
    has_texts: bool,
    drawn: bool,
    /// Large files are only looked at here: parts of them can't be staged.
    pub is_huge: bool,
    /// A submodule is staged as a whole, and there is no file to open.
    is_module: bool,
    /// Only the first changes are shown.
    is_cut: bool,
    known: Known,
    /// The first thing to show is the last change: one came from below.
    at_the_end: bool,
    /// The large texts that were compared last.
    compared: Option<String>,
    /// The comparison that runs, and whether it is out of date already.
    running: Option<Arc<Job>>,
    again: bool,
    noted: Noted,
    /// The note one came for, with its line, until the texts are there.
    pub aim: Option<(u64, usize)>,
    _changed: [Subscription; 2],
}

impl DiffTab {
    pub fn new(
        root: PathBuf,
        name: String,
        old_name: Option<String>,
        source: Source,
        cx: &mut Context<Workbench>,
    ) -> DiffTab {
        let state = cx.new(|cx| {
            DiffState::new(Vec::<DiffFile>::new(), cx)
                .with_mode(DiffMode::Split)
                .with_context_lines(Some(CONTEXT))
                .with_expansion_lines(20)
                .with_syntax_highlighter(diff_painter(theme::look()))
        });
        let changed = follow(&state, cx);
        DiffTab {
            root,
            name,
            old_name,
            source,
            state,
            old: Arc::default(),
            new: Arc::default(),
            raw: Default::default(),
            map: MapView::default(),
            changes: Vec::new(),
            hidden: None,
            current: 0,
            inline: false,
            whole: false,
            nothing: None,
            pictures: None,
            view: View::new(cx),
            has_texts: true,
            drawn: false,
            is_huge: false,
            is_module: false,
            is_cut: false,
            known: Known::default(),
            at_the_end: false,
            compared: None,
            running: None,
            again: false,
            noted: Noted::default(),
            aim: None,
            _changed: changed,
        }
    }

    /// Take the result of a comparison; `None` when it was stopped.
    fn show(&mut self, found: Option<Found>, cx: &mut App) {
        let Some(found) = found else {
            self.nothing = Some("The comparison was stopped".into());
            return;
        };
        let was_shown = self.nothing.is_none() && !self.changes.is_empty();
        // It is compared again with whatever happens in the window, and the view
        // begins anew with every text it gets.
        if was_shown
            && !found.is_huge
            && found.old == self.old
            && found.new == self.new
            && found.raw == self.raw
            && found.hidden == self.hidden
        {
            return;
        }
        let place = self.place(cx).filter(|_| was_shown);
        self.nothing = found.nothing();
        self.has_texts = !found.is_binary;
        self.pictures = found.pictures;
        self.is_huge = found.is_huge;
        self.is_module = found.is_module;
        self.is_cut = found.is_cut;
        self.old = found.old;
        self.new = found.new;
        self.raw = found.raw;
        self.map.map = found.map;
        self.current = self.current.min(found.changes.len().saturating_sub(1));
        self.changes = found.changes;
        self.hidden = found.hidden;
        let is_plain = found.is_huge || self.old.len().max(self.new.len()) > PLAIN_ABOVE;
        self.state.update(cx, |state, cx| {
            if is_plain {
                state.set_inline_unit(None, cx);
                state.set_syntax_max_line_length(0, cx);
            }
            state.set_files(found.files, cx);
            if let Some(place) = place {
                state.scroll_to_line(place, cx);
            }
        });
        if std::mem::take(&mut self.at_the_end) {
            self.current = self.changes.len().saturating_sub(1);
            self.show_current(cx);
        }
    }

    /// Whether the pictures are in front and not the texts.
    pub fn shows_pictures(&self) -> bool {
        self.pictures.is_some() && (!self.has_texts || self.drawn)
    }

    #[cfg(test)]
    pub fn picture_sizes(&self) -> Option<[Option<(u32, u32)>; 2]> {
        let size = |shown: &Option<Shown>| {
            let picture = &shown.as_ref()?.picture;
            Some((picture.width, picture.height))
        };
        self.pictures
            .as_ref()
            .map(|pictures| [size(&pictures[0]), size(&pictures[1])])
    }

    /// Scroll to the change one is at.
    fn show_current(&self, cx: &mut App) {
        if let Some(change) = self.changes.get(self.current) {
            let position = position_of(&self.name, change);
            self.state
                .update(cx, |state, cx| state.scroll_to_line(position, cx));
        }
    }

    /// The lines of the change one is at: the new ones, or the removed ones
    /// where nothing came instead.
    pub fn current_lines(&self) -> Option<DiffLineRange> {
        let change = self.changes.get(self.current)?;
        let (side, lines) = if change.new.is_empty() {
            (DiffSide::Original, &change.old)
        } else {
            (DiffSide::Modified, &change.new)
        };
        let name = self.name.clone();
        Some(DiffLineRange::new(name, side, lines.start + 1, lines.end))
    }

    /// The comparison as the notes see it, with the notes in it; `None` for
    /// those that can't have any. `commit` is the last one of the branch.
    pub fn noted(
        &self,
        version: u64,
        notes: &[Note],
        commit: Option<String>,
    ) -> Option<(Rc<Compared>, Rc<Spots>)> {
        if self.is_huge || self.is_module || self.shows_pictures() || self.nothing.is_some() {
            return None;
        }
        let index = || "index".to_string();
        let (version_there, older) = match &self.source {
            // Two files are compared here only when they are no texts, or too
            // large.
            Source::Disk { .. } | Source::Files { .. } => return None,
            Source::Working => (None, index()),
            Source::Branch { rev } => (None, rev.clone()),
            Source::Staged => (Some(index()), commit.unwrap_or_else(|| "HEAD".into())),
            Source::Commits { from, to } => (Some(to.clone()), from.clone()),
        };
        let make = || Compared {
            name: self.name.clone(),
            file: super::project::under(&self.root, &self.name),
            version: version_there,
            older,
            old: self.old.clone(),
            new: self.new.clone(),
            counts: [line_count(&self.old), line_count(&self.new)],
            changes: spans(&self.changes),
        };
        let texts = [&self.old, &self.new];
        Some(self.noted.look(version, notes, texts, make))
    }

    /// The line at the top of the screen, unless that is where the view begins.
    fn place(&self, cx: &App) -> Option<DiffLinePosition> {
        let state = self.state.read(cx);
        let shape = self.shape();
        let map = self.map.map.as_ref()?;
        if map.is_at_the_beginning(state, shape) {
            return None;
        }
        state
            .top_visible_line(DiffSide::Modified)
            .or_else(|| state.top_visible_line(DiffSide::Original))
    }

    pub fn shape(&self) -> Shape {
        Shape {
            inline: self.inline,
            whole: self.whole,
        }
    }

    pub fn title(&self) -> String {
        let name = name_of(Path::new(&self.name));
        match &self.source {
            Source::Working => format!("{name} (changes)"),
            Source::Staged => format!("{name} (staged)"),
            Source::Commits { to, .. } => format!("{name} ({})", short(to)),
            Source::Disk { .. } => format!("{name} (disk)"),
            Source::Files { old, new } => format!("{} - {}", name_of(old), name_of(new)),
            Source::Branch { rev } => format!("{name} ({})", short(rev)),
        }
    }

    /// Whether this tab shows the same thing a row of the sidebar would open.
    pub fn is_of(&self, name: &str, staged: bool) -> bool {
        let source = if staged {
            Source::Staged
        } else {
            Source::Working
        };
        self.name == name && self.source == source
    }

    fn said(&self) -> String {
        let commit = |hash: &str| {
            if hash == EMPTY_TREE {
                "nothing".to_string()
            } else {
                short(hash).to_string()
            }
        };
        match &self.source {
            Source::Working => "index against the file".into(),
            Source::Staged => "last commit against the index".into(),
            Source::Commits { from, to } => format!("{} against {}", commit(from), commit(to)),
            Source::Disk { .. } => "the disk against this tab".into(),
            Source::Files { old, new } => {
                let name = |path: &PathBuf| crate::files::relative(&self.root, path);
                format!("{} against {}", name(old), name(new))
            }
            Source::Branch { rev } => format!("{} against the file here", short(rev)),
        }
    }
}

impl Workbench {
    /// Show what changed in a file, for the sidebar and the tree.
    pub(super) fn show_change(
        &mut self,
        name: &str,
        staged: bool,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = if staged {
            Source::Staged
        } else {
            Source::Working
        };
        self.show_diff(name, None, source, preview, window, cx);
    }

    /// The changes of the file in the active tab; staged ones when there are
    /// no others, unsaved text among them.
    pub(super) fn show_own_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self
            .active_tab()
            .and_then(|tab| tab.path())
            .map(Path::to_path_buf);
        let Some(path) = path else {
            return;
        };
        self.aim_at(&path, cx);
        let Some(name) = self.name_in_repository(&path) else {
            return;
        };
        let status = self.status();
        let is_in = |list: Option<&Vec<crate::git::status::Entry>>| {
            list.is_some_and(|list| list.iter().any(|entry| entry.name == name))
        };
        let staged = is_in(status.map(|s| &s.staged))
            && !is_in(status.map(|s| &s.changed))
            && !self.is_unsaved(&path);
        self.show_change(&name, staged, false, window, cx);
    }

    pub(super) fn compare_with_disk(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab(id) else {
            return;
        };
        let (side, name) = (tab.side(), tab.text_tab().map(|text| text.name.clone()));
        let Some(name) = name.or_else(|| tab.path().map(name_of)) else {
            return;
        };
        let source = Source::Disk { tab: id, side };
        self.show_diff(&name, None, source, false, window, cx);
    }

    pub(super) fn show_diff(
        &mut self,
        name: &str,
        old_name: Option<String>,
        source: Source,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Two files of the tree are named from the project, with or without git.
        let folder = self.project.as_ref().map(|project| project.folder.clone());
        let root = match (&source, folder) {
            (Source::Files { .. }, Some(folder)) => folder,
            _ => self.root(),
        };
        let known = self.tabs().find_map(|tab| match &tab.content {
            Content::Diff(diff)
                if diff.root == root && diff.name == name && diff.source == source =>
            {
                Some(tab.id)
            }
            _ => None,
        });
        if let Some(id) = known {
            self.show_tab(id, window, cx);
            return;
        }
        let tab = DiffTab::new(root, name.to_string(), old_name, source, cx);
        let id = self.add(Content::Diff(Box::new(tab)), preview, window, cx);
        self.read_diff(id, cx);
    }

    /// The comparison of git in a tab.
    fn diff(&self, id: u64) -> Option<&DiffTab> {
        self.tab(id).and_then(|tab| tab.diff())
    }

    fn diff_mut(&mut self, id: u64) -> Option<&mut DiffTab> {
        self.tab_mut(id).and_then(|tab| tab.diff_mut())
    }

    /// Show a comparison the way the one before it was shown, and begin at its
    /// last change when one came from below.
    pub(super) fn look_like(
        &mut self,
        id: u64,
        shape: Option<Shape>,
        at_the_end: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(diff) = self.diff_mut(id) else {
            return;
        };
        diff.at_the_end = at_the_end && diff.changes.is_empty();
        if at_the_end && !diff.changes.is_empty() {
            diff.current = diff.changes.len() - 1;
            diff.show_current(cx);
        } else if !at_the_end && diff.current > 0 {
            diff.current = 0;
            diff.show_current(cx);
        }
        let Some(shape) = shape else {
            return;
        };
        if diff.inline != shape.inline {
            self.toggle_inline(id, cx);
        }
        if self.diff(id).is_some_and(|diff| diff.whole != shape.whole) {
            self.toggle_whole(id, cx);
        }
    }

    /// Read both sides again and show them.
    pub(super) fn read_diff(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(diff) = self.diff_mut(id) else {
            return;
        };
        if diff.running.is_some() {
            diff.again = true;
            return;
        }
        let job = Arc::new(Job::default());
        diff.running = Some(job.clone());
        diff.again = false;
        let (name, source) = (diff.name.clone(), diff.source.clone());
        let (known, before) = (diff.known.clone(), diff.compared.clone());
        let old_name = diff.old_name.clone().unwrap_or_else(|| name.clone());
        let root = diff.root.clone();
        let path = match &source {
            Source::Disk { tab, side } => self
                .text_at(*tab, *side)
                .and_then(|text| text.path.as_deref())
                .or_else(|| self.tab(*tab)?.path())
                .map(Path::to_path_buf),
            Source::Files { new, .. } => Some(new.clone()),
            _ => Some(super::project::under(&root, &name)),
        };
        let git = self
            .repository_at(&root)
            .map(|repository| repository.git.clone());
        let live = match &source {
            Source::Disk { tab, side } => self.side_of_tab(*tab, *side, cx),
            _ => self.live_side(path.as_deref(), cx),
        };
        let old_typed = match &source {
            Source::Files { old, .. } => self.live_side(Some(old), cx),
            _ => Side::Nothing,
        };
        let ways = Ways::of(config::settings(cx));
        self.show_slow_work(format!("Comparing {}", name_of(Path::new(&name))), &job, cx);
        let reading = cx.background_spawn({
            let job = job.clone();
            async move {
                let names = (name.as_str(), old_name.as_str());
                let sides = match (&source, path.as_deref()) {
                    (Source::Files { old, .. }, Some(new)) => {
                        Sides::of_files(old, new, (old_typed, live), &known)
                    }
                    _ => Sides::read(git.as_ref(), &source, names, path.as_deref(), live, &known),
                };
                let compared = sides.name();
                if compared.is_some() && compared == before {
                    return None;
                }
                let found = compare(&name, sides, &ways, |done, of| {
                    job.reach(done, of);
                    !job.is_stopped()
                });
                Some((found, compared))
            }
        });
        cx.spawn(async move |this, cx| {
            let found = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.done_working(&job, cx);
                let Some(diff) = this.diff_mut(id) else {
                    return;
                };
                diff.running = None;
                if let Some((found, compared)) = found {
                    diff.compared = compared.filter(|_| found.is_some());
                    diff.show(found, cx);
                }
                let again = diff.again;
                cx.notify();
                this.reach_note(id, cx);
                if again {
                    this.read_diff(id, cx);
                }
            });
        })
        .detach();
    }

    /// What an open tab would be saved as: what is typed counts, saved or not
    /// (spec CV15). A saved tab is read from the disk like any file.
    pub(super) fn live_side(&self, path: Option<&Path>, cx: &App) -> Side {
        let open = self
            .tabs()
            .find(|tab| tab.path() == path && path.is_some() && tab.is_dirty());
        open.map_or(Side::Nothing, |tab| self.side_of_tab(tab.id, 0, cx))
    }

    /// A text of a tab as it would be saved.
    fn side_of_tab(&self, id: u64, side: usize, cx: &App) -> Side {
        if let Some(text) = self.text_at(id, side) {
            return encoding::encode(&text.text(cx), text.format)
                .map_or(Side::Nothing, Side::Bytes);
        }
        let Some(huge) = self.tab(id).and_then(|tab| tab.huge_tab()) else {
            return Side::Nothing;
        };
        let document = &huge.editor.read(cx).document;
        let original = Arc::as_ptr(document.text().original());
        let name = format!("{id} {original:p} {}", document.version());
        Side::Parts(name, document.text().clone())
    }

    /// Diffs of the working tree follow every edit and every command of git.
    pub(super) fn refresh_diffs(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let live: Vec<u64> = self
            .tabs()
            .filter(|tab| {
                tab.diff()
                    .is_some_and(|diff| !matches!(diff.source, Source::Commits { .. }))
            })
            .map(|tab| tab.id)
            .collect();
        for id in live {
            self.read_diff(id, cx);
        }
    }

    /// Something else is left out from now on: compare everything again.
    pub(super) fn overlook_again(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self.tabs().map(|tab| tab.id).collect();
        for id in ids {
            match self.tab(id).map(|tab| &tab.content) {
                Some(Content::Diff(_) | Content::Between(_)) => self.read_diff(id, cx),
                Some(Content::Versions(_)) => self.compare_version(id, cx),
                _ => {}
            }
        }
    }

    // Going through the changes

    pub(super) fn turn_change(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.active_folders() {
            self.turn_folders(id, forward, cx);
            return;
        }
        if let Some(id) = self.active_pair() {
            self.turn_pair(id, forward, window, cx);
            return;
        }
        match self.active_tab_mut().map(|tab| &mut tab.content) {
            Some(Content::Diff(_) | Content::Between(_)) => {
                self.turn_in_diff(forward, window, cx);
            }
            Some(Content::Merge(_)) => self.turn_conflict(forward, window, cx),
            Some(Content::Text(text)) => {
                let marks = text.tints.get();
                let editor = text.editor.clone();
                let line = editor.read(cx).cursor_position().line as usize;
                let next = if forward {
                    marks
                        .iter()
                        .find(|(lines, _)| lines.start > line)
                        .or(marks.first())
                } else {
                    marks
                        .iter()
                        .rev()
                        .find(|(lines, _)| lines.start < line)
                        .or(marks.last())
                };
                if let Some((lines, _)) = next {
                    let position = gpui_kit::component::input::Position::new(lines.start as u32, 0);
                    editor.update(cx, |editor, cx| {
                        editor.set_cursor_position(position, window, cx);
                    });
                    editing::show_caret(&editor, window, cx);
                    editing::reveal(&editor, cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// To the next change of a comparison, and past the last one into the next
    /// file (spec 8.8).
    fn turn_in_diff(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active_tab().map(|tab| tab.id) else {
            return;
        };
        let Some(diff) = self.diff(id) else {
            return;
        };
        let count = diff.changes.len();
        // The file one has just come to is still being read.
        if count == 0 && diff.nothing.is_none() && diff.pictures.is_none() {
            return;
        }
        let is_last = if forward {
            diff.current + 1 >= count
        } else {
            diff.current == 0
        };
        if (is_last && self.go_past(forward, window, cx)) || count == 0 {
            return;
        }
        if let Some(diff) = self.diff_mut(id) {
            let step = if forward { 1 } else { count - 1 };
            diff.current = (diff.current + step) % count;
            diff.show_current(cx);
        }
    }

    /// Choose the change a clicked line belongs to.
    fn choose_change(&mut self, id: u64, side: DiffSide, line: usize, cx: &mut Context<Self>) {
        let Some(diff) = self.diff_mut(id) else {
            return;
        };
        let line = line.saturating_sub(1);
        let found = diff.changes.iter().position(|change| match side {
            DiffSide::Original => change.old.contains(&line),
            _ => change.new.contains(&line),
        });
        if let Some(index) = found {
            diff.current = index;
            cx.notify();
        }
    }

    /// Which lines the buttons act on: the selected ones, or the whole current
    /// change.
    fn picked(diff: &DiffTab, cx: &App) -> impl Fn(diff::Side, usize) -> bool + use<> {
        let change = diff.changes.get(diff.current).cloned();
        let changes = diff.changes.clone();
        let selected = diff.state.read(cx).selected_lines();
        move |side, line| {
            if let Some(range) = &selected {
                return is_selected(range, &changes, side, line);
            }
            change.as_ref().is_some_and(|change| match side {
                diff::Side::Old => change.old.contains(&line),
                diff::Side::New => change.new.contains(&line),
            })
        }
    }

    /// Stage the picked lines, or unstage them in a diff of staged changes.
    fn stage_picked(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(diff) = self.diff(id) else {
            return;
        };
        let picked = Self::picked(diff, cx);
        let old = diff.raw[0].bytes(&diff.old);
        let new = diff.raw[1].bytes(&diff.new);
        let (old_bytes, new_bytes) = (old.unwrap_or_default(), new.unwrap_or_default());
        // What the index has, what the lines come from, and the index after it.
        let (index, other, made) = match diff.source {
            Source::Working => {
                // A file written with CRLF is in the index without it.
                let plain = old.filter(|old| !has_returns(old));
                let new_bytes = in_the_ends_of(new_bytes, plain);
                let made = taken(diff, old_bytes, &new_bytes, diff::Side::Old, &picked);
                (old, new, made)
            }
            Source::Staged => {
                let made = taken(diff, old_bytes, new_bytes, diff::Side::New, |side, line| {
                    !picked(side, line)
                });
                (new, old, made)
            }
            _ => return,
        };
        let made = match made {
            Ok(made) => made,
            Err(why) => {
                self.notify(why, None, cx);
                return;
            }
        };
        // A file that the other side does not have is added or removed as a
        // whole once nothing of it is left.
        let after = (!made.is_empty() || other.is_some()).then_some(made.as_slice());
        if after.is_some() && made == index.unwrap_or_default() {
            self.notify("No changed line is selected", None, cx);
            return;
        }
        let patch = diff::patch_bytes(&diff.name, index, after, CONTEXT);
        let root = diff.root.clone();
        // A folder can hold several repositories, and another one may have been
        // chosen since this comparison was opened.
        self.aim_at(&root, cx);
        self.change(
            None,
            move |git| {
                git.change_with(
                    &["apply", "--cached", "--whitespace=nowarn", "-"],
                    Some(&patch),
                )
            },
            |_, _| {},
            cx,
        );
    }

    /// Put the picked lines back as they are in the index. It is an edit of
    /// the file's tab, so undo brings them back.
    fn revert_picked(&mut self, id: u64, said: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(diff) = self.diff(id) else {
            return;
        };
        let picked = Self::picked(diff, cx);
        let path = super::project::under(&diff.root, &diff.name);
        let open = self
            .text_tabs()
            .find(|tab| tab.path.as_deref() == Some(path.as_path()));
        let format = open.map(|tab| tab.format);
        let now = match open {
            Some(tab) => match encoding::encode(&tab.text(cx), tab.format) {
                Ok(bytes) => bytes,
                Err(_) => {
                    let name = tab.format.charset.name();
                    self.notify(format!("{name} can't hold this text"), None, cx);
                    return;
                }
            },
            // A file that was deleted comes back with the lines alone.
            None => std::fs::read(&path).unwrap_or_default(),
        };
        let old = diff.raw[0].bytes(&diff.old).unwrap_or_default();
        // A file without a line end has none to give.
        let like = Some(now.as_slice()).filter(|now| now.contains(&b'\n'));
        let old = in_the_ends_of(old, like);
        let made = taken(diff, &old, &now, diff::Side::New, |side, line| {
            !picked(side, line)
        });
        let made = match made {
            Ok(made) if made == now => {
                self.notify("No changed line is selected", None, cx);
                return;
            }
            Ok(made) => made,
            Err(why) => {
                self.notify(why, None, cx);
                return;
            }
        };
        match format {
            Some(format) => {
                let text = encoding::decode_as(&made, format.charset, format.mark).text;
                self.put_text(&path, text, said, window, cx);
            }
            None => {
                self.put_bytes(&path, &made, said, cx);
                self.look(cx);
            }
        }
    }

    /// Give a file another text: in its tab, where undo brings the old one back,
    /// or on the disk with a way back in the notice.
    pub(super) fn put_text(
        &mut self,
        path: &Path,
        text: String,
        said: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self
            .text_tabs()
            .find(|tab| tab.path.as_deref() == Some(path))
            .map(|tab| tab.editor.clone());
        match open {
            Some(editor) => {
                let text = text.replace("\r\n", "\n");
                editor.update(cx, |editor, cx| {
                    let position = editor.cursor_position();
                    editor.replace_all(text, window, cx);
                    editor.set_cursor_position(position, window, cx);
                });
                let said = format!("{said} in the open tab; save it to keep that");
                self.notify(said, None, cx);
            }
            None => {
                // The file keeps its encoding and the endings of its lines.
                let before = Kept::of(path);
                let fallback = config::settings(cx).charset();
                let format = match &before {
                    Kept::Bytes(bytes) => encoding::decode(bytes, fallback).format,
                    _ => Format::default(),
                };
                let text = text.replace("\r\n", "\n");
                let Ok(bytes) = encoding::encode(&text, format) else {
                    let name = format.charset.name();
                    self.notify(format!("{name} can't hold this text"), None, cx);
                    return;
                };
                self.put_bytes(path, &bytes, said, cx);
            }
        }
        self.look(cx);
    }

    /// Write a file over, with a way back in the notice.
    pub(super) fn put_bytes(
        &mut self,
        path: &Path,
        bytes: &[u8],
        said: &str,
        cx: &mut Context<Self>,
    ) {
        let before = Kept::of(path);
        if let Err(e) = crate::files::disk::write(path, bytes) {
            log::warn!("cannot write {}: {e:?}", logged(path));
            self.notify(format!("Couldn't write {}", name_of(path)), None, cx);
            return;
        }
        let undo = self.project.as_mut().map(|project| {
            project.discarded.push(vec![(path.to_path_buf(), before)]);
            super::notices::Offered::UndoDiscard
        });
        self.notify(format!("{said} the file"), undo, cx);
    }

    fn open_at_change(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(diff) = self.diff(id) else {
            return;
        };
        let line = diff
            .changes
            .get(diff.current)
            .map_or(0, |change| change.new.start);
        let path = super::project::under(&diff.root, &diff.name);
        let target = Target {
            line,
            columns: 0..0,
        };
        self.open_at(&path, false, Some(target), window, cx);
    }

    // Drawing

    pub(super) fn diff_view(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(diff) = self.diff(id) else {
            return div();
        };
        let p = palette(cx);
        let view = div().flex_1().min_h_0().flex().flex_col();
        let bar = self.diff_bar(id, diff, cx);
        if let Some(pictures) = diff.pictures.as_ref().filter(|_| diff.shows_pictures()) {
            let body = self.pictures_view(pictures, &diff.view, diff.inline, window, cx);
            let focus = diff.state.read(cx).focus_handle(cx);
            return view.child(bar).child(body.track_focus(&focus));
        }
        if let Some(nothing) = diff.nothing.clone() {
            return view.child(bar).child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(hsla(p.muted))
                    .track_focus(&diff.state.read(cx).focus_handle(cx))
                    .debug_selector(|| "diff.nothing".into())
                    .child(nothing),
            );
        }
        let weak = cx.weak_entity();
        let texts = Diff::new(&diff.state)
            .header_visible(false)
            .change_indicator(DiffChangeIndicator::None)
            .hunk_separator(DiffHunkSeparator::Simple)
            .soft_wrap(config::settings(cx).word_wrap)
            .change_background(diff.hidden.is_none())
            .decorations(tints(
                &diff.name,
                &diff.changes,
                diff.hidden.as_ref(),
                Some(diff.current),
                p,
            ))
            .on_line_click(move |position, _, _, cx| {
                let (side, line) = (position.side(), position.line());
                let _ = weak.update(cx, |this, cx| {
                    this.choose_change(id, side, line, cx);
                });
            });
        let texts = self.with_notes(id, &diff.state, texts, cx);
        let shape = diff.shape();
        view.child(bar).child(
            div()
                .flex_1()
                .min_h_0()
                .debug_selector(|| "diff".into())
                .child(self.with_diff_map(id, &diff.state, &diff.map, shape, texts, cx)),
        )
    }

    /// What the map of a comparison is about: the name of the file, its view and
    /// how it is shown.
    pub(super) fn mapped(&self, id: u64) -> Option<(String, Entity<DiffState>, MapView, Shape)> {
        match &self.tab(id)?.content {
            Content::Versions(versions) => versions.mapped(),
            _ => {
                let diff = self.diff(id)?;
                let map = diff.map.clone();
                Some((diff.name.clone(), diff.state.clone(), map, diff.shape()))
            }
        }
    }

    fn diff_bar(&self, id: u64, diff: &DiffTab, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let count = diff.changes.len();
        let selected = diff.state.read(cx).selected_lines().is_some();
        let what = if selected { "lines" } else { "change" };
        let (inline, whole) = (diff.inline, diff.whole);
        // A comparison of branches names both in the head of its tab.
        let is_between = matches!(
            self.tab(id).map(|tab| &tab.content),
            Some(Content::Between(_))
        );
        let said = (!is_between).then(|| diff.said());
        // The tab with that text may be out of sight.
        let live = match &diff.source {
            Source::Working | Source::Branch { .. } => {
                vec![super::project::under(&diff.root, &diff.name)]
            }
            Source::Files { old, new } => vec![old.clone(), new.clone()],
            _ => Vec::new(),
        };
        let is_unsaved = live.iter().any(|path| self.is_unsaved(path));
        let bar = div()
            // A press outside the texts drops the selected lines, and with them
            // the button that was to act on them.
            .keep_text_selection("diff.bar")
            .min_h(u(38.))
            .px(u(12.))
            .py(u(5.))
            .flex()
            .flex_none()
            // Beside another file there is not room for all of it in one row.
            .flex_wrap()
            .items_center()
            .gap(u(8.))
            .border_b_1()
            .border_color(hsla(p.line))
            .child(
                div()
                    .flex_1()
                    .min_w(u(140.))
                    .flex()
                    .gap(u(8.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(diff.name.clone()),
                    )
                    .children(said.map(|said| {
                        div()
                            .min_w_0()
                            .truncate()
                            .debug_selector(|| "diff.said".into())
                            .text_color(hsla(p.muted))
                            .child(said)
                    }))
                    .children(is_unsaved.then(|| unsaved("diff.unsaved", cx))),
            );
        let has_pictures = diff.shows_pictures();
        let is_whole_text = !diff.is_huge
            && !diff.is_module
            && !has_pictures
            && !matches!(diff.source, Source::Disk { .. });
        // Of two groups beside each other only the active one is gone through.
        let is_active = self.active_tab().is_some_and(|tab| tab.id == id);
        let bar = bar
            .children(self.lost_notes(id, cx))
            .children(diff.hidden.as_ref().and_then(|hidden| told(hidden, cx)))
            .when(is_active, |bar| bar.children(self.review_marks(cx)))
            .when(has_pictures, |bar| {
                bar.child(super::picture_tab::zoom_controls(&diff.view, cx))
            });
        // The switches go into a second row together when there is no room.
        let switches = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(8.))
            .when(is_whole_text, |row| {
                row.children(overlook_chips("diff", cx))
            })
            // An SVG is both: a text that changed, and a picture.
            .when(diff.pictures.is_some() && diff.has_texts, |row| {
                row.child(
                    chip(
                        "diff.drawn",
                        "picture",
                        "What it looks like, before and after",
                        diff.drawn,
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(diff) = this.diff_mut(id) {
                            diff.drawn = !diff.drawn;
                            cx.notify();
                        }
                    })),
                )
            })
            .when(has_pictures || count > 0, |row| {
                row.child(
                    chip(
                        "diff.inline",
                        "inline",
                        "One column instead of two",
                        inline,
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_inline(id, cx))),
                )
            })
            .when(
                count > 0 && !has_pictures && !diff.is_huge && !diff.is_module,
                |row| {
                    row.child(
                        chip(
                            "diff.whole",
                            "whole file",
                            "Show the unchanged lines too",
                            whole,
                            cx,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_whole(id, cx))),
                    )
                },
            );
        if has_pictures || count == 0 {
            return bar.child(switches);
        }
        let bar = bar
            .child(
                div()
                    .flex_none()
                    .debug_selector(|| "diff.count".into())
                    .font_features(tabular_numbers())
                    .text_color(hsla(p.muted))
                    .child(if diff.is_cut {
                        format!("{} of the first {count}", diff.current + 1)
                    } else {
                        format!("{} of {count}", diff.current + 1)
                    }),
            )
            .child(
                icon_button("diff.previous", "up", "Previous change", cx).on_click(
                    cx.listener(|this, _, window, cx| this.turn_change(false, window, cx)),
                ),
            )
            .child(
                icon_button("diff.next", "down", "Next change", cx).on_click(
                    cx.listener(|this, _, window, cx| this.turn_change(true, window, cx)),
                ),
            );
        let open = text_button("Open file", cx)
            .on_click(cx.listener(move |this, _, window, cx| this.open_at_change(id, window, cx)));
        let bar = match diff.source {
            Source::Disk { .. } | Source::Files { .. } => bar,
            _ if diff.is_module => bar,
            _ if diff.is_huge => bar.child(open),
            Source::Branch { ref rev } => bar
                .child(
                    button(format!("Take {what}"), cx)
                        .tooltip(hint(format!(
                            "Put it into the file as {} has it",
                            short(rev)
                        )))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.revert_picked(id, "Changed", window, cx);
                        })),
                )
                .child(open),
            Source::Working => bar
                .child(
                    button(format!("Stage {what}"), cx)
                        .on_click(cx.listener(move |this, _, _, cx| this.stage_picked(id, cx))),
                )
                .child(button(format!("Revert {what}"), cx).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.revert_picked(id, "Reverted", window, cx);
                    },
                )))
                .child(open),
            Source::Staged => bar.child(
                button(format!("Unstage {what}"), cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.stage_picked(id, cx))),
            ),
            Source::Commits { .. } => bar.child(open),
        };
        bar.child(switches)
    }

    fn toggle_inline(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(diff) = self.diff_mut(id) {
            diff.inline = !diff.inline;
            let mode = if diff.inline {
                DiffMode::Unified
            } else {
                DiffMode::Split
            };
            diff.state.update(cx, |state, cx| state.set_mode(mode, cx));
            cx.notify();
        }
    }

    fn toggle_whole(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(diff) = self.diff_mut(id) {
            diff.whole = !diff.whole;
            let lines = (!diff.whole).then_some(CONTEXT);
            diff.state
                .update(cx, |state, cx| state.set_context_lines(lines, cx));
            cx.notify();
        }
    }
}

/// Where a line stands, from 0, in the one column of the inline view.
fn inline_row(changes: &[Change], side: diff::Side, line: usize) -> usize {
    let above = changes.iter().map(|change| match side {
        diff::Side::Old if change.old.end <= line => change.new.len(),
        diff::Side::New if change.new.start <= line => change.old.len(),
        _ => 0,
    });
    line + above.sum::<usize>()
}

/// Whether a line is in the selection. One that begins on a side and ends on
/// the other, as the inline view makes them, holds all that stands between.
fn is_selected(range: &DiffLineRange, changes: &[Change], side: diff::Side, line: usize) -> bool {
    let of = |side| match side {
        DiffSide::Original => diff::Side::Old,
        _ => diff::Side::New,
    };
    if range.side() == range.end_side() {
        return of(range.side()) == side && (range.start()..=range.end()).contains(&(line + 1));
    }
    let start = inline_row(changes, of(range.side()), range.start() - 1);
    let end = inline_row(changes, of(range.end_side()), range.end() - 1);
    (start.min(end)..=start.max(end)).contains(&inline_row(changes, side, line))
}

fn has_returns(bytes: &[u8]) -> bool {
    bytes.windows(2).any(|pair| pair == b"\r\n")
}

/// `bytes` with CRLF where `like` ends its lines so and they don't, and the
/// other way round: git keeps the ends of its own in the index.
fn in_the_ends_of<'a>(bytes: &'a [u8], like: Option<&[u8]>) -> std::borrow::Cow<'a, [u8]> {
    match like.map(has_returns) {
        Some(true) if !has_returns(bytes) => bytes
            .split(|byte| *byte == b'\n')
            .collect::<Vec<_>>()
            .join(&b"\r\n"[..])
            .into(),
        Some(false) if has_returns(bytes) => {
            let lines = bytes.split_inclusive(|byte| *byte == b'\n');
            lines
                .flat_map(|line| match line.strip_suffix(b"\r\n") {
                    Some(bare) => [bare, b"\n"].concat(),
                    None => line.to_vec(),
                })
                .collect::<Vec<_>>()
                .into()
        }
        _ => bytes.into(),
    }
}

/// `old` with the picked lines of `new`, or the other way round (`rest`), byte
/// for byte: every line keeps the encoding and the end it has in its file.
fn taken(
    diff: &DiffTab,
    old: &[u8],
    new: &[u8],
    rest: diff::Side,
    picked: impl Fn(diff::Side, usize) -> bool,
) -> Result<Vec<u8>, &'static str> {
    let is_wide = |bytes| encoding::detect(bytes, true, Charset::UTF8).0.unit() > 1;
    if is_wide(old) || is_wide(new) {
        return Err("Lines of a UTF-16 or UTF-32 file can't be taken one by one");
    }
    let has_letters = |bytes: &[u8]| !bytes.is_ascii();
    let is_utf8 = |bytes| std::str::from_utf8(bytes).is_ok();
    if has_letters(old) && has_letters(new) && is_utf8(old) != is_utf8(new) {
        return Err("The two versions differ in encoding, so take the whole file");
    }
    // The comparison counts a lone CR as the end of a line, and git does not.
    let has_lone = |text: &str| text.replace("\r\n", "").contains('\r');
    // Every byte as one letter, so that nothing is decoded on the way.
    let letters = |bytes: &[u8]| {
        bytes
            .iter()
            .map(|byte| char::from(*byte))
            .collect::<String>()
    };
    let (old, new) = (letters(old), letters(new));
    let count = |text: &str| text.split_inclusive('\n').count();
    if has_lone(&diff.old)
        || has_lone(&diff.new)
        || count(&old) != count(&diff.old)
        || count(&new) != count(&diff.new)
    {
        return Err("These lines can't be told apart, so take the whole file");
    }
    let made = diff::take(&old, &new, &diff.changes, rest, picked);
    Ok(made.chars().map(|letter| letter as u8).collect())
}

/// Says that a side of a comparison is not on the disk yet.
pub(super) fn unsaved(selector: &'static str, cx: &App) -> Div {
    div()
        .flex_none()
        .debug_selector(move || selector.into())
        .text_color(hsla(palette(cx).change))
        .child("unsaved")
}

/// The switches for what a comparison of git leaves out. They are one setting
/// for all of them: the next file is looked at the same way.
pub(super) fn overlook_chips(prefix: &str, cx: &App) -> Vec<Stateful<Div>> {
    type Pick = fn(&mut Overlooked) -> &mut bool;
    let switches: [(&str, &str, &str, Pick); 3] = [
        (
            "spaces",
            "spaces",
            "How many spaces and tabs is no difference",
            |overlook| &mut overlook.spaces,
        ),
        (
            "blank",
            "blank lines",
            "Blank lines are no difference",
            |overlook| &mut overlook.blank,
        ),
        (
            "moved",
            "moved",
            "Blocks that only moved have a color of their own",
            |overlook| &mut overlook.moved,
        ),
    ];
    let mut now = config::settings(cx).overlook;
    switches
        .into_iter()
        .map(|(id, label, tip, pick)| {
            let on = *pick(&mut now);
            chip(format!("{prefix}.{id}"), label, tip, on, cx).on_click(move |_, _, cx| {
                config::update(cx, |settings| *pick(&mut settings.overlook) = !on);
            })
        })
        .collect()
}

/// How many lines differ in what is left out: they are in the file, and would
/// go into a commit with it.
pub(super) fn told(hidden: &Hidden, cx: &App) -> Option<Div> {
    let count = hidden.lines;
    let lines = if count == 1 {
        "1 line differs".into()
    } else {
        format!("{count} lines differ")
    };
    (count > 0).then(|| {
        div()
            .flex_none()
            .debug_selector(|| "diff.hidden".into())
            .text_color(hsla(palette(cx).change))
            .child(format!("{lines} only in {}", hidden.said()))
    })
}

/// The colors of the changes. The view has its own for an ordinary comparison;
/// one that leaves something out colors only what counts, and the chosen change
/// stands out in both.
pub(super) fn tints(
    name: &str,
    changes: &[Change],
    hidden: Option<&Hidden>,
    chosen: Option<usize>,
    p: theme::Palette,
) -> Vec<DiffDecoration> {
    let mut tints = Vec::new();
    for (index, change) in changes.iter().enumerate() {
        let is_chosen = chosen == Some(index);
        if hidden.is_none() && !is_chosen {
            continue;
        }
        let moved = hidden.is_some_and(|hidden| hidden.moved.get(index) == Some(&true));
        let (gone, come) = if moved {
            (p.accent, p.accent)
        } else {
            (p.remove, p.add)
        };
        let deep = if hidden.is_some() && is_chosen {
            0.24
        } else {
            0.12
        };
        let sides = [
            (DiffSide::Original, &change.old, gone),
            (DiffSide::Modified, &change.new, come),
        ];
        for (side, lines, colour) in sides {
            if !lines.is_empty() {
                let range = DiffLineRange::new(name.to_string(), side, lines.start + 1, lines.end);
                tints.push(DiffDecoration::new(range).with_background(hsla(colour).opacity(deep)));
            }
        }
    }
    tints
}

/// Draw the window again with every step of the view: the map beside it shows
/// where it stands. The wheel tells of itself in a way of its own.
pub(super) fn follow(state: &Entity<DiffState>, cx: &mut Context<Workbench>) -> [Subscription; 2] {
    [
        cx.observe(state, |_, _, cx| cx.notify()),
        cx.subscribe(state, |_, _, event: &DiffEvent, cx| {
            if matches!(event, DiffEvent::Scrolled) {
                cx.notify();
            }
        }),
    ]
}

fn position_of(name: &str, change: &Change) -> DiffLinePosition {
    if change.new.is_empty() {
        DiffLinePosition::new(name.to_string(), DiffSide::Original, change.old.start + 1)
    } else {
        DiffLinePosition::new(name.to_string(), DiffSide::Modified, change.new.start + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    /// Lines 1 and 2 became other ones; one more was added before line 4.
    fn changes() -> [Change; 2] {
        [
            Change {
                old: 1..3,
                new: 1..3,
            },
            Change {
                old: 4..4,
                new: 4..5,
            },
        ]
    }

    fn selected(range: &DiffLineRange) -> [Vec<usize>; 2] {
        [diff::Side::Old, diff::Side::New].map(|side| {
            (0..6)
                .filter(|line| is_selected(range, &changes(), side, *line))
                .collect()
        })
    }

    #[test]
    fn a_selection_over_both_sides_holds_what_stands_between() {
        let range = |side, start, end| DiffLineRange::new("a", side, start, end);
        // From the first removed line to the first added one.
        let down = range(DiffSide::Original, 2, 2).with_end_side(DiffSide::Modified);
        assert_eq!(selected(&down), [vec![1, 2], vec![1]]);
        // The same from the bottom up.
        let up = range(DiffSide::Modified, 2, 2).with_end_side(DiffSide::Original);
        assert_eq!(selected(&up), [vec![1, 2], vec![1]]);
        let one = range(DiffSide::Modified, 2, 5);
        assert_eq!(selected(&one), [vec![], vec![1, 2, 3, 4]]);
    }

    #[test]
    fn lines_get_the_ends_of_the_file_they_go_to() {
        let like = |bytes: &[u8], like: &[u8]| in_the_ends_of(bytes, Some(like)).into_owned();
        assert_eq!(like(b"a\nb\n", b"x\r\n"), b"a\r\nb\r\n");
        assert_eq!(like(b"a\r\nb\rc", b"x\n"), b"a\nb\rc");
        assert_eq!(like(b"a\r\n", b"x\r\n"), b"a\r\n");
        assert_eq!(in_the_ends_of(b"a\r\n", None).as_ref(), b"a\r\n");
    }
}

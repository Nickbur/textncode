//! The history of a file, a folder or some lines (spec 8.5): the commits on
//! the left, and what the chosen one did to the file on the right.

use super::act::{Act, short};
use super::command::Do;
use super::controls::{button, hint, icon_button, text_button};
use super::diff_map::{MapView, Shape};
use super::diff_sides::{
    Found, Hidden, Known, Side, Sides, Source, Ways, compare, read_patch, version as version_of,
};
use super::diff_tab::{follow, overlook_chips, tints, told, unsaved};
use super::earlier;
use super::history::counts;
use super::motion::{FreshRows, fresh_row, key};
use super::note_places::{Compared, Noted, Spots, line_count, spans};
use super::paint::diff_painter;
use super::picture_tab::{Shown, View};
use super::reviewing::{Stop, view_label, viewed_mark};
use super::tabs::Content;
use super::theme::{self, CONTROL, hsla, palette, tabular_numbers, u};
use super::{Drag, Workbench, config};
use crate::earlier::Earlier;
use crate::files::{human_size, name_of};
use crate::git::diff::Change as Block;
use crate::git::job::Job;
use crate::git::log::{self, Touched};
use crate::git::status::Change;
use crate::git::versions::{self, PAGE, Version};
use crate::git::{EMPTY_TREE, Git};
use crate::notes::Note;
use crate::text::language;
use gpui_kit::component::diff::{
    Diff, DiffChangeIndicator, DiffFile, DiffHunkSeparator, DiffMode, DiffState,
};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::ops::{Range, RangeInclusive};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

const ROW: f32 = 46.;
const CONTEXT: usize = 3;

/// What the history is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Subject {
    File(String),
    /// The name is empty for the whole repository.
    Folder(String),
    /// Lines counted from 1 in the last commit.
    Lines(String, RangeInclusive<usize>),
}

impl Subject {
    pub fn name(&self) -> &str {
        match self {
            Subject::File(name) | Subject::Folder(name) | Subject::Lines(name, _) => name,
        }
    }

    fn said(&self) -> String {
        match self {
            Subject::File(name) => name.clone(),
            Subject::Folder(name) => format!("{name}/"),
            Subject::Lines(name, lines) if lines.start() == lines.end() => {
                format!("{name}, line {}", lines.start())
            }
            Subject::Lines(name, lines) => {
                format!("{name}, lines {} to {}", lines.start(), lines.end())
            }
        }
    }
}

/// What a version is compared with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Against {
    /// The version before it.
    #[default]
    Before,
    /// The file as it is now.
    Now,
    /// Another version, by its hash.
    Version(String),
}

/// A line of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    /// A copy of the file before anybody committed it (spec 8.10).
    Copy(Earlier),
    /// The place among the commits.
    Commit(usize),
}

/// A state of the file that can be read.
struct State {
    id: String,
    name: String,
}

pub(crate) struct VersionsTab {
    /// The repository, or the folder of a file that is in none.
    pub root: PathBuf,
    /// The files of the chosen commit that a folder brought, which fade in.
    pub(super) fresh: FreshRows,
    is_outside: bool,
    pub subject: Subject,
    pub versions: Vec<Version>,
    pub copies: Vec<Earlier>,
    /// Both together, the newest first.
    rows: Vec<Row>,
    done: bool,
    reading: bool,
    pub wrong: Option<String>,
    /// The place of the chosen version.
    pub chosen: usize,
    pub against: Against,
    /// What the chosen commit changed besides.
    pub files: Vec<Touched>,
    /// The file on the right, when it is another one than the subject.
    pub shown: Option<Touched>,
    pub state: Entity<DiffState>,
    pub nothing: Option<String>,
    /// Both versions of a picture, and how they are drawn.
    pub pictures: Option<[Option<Shown>; 2]>,
    view: View,
    changes: Vec<Block>,
    /// Both texts; without them, as in the history of a line, there are no
    /// notes.
    texts: Option<[Arc<String>; 2]>,
    /// What stands on both sides, by the names of the versions; without one on
    /// the right it is the file as it is now.
    sides: (String, Option<String>),
    noted: Noted,
    pub hidden: Option<Hidden>,
    map: MapView,
    inline: bool,
    /// The comparison that runs; a newer one stops it.
    running: Arc<Job>,
    known: Known,
    scroll: UniformListScrollHandle,
    pub focus: FocusHandle,
    width: f32,
    _changed: [Subscription; 2],
}

impl VersionsTab {
    pub fn title(&self) -> String {
        let name = name_of(Path::new(self.subject.name()));
        match &self.subject {
            Subject::File(_) | Subject::Folder(_) => format!("{name} (history)"),
            Subject::Lines(_, lines) => format!("{name}:{} (history)", lines.start()),
        }
    }

    /// The comparison as the notes see it, with the notes in it.
    pub fn noted(&self, version: u64, notes: &[Note]) -> Option<(Rc<Compared>, Rc<Spots>)> {
        if self.nothing.is_some() || self.pictures.is_some() {
            return None;
        }
        let [old, new] = self.texts.as_ref()?;
        let (name, _) = self.shown_names();
        let make = || Compared {
            file: super::project::under(&self.root, &name),
            version: self.sides.1.clone(),
            older: self.sides.0.clone(),
            old: old.clone(),
            new: new.clone(),
            counts: [line_count(old), line_count(new)],
            changes: spans(&self.changes),
            name,
        };
        Some(self.noted.look(version, notes, [old, new], make))
    }

    /// The chosen commit.
    fn version(&self) -> Option<&Version> {
        match self.rows.get(self.chosen)? {
            Row::Commit(index) => self.versions.get(*index),
            Row::Copy(_) => None,
        }
    }

    /// The file this is the history of, for copies of it.
    pub fn file(&self) -> Option<PathBuf> {
        match &self.subject {
            Subject::File(name) => Some(super::project::under(&self.root, name)),
            _ => None,
        }
    }

    /// The same when it is in no repository.
    pub fn outside(&self) -> Option<PathBuf> {
        self.file().filter(|_| self.is_outside)
    }

    /// Put the copies between the commits, by time.
    fn arrange(&mut self) {
        let chosen = self.state(self.chosen).map(|state| state.id);
        let mut copies = self.copies.iter().copied().peekable();
        self.rows.clear();
        for (index, version) in self.versions.iter().enumerate() {
            while let Some(copy) = copies.next_if(|copy| copy.taken >= version.commit.time) {
                self.rows.push(Row::Copy(copy));
            }
            self.rows.push(Row::Commit(index));
        }
        self.rows.extend(copies.map(Row::Copy));
        let place = (0..self.rows.len())
            .find(|index| chosen.is_some() && self.state(*index).map(|state| state.id) == chosen);
        self.chosen = place.unwrap_or(0);
    }

    /// The file after a line of the list.
    fn state(&self, index: usize) -> Option<State> {
        Some(match self.rows.get(index)? {
            Row::Copy(copy) => State {
                id: earlier::id_of(*copy),
                name: self.subject.name().to_string(),
            },
            Row::Commit(index) => {
                let version = self.versions.get(*index)?;
                State {
                    id: version.commit.hash.clone(),
                    name: self.names(version).0,
                }
            }
        })
    }

    /// The name of the file on the right, now and before the chosen state.
    fn shown_names(&self) -> (String, String) {
        self.version().map_or_else(
            || {
                let name = self.subject.name().to_string();
                (name.clone(), name)
            },
            |version| self.names(version),
        )
    }

    fn shape(&self) -> Shape {
        Shape {
            inline: self.inline,
            whole: false,
        }
    }

    /// What the map of the comparison is about.
    pub(super) fn mapped(&self) -> Option<(String, Entity<DiffState>, MapView, Shape)> {
        self.rows.get(self.chosen)?;
        let name = self.shown_names().0;
        Some((name, self.state.clone(), self.map.clone(), self.shape()))
    }

    /// The name of the file on the right, now and before the commit.
    fn names(&self, version: &Version) -> (String, String) {
        let (name, old) = match &self.shown {
            Some(file) => (file.name.clone(), file.old_name.clone()),
            None => (version.name.clone(), version.old_name.clone()),
        };
        let old = old.unwrap_or_else(|| name.clone());
        (name, old)
    }
}

impl Workbench {
    pub(super) fn show_versions(
        &mut self,
        subject: Subject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_versions_in(self.root(), subject, window, cx);
    }

    pub(super) fn show_versions_in(
        &mut self,
        root: PathBuf,
        subject: Subject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let known = self.tabs().find_map(|tab| match &tab.content {
            Content::Versions(known) if known.root == root && known.subject == subject => {
                Some(tab.id)
            }
            _ => None,
        });
        if let Some(id) = known {
            self.show_tab(id, window, cx);
            return;
        }
        // A few lines are read faster below each other.
        let inline = matches!(subject, Subject::Lines(..));
        let mode = if inline {
            DiffMode::Unified
        } else {
            DiffMode::Split
        };
        let state = cx.new(|cx| {
            DiffState::new(Vec::<DiffFile>::new(), cx)
                .with_mode(mode)
                .with_context_lines(Some(CONTEXT))
                .with_expansion_lines(20)
                .with_syntax_highlighter(diff_painter(theme::look()))
        });
        let changed = follow(&state, cx);
        let tab = VersionsTab {
            fresh: FreshRows::default(),
            is_outside: self.repository_at(&root).is_none(),
            root,
            subject,
            versions: Vec::new(),
            copies: Vec::new(),
            rows: Vec::new(),
            done: false,
            reading: false,
            wrong: None,
            chosen: 0,
            against: Against::default(),
            files: Vec::new(),
            shown: None,
            state,
            nothing: None,
            pictures: None,
            view: View::new(cx),
            changes: Vec::new(),
            texts: None,
            sides: (String::new(), None),
            noted: Noted::default(),
            hidden: None,
            map: MapView::default(),
            inline,
            running: Arc::default(),
            known: Known::default(),
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            width: 340.,
            _changed: changed,
        };
        let id = self.add(Content::Versions(Box::new(tab)), false, window, cx);
        self.read_versions(id, cx);
    }

    /// The history of the active file.
    pub(super) fn show_file_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = match self.active_tab().map(|tab| &tab.content) {
            Some(Content::Diff(_) | Content::Between(_)) => self
                .active_tab()
                .and_then(|tab| tab.diff())
                .map(|diff| diff.name.clone()),
            // An old version that was opened by itself.
            Some(Content::Text(text)) if text.version_of.is_some() => text
                .version_of
                .as_ref()
                .map(|name| name.to_string_lossy().replace('\\', "/")),
            _ => {
                let path = self.active_tab().and_then(|tab| tab.path());
                match path.map(Path::to_path_buf) {
                    Some(path) => self.show_history_of(&path, window, cx),
                    None => self.notify("Save the file first: it has no history yet", None, cx),
                }
                return;
            }
        };
        if let Some(name) = name {
            self.show_versions(Subject::File(name), window, cx);
        }
    }

    pub(super) fn show_folder_history(
        &mut self,
        folder: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.aim_at(folder, cx);
        match self.name_in_repository(folder) {
            // The history of everything is the graph.
            Some(name) if name.is_empty() => self.show_history(window, cx),
            Some(name) => self.show_versions(Subject::Folder(name), window, cx),
            None => self.notify("This folder is in no repository", None, cx),
        }
    }

    /// The history of the selected lines, or of the line of the caret. They are
    /// looked for in the last commit, where they may stand somewhere else.
    pub(super) fn show_line_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::input::RopeExt as _;
        let Some(text) = self.text() else {
            return;
        };
        let Some((git, name)) = text.path.as_deref().and_then(|path| {
            let git = self.git_of(path)?.clone();
            Some((git, self.name_in_repository(path)?))
        }) else {
            self.notify("This file is in no repository", None, cx);
            return;
        };
        let editor = text.editor.read(cx);
        let rope = editor.text();
        let range = editor.selected_range();
        let first = rope.offset_to_point(range.start).row;
        let last = rope.offset_to_point(range.end);
        // A selection that ends at the start of a line leaves that line out.
        let last = if last.column == 0 && last.row > first {
            last.row - 1
        } else {
            last.row
        };
        let now = rope.to_string();
        let committed = git
            .file_at("HEAD", &name)
            .map(|bytes| String::from_utf8_lossy(&bytes).replace("\r\n", "\n"))
            .unwrap_or_default();
        match committed_lines(&committed, &now, first..=last) {
            Some(lines) => self.show_versions(Subject::Lines(name, lines), window, cx),
            None => self.notify("These lines are not committed yet", None, cx),
        }
    }

    /// The new rows of the files of the version a tab shows.
    fn versions_fresh(&self, id: u64) -> Option<&FreshRows> {
        match self.tab(id).map(|tab| &tab.content) {
            Some(Content::Versions(versions)) => Some(&versions.fresh),
            _ => None,
        }
    }

    fn versions_mut(&mut self, id: u64) -> Option<&mut VersionsTab> {
        match self.tab_mut(id).map(|tab| &mut tab.content) {
            Some(Content::Versions(versions)) => Some(versions),
            _ => None,
        }
    }

    fn active_versions(&self) -> Option<(u64, &VersionsTab)> {
        let tab = self.active_tab()?;
        match &tab.content {
            Content::Versions(versions) => Some((tab.id, versions)),
            _ => None,
        }
    }

    /// Read the next page.
    fn read_versions(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(Content::Versions(tab)) = self.tab(id).map(|tab| &tab.content) else {
            return;
        };
        if tab.reading || tab.done {
            return;
        }
        let git = self.repository_at(&tab.root).map(|known| known.git.clone());
        if git.is_none() && !tab.is_outside {
            return;
        }
        let (subject, skip) = (tab.subject.clone(), tab.versions.len());
        let file = tab.file().filter(|_| skip == 0);
        let shelf = config::shelf(cx);
        if let Some(tab) = self.versions_mut(id) {
            tab.reading = true;
        }
        let reading = cx.background_spawn(async move {
            let copies = file.map(|file| shelf.open().of(&file, earlier::now()));
            let Some(git) = git else {
                return (copies, Ok(Vec::new()));
            };
            let read = match &subject {
                Subject::File(name) => versions::of_path(&git, name, false, skip),
                Subject::Folder(name) => versions::of_path(&git, name, true, skip),
                Subject::Lines(name, lines) => versions::of_lines(&git, name, lines),
            };
            (copies, read)
        });
        cx.spawn(async move |this, cx| {
            let (copies, read) = reading.await;
            let _ = this.update(cx, |this, cx| {
                let Some(tab) = this.versions_mut(id) else {
                    return;
                };
                tab.reading = false;
                if let Some(copies) = copies {
                    tab.copies = copies;
                }
                match read {
                    Ok(versions) => {
                        let is_lines = matches!(tab.subject, Subject::Lines(..));
                        tab.done = versions.len() < PAGE || is_lines;
                        tab.versions.extend(versions);
                    }
                    Err(error) => {
                        tab.done = true;
                        tab.wrong = Some(error.summary().to_string());
                    }
                }
                tab.arrange();
                if skip == 0 && !tab.rows.is_empty() {
                    this.choose_version(id, 0, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The copies of the file are other ones now; what is chosen stays that.
    pub(super) fn take_earlier(&mut self, id: u64, copies: Vec<Earlier>, cx: &mut Context<Self>) {
        let Some(tab) = self.versions_mut(id).filter(|tab| tab.copies != copies) else {
            return;
        };
        let was_empty = tab.rows.is_empty();
        tab.copies = copies;
        tab.arrange();
        if was_empty && !tab.rows.is_empty() {
            self.choose_version(id, 0, cx);
        }
        cx.notify();
    }

    pub(super) fn choose_version(&mut self, id: u64, index: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.versions_mut(id) else {
            return;
        };
        if index >= tab.rows.len() {
            return;
        }
        tab.chosen = index;
        let commit = tab.version().map(|version| version.commit.clone());
        tab.shown = None;
        tab.files.clear();
        tab.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        let near_the_end = index + 20 > tab.rows.len();
        let git = self.git_of_versions(id);
        self.compare_version(id, cx);
        if near_the_end {
            self.read_versions(id, cx);
        }
        let (Some(git), Some(commit)) = (git, commit) else {
            return;
        };
        let hash = commit.hash.clone();
        let reading = cx.background_spawn(async move {
            log::touched(&git, log::base_of(&commit), &commit.hash).unwrap_or_default()
        });
        cx.spawn(async move |this, cx| {
            let files = reading.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(tab) = this.versions_mut(id)
                    && tab.version().is_some_and(|now| now.commit.hash == hash)
                {
                    tab.files = files;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn git_of_versions(&self, id: u64) -> Option<Git> {
        let Content::Versions(tab) = &self.tab(id)?.content else {
            return None;
        };
        let repository = self.repository_at(&tab.root)?;
        Some(repository.git.clone())
    }

    /// Show the chosen version against what it is compared with.
    pub(super) fn compare_version(&mut self, id: u64, cx: &mut Context<Self>) {
        let git = self.git_of_versions(id);
        let Some(tab) = self.versions_mut(id) else {
            return;
        };
        let Some(chosen) = tab.state(tab.chosen) else {
            return;
        };
        let below = tab.state(tab.chosen + 1);
        let version = tab.version().cloned();
        tab.running.stop();
        let job = Arc::new(Job::default());
        tab.running = job.clone();
        let known = tab.known.clone();
        let (name, old_name) = tab.shown_names();
        let (root, against) = (tab.root.clone(), tab.against.clone());
        let before = version
            .as_ref()
            .and_then(|version| version.commit.parents.first().cloned())
            .or_else(|| below.as_ref().map(|below| below.id.clone()))
            .unwrap_or_else(|| EMPTY_TREE.into());
        let label = |id: &str| match earlier::number_of(id) {
            Some(_) => "kept copy".to_string(),
            None => id.to_string(),
        };
        let shown = label(&chosen.id);
        let labels = match &against {
            Against::Before => (label(&before), Some(shown)),
            Against::Version(other) => (label(other), Some(shown)),
            Against::Now => (shown, None),
        };
        let hash = chosen.id.clone();
        let patch = version
            .as_ref()
            .and_then(|version| version.patch.clone())
            .filter(|_| against == Against::Before && tab.shown.is_none());
        let now = super::project::under(&root, tab.subject.name());
        let live = self.live_side(Some(&now), cx);
        let shelf = config::shelf(cx);
        self.show_slow_work(format!("Comparing {}", name_of(Path::new(&name))), &job, cx);
        let ways = Ways::of(config::settings(cx));
        let comparing = cx.background_spawn({
            let job = job.clone();
            async move {
                if let Some(patch) = patch {
                    let language = language::of(Some(Path::new(&name)), "", &ways.types);
                    return Some(Found {
                        files: read_patch(&patch, language),
                        ..Found::default()
                    });
                }
                let sides = |from: &str, to: &str| {
                    let source = Source::Commits {
                        from: from.to_string(),
                        to: to.to_string(),
                    };
                    let names = (name.as_str(), old_name.as_str());
                    Sides::read(git.as_ref(), &source, names, None, Side::Nothing, &known)
                };
                // A copy is a file of its own, the rest is asked of git.
                let state = |id: &str, name: &str| match earlier::number_of(id) {
                    Some(number) => shelf.open().read(number).map_or(Side::Nothing, Side::Bytes),
                    None => git
                        .as_ref()
                        .and_then(|git| version_of(git, id, name).ok())
                        .unwrap_or_default(),
                };
                let is_copy = |id: &str| earlier::number_of(id).is_some();
                let sides = match (&against, &version) {
                    (Against::Before, Some(version)) => {
                        let base = version.commit.parents.first();
                        sides(base.map_or(EMPTY_TREE, String::as_str), &hash)
                    }
                    // Before a copy is what stands below it.
                    (Against::Before, None) => Sides {
                        old: below.map_or(Side::Nothing, |below| state(&below.id, &below.name)),
                        new: state(&hash, &name),
                    },
                    (Against::Version(other), _) if is_copy(other) || is_copy(&hash) => Sides {
                        old: state(other, &old_name),
                        new: state(&hash, &name),
                    },
                    (Against::Version(other), _) => sides(other, &hash),
                    (Against::Now, _) => {
                        let old = is_copy(&hash).then(|| state(&hash, &name));
                        let mut sides =
                            Sides::against_now(git.as_ref(), (&hash, &name), &now, live, &known);
                        if let Some(old) = old {
                            sides.old = old;
                        }
                        sides
                    }
                };
                compare(&name, sides, &ways, |done, of| {
                    job.reach(done, of);
                    !job.is_stopped()
                })
            }
        });
        cx.spawn(async move |this, cx| {
            let found = comparing.await;
            let _ = this.update(cx, |this, cx| {
                this.done_working(&job, cx);
                let Some(tab) = this.versions_mut(id) else {
                    return;
                };
                if !Arc::ptr_eq(&tab.running, &job) {
                    return;
                }
                let found = found.unwrap_or_default();
                let has_texts = !found.is_huge && !(found.old.is_empty() && found.new.is_empty());
                tab.texts = has_texts.then(|| [found.old.clone(), found.new.clone()]);
                tab.sides = labels;
                tab.nothing = if job.is_stopped() {
                    Some("The comparison was stopped".into())
                } else {
                    found.nothing()
                };
                tab.map.map = found.map;
                tab.pictures = found.pictures.filter(|_| found.is_binary);
                tab.changes = found.changes;
                tab.hidden = found.hidden;
                tab.state
                    .update(cx, |state, cx| state.set_files(found.files, cx));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn step_version(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some((id, tab)) = self.active_versions() else {
            return;
        };
        let next = if down {
            tab.chosen + 1
        } else {
            tab.chosen.saturating_sub(1)
        };
        if next != tab.chosen {
            self.choose_version(id, next, cx);
        }
    }

    fn set_against(&mut self, id: u64, against: Against, cx: &mut Context<Self>) {
        if let Some(tab) = self.versions_mut(id) {
            tab.against = against;
            tab.shown = None;
            self.compare_version(id, cx);
        }
    }

    pub(super) fn drag_versions(&mut self, at: Point<Pixels>, scale: f32) {
        let width = (f32::from(at.x - self.main.left()) / scale).clamp(220., 700.);
        match self.active_tab_mut().map(|tab| &mut tab.content) {
            Some(Content::Versions(tab)) => tab.width = width,
            Some(Content::Between(tab)) => tab.width = width,
            _ => {}
        }
    }

    // Drawing

    pub(super) fn versions_view(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(Content::Versions(tab)) = self.tab(id).map(|tab| &tab.content) else {
            return div();
        };
        let p = palette(cx);
        let view = div()
            .flex_1()
            .min_h_0()
            .flex()
            .key_context("Versions")
            .track_focus(&tab.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    "down" => this.step_version(true, cx),
                    "up" => this.step_version(false, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }));
        if tab.rows.is_empty() {
            let said = match &tab.wrong {
                Some(wrong) => wrong.clone(),
                None if tab.done && tab.is_outside => "No earlier version yet".into(),
                None if tab.done => "No commit has changed it yet".into(),
                None => String::new(),
            };
            return view.child(super::history::empty(said, cx));
        }
        let count = tab.rows.len();
        let list = uniform_list(
            ("versions", id),
            count,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                let Some(Content::Versions(tab)) = this.tab(id).map(|tab| &tab.content) else {
                    return Vec::new();
                };
                range
                    .filter_map(|index| this.version_row(id, tab, index, cx))
                    .collect()
            }),
        )
        .track_scroll(&tab.scroll)
        .size_full();
        let more = if tab.done { "" } else { "+" };
        let head = div()
            .h(u(38.))
            .px(u(12.))
            .flex()
            .flex_none()
            .items_center()
            .gap(u(8.))
            .border_b_1()
            .border_color(hsla(p.line))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(tab.subject.said()),
            )
            .child(
                div()
                    .flex_none()
                    .debug_selector(|| "versions.count".into())
                    .text_color(hsla(p.muted))
                    .child(format!("{count}{more}")),
            );
        let left = div()
            .w(u(tab.width))
            .h_full()
            .flex()
            .flex_col()
            .flex_none()
            .child(head)
            .child(
                div()
                    .id("versions-area")
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(list)
                    .vertical_scrollbar(&tab.scroll),
            )
            .child(self.files_of_version(id, tab, cx));
        let edge = div()
            .w(px(1.))
            .h_full()
            .flex_none()
            .bg(hsla(p.line))
            .child(self.grip("versions-grip", false, Drag::Versions, cx));
        view.child(left)
            .child(edge)
            .child(self.compared_view(id, tab, window, cx))
    }

    fn version_row(
        &self,
        id: u64,
        tab: &VersionsTab,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let p = palette(cx);
        let state = tab.state(index)?;
        let chosen = tab.chosen == index;
        let other = tab.against == Against::Version(state.id.clone());
        let (title, tip, said, end) = match tab.rows.get(index)? {
            Row::Commit(index) => {
                let version = tab.versions.get(*index)?;
                let commit = &version.commit;
                let end = div()
                    .flex()
                    .gap(u(8.))
                    .children(version.counts.map(|lines| counts(lines, cx)))
                    .child(short(&commit.hash).to_string());
                (
                    div().child(commit.subject.clone()),
                    format!("{}, {}", log::full_date(commit.time), commit.email),
                    format!("{}, {}", commit.author, log::age(commit.time)),
                    end,
                )
            }
            Row::Copy(copy) => (
                div()
                    .text_color(hsla(p.muted))
                    .child(format!("Kept copy, {}", log::moment(copy.taken))),
                format!(
                    "{}, before anybody committed it",
                    log::full_date(copy.taken)
                ),
                log::age(copy.taken),
                div().child(human_size(copy.size)),
            ),
        };
        let row = div()
            .id(("version", index))
            .debug_selector(move || format!("version.{index}"))
            .h(u(ROW))
            .w_full()
            .px(u(12.))
            .flex()
            .flex_col()
            .justify_center()
            .gap(u(2.))
            .when(chosen, |row| row.bg(p.chosen()))
            .when(other, |row| row.bg(p.hover()))
            .when(!chosen, |row| row.hover(move |style| style.bg(p.hover())))
            .tooltip(hint(tip))
            .cursor_pointer()
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                // With Ctrl it is what the chosen one is compared with.
                if event.modifiers().secondary(cx) {
                    this.set_against(id, Against::Version(state.id.clone()), cx);
                } else {
                    this.choose_version(id, index, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.choose_version(id, index, cx);
                    this.version_menu(id, event.position, window, cx);
                }),
            )
            .child(title.truncate())
            .child(
                div()
                    .flex()
                    .gap(u(8.))
                    .text_size(u(11.))
                    .text_color(hsla(p.muted))
                    .font_features(tabular_numbers())
                    .child(div().flex_1().min_w_0().truncate().child(said))
                    .child(end.flex_none()),
            );
        Some(row)
    }

    /// The other files of the chosen commit, below the list.
    fn files_of_version(&self, id: u64, tab: &VersionsTab, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let Some(version) = tab.version() else {
            return div();
        };
        let own = version.name.clone();
        let shown = tab.shown.as_ref().map_or(&own, |file| &file.name).clone();
        let count = tab.files.len();
        let choose = move |this: &mut Self, file: &Touched, _: bool, cx: &mut Context<Self>| {
            if let Some(tab) = this.versions_mut(id) {
                tab.shown = (file.name != own).then(|| file.clone());
                tab.against = Against::Before;
                this.compare_version(id, cx);
            }
        };
        let first = Some(version.name.as_str());
        let rows = self.committed_files(
            &tab.files,
            first,
            &shown,
            choose,
            move |this| this.versions_fresh(id),
            cx,
        );
        div()
            .h(relative(0.38))
            .flex()
            .flex_col()
            .flex_none()
            .border_t_1()
            .border_color(hsla(p.line))
            .child(
                div()
                    .h(u(28.))
                    .px(u(12.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .text_color(hsla(p.muted))
                    .child(if count == 1 {
                        "1 file in this commit".to_string()
                    } else {
                        format!("{count} files in this commit")
                    }),
            )
            .child(
                div()
                    .id("version-files")
                    .flex_1()
                    .min_h_0()
                    .pb(u(6.))
                    .children(rows)
                    .overflow_y_scrollbar(),
            )
    }

    fn compared_view(
        &self,
        id: u64,
        tab: &VersionsTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let column = div().flex_1().min_w_0().h_full().flex().flex_col();
        if tab.rows.get(tab.chosen).is_none() {
            return column;
        }
        let against = match &tab.against {
            Against::Before => "against the version before".to_string(),
            Against::Now => "against the file as it is now".into(),
            Against::Version(id) if earlier::number_of(id).is_some() => {
                "against a kept copy".into()
            }
            Against::Version(hash) => format!("against {}", short(hash)),
        };
        let is_unsaved =
            tab.against == Against::Now && tab.file().is_some_and(|path| self.is_unsaved(&path));
        let name = tab.shown_names().0;
        let root = tab.root.clone();
        let hash = tab.version().map(|version| version.commit.hash.clone());
        let is_folder = matches!(tab.subject, Subject::Folder(_));
        let inline = tab.inline;
        // The patches of single lines come from git as they are.
        let is_lines = matches!(tab.subject, Subject::Lines(..));
        let bar = div()
            .min_h(u(38.))
            .px(u(12.))
            .py(u(5.))
            .flex()
            .flex_none()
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
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .debug_selector(|| "versions.against".into())
                            .text_color(hsla(p.muted))
                            .child(against),
                    )
                    .children(is_unsaved.then(|| unsaved("versions.unsaved", cx))),
            )
            .children(tab.hidden.as_ref().and_then(|hidden| told(hidden, cx)))
            .when(!is_lines, |bar| {
                bar.children(overlook_chips("versions", cx))
            })
            .when(tab.against != Against::Before, |bar| {
                bar.child(
                    text_button("Compare with the one before", cx).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.set_against(id, Against::Before, cx);
                        },
                    )),
                )
            })
            .when(tab.against != Against::Now && !is_folder, |bar| {
                bar.child(button("Compare with now", cx).on_click(
                    cx.listener(move |this, _, _, cx| this.set_against(id, Against::Now, cx)),
                ))
            })
            .child(
                icon_button("versions.inline", "list", "One column or two", cx).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if let Some(tab) = this.versions_mut(id) {
                            tab.inline = !inline;
                            let mode = if inline {
                                DiffMode::Split
                            } else {
                                DiffMode::Unified
                            };
                            tab.state.update(cx, |state, cx| state.set_mode(mode, cx));
                        }
                    }),
                ),
            )
            .children(hash.map(|hash| {
                icon_button("versions.graph", "graph", "Show in Git Graph", cx).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.aim_at(&root, cx);
                        this.act(Act::ShowInGraph(hash.clone()), window, cx);
                    }),
                )
            }))
            .child(
                icon_button("versions.more", "more", "More", cx).on_click(cx.listener(
                    move |this, event: &ClickEvent, window, cx| {
                        this.version_menu(id, event.position(), window, cx);
                    },
                )),
            );
        let column = column.child(bar);
        if let Some(pictures) = &tab.pictures {
            return column.child(self.pictures_view(pictures, &tab.view, inline, window, cx));
        }
        if let Some(nothing) = tab.nothing.clone() {
            return column.child(super::history::empty(nothing, cx));
        }
        let texts = Diff::new(&tab.state)
            .header_visible(false)
            .change_indicator(DiffChangeIndicator::None)
            .hunk_separator(DiffHunkSeparator::Simple)
            .soft_wrap(config::settings(cx).word_wrap)
            .change_background(tab.hidden.is_none())
            .decorations(tints(&name, &tab.changes, tab.hidden.as_ref(), None, p));
        let texts = self.with_notes(id, &tab.state, texts, cx);
        column.child(
            div()
                .flex_1()
                .min_h_0()
                .debug_selector(|| "versions.diff".into())
                .child(self.with_diff_map(id, &tab.state, &tab.map, tab.shape(), texts, cx)),
        )
    }

    fn version_menu(
        &mut self,
        id: u64,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Content::Versions(tab)) = self.tab(id).map(|tab| &tab.content) else {
            return;
        };
        let act = |act: Act| Box::new(Do(act));
        if let (Some(Row::Copy(copy)), Some(path)) = (tab.rows.get(tab.chosen), tab.file()) {
            let (number, file) = (copy.number, path.clone());
            NativeMenu::new()
                .menu("Open this version", act(Act::OpenEarlier(number, file)))
                .menu(
                    "Go back to this version",
                    act(Act::RestoreEarlier(number, path.clone())),
                )
                .menu("Open the file", act(Act::Open(path)))
                .show(at, window, cx);
            return;
        }
        let Some(version) = tab.version().cloned() else {
            return;
        };
        let name = tab.names(&version).0;
        let root = tab.root.clone();
        self.aim_at(&root, cx);
        let commit = version.commit;
        let hash = commit.hash;
        NativeMenu::new()
            .menu(
                "Open this version",
                act(Act::OpenVersion(hash.clone(), name.clone())),
            )
            .menu(
                "Go back to this version",
                act(Act::RestoreVersion(hash.clone(), name.clone())),
            )
            .menu("Open the file", act(Act::Open(root.join(&name))))
            .separator()
            .menu("Show in Git Graph", act(Act::ShowInGraph(hash.clone())))
            .menu("History of this file", act(Act::FileHistory(name)))
            .separator()
            .menu("Copy hash", act(Act::Copy(hash)))
            .menu("Copy message", act(Act::Copy(commit.subject)))
            .show(at, window, cx);
    }

    /// The files of a commit as folders, the one that was come from on top.
    pub(super) fn committed_files(
        &self,
        files: &[Touched],
        first: Option<&str>,
        shown: &str,
        choose: impl Fn(&mut Self, &Touched, bool, &mut Context<Self>) + Clone + 'static,
        fresh: impl Fn(&Workbench) -> Option<&FreshRows> + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        use crate::files::folders::{Node, Place, tree};
        let mut rows: Vec<AnyElement> = Vec::new();
        let own = first.and_then(|first| files.iter().find(|file| file.name == first));
        if let Some(own) = own.filter(|_| files.len() > 1) {
            let place = own.name.rsplit_once('/').map_or("", |(folder, _)| folder);
            let on = shown == own.name;
            let place = (Some(place), None);
            let row = self.committed_file(own, (0, None), on, place, choose.clone(), cx);
            rows.push(row.into_any_element());
            rows.push(
                div()
                    .h(px(1.))
                    .my(u(4.))
                    .mx(u(12.))
                    .bg(hsla(palette(cx).line))
                    .into_any_element(),
            );
        }
        let names: Vec<&str> = files.iter().map(|file| file.name.as_str()).collect();
        let turned = &self.turned_commits;
        let is_open = |place: Place| match place {
            Place::Folder(path) => !turned.contains(path),
            Place::File(name) => turned.contains(name),
        };
        let nesting = super::project::nesting(config::settings(cx));
        let nodes = tree(&names, &nesting, is_open);
        let key_of = |node: &Node| match node {
            Node::File { index, .. } => key(&(true, &files[*index].name)),
            Node::Folder { path, .. } => key(&(false, path)),
        };
        let keys: Vec<u64> = nodes.iter().map(key_of).collect();
        self.take_rows(fresh.clone(), keys.iter().copied(), cx);
        for (node, key) in nodes.into_iter().zip(keys) {
            let row = match node {
                Node::File { index, depth, open } => {
                    let file = &files[index];
                    let on = shown == file.name;
                    self.committed_file(file, (depth, open), on, (None, None), choose.clone(), cx)
                }
                Node::Folder {
                    path,
                    label,
                    depth,
                    open,
                } => self.committed_folder(path, label, depth, open, cx),
            };
            rows.push(fresh_row(row, key, fresh(self)));
        }
        rows
    }

    pub(super) fn committed_folder(
        &self,
        path: String,
        label: String,
        depth: usize,
        open: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let name = name_of(Path::new(&path));
        div()
            .id(SharedString::from(format!("committed-folder.{path}")))
            .h(u(24.))
            .pl(u(10. + 12. * depth as f32))
            .flex()
            .items_center()
            .gap(u(4.))
            .hover(move |style| style.bg(p.hover()))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.turn_committed(&path, cx)))
            .child(super::change_rows::arrow(open, cx))
            .child(super::controls::folder_icon(&name, open, cx))
            .child(div().min_w_0().truncate().child(label))
    }

    /// Fold a folder of committed files, or open a file others hide under.
    fn turn_committed(&mut self, name: &str, cx: &mut Context<Self>) {
        if !self.turned_commits.remove(name) {
            self.turned_commits.insert(name.to_string());
        }
        cx.notify();
    }

    pub(super) fn committed_file(
        &self,
        file: &Touched,
        // With whether the files under it show, if there are any.
        (depth, open): (usize, Option<bool>),
        on: bool,
        // The folder, for the one that stands apart from the tree; and whether
        // it was viewed, where files are marked.
        (place, mark): (Option<&str>, Option<(Stop, bool)>),
        choose: impl Fn(&mut Self, &Touched, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let name = name_of(Path::new(&file.name));
        let key = if place.is_some() { "own" } else { "touched" };
        let selector = format!("{key}.{}", file.name);
        let (chosen, menu, turned) = (file.clone(), file.name.clone(), file.name.clone());
        let is_viewed = mark.as_ref().is_some_and(|mark| mark.1);
        let arrow = super::change_rows::arrow_place(open, format!("arrow.{selector}"), cx);
        let arrow = arrow.when(open.is_some(), |arrow| {
            arrow.on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.turn_committed(&turned, cx);
            }))
        });
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .h(u(24.))
            .w_full()
            .pl(u(8. + 12. * depth as f32))
            .pr(u(10.))
            .flex()
            .items_center()
            .gap(u(6.))
            .when(on, |row| row.bg(p.chosen()))
            .when(!on, |row| row.hover(move |style| style.bg(p.hover())))
            .rounded(CONTROL)
            .cursor_pointer()
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                choose(this, &chosen, event.click_count() < 2, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let path = super::project::under(&this.root(), &menu);
                    let act = |act: Act| Box::new(Do(act));
                    let list = match mark.clone() {
                        Some((stop, on)) => NativeMenu::new()
                            .menu(view_label(on), act(Act::View(vec![stop], !on)))
                            .separator(),
                        None => NativeMenu::new(),
                    };
                    list.menu("History of this file", act(Act::FileHistory(menu.clone())))
                        .menu("Open the file", act(Act::Open(path)))
                        .menu("Copy name", act(Act::Copy(menu.clone())))
                        .show(event.position, window, cx);
                }),
            )
            .child(arrow)
            .child(super::controls::file_icon(&name, cx))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .when(file.change == Change::Deleted, Styled::line_through)
                    .when(is_viewed, |name| name.text_color(hsla(p.muted)))
                    .child(name),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(u(11.))
                    .text_color(hsla(p.muted))
                    .child(place.unwrap_or_default().to_string()),
            )
            .children(is_viewed.then(|| viewed_mark(cx)))
            .children(file.lines.map(|lines| counts(lines, cx)))
            .child(super::controls::change_letter(file.change, cx))
    }
}

/// The lines in the committed text, from 1, that became these lines of the text
/// at hand, from 0. Lines that are new have no place there.
fn committed_lines(
    committed: &str,
    now: &str,
    lines: RangeInclusive<usize>,
) -> Option<RangeInclusive<usize>> {
    let place = |line: usize| versions::committed_line(committed, now, line);
    let first = lines.clone().find_map(place)?;
    let last = lines.rev().find_map(place)?;
    Some(first + 1..=last + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn a_subject_is_told_in_words() {
        let name = || "src/a.rs".to_string();
        assert_eq!(Subject::File(name()).said(), "src/a.rs");
        assert_eq!(Subject::Folder("src".into()).said(), "src/");
        assert_eq!(Subject::Lines(name(), 4..=4).said(), "src/a.rs, line 4");
        assert_eq!(
            Subject::Lines(name(), 4..=9).said(),
            "src/a.rs, lines 4 to 9"
        );
        assert_eq!(Subject::Lines(name(), 4..=9).name(), "src/a.rs");
    }

    #[test]
    fn lines_at_hand_are_found_in_the_last_commit() {
        let (old, new) = ("a\nb\nc\nd\n", "new\na\nB\nc\nd\n");
        assert_eq!(committed_lines(old, new, 1..=3), Some(1..=3));
        assert_eq!(committed_lines(old, new, 2..=4), Some(3..=4));
        assert_eq!(committed_lines(old, new, 0..=0), None);
        assert_eq!(committed_lines("", new, 0..=4), None);
    }
}

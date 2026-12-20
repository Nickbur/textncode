//! Two versions of a file side by side (spec 8.3): the index against the text
//! in the editor, a commit against its parent, a tab against the disk. The
//! changes can be staged, unstaged and reverted one by one or line by line.

use super::act::short;
use super::controls::{button, chip, icon_button, text_button};
use super::diff_map::{MapView, Shape};
use super::diff_sides::{CONTEXT, Found, Known, Side, Sides, Source, compare};
use super::paint::diff_painter;
use super::tabs::{Content, Target};
use super::theme::{self, hsla, palette, tabular_numbers, u};
use super::{Workbench, config, editing};
use crate::files::disk::Kept;
use crate::files::{logged, name_of};
use crate::git::EMPTY_TREE;
use crate::git::diff::{self, Change};
use crate::git::job::Job;
use crate::text::encoding::{self, Format};
use gpui_kit::component::diff::{
    Diff, DiffChangeIndicator, DiffDecoration, DiffEvent, DiffFile, DiffHunkSeparator,
    DiffLinePosition, DiffLineRange, DiffMode, DiffSide, DiffState,
};
use gpui_kit::*;
use std::ops::Range;
use std::path::{Path, PathBuf};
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
    map: MapView,
    pub changes: Vec<Change>,
    pub current: usize,
    pub inline: bool,
    pub whole: bool,
    /// Why there is nothing to compare.
    pub nothing: Option<&'static str>,
    /// Large files are only looked at here: parts of them can't be staged.
    pub is_huge: bool,
    /// Only the first changes are shown.
    is_cut: bool,
    known: Known,
    /// The large texts that were compared last.
    compared: Option<String>,
    /// The comparison that runs, and whether it is out of date already.
    running: Option<Arc<Job>>,
    again: bool,
    _changed: [Subscription; 2],
}

impl DiffTab {
    /// Take the result of a comparison; `None` when it was stopped.
    fn show(&mut self, found: Option<Found>, cx: &mut App) {
        let Some(found) = found else {
            self.nothing = Some("The comparison was stopped");
            return;
        };
        let was_shown = self.nothing.is_none() && !self.changes.is_empty();
        // It is compared again with whatever happens in the window, and the view
        // begins anew with every text it gets.
        if was_shown && !found.is_huge && found.old == self.old && found.new == self.new {
            return;
        }
        let place = self.place(cx).filter(|_| was_shown);
        self.nothing = found.nothing();
        self.is_huge = found.is_huge;
        self.is_cut = found.is_cut;
        self.old = found.old;
        self.new = found.new;
        self.map.map = found.map;
        self.current = self.current.min(found.changes.len().saturating_sub(1));
        self.changes = found.changes;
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

    fn shape(&self) -> Shape {
        Shape {
            inline: self.inline,
            whole: self.whole,
        }
    }

    /// The text of the new side, as a test reads it.
    #[cfg(test)]
    pub fn new_text(&self) -> String {
        self.new.to_string()
    }

    pub fn title(&self) -> String {
        let name = name_of(Path::new(&self.name));
        match &self.source {
            Source::Working => format!("{name} (changes)"),
            Source::Staged => format!("{name} (staged)"),
            Source::Commits { to, .. } => format!("{name} ({})", short(to)),
            Source::Disk { .. } => format!("{name} (disk)"),
            Source::Files { old, new } => format!("{} - {}", name_of(old), name_of(new)),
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

    pub(super) fn said(&self) -> String {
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
    /// no others.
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
        let staged = is_in(status.map(|s| &s.staged)) && !is_in(status.map(|s| &s.changed));
        self.show_change(&name, staged, false, window, cx);
    }

    /// Two files of the tree against each other.
    pub(super) fn compare_files(
        &mut self,
        old: PathBuf,
        new: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = name_of(&new);
        self.show_diff(&name, None, Source::Files { old, new }, false, window, cx);
    }

    pub(super) fn compare_with_disk(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.tab(id).and_then(|tab| tab.path()) else {
            return;
        };
        let name = name_of(path);
        self.show_diff(&name, None, Source::Disk { tab: id }, false, window, cx);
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
        let state = cx.new(|cx| {
            DiffState::new(Vec::<DiffFile>::new(), cx)
                .with_mode(DiffMode::Split)
                .with_context_lines(Some(CONTEXT))
                .with_expansion_lines(20)
                .with_syntax_highlighter(diff_painter(theme::look()))
        });
        let changed = follow(&state, cx);
        let tab = DiffTab {
            root,
            name: name.to_string(),
            old_name,
            source,
            state,
            old: Arc::default(),
            new: Arc::default(),
            map: MapView::default(),
            changes: Vec::new(),
            current: 0,
            inline: false,
            whole: false,
            nothing: None,
            is_huge: false,
            is_cut: false,
            known: Known::default(),
            compared: None,
            running: None,
            again: false,
            _changed: changed,
        };
        let id = self.add(Content::Diff(Box::new(tab)), preview, window, cx);
        self.read_diff(id, cx);
    }

    /// Read both sides again and show them.
    fn read_diff(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(Content::Diff(diff)) = self.tab_mut(id).map(|tab| &mut tab.content) else {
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
            Source::Disk { tab } => self
                .tab(*tab)
                .and_then(|tab| tab.path())
                .map(Path::to_path_buf),
            Source::Files { new, .. } => Some(new.clone()),
            _ => Some(super::project::under(&root, &name)),
        };
        let git = self
            .repository_at(&root)
            .map(|repository| repository.git.clone());
        let always = matches!(source, Source::Disk { .. });
        let live = self.live_side(path.as_deref(), always, cx);
        let old_typed = match &source {
            Source::Files { old, .. } => self.live_side(Some(old), false, cx),
            _ => Side::Nothing,
        };
        let types = config::settings(cx).file_types.clone();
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
                let found = compare(&name, sides, &types, |done, of| {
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
                let Some(Content::Diff(diff)) = this.tab_mut(id).map(|tab| &mut tab.content) else {
                    return;
                };
                diff.running = None;
                if let Some((found, compared)) = found {
                    diff.compared = compared.filter(|_| found.is_some());
                    diff.show(found, cx);
                }
                let again = diff.again;
                cx.notify();
                if again {
                    this.read_diff(id, cx);
                }
            });
        })
        .detach();
    }

    /// What an open tab would be saved as: what is typed counts, saved or not
    /// (spec CV15). A saved tab is read from the disk like any file, unless it
    /// is `always` wanted.
    pub(super) fn live_side(&self, path: Option<&Path>, always: bool, cx: &App) -> Side {
        let Some(tab) = self
            .tabs()
            .find(|tab| tab.path() == path && path.is_some() && (tab.is_dirty() || always))
        else {
            return Side::Nothing;
        };
        match &tab.content {
            Content::Text(text) => {
                encoding::encode(&text.text(cx), text.format).map_or(Side::Nothing, Side::Bytes)
            }
            Content::Huge(huge) => {
                let document = &huge.editor.read(cx).document;
                let original = Arc::as_ptr(document.text().original());
                let name = format!("{id} {original:p} {}", document.version(), id = tab.id);
                Side::Parts(name, document.text().clone())
            }
            _ => Side::Nothing,
        }
    }

    /// Diffs of the working tree follow every edit and every command of git.
    pub(super) fn refresh_diffs(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let live: Vec<u64> = self
            .tabs()
            .filter(|tab| match &tab.content {
                Content::Diff(diff) => !matches!(diff.source, Source::Commits { .. }),
                _ => false,
            })
            .map(|tab| tab.id)
            .collect();
        for id in live {
            self.read_diff(id, cx);
        }
    }

    // Going through the changes

    pub(super) fn turn_change(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.active_tab_mut().map(|tab| &mut tab.content) {
            Some(Content::Diff(diff)) => {
                let count = diff.changes.len();
                if count == 0 {
                    return;
                }
                let step = if forward { 1 } else { count - 1 };
                diff.current = (diff.current + step) % count;
                let change = diff.changes[diff.current].clone();
                let position = position_of(&diff.name, &change);
                diff.state
                    .update(cx, |state, cx| state.scroll_to_line(position, cx));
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
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// Choose the change a clicked line belongs to.
    fn choose_change(&mut self, id: u64, side: DiffSide, line: usize, cx: &mut Context<Self>) {
        let Some(Content::Diff(diff)) = self.tab_mut(id).map(|tab| &mut tab.content) else {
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
        let selected = diff.state.read(cx).selected_lines();
        move |side, line| {
            if let Some(range) = &selected {
                let on = match side {
                    diff::Side::Old => DiffSide::Original,
                    diff::Side::New => DiffSide::Modified,
                };
                return range.side() == on && (range.start()..=range.end()).contains(&(line + 1));
            }
            change.as_ref().is_some_and(|change| match side {
                diff::Side::Old => change.old.contains(&line),
                diff::Side::New => change.new.contains(&line),
            })
        }
    }

    /// Stage the picked lines, or unstage them in a diff of staged changes.
    fn stage_picked(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(Content::Diff(diff)) = self.tab(id).map(|tab| &tab.content) else {
            return;
        };
        let name = diff.name.clone();
        let picked = Self::picked(diff, cx);
        let (from, to) = match diff.source {
            Source::Working => {
                let next = diff::take(&diff.old, &diff.new, &picked);
                (diff.old.clone(), next)
            }
            Source::Staged => {
                // Backwards: the picked lines go, the rest stays.
                let next = diff::take(&diff.old, &diff.new, |side, line| !picked(side, line));
                (diff.new.clone(), next)
            }
            _ => return,
        };
        let is_new = self
            .status()
            .is_some_and(|status| status.untracked.iter().any(|entry| entry.name == name));
        let patch = diff::patch(
            &name,
            (!is_new).then_some(from.as_str()),
            Some(&to),
            CONTEXT,
        );
        self.change(
            None,
            move |git| {
                git.change_with(
                    &["apply", "--cached", "--whitespace=nowarn", "-"],
                    Some(patch.as_bytes()),
                )
            },
            |_, _| {},
            cx,
        );
    }

    /// Put the picked lines back as they are in the index. It is an edit of
    /// the file's tab, so undo brings them back.
    fn revert_picked(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Content::Diff(diff)) = self.tab(id).map(|tab| &tab.content) else {
            return;
        };
        let picked = Self::picked(diff, cx);
        let text = diff::take(&diff.old, &diff.new, |side, line| !picked(side, line));
        let path = super::project::under(&diff.root, &diff.name);
        self.put_text(&path, text, "Reverted", window, cx);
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
                if let Err(e) = crate::files::disk::write(path, &bytes) {
                    log::warn!("cannot write {}: {e:?}", logged(path));
                    self.notify(format!("Couldn't write {}", name_of(path)), None, cx);
                    return;
                }
                if let Some(project) = &mut self.project {
                    project.discarded.push(vec![(path.to_path_buf(), before)]);
                }
                let undo = Some(super::notices::Offered::UndoDiscard);
                self.notify(format!("{said} the file"), undo, cx);
            }
        }
        self.look(cx);
    }

    fn open_at_change(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Content::Diff(diff)) = self.tab(id).map(|tab| &tab.content) else {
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

    pub(super) fn diff_view(&mut self, id: u64, _: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(Content::Diff(diff)) = self.tab(id).map(|tab| &tab.content) else {
            return div();
        };
        let p = palette(cx);
        let view = div().flex_1().min_h_0().flex().flex_col();
        let bar = self.diff_bar(id, diff, cx);
        if let Some(nothing) = diff.nothing {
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
        let chosen = diff.changes.get(diff.current);
        let decorations = chosen.into_iter().flat_map(|change| {
            let lines = |side: DiffSide, lines: &Range<usize>, colour: u32| {
                (!lines.is_empty()).then(|| {
                    let name = diff.name.clone();
                    DiffDecoration::new(DiffLineRange::new(name, side, lines.start + 1, lines.end))
                        .with_background(hsla(colour).opacity(0.12))
                })
            };
            [
                lines(DiffSide::Original, &change.old, p.remove),
                lines(DiffSide::Modified, &change.new, p.add),
            ]
            .into_iter()
            .flatten()
        });
        let weak = cx.weak_entity();
        let texts = Diff::new(&diff.state)
            .header_visible(false)
            .change_indicator(DiffChangeIndicator::None)
            .hunk_separator(DiffHunkSeparator::Simple)
            .soft_wrap(config::settings(cx).word_wrap)
            .decorations(decorations)
            .on_line_click(move |position, _, _, cx| {
                let (side, line) = (position.side(), position.line());
                let _ = weak.update(cx, |this, cx| {
                    this.choose_change(id, side, line, cx);
                });
            });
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
            Content::Diff(diff) => Some((
                diff.name.clone(),
                diff.state.clone(),
                diff.map.clone(),
                diff.shape(),
            )),
            Content::Versions(versions) => versions.mapped(),
            _ => None,
        }
    }

    fn diff_bar(&self, id: u64, diff: &DiffTab, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let count = diff.changes.len();
        let selected = diff.state.read(cx).selected_lines().is_some();
        let what = if selected { "lines" } else { "change" };
        let (inline, whole) = (diff.inline, diff.whole);
        let bar = div()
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
                    .flex()
                    .gap(u(8.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(diff.name.clone()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .debug_selector(|| "diff.said".into())
                            .text_color(hsla(p.muted))
                            .child(diff.said()),
                    ),
            );
        if count == 0 {
            return bar;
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
            )
            .child(
                chip(
                    "diff.inline",
                    "inline",
                    "One column instead of two",
                    inline,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_inline(id, cx))),
            )
            .children((!diff.is_huge).then(|| {
                chip(
                    "diff.whole",
                    "whole file",
                    "Show the unchanged lines too",
                    whole,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_whole(id, cx)))
            }));
        let open = text_button("Open file", cx)
            .on_click(cx.listener(move |this, _, window, cx| this.open_at_change(id, window, cx)));
        match diff.source {
            Source::Disk { .. } | Source::Files { .. } => bar,
            _ if diff.is_huge => bar.child(open),
            Source::Working => bar
                .child(
                    button(format!("Stage {what}"), cx)
                        .on_click(cx.listener(move |this, _, _, cx| this.stage_picked(id, cx))),
                )
                .child(button(format!("Revert {what}"), cx).on_click(
                    cx.listener(move |this, _, window, cx| this.revert_picked(id, window, cx)),
                ))
                .child(open),
            Source::Staged => bar.child(
                button(format!("Unstage {what}"), cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.stage_picked(id, cx))),
            ),
            Source::Commits { .. } => bar.child(open),
        }
    }

    fn toggle_inline(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(Content::Diff(diff)) = self.tab_mut(id).map(|tab| &mut tab.content) {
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
        if let Some(Content::Diff(diff)) = self.tab_mut(id).map(|tab| &mut tab.content) {
            diff.whole = !diff.whole;
            let lines = (!diff.whole).then_some(CONTEXT);
            diff.state
                .update(cx, |state, cx| state.set_context_lines(lines, cx));
            cx.notify();
        }
    }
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

//! The history of a file, a folder or some lines (spec 8.5): the commits on
//! the left, and what the chosen one did to the file on the right.

use super::act::{Act, short};
use super::command::Do;
use super::controls::{button, drawing, hint, icon_button, text_button};
use super::diff_map::{MapView, Shape};
use super::diff_sides::{Found, Known, Side, Sides, Source, compare, read_patch};
use super::diff_tab::follow;
use super::history::counts;
use super::paint::diff_painter;
use super::tabs::Content;
use super::theme::{self, CONTROL, hsla, palette, tabular_numbers, u};
use super::{Drag, Workbench, config};
use crate::files::name_of;
use crate::git::job::Job;
use crate::git::log::{self, Touched};
use crate::git::status::Change;
use crate::git::versions::{self, PAGE, Version};
use crate::git::{EMPTY_TREE, Git};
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

pub(crate) struct VersionsTab {
    pub root: PathBuf,
    pub subject: Subject,
    pub versions: Vec<Version>,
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
    pub nothing: Option<&'static str>,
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

    fn version(&self) -> Option<&Version> {
        self.versions.get(self.chosen)
    }

    fn shape(&self) -> Shape {
        Shape {
            inline: self.inline,
            whole: false,
        }
    }

    /// What the map of the comparison is about.
    pub(super) fn mapped(&self) -> Option<(String, Entity<DiffState>, MapView, Shape)> {
        let name = self.names(self.version()?).0;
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
        let root = self.root();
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
            root,
            subject,
            versions: Vec::new(),
            done: false,
            reading: false,
            wrong: None,
            chosen: 0,
            against: Against::default(),
            files: Vec::new(),
            shown: None,
            state,
            nothing: None,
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
            Some(Content::Diff(diff)) => Some(diff.name.clone()),
            // An old version that was opened by itself.
            Some(Content::Text(text)) if text.version_of.is_some() => text
                .version_of
                .as_ref()
                .map(|name| name.to_string_lossy().replace('\\', "/")),
            _ => self
                .active_tab()
                .and_then(|tab| tab.path())
                .and_then(|path| self.name_in_repository(path)),
        };
        match name {
            Some(name) => self.show_versions(Subject::File(name), window, cx),
            None => self.notify("This file is in no repository", None, cx),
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
        let Some(git) = self.repository_at(&tab.root).map(|known| known.git.clone()) else {
            return;
        };
        let (subject, skip) = (tab.subject.clone(), tab.versions.len());
        if let Some(tab) = self.versions_mut(id) {
            tab.reading = true;
        }
        let reading = cx.background_spawn(async move {
            match &subject {
                Subject::File(name) => versions::of_path(&git, name, false, skip),
                Subject::Folder(name) => versions::of_path(&git, name, true, skip),
                Subject::Lines(name, lines) => versions::of_lines(&git, name, lines),
            }
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                let Some(tab) = this.versions_mut(id) else {
                    return;
                };
                tab.reading = false;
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
                if skip == 0 && !tab.versions.is_empty() {
                    this.choose_version(id, 0, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn choose_version(&mut self, id: u64, index: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.versions_mut(id) else {
            return;
        };
        let Some(version) = tab.versions.get(index) else {
            return;
        };
        let commit = version.commit.clone();
        tab.chosen = index;
        tab.shown = None;
        tab.files.clear();
        tab.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        let near_the_end = index + 20 > tab.versions.len();
        let git = self.git_of_versions(id);
        self.compare_version(id, cx);
        if near_the_end {
            self.read_versions(id, cx);
        }
        let Some(git) = git else {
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
    fn compare_version(&mut self, id: u64, cx: &mut Context<Self>) {
        let git = self.git_of_versions(id);
        let Some(tab) = self.versions_mut(id) else {
            return;
        };
        let Some(version) = tab.version().cloned() else {
            return;
        };
        tab.running.stop();
        let job = Arc::new(Job::default());
        tab.running = job.clone();
        let known = tab.known.clone();
        let (name, old_name) = tab.names(&version);
        let (root, against) = (tab.root.clone(), tab.against.clone());
        let hash = version.commit.hash.clone();
        let patch = version
            .patch
            .clone()
            .filter(|_| against == Against::Before && tab.shown.is_none());
        let now = super::project::under(&root, tab.subject.name());
        let live = self.live_side(Some(&now), false, cx);
        self.show_slow_work(format!("Comparing {}", name_of(Path::new(&name))), &job, cx);
        let types = config::settings(cx).file_types.clone();
        let comparing = cx.background_spawn({
            let job = job.clone();
            async move {
                if let Some(patch) = patch {
                    let language = language::of(Some(Path::new(&name)), "", &types);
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
                let sides = match &against {
                    Against::Before => {
                        let base = version.commit.parents.first();
                        sides(base.map_or(EMPTY_TREE, String::as_str), &hash)
                    }
                    Against::Version(other) => sides(other, &hash),
                    Against::Now => {
                        Sides::against_now(git.as_ref(), (&hash, &name), &now, live, &known)
                    }
                };
                compare(&name, sides, &types, |done, of| {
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
                tab.nothing = if job.is_stopped() {
                    Some("The comparison was stopped")
                } else {
                    found.nothing()
                };
                tab.map.map = found.map;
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
        let left = self.main.left();
        if let Some(Content::Versions(tab)) = self.active_tab_mut().map(|tab| &mut tab.content) {
            tab.width = (f32::from(at.x - left) / scale).clamp(220., 700.);
        }
    }

    // Drawing

    pub(super) fn versions_view(&mut self, id: u64, cx: &mut Context<Self>) -> Div {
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
        if tab.versions.is_empty() {
            let said = match &tab.wrong {
                Some(wrong) => wrong.clone(),
                None if tab.done => "No commit has changed it yet".into(),
                None => String::new(),
            };
            return view.child(super::history::empty(said, cx));
        }
        let count = tab.versions.len();
        let list = uniform_list(
            ("versions", id),
            count,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                let Some(Content::Versions(tab)) = this.tab(id).map(|tab| &tab.content) else {
                    return Vec::new();
                };
                range
                    .filter_map(|index| {
                        let version = tab.versions.get(index)?;
                        Some(this.version_row(id, tab, index, version, cx))
                    })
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
            .child(self.compared_view(id, tab, cx))
    }

    fn version_row(
        &self,
        id: u64,
        tab: &VersionsTab,
        index: usize,
        version: &Version,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let commit = &version.commit;
        let hash = commit.hash.clone();
        let chosen = tab.chosen == index;
        let other = tab.against == Against::Version(hash.clone());
        let tip = format!("{}, {}", log::full_date(commit.time), commit.email);
        div()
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
                    this.set_against(id, Against::Version(hash.clone()), cx);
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
            .child(div().truncate().child(commit.subject.clone()))
            .child(
                div()
                    .flex()
                    .gap(u(8.))
                    .text_size(u(11.))
                    .text_color(hsla(p.muted))
                    .font_features(tabular_numbers())
                    .child(div().flex_1().min_w_0().truncate().child(format!(
                        "{}, {}",
                        commit.author,
                        log::age(commit.time)
                    )))
                    .children(version.counts.map(|lines| counts(lines, cx)))
                    .child(short(&commit.hash).to_string()),
            )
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
        let rows =
            self.committed_files(&tab.files, Some(version.name.as_str()), &shown, choose, cx);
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

    fn compared_view(&self, id: u64, tab: &VersionsTab, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let column = div().flex_1().min_w_0().h_full().flex().flex_col();
        let Some(version) = tab.version() else {
            return column;
        };
        let commit = &version.commit;
        let against = match &tab.against {
            Against::Before => "against the version before".to_string(),
            Against::Now => "against the file as it is now".into(),
            Against::Version(hash) => format!("against {}", short(hash)),
        };
        let name = tab.names(version).0;
        let (root, hash) = (tab.root.clone(), commit.hash.clone());
        let is_folder = matches!(tab.subject, Subject::Folder(_));
        let inline = tab.inline;
        let bar = div()
            .min_h(u(38.))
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
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .debug_selector(|| "versions.against".into())
                            .text_color(hsla(p.muted))
                            .child(against),
                    ),
            )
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
            .child(
                icon_button("versions.graph", "graph", "Show in Git Graph", cx).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.aim_at(&root, cx);
                        this.act(Act::ShowInGraph(hash.clone()), window, cx);
                    }),
                ),
            )
            .child(
                icon_button("versions.more", "more", "More", cx).on_click(cx.listener(
                    move |this, event: &ClickEvent, window, cx| {
                        this.version_menu(id, event.position(), window, cx);
                    },
                )),
            );
        let column = column.child(bar);
        if let Some(nothing) = tab.nothing {
            return column.child(super::history::empty(nothing.into(), cx));
        }
        let texts = Diff::new(&tab.state)
            .header_visible(false)
            .change_indicator(DiffChangeIndicator::None)
            .hunk_separator(DiffHunkSeparator::Simple)
            .soft_wrap(config::settings(cx).word_wrap);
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
        let Some(version) = tab.version().cloned() else {
            return;
        };
        let name = tab.names(&version).0;
        let root = tab.root.clone();
        self.aim_at(&root, cx);
        let commit = version.commit;
        let hash = commit.hash;
        let act = |act: Act| Box::new(Do(act));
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
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        use crate::files::folders::{Node, Place, tree};
        let mut rows: Vec<AnyElement> = Vec::new();
        let own = first.and_then(|first| files.iter().find(|file| file.name == first));
        if let Some(own) = own.filter(|_| files.len() > 1) {
            let place = own.name.rsplit_once('/').map_or("", |(folder, _)| folder);
            let on = shown == own.name;
            let row = self.committed_file(own, (0, None), on, Some(place), choose.clone(), cx);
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
        for node in tree(&names, &nesting, is_open) {
            rows.push(match node {
                Node::File { index, depth, open } => {
                    let file = &files[index];
                    let on = shown == file.name;
                    self.committed_file(file, (depth, open), on, None, choose.clone(), cx)
                        .into_any_element()
                }
                Node::Folder {
                    path,
                    label,
                    depth,
                    open,
                } => self
                    .committed_folder(path, label, depth, open, cx)
                    .into_any_element(),
            });
        }
        rows
    }

    fn committed_folder(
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
            .child(drawing(super::change_rows::arrow(open), 14., hsla(p.muted)))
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

    fn committed_file(
        &self,
        file: &Touched,
        // With whether the files under it show, if there are any.
        (depth, open): (usize, Option<bool>),
        on: bool,
        // The folder, for the one that stands apart from the tree.
        place: Option<&str>,
        choose: impl Fn(&mut Self, &Touched, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let name = name_of(Path::new(&file.name));
        let key = if place.is_some() { "own" } else { "touched" };
        let selector = format!("{key}.{}", file.name);
        let (chosen, menu, turned) = (file.clone(), file.name.clone(), file.name.clone());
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
                    NativeMenu::new()
                        .menu("History of this file", act(Act::FileHistory(menu.clone())))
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

//! The history graph (spec 8.6): lanes, names, messages; the details of the
//! chosen commit below or beside them. And the reflog, the way back after a
//! reset.

use super::act::{Act, Reset, short};
use super::command::{Cmd, Do};
use super::controls::{button, field, icon_button, text_button};
use super::diff_sides::Source;
use super::history_filter::{Narrow, chooser};
use super::motion::FreshRows;
use super::palette::Offer;
use super::tabs::Content;
use super::theme::{hsla, mono, palette, tabular_numbers, u};
use super::{Drag, Workbench, config};
use crate::files::grouped;
use crate::git::Git;
use crate::git::graph::{Lanes, Line, Row};
use crate::git::log::{self, Commit, Filter, PAGE, Ref, RefKind, Touched};
use crate::git::refs::{self, Point as Moment};
use crate::settings::CommitPanel;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

const ROW: f32 = 26.;
const LANE: f32 = 16.;
const DOT: f32 = 4.;
/// Lanes past this one are drawn over each other; the messages keep their
/// place.
const MOST_LANES: usize = 14;

/// More branches than this stand in a list to choose from and not in a menu.
const MOST_BRANCHES: usize = 25;

/// What the details leave of the commits while there is room for both: a few
/// rows, or the columns with some words of the message.
const LEAST_ROWS: f32 = 120.;
const LEAST_COLUMNS: f32 = 440.;
/// Below this the message takes from the author, and gets shorter itself only
/// when the author is gone. The date and the hash stay whole.
const SHORT_MESSAGE: f32 = 150.;

/// The next page is read when this many rows are left below the screen.
const AHEAD: usize = 100;

pub(crate) struct HistoryTab {
    /// The repository it shows.
    pub root: PathBuf,
    /// The list of commits has the keys: the arrows go through them.
    pub(super) focus: FocusHandle,
    /// The files of the chosen commit that a folder brought, which fade in.
    pub(super) fresh: FreshRows,
    pub filter: Filter,
    pub commits: Vec<Commit>,
    /// Empty when the filter leaves gaps.
    pub rows: Vec<Row>,
    lanes: Lanes,
    /// Pages that were read; with words in the filter one holds more or fewer
    /// commits than the others.
    pages: usize,
    /// Every commit was read.
    pub done: bool,
    reading: bool,
    /// Counts readings from the start, so an old page is dropped.
    number: u64,
    /// A commit to choose as soon as it is read.
    wanted: Option<String>,
    pub selected: Option<String>,
    /// A second commit to compare the first one with.
    pub other: Option<String>,
    pub details: Option<Details>,
    /// The commits and the details of one, as they were drawn.
    area: Bounds<Pixels>,
    pub words: Entity<InputState>,
    scroll: UniformListScrollHandle,
    wrong: Option<String>,
    _typed: Subscription,
}

pub(crate) struct Details {
    pub message: String,
    pub files: Vec<Touched>,
    from: String,
    to: String,
}

pub(crate) struct ReflogTab {
    pub root: PathBuf,
    pub points: Vec<Moment>,
    scroll: UniformListScrollHandle,
}

impl HistoryTab {
    /// Bring a row of the list into view, for the keys.
    pub(super) fn scroll_to(&self, index: usize) {
        self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
    }

    fn commit(&self, hash: &str) -> Option<&Commit> {
        self.commits.iter().find(|commit| commit.hash == hash)
    }

    fn forget(&mut self) {
        self.commits.clear();
        self.rows.clear();
        self.lanes = Lanes::default();
        self.pages = 0;
    }

    fn take(&mut self, commits: Vec<Commit>) {
        if !self.filter.has_gaps() {
            for commit in &commits {
                let row = self.lanes.place(&commit.hash, &commit.parents);
                self.rows.push(row);
            }
        }
        self.commits.extend(commits);
        if self.filter.has_words() {
            log::in_order(&mut self.commits);
        }
    }
}

impl Workbench {
    pub(super) fn show_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.repository().is_none() {
            self.notify("This folder is not a git repository", None, cx);
            return;
        }
        let root = self.root();
        let known = self.tabs().find_map(|tab| match &tab.content {
            Content::History(_) => Some(tab.id),
            _ => None,
        });
        if let Some(id) = known {
            self.show_graph_of(id, root, cx);
            self.show_tab(id, window, cx);
            return;
        }
        let words =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter by message or author"));
        let typed = cx.subscribe_in(&words, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.filter_words(cx);
            }
        });
        let tab = HistoryTab {
            root: self.root(),
            focus: cx.focus_handle(),
            fresh: FreshRows::default(),
            filter: Filter::default(),
            commits: Vec::new(),
            rows: Vec::new(),
            lanes: Lanes::default(),
            pages: 0,
            done: false,
            reading: false,
            number: 0,
            wanted: None,
            selected: None,
            other: None,
            details: None,
            area: Bounds::default(),
            words,
            scroll: UniformListScrollHandle::new(),
            wrong: None,
            _typed: typed,
        };
        let id = self.add(Content::History(Box::new(tab)), false, window, cx);
        self.read_history(id, true, cx);
    }

    /// The one graph of the window turns to another repository.
    pub(super) fn show_graph_of(&mut self, id: u64, root: PathBuf, cx: &mut Context<Self>) {
        let Some(history) = self.history_mut(id) else {
            return;
        };
        if history.root == root {
            return;
        }
        history.root.clone_from(&root);
        // A person and a path belong to one repository.
        history.filter = Filter {
            text: std::mem::take(&mut history.filter.text),
            time: history.filter.time,
            ..Filter::default()
        };
        history.selected = None;
        history.other = None;
        history.details = None;
        // As many pages as the other one had would be read otherwise.
        history.forget();
        self.read_history(id, true, cx);
        self.aim_at(&root, cx);
    }

    /// The repository a tab belongs to.
    pub(super) fn git_of_tab(&self, id: u64) -> Option<Git> {
        let root = match &self.tab(id)?.content {
            Content::History(history) => &history.root,
            Content::Reflog(reflog) => &reflog.root,
            _ => return None,
        };
        let repository = self.repository_at(root)?;
        Some(repository.git.clone())
    }

    /// The new rows of the files of the commit a graph shows.
    fn history_fresh(&self, id: u64) -> Option<&FreshRows> {
        match self.tab(id).map(|tab| &tab.content) {
            Some(Content::History(history)) => Some(&history.fresh),
            _ => None,
        }
    }

    pub(super) fn history_mut(&mut self, id: u64) -> Option<&mut HistoryTab> {
        match self.tab_mut(id).map(|tab| &mut tab.content) {
            Some(Content::History(history)) => Some(history),
            _ => None,
        }
    }

    pub(super) fn active_history(&mut self) -> Option<(u64, &mut HistoryTab)> {
        let tab = self.active_tab_mut()?;
        match &mut tab.content {
            Content::History(history) => Some((tab.id, history)),
            _ => None,
        }
    }

    fn filter_words(&mut self, cx: &mut Context<Self>) {
        let Some((id, history)) = self.active_history() else {
            return;
        };
        history.number += 1;
        let number = history.number;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(history) = this.history_mut(id) else {
                    return;
                };
                if history.number == number {
                    let words = history.words.read(cx).value().to_string();
                    history.filter.text = words;
                    this.read_history(id, true, cx);
                }
            });
        })
        .detach();
    }

    /// Read the next page, or the first one `anew`.
    pub(super) fn read_history(&mut self, id: u64, anew: bool, cx: &mut Context<Self>) {
        let Some(git) = self.git_of_tab(id) else {
            return;
        };
        let Some(history) = self.history_mut(id) else {
            return;
        };
        if !anew && (history.reading || history.done) {
            return;
        }
        if anew {
            history.number += 1;
        }
        history.reading = true;
        let number = history.number;
        let filter = history.filter.clone();
        // Reading again after a commit shows as much as was shown before.
        let (first, pages) = if anew {
            (0, history.pages.max(1))
        } else {
            (history.pages, 1)
        };
        let reading = cx.background_spawn(async move {
            let mut commits = Vec::new();
            let mut done = false;
            for page in first..first + pages {
                let next = log::read(&git, &filter, page)?;
                done = next.len() < PAGE;
                commits.extend(next);
                if done {
                    break;
                }
            }
            Ok::<_, crate::git::GitError>((commits, done))
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                let Some(history) = this.history_mut(id) else {
                    return;
                };
                if history.number != number {
                    return;
                }
                history.reading = false;
                match read {
                    Ok((commits, done)) => {
                        if anew {
                            history.forget();
                        }
                        history.wrong = None;
                        history.done = done;
                        history.pages += pages;
                        history.take(commits);
                        this.choose_wanted(id, cx);
                    }
                    Err(error) => {
                        history.done = true;
                        history.forget();
                        history.wrong = Some(
                            if error.said.contains("does not have any commits")
                                || error.said.contains("ambiguous argument 'HEAD'")
                            {
                                "No commits yet".into()
                            } else {
                                error.summary().to_string()
                            },
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Open the graph at a commit, from a line or a version of a file.
    pub(super) fn show_in_graph(
        &mut self,
        hash: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_history(window, cx);
        if let Some((id, history)) = self.active_history() {
            // With a filter it might not be among the commits.
            let filtered = history.filter != Filter::default();
            history.wanted = Some(hash);
            if filtered {
                history.filter = Filter::default();
                self.clear_words(window, cx);
                self.read_history(id, true, cx);
            } else {
                self.choose_wanted(id, cx);
            }
        }
    }

    fn clear_words(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, history)) = self.active_history() {
            history.filter.text.clear();
            let words = history.words.clone();
            words.update(cx, |words, cx| words.set_value("", window, cx));
        }
    }

    /// Choose the commit that was asked for, or read on until it comes.
    fn choose_wanted(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(history) = self.history_mut(id) else {
            return;
        };
        let Some(hash) = history.wanted.clone() else {
            return;
        };
        let place = history.commits.iter().position(|known| known.hash == hash);
        match place {
            Some(index) => {
                history.wanted = None;
                history.selected = None;
                let scroll = history.scroll.clone();
                scroll.scroll_to_item(index, ScrollStrategy::Center);
                self.choose_commit(id, &hash, false, cx);
            }
            None if history.done => history.wanted = None,
            None => self.read_history(id, false, cx),
        }
    }

    /// The branches moved: the open histories and the reflog are out of date.
    pub(super) fn refresh_changes(&mut self, root: &Path, moved: bool, cx: &mut Context<Self>) {
        let between: Vec<u64> = self
            .tabs()
            .filter(|tab| self.belongs(tab, root) && matches!(tab.content, Content::Between(_)))
            .map(|tab| tab.id)
            .collect();
        for id in between.into_iter().filter(|_| moved) {
            self.read_between(id, cx);
        }
        let ids: Vec<(u64, bool)> = self
            .tabs()
            .filter(|tab| self.belongs(tab, root))
            .filter_map(|tab| match &tab.content {
                Content::History(_) => Some((tab.id, true)),
                Content::Reflog(_) => Some((tab.id, false)),
                _ => None,
            })
            .collect();
        if moved {
            for (id, is_history) in ids {
                if is_history {
                    self.read_history(id, true, cx);
                } else {
                    self.read_reflog(id, cx);
                }
            }
        }
        self.in_window(cx, Self::refresh_diffs);
        self.refresh_merges(root, cx);
    }

    /// Choose a commit; with Ctrl a second one to compare it with.
    pub(super) fn choose_commit(
        &mut self,
        id: u64,
        hash: &str,
        compare: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(git) = self.git_of_tab(id) else {
            return;
        };
        let Some(history) = self.history_mut(id) else {
            return;
        };
        if compare && history.selected.is_some() && history.selected.as_deref() != Some(hash) {
            history.other = Some(hash.to_string());
        } else if history.selected.as_deref() == Some(hash) && history.other.is_none() {
            history.selected = None;
            history.details = None;
            cx.notify();
            return;
        } else {
            history.selected = Some(hash.to_string());
            history.other = None;
        }
        let Some(commit) = history
            .selected
            .as_deref()
            .and_then(|hash| history.commit(hash))
            .cloned()
        else {
            return;
        };
        let (from, to) = match history.other.clone() {
            Some(other) => {
                // The older one is the old side.
                let newer = history.commits.iter().position(|known| known.hash == other)
                    < history
                        .commits
                        .iter()
                        .position(|known| known.hash == commit.hash);
                if newer {
                    (commit.hash.clone(), other)
                } else {
                    (other, commit.hash.clone())
                }
            }
            None => (log::base_of(&commit).to_string(), commit.hash.clone()),
        };
        let reading = cx.background_spawn(async move {
            let message = log::message(&git, &commit.hash).unwrap_or_default();
            let files = log::touched(&git, &from, &to).unwrap_or_default();
            Details {
                message,
                files,
                from,
                to,
            }
        });
        cx.spawn(async move |this, cx| {
            let details = reading.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(history) = this.history_mut(id) {
                    history.details = Some(details);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Where the details of a commit stand and how large they are.
    fn commit_panel(&self, cx: &App) -> CommitPanel {
        self.held_panel.unwrap_or(config::settings(cx).commit_panel)
    }

    /// Put the details beside the commits or below them. The chosen commit
    /// stays in sight.
    fn turn_details(&mut self, id: u64, cx: &mut Context<Self>) {
        config::update(cx, |settings| {
            settings.commit_panel.aside = !settings.commit_panel.aside;
        });
        let Some(Content::History(history)) = self.tab(id).map(|tab| &tab.content) else {
            return;
        };
        let chosen = history.selected.as_ref();
        let place = chosen.and_then(|hash| {
            let mut commits = history.commits.iter();
            commits.position(|known| known.hash == *hash)
        });
        if let Some(place) = place {
            let row = place + usize::from(self.waiting_above(history).is_some());
            history.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    pub(super) fn drag_details(
        &mut self,
        id: u64,
        at: gpui_kit::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let mut panel = self.commit_panel(cx);
        let scale = config::settings(cx).scale;
        let Some(history) = self.history_mut(id) else {
            return;
        };
        let area = history.area;
        let size = |length: Pixels| f32::from(length) / scale;
        if panel.aside {
            let most = (size(area.size.width) - LEAST_COLUMNS).max(CommitPanel::LEAST_WIDTH);
            panel.width = size(area.right() - at.x).clamp(CommitPanel::LEAST_WIDTH, most);
        } else {
            let most = (size(area.size.height) - LEAST_ROWS).max(CommitPanel::LEAST_HEIGHT);
            panel.height = size(area.bottom() - at.y).clamp(CommitPanel::LEAST_HEIGHT, most);
        }
        self.held_panel = Some(panel);
    }

    /// The edge between the message of a commit and its files.
    pub(super) fn drag_about(
        &mut self,
        id: u64,
        at: gpui_kit::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let mut panel = self.commit_panel(cx);
        let Some(history) = self.history_mut(id) else {
            return;
        };
        let area = history.area;
        panel.set_about(if panel.aside {
            (at.y - area.top()) / area.size.height
        } else {
            (at.x - area.left()) / area.size.width
        });
        self.held_panel = Some(panel);
    }

    /// How many files wait to be committed, when their row stands above the
    /// newest commit.
    pub(super) fn waiting_above(&self, history: &HistoryTab) -> Option<usize> {
        let filter = &history.filter;
        let whole = !filter.has_gaps() && filter.rev.is_none() && filter.time.is_none();
        let status = self.repository_at(&history.root)?.status.as_ref()?;
        Some(status.count()).filter(|count| whole && *count > 0)
    }

    // Drawing

    pub(super) fn history_view(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(Content::History(history)) = self.tab(id).map(|tab| &tab.content) else {
            return div();
        };
        let p = palette(cx);
        // What is done here is done to the repository of the graph, also when
        // another one was chosen in the sidebar meanwhile.
        let root = history.root.clone();
        let view = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .capture_any_mouse_down(cx.listener(move |this, _, _, cx| this.aim_at(&root, cx)));
        let bar = self.history_bar(id, history, window, cx);
        if let Some(wrong) = &history.wrong {
            return view.child(bar).child(empty(wrong.clone(), cx));
        }
        if history.done && history.commits.is_empty() {
            return view
                .child(bar)
                .child(empty("No commits fit the filter".into(), cx).child(
                    button("Show everything", cx).on_click(cx.listener(|this, _, window, cx| {
                        this.clear_words(window, cx);
                        this.narrow_history(Narrow::Nothing, cx);
                    })),
                ));
        }
        let waiting = self.waiting_above(history);
        let above = usize::from(waiting.is_some());
        let count = history.commits.len() + above;
        let widest = history.rows.iter().map(Row::width).max().unwrap_or(1);
        let lanes = widest.clamp(1, MOST_LANES) as f32 * LANE + 14.;
        let list = uniform_list(
            ("history", id),
            count,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                let end = range.end;
                let rows: Vec<AnyElement> = range
                    .filter_map(|index| {
                        if let Some(waiting) = waiting.filter(|_| index == 0) {
                            return Some(this.waiting_row(waiting, lanes, cx).into_any_element());
                        }
                        let Some(Content::History(history)) = this.tab(id).map(|tab| &tab.content)
                        else {
                            return None;
                        };
                        let commit = history.commits.get(index - above)?;
                        let row = history.rows.get(index - above);
                        Some(
                            this.commit_row(id, history, commit, row, lanes, cx)
                                .into_any_element(),
                        )
                    })
                    .collect();
                if end + AHEAD > count {
                    Self::read_on(id, cx);
                }
                rows
            }),
        )
        .track_scroll(&history.scroll)
        .size_full();
        let panel = self.commit_panel(cx);
        let details = history
            .selected
            .as_ref()
            .map(|_| self.details_view(id, history, panel, cx));
        let this = cx.weak_entity();
        let measure = canvas(
            move |bounds, _, cx| {
                let _ = this.update(cx, |this, _| {
                    if let Some(history) = this.history_mut(id) {
                        history.area = bounds;
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let commits = div()
            .id("history-area")
            .debug_selector(|| "history.commits".into())
            .track_focus(&history.focus)
            .key_context("Graph")
            .flex_grow(1.)
            .flex_basis(u(if panel.aside {
                LEAST_COLUMNS
            } else {
                LEAST_ROWS
            }))
            .relative()
            .map(|commits| {
                if panel.aside {
                    commits.h_full().min_w_0()
                } else {
                    commits.w_full().min_h_0()
                }
            })
            .child(list)
            .vertical_scrollbar(&history.scroll);
        let edge = self.grip("details-grip", !panel.aside, Drag::Details(id), cx);
        let body = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .when(!panel.aside, Styled::flex_col)
            .child(measure)
            .child(commits)
            .when_some(details, |body, details| {
                body.child(edge_line(!panel.aside, p).child(edge))
                    .child(details)
            });
        view.child(bar).child(body)
    }

    fn history_bar(
        &self,
        id: u64,
        history: &HistoryTab,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let rev = history.filter.rev.clone();
        let shown = rev.unwrap_or_else(|| "All branches".into());
        let count = grouped(history.commits.len());
        let more = if history.done { "" } else { "+" };
        let commits = if history.commits.len() == 1 {
            "commit"
        } else {
            "commits"
        };
        let repository = self
            .repository_at(&history.root)
            .filter(|_| self.repositories().len() > 1);
        let repository = repository.map(|repository| {
            chooser(
                "history.repository",
                repository.name.clone(),
                "Choose a repository",
                cx,
            )
            .flex_none()
            .on_click(cx.listener(|this, _, window, cx| this.run(Cmd::Repositories, window, cx)))
        });
        let filters = self.filters_bar(history, cx);
        // Two buttons in one place: the hint of one never shows on the other.
        let (turn, icon, tip) = if self.commit_panel(cx).aside {
            ("history.below", "panel-below", "Show the commit below")
        } else {
            (
                "history.aside",
                "panel-right",
                "Show the commit on the right",
            )
        };
        div()
            .min_h(u(38.))
            .px(u(12.))
            .py(u(6.))
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(u(10.))
            .border_b_1()
            .border_color(hsla(p.line))
            .children(repository)
            .child(
                chooser("history.refs", shown, "Choose a branch", cx)
                    .flex_none()
                    .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                        this.choose_refs(event.position(), window, cx);
                    })),
            )
            .children(filters)
            .child(
                div()
                    .flex_1()
                    .text_color(hsla(p.muted))
                    .font_features(tabular_numbers())
                    .child(format!("{count}{more} {commits}")),
            )
            .child(
                div()
                    .w(u(240.))
                    .child(field(&history.words, false, window, cx)),
            )
            .child(
                icon_button(turn, icon, tip, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.turn_details(id, cx))),
            )
    }

    /// The branches in a menu, or in a list when there are too many for one.
    fn choose_refs(
        &mut self,
        at: gpui_kit::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .refs()
            .is_some_and(|refs| refs.branches.len() > MOST_BRANCHES)
        {
            self.offer(Offer::HistoryBranches, window, cx);
            return;
        }
        let act = |rev: Option<String>| Box::new(Do(Act::Narrow(Narrow::Branch(rev))));
        let mut menu = NativeMenu::new()
            .menu("All branches", act(None))
            .menu("Current branch", act(Some("HEAD".into())))
            .separator();
        for branch in self.refs().into_iter().flat_map(|refs| &refs.branches) {
            menu = menu.menu(branch.name.clone(), act(Some(branch.name.clone())));
        }
        menu.show(at, window, cx);
    }

    /// The row of everything that is not committed.
    fn waiting_row(&self, waiting: usize, lanes: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let files = if waiting == 1 { "file" } else { "files" };
        div()
            .id("history.waiting")
            .debug_selector(|| "history.waiting".into())
            .h(u(ROW))
            .w_full()
            .flex()
            .items_center()
            .hover(move |style| style.bg(p.hover()))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.show_changes(cx)))
            .child(
                div().w(u(lanes)).pl(u(12. - DOT)).flex_none().child(
                    div()
                        .size(u(DOT * 2.))
                        .rounded_full()
                        .border_1()
                        .border_color(hsla(p.accent)),
                ),
            )
            .child(
                div()
                    .text_color(hsla(p.muted))
                    .child(format!("Uncommitted changes in {waiting} {files}")),
            )
    }

    fn commit_row(
        &self,
        id: u64,
        history: &HistoryTab,
        commit: &Commit,
        row: Option<&Row>,
        lanes: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let hash = commit.hash.clone();
        let chosen = [&history.selected, &history.other]
            .into_iter()
            .flatten()
            .any(|known| *known == hash);
        let muted = |width: f32| div().w(u(width)).flex_none().text_color(hsla(p.muted));
        let selector = format!("commit.{}", commit.subject);
        let message = format!("message.{}", commit.subject);
        let hash_name = format!("hash.{}", commit.subject);
        div()
            .id(SharedString::from(hash.clone()))
            .debug_selector(move || selector)
            .h(u(ROW))
            .w_full()
            .pr(u(14.))
            .flex()
            .items_center()
            .when(chosen, |view| view.bg(p.chosen()))
            .when(!chosen, |view| view.hover(move |style| style.bg(p.hover())))
            .cursor_pointer()
            .on_click(cx.listener({
                let hash = hash.clone();
                move |this, event: &ClickEvent, window, cx| {
                    let second = event.modifiers().secondary(cx);
                    if let Some(history) = this.history_mut(id) {
                        window.focus(&history.focus.clone(), cx);
                    }
                    this.choose_commit(id, &hash, second, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener({
                    let commit = commit.clone();
                    move |this, event: &MouseDownEvent, window, cx| {
                        this.commit_menu(&commit, event.position, window, cx);
                    }
                }),
            )
            .child(match row {
                Some(row) => lanes_view(row.clone(), p).w(u(lanes)).h_full(),
                None => div().w(u(12.)).flex_none(),
            })
            .child(
                div()
                    .debug_selector(move || message)
                    .flex_grow(1.)
                    .flex_shrink(1.)
                    .flex_basis(u(SHORT_MESSAGE))
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(u(6.))
                    .children(
                        commit
                            .refs
                            .iter()
                            .take(5)
                            .map(|name| self.ref_view(name, commit, cx)),
                    )
                    .child(div().min_w_0().truncate().child(commit.subject.clone())),
            )
            .child(
                muted(140.)
                    .flex_shrink(1000.)
                    .min_w_0()
                    .pl(u(12.))
                    .truncate()
                    .child(commit.author.clone()),
            )
            .child(
                muted(96.)
                    .text_right()
                    .font_features(tabular_numbers())
                    .child(commit.date()),
            )
            .child(
                muted(72.)
                    .debug_selector(move || hash_name)
                    .text_right()
                    .font_family(mono(cx))
                    .text_size(u(11.))
                    .child(commit.short().to_string()),
            )
    }

    fn ref_view(&self, name: &Ref, commit: &Commit, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let colour = if name.current || name.kind == RefKind::Head {
            hsla(p.accent)
        } else {
            hsla(p.muted)
        };
        let (name, hash) = (name.clone(), commit.hash.clone());
        div()
            .id(SharedString::from(format!("{:?}.{}", name.kind, name.name)))
            .px(u(5.))
            .flex_none()
            .max_w(u(180.))
            .truncate()
            .rounded(px(3.))
            .border_1()
            .border_color(colour.opacity(0.6))
            .text_color(colour)
            .text_size(u(10.))
            .when(name.kind == RefKind::Tag, |view| {
                view.bg(p.hover()).text_color(hsla(p.text))
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener({
                    let name = name.clone();
                    move |this, event: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.ref_menu(&name, &hash, event.position, window, cx);
                    }
                }),
            )
            .child(name.name)
    }

    fn commit_menu(
        &self,
        commit: &Commit,
        at: gpui_kit::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hash = commit.hash.clone();
        let act = |act: Act| Box::new(Do(act));
        let is_head = self
            .status()
            .and_then(|status| status.commit.as_ref())
            .is_some_and(|head| *head == hash);
        let branch = self
            .status()
            .map(|status| status.head())
            .unwrap_or_default();
        let reset = NativeMenu::new()
            .menu(
                "Soft: keep the files and the index",
                act(Act::Reset(hash.clone(), Reset::Soft)),
            )
            .menu(
                "Mixed: keep the files",
                act(Act::Reset(hash.clone(), Reset::Mixed)),
            )
            .menu(
                "Hard: lose the changes...",
                act(Act::Reset(hash.clone(), Reset::Hard)),
            );
        NativeMenu::new()
            .menu("New branch here...", act(Act::BranchFrom(hash.clone())))
            .menu("New tag here...", act(Act::TagAt(hash.clone())))
            .menu_with_disabled("Check out", is_head, act(Act::CheckOut(hash.clone())))
            .separator()
            .menu_with_disabled("Cherry-pick", is_head, act(Act::CherryPick(hash.clone())))
            .menu("Revert", act(Act::Revert(hash.clone())))
            .menu_with_disabled(
                format!("Merge into {branch}"),
                is_head,
                act(Act::MergeBranch(hash.clone())),
            )
            .menu_with_disabled(
                format!("Rebase {branch} onto this..."),
                is_head,
                act(Act::RebaseOnto(hash.clone())),
            )
            .menu(
                "Interactive rebase from here...",
                act(Act::RebaseFrom(hash.clone())),
            )
            .submenu(format!("Reset {branch} to this"), reset)
            .separator()
            .menu("Copy hash", act(Act::Copy(hash)))
            .menu("Copy message", act(Act::Copy(commit.subject.clone())))
            .show(at, window, cx);
    }

    fn ref_menu(
        &self,
        name: &Ref,
        hash: &str,
        at: gpui_kit::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let act = |act: Act| Box::new(Do(act));
        let own = name.name.clone();
        let branch = self
            .status()
            .map(|status| status.head())
            .unwrap_or_default();
        let menu = NativeMenu::new();
        let menu = match name.kind {
            RefKind::Branch => menu
                .menu_with_disabled("Switch to it", name.current, act(Act::Switch(own.clone())))
                .menu_with_disabled(
                    format!("Merge into {branch}"),
                    name.current,
                    act(Act::MergeBranch(own.clone())),
                )
                .menu_with_disabled(
                    format!("Rebase {branch} onto it..."),
                    name.current,
                    act(Act::RebaseOnto(own.clone())),
                )
                .menu_with_disabled(
                    format!("Interactive rebase of {branch} onto it..."),
                    name.current,
                    act(Act::RebaseAsking(own.clone())),
                )
                .menu("Push", act(Act::PushBranch(own.clone())))
                .separator()
                .menu("Rename...", act(Act::RenameBranch(own.clone())))
                .menu_with_disabled(
                    "Delete...",
                    name.current,
                    act(Act::DeleteBranch(own.clone())),
                ),
            RefKind::Remote => menu
                .menu("Switch to it", act(Act::Switch(own.clone())))
                .menu(
                    format!("Merge into {branch}"),
                    act(Act::MergeBranch(own.clone())),
                ),
            RefKind::Tag => menu
                .menu("Push", act(Act::PushTag(own.clone())))
                .menu("Delete...", act(Act::DeleteTag(own.clone()))),
            RefKind::Stash => menu
                .menu("Pop", act(Act::StashPop(0)))
                .menu("Apply and keep", act(Act::StashApply(0)))
                .menu("Drop...", act(Act::StashDrop(0))),
            RefKind::Head => {
                menu.menu("New branch here...", act(Act::BranchFrom(hash.to_string())))
            }
        };
        menu.separator()
            .menu("Copy name", act(Act::Copy(own)))
            .show(at, window, cx);
    }

    fn details_view(
        &self,
        id: u64,
        history: &HistoryTab,
        place: CommitPanel,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let panel = div()
            .id("details")
            .debug_selector(|| "details".into())
            // A small window takes from the details down to their least size,
            // and only then from the commits.
            .flex_shrink(1000.)
            .flex()
            .bg(hsla(p.panel))
            .map(|panel| {
                if place.aside {
                    panel
                        .flex_col()
                        .h_full()
                        .w(u(place.width))
                        .min_w(u(CommitPanel::LEAST_WIDTH))
                } else {
                    panel
                        .w_full()
                        .h(u(place.height))
                        .min_h(u(CommitPanel::LEAST_HEIGHT))
                }
            });
        let (Some(details), Some(commit)) = (
            &history.details,
            history
                .selected
                .as_deref()
                .and_then(|hash| history.commit(hash)),
        ) else {
            return panel;
        };
        let line = |name: &'static str, value: String| {
            div()
                .flex()
                .gap(u(10.))
                .child(
                    div()
                        .w(u(56.))
                        .flex_none()
                        .text_color(hsla(p.muted))
                        .child(name),
                )
                .child(div().min_w_0().child(value))
        };
        let about = match &history.other {
            Some(_) => div()
                .flex()
                .flex_col()
                .gap(u(6.))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Two commits compared"),
                )
                .child(line("From", describe(history, &details.from)))
                .child(line("To", describe(history, &details.to))),
            None => {
                let (subject, body) = details
                    .message
                    .split_once('\n')
                    .unwrap_or((&details.message, ""));
                let hash = commit.hash.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap(u(6.))
                    .child(
                        div()
                            .text_size(u(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(subject.to_string()),
                    )
                    .when(!body.trim().is_empty(), |view| {
                        view.child(div().child(body.trim().to_string()))
                    })
                    .child(line(
                        "Author",
                        format!("{}, {}", commit.author, commit.email),
                    ))
                    .child(line("Date", log::full_date(commit.time)))
                    .child(line("Commit", short(&commit.hash).to_string()).child(
                        text_button("Copy", cx).on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(hash.clone()));
                        }),
                    ))
                    .when(commit.parents.len() > 1, |view| {
                        let parents: Vec<&str> =
                            commit.parents.iter().map(|hash| short(hash)).collect();
                        view.child(line("Merges", parents.join(" and ")))
                    })
            }
        };
        let (from, to) = (details.from.clone(), details.to.clone());
        let choose =
            move |this: &mut Self, file: &Touched, preview: bool, cx: &mut Context<Self>| {
                let source = Source::Commits {
                    from: from.clone(),
                    to: to.clone(),
                };
                let (name, old) = (file.name.clone(), file.old_name.clone());
                this.in_window(cx, move |this, window, cx| {
                    this.show_diff(&name, old, source, preview, window, cx);
                });
            };
        let files = self.committed_files(
            &details.files,
            None,
            "",
            choose,
            move |this| this.history_fresh(id),
            cx,
        );
        let part = relative(place.about());
        let about = div()
            .debug_selector(|| "details.about".into())
            .flex_none()
            .map(|view| {
                if place.aside {
                    view.w_full().h(part)
                } else {
                    view.h_full().w(part)
                }
            })
            .child(
                div()
                    .id("details-about")
                    .size_full()
                    .px(u(14.))
                    .py(u(12.))
                    .child(about)
                    .overflow_y_scrollbar(),
            );
        let files = div()
            .debug_selector(|| "details.files".into())
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                div()
                    .id("details-files")
                    .size_full()
                    .px(u(6.))
                    .py(u(8.))
                    .children(files)
                    .overflow_y_scrollbar(),
            );
        let edge = self.grip("about-grip", place.aside, Drag::About(id), cx);
        panel
            .child(about)
            .child(edge_line(place.aside, p).child(edge))
            .child(files)
    }

    // The reflog

    pub(super) fn show_reflog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.repository().is_none() {
            return;
        }
        let known = self
            .tabs()
            .find(|tab| matches!(tab.content, Content::Reflog(_)))
            .map(|tab| tab.id);
        if let Some(id) = known {
            self.show_tab(id, window, cx);
            return;
        }
        let tab = ReflogTab {
            root: self.root(),
            points: Vec::new(),
            scroll: UniformListScrollHandle::new(),
        };
        let id = self.add(Content::Reflog(Box::new(tab)), false, window, cx);
        self.read_reflog(id, cx);
    }

    fn read_reflog(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(git) = self.git_of_tab(id) else {
            return;
        };
        let reading = cx.background_spawn(async move { refs::reflog(&git, 500) });
        cx.spawn(async move |this, cx| {
            let points = reading.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if let Some(Content::Reflog(reflog)) = this.tab_mut(id).map(|tab| &mut tab.content)
                {
                    reflog.points = points;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn reflog_view(&self, id: u64, cx: &mut Context<Self>) -> Div {
        let Some(Content::Reflog(reflog)) = self.tab(id).map(|tab| &tab.content) else {
            return div();
        };
        let p = palette(cx);
        let list = uniform_list(
            "reflog",
            reflog.points.len(),
            cx.processor(move |this, range: Range<usize>, _, cx| {
                let Some(Content::Reflog(reflog)) = this.tab(id).map(|tab| &tab.content) else {
                    return Vec::new();
                };
                reflog.points[range]
                    .iter()
                    .map(|point| this.point_row(point, cx))
                    .collect()
            }),
        )
        .track_scroll(&reflog.scroll)
        .size_full();
        let root = reflog.root.clone();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .capture_any_mouse_down(cx.listener(move |this, _, _, cx| this.aim_at(&root, cx)))
            .child(
                div()
                    .px(u(14.))
                    .py(u(10.))
                    .flex_none()
                    .border_b_1()
                    .border_color(hsla(p.line))
                    .text_color(hsla(p.muted))
                    .child("Where HEAD was, the newest first. A lost commit is found here."),
            )
            .child(
                div()
                    .id("reflog-area")
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(list)
                    .vertical_scrollbar(&reflog.scroll),
            )
    }

    fn point_row(&self, point: &Moment, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let hovered = SharedString::from(point.name.clone());
        let hash = point.hash.clone();
        let (reset, branch) = (hash.clone(), hash.clone());
        let selector = point.name.clone();
        div()
            .id(hovered.clone())
            .debug_selector(move || selector)
            .group(hovered.clone())
            .h(u(ROW))
            .w_full()
            .px(u(14.))
            .flex()
            .items_center()
            .gap(u(12.))
            .hover(move |style| style.bg(p.hover()))
            .child(
                div()
                    .w(u(64.))
                    .flex_none()
                    .font_family(mono(cx))
                    .text_size(u(11.))
                    .text_color(hsla(p.muted))
                    .child(short(&point.hash).to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(point.text.clone()),
            )
            .child(
                div()
                    .flex()
                    .opacity(0.)
                    .group_hover(hovered, |style| style.opacity(1.))
                    .child(text_button("New branch here", cx).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.act(Act::BranchFrom(branch.clone()), window, cx);
                        },
                    )))
                    .child(text_button("Reset to here", cx).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.act(Act::Reset(reset.clone(), Reset::Hard), window, cx);
                        },
                    ))),
            )
            .child(
                div()
                    .w(u(220.))
                    .flex_none()
                    .text_right()
                    .text_color(hsla(p.muted))
                    .child(log::full_date(point.time)),
            )
    }

    /// Read the next page once the rows on the screen are drawn: a list can't
    /// grow while it is being laid out.
    fn read_on(id: u64, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = view.update(cx, |this, cx| this.read_history(id, false, cx));
        });
    }
}

fn describe(history: &HistoryTab, hash: &str) -> String {
    match history.commit(hash) {
        Some(commit) => format!("{} {}", commit.short(), commit.subject),
        None => short(hash).to_string(),
    }
}

/// The thin line between two parts, across or down.
fn edge_line(across: bool, p: super::theme::Palette) -> Div {
    let line = div().flex_none().bg(hsla(p.line));
    if across {
        line.w_full().h(px(1.))
    } else {
        line.h_full().w(px(1.))
    }
}

pub(super) fn empty(text: String, cx: &App) -> Div {
    let p = palette(cx);
    div()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .text_color(hsla(p.muted))
        .child(text)
}

/// The graph's part of a row: lines past it, into it and out of it.
fn lanes_view(row: Row, p: super::theme::Palette) -> Div {
    div().flex_none().child(
        canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                let scale = f32::from(window.rem_size()) / 16.;
                let x = |column: usize| {
                    bounds.left() + px((12. + column.min(MOST_LANES) as f32 * LANE) * scale)
                };
                let (top, bottom) = (bounds.top(), bounds.bottom());
                let middle = bounds.center().y;
                let dot = point(x(row.dot), middle);
                let mut stroke =
                    |line: &Line, from: gpui_kit::Point<Pixels>, to: gpui_kit::Point<Pixels>| {
                        let mut path = PathBuilder::stroke(px(1.5 * scale));
                        path.move_to(from);
                        if from.x == to.x {
                            path.line_to(to);
                        } else {
                            let half = (to.y - from.y) * 0.5;
                            path.cubic_bezier_to(
                                to,
                                point(from.x, from.y + half),
                                point(to.x, to.y - half),
                            );
                        }
                        if let Ok(path) = path.build() {
                            window.paint_path(path, p.lane(line.colour));
                        }
                    };
                for line in &row.through {
                    let at = x(line.column);
                    stroke(line, point(at, top), point(at, bottom));
                }
                for line in &row.into {
                    stroke(line, point(x(line.column), top), dot);
                }
                for line in &row.out {
                    stroke(line, dot, point(x(line.column), bottom));
                }
                let radius = px(DOT * scale);
                let circle = Bounds::new(
                    point(dot.x - radius, dot.y - radius),
                    size(radius * 2., radius * 2.),
                );
                window.paint_quad(fill(circle, p.lane(row.colour)).corner_radii(radius));
            },
        )
        .size_full(),
    )
}

/// "+3 -1" in the colours of the diff.
pub(super) fn counts((added, removed): (usize, usize), cx: &App) -> Div {
    let p = palette(cx);
    div()
        .flex()
        .flex_none()
        .gap(u(6.))
        .text_size(u(11.))
        .font_features(tabular_numbers())
        .child(div().text_color(hsla(p.add)).child(format!("+{added}")))
        .child(
            div()
                .text_color(hsla(p.remove))
                .child(format!("-{removed}")),
        )
}

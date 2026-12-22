//! Search in the project, in the sidebar (spec 6.2): the query, where to look,
//! the results by file, and replacing in all of them.

use super::command::{Cmd, Run};
use super::controls::{
    button, change_letter, chip, drawing, field, file_icon, icon_button, lit, main_button,
    match_style, text_button,
};
use super::dialogs::Dialog;
use super::tabs::{Content, Target};
use super::theme::{hsla, mono, palette, tabular_numbers, u};
use super::{Section, Workbench, config};
use crate::files::disk::Kept;
use crate::files::grouped;
use crate::files::search::{
    AROUND, FileHits, Hit, Near, Open, Place, Plan, Request, Search, within,
};
use crate::remembered;
use crate::text::matcher::Query;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// The search starts when the typing pauses.
const PAUSE: Duration = Duration::from_millis(220);
/// How often the results found meanwhile are shown.
const SHOW: Duration = Duration::from_millis(60);

pub(crate) struct SearchView {
    pub query: Entity<InputState>,
    pub with: Entity<InputState>,
    include: Entity<InputState>,
    exclude: Entity<InputState>,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
    pub replacing: bool,
    pub found: Vec<FileHits>,
    folded: HashSet<PathBuf>,
    running: Option<Arc<Search>>,
    /// Counts searches, so the results of an old one are dropped.
    number: u64,
    pub wrong: Option<String>,
    /// The cap was reached.
    pub full: bool,
    /// A search has ended since the query was typed.
    pub searched: bool,
    /// The last searches in this folder, the newest first.
    pub recent: Vec<String>,
    /// The files changed by the last replace, as they were before.
    pub(super) replaced: Vec<(PathBuf, Kept)>,
    scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

/// A search that is asked for from somewhere else, in the whole project.
pub(super) struct Asked {
    text: String,
    case: bool,
    word: bool,
}

impl Asked {
    pub fn whole_word(word: &str) -> Asked {
        Asked {
            text: word.to_string(),
            case: true,
            word: true,
        }
    }
}

/// A row of the results.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    File(usize),
    /// A line of a file.
    Line(usize, Place, Stands),
}

/// How a line stands among its neighbours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Stands {
    /// The line before it in the results is not the one before it in the file.
    apart: bool,
    /// The indent all lines around it go without.
    indent: usize,
}

/// The rows of one file with what is around the matches.
fn rows_around(index: usize, file: &FileHits) -> Vec<Row> {
    let lines = file.lines(&(0..usize::MAX));
    let mut rows = Vec::new();
    for (number, group) in lines.chunk_by(|a, b| a.0 + 1 == b.0).enumerate() {
        let indent = shared_indent(file, group);
        rows.extend(group.iter().enumerate().map(|(place, line)| {
            let stands = Stands {
                apart: number > 0 && place == 0,
                indent,
            };
            Row::Line(index, line.1, stands)
        }));
    }
    rows
}

/// The indent every line has. An empty one has none and doesn't count.
fn shared_indent(file: &FileHits, lines: &[(usize, Place)]) -> usize {
    let indents = lines.iter().filter_map(|(_, place)| match place {
        Place::Hit(hit) => Some(file.hits[*hit].indent),
        Place::Near(near) => {
            let near = &file.near[*near];
            (!near.text.is_empty()).then_some(near.indent)
        }
    });
    indents.min().unwrap_or(0)
}

/// A line of the card a match shows.
struct Shown {
    line: usize,
    text: String,
    at: Vec<Range<usize>>,
}

/// A match with the lines around it, as the card shows them.
fn card_of(file: &FileHits, hit: &Hit) -> Vec<Shown> {
    let within = hit.line.saturating_sub(AROUND)..hit.line + AROUND + 1;
    let lines = file.lines(&within);
    let indent = shared_indent(file, &lines);
    let shown = lines.into_iter().map(|(line, place)| {
        let (text, at) = match place {
            Place::Hit(index) => matched(&file.hits[index], indent),
            Place::Near(index) => (beside(&file.near[index], indent), Vec::new()),
        };
        Shown { line, text, at }
    });
    shown.collect()
}

/// The spaces before a line of which `shared` is left out. A very deep one
/// would push the text out of the sidebar.
fn kept(indent: usize, shared: usize) -> usize {
    indent.saturating_sub(shared).min(40)
}

fn matched(hit: &Hit, shared: usize) -> (String, Vec<Range<usize>>) {
    let kept = kept(hit.indent, shared);
    let at = hit.at.iter().map(|at| at.start + kept..at.end + kept);
    (format!("{}{}", " ".repeat(kept), hit.text), at.collect())
}

fn beside(near: &Near, shared: usize) -> String {
    format!("{}{}", " ".repeat(kept(near.indent, shared)), near.text)
}

impl SearchView {
    pub fn new(window: &mut Window, cx: &mut Context<Workbench>) -> SearchView {
        let input = |hint: &'static str, window: &mut Window, cx: &mut Context<Workbench>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(hint))
        };
        let query = input("Search", window, cx);
        let with = input("Replace with", window, cx);
        let include = input("Only in: src, *.rs", window, cx);
        let exclude = input("Not in: vendor, *.min.js", window, cx);
        let subscriptions = [&query, &include, &exclude]
            .into_iter()
            .map(|field| {
                cx.subscribe_in(field, window, |this, _, event, _, cx| match event {
                    InputEvent::Change => this.search_soon(PAUSE, cx),
                    InputEvent::PressEnter { .. } => {
                        this.remember_search(cx);
                        this.search_soon(Duration::ZERO, cx);
                    }
                    _ => {}
                })
            })
            .collect();
        let settings = config::settings(cx);
        SearchView {
            case: settings.search_case,
            regex: settings.search_regex,
            query,
            with,
            include,
            exclude,
            word: false,
            replacing: false,
            found: Vec::new(),
            folded: HashSet::new(),
            running: None,
            number: 0,
            wrong: None,
            full: false,
            searched: false,
            recent: Vec::new(),
            replaced: Vec::new(),
            scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.query.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    /// Another folder is open: what was found is not in it.
    pub fn clear(&mut self) {
        self.stop();
        self.found.clear();
        self.replaced.clear();
        self.searched = false;
    }

    fn stop(&mut self) {
        self.number += 1;
        if let Some(running) = self.running.take() {
            running.stop();
        }
    }

    fn count(&self) -> usize {
        self.found.iter().map(|file| file.count).sum()
    }

    fn rows(&self, around: bool) -> Vec<Row> {
        let mut rows = Vec::new();
        for (index, file) in self.found.iter().enumerate() {
            rows.push(Row::File(index));
            if self.folded.contains(&file.path) {
                continue;
            }
            if around {
                rows.extend(rows_around(index, file));
            } else {
                rows.extend(file.hits.iter().enumerate().map(|(place, hit)| {
                    let stands = Stands {
                        apart: false,
                        indent: hit.indent,
                    };
                    Row::Line(index, Place::Hit(place), stands)
                }));
            }
        }
        rows
    }

    pub(super) fn asked(&self, cx: &App) -> Query {
        Query {
            text: self.query.read(cx).value().to_string(),
            case: self.case,
            word: self.word,
            regex: self.regex,
        }
    }
}

impl Workbench {
    pub(super) fn find_in_project(
        &mut self,
        replacing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.section = Section::Search;
        self.sidebar = true;
        self.search.replacing |= replacing;
        let chosen = match self.text() {
            Some(tab) => {
                let range = tab.editor.read(cx).selected_range();
                Some(tab.text(cx)[range].to_string())
            }
            None => self.chosen_far(cx).map(|(_, text)| text),
        };
        if let Some(chosen) = chosen.filter(|text| !text.is_empty() && !text.contains('\n')) {
            self.search_for(chosen, window, cx);
        }
        self.search.focus(window, cx);
        cx.notify();
    }

    /// Search for something, whatever the section was set to before. The keys
    /// stay in the text: the results are looked at with the mouse or by going
    /// to the section.
    pub(super) fn search_as(&mut self, asked: Asked, window: &mut Window, cx: &mut Context<Self>) {
        self.section = Section::Search;
        self.sidebar = true;
        self.search.case = asked.case;
        self.search.word = asked.word;
        self.search.regex = false;
        for place in [&self.search.include, &self.search.exclude] {
            place.update(cx, |input, cx| input.set_value("", window, cx));
        }
        let text = asked.text;
        self.search
            .query
            .update(cx, |input, cx| input.set_value(text, window, cx));
        self.remember_search(cx);
        self.search_soon(Duration::ZERO, cx);
        self.settle(window, cx);
        cx.notify();
    }

    /// The search with folders and files filled in, to look only there.
    pub(super) fn search_in(
        &mut self,
        places: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = &self.project else {
            return;
        };
        let place = places
            .iter()
            .map(|place| within(&project.folder, place))
            .collect::<Vec<_>>()
            .join(", ");
        self.search
            .include
            .update(cx, |input, cx| input.set_value(place, window, cx));
        self.section = Section::Search;
        self.sidebar = true;
        self.search.focus(window, cx);
        self.search_soon(Duration::ZERO, cx);
        self.settle(window, cx);
    }

    pub(super) fn search_soon(&mut self, pause: Duration, cx: &mut Context<Self>) {
        self.search.stop();
        self.search.searched = false;
        let number = self.search.number;
        cx.spawn(async move |this, cx| {
            if !pause.is_zero() {
                cx.background_executor().timer(pause).await;
            }
            let _ = this.update(cx, |this, cx| {
                if this.search.number == number {
                    this.start_search(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn start_search(&mut self, cx: &mut Context<Self>) {
        self.search.found.clear();
        self.search.folded.clear();
        self.search.full = false;
        self.search.wrong = None;
        let query = self.search.asked(cx);
        let Some(project) = &self.project else {
            return;
        };
        if query.text.is_empty() {
            cx.notify();
            return;
        }
        let settings = config::settings(cx);
        let request = Request {
            query,
            include: self.search.include.read(cx).value().to_string(),
            // Two lists with a comma between them are one list.
            exclude: format!(
                "{}, {}",
                self.search.exclude.read(cx).value(),
                settings.search_leave_out
            ),
            cap: settings.search_cap,
        };
        let plan = match Plan::new(request) {
            Ok(plan) => plan,
            Err(why) => {
                self.search.wrong = Some(why);
                cx.notify();
                return;
            }
        };
        let unsaved: HashMap<PathBuf, Open> = self
            .tabs()
            .filter(|tab| tab.is_dirty() && settings.search_unsaved)
            .filter_map(|tab| {
                let open = match &tab.content {
                    Content::Text(text) => Open::Whole(text.text(cx)),
                    Content::Huge(huge) => Open::Parts(huge.editor.read(cx).text().clone()),
                    _ => return None,
                };
                Some((tab.path()?.to_path_buf(), open))
            })
            .collect();
        let folder = project.folder.clone();
        let search = Arc::new(Search::default());
        self.search.running = Some(search.clone());
        let number = self.search.number;
        cx.background_spawn({
            let search = search.clone();
            async move { plan.run(&folder, &unsaved, &search) }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                // Read before the results: none can come after it.
                let done = search.done.load(Ordering::Acquire);
                let found = search.take();
                let goes_on = this.update(cx, |this, cx| {
                    if this.search.number != number {
                        return false;
                    }
                    this.take_found(found, &search, done);
                    cx.notify();
                    !done
                });
                if !goes_on.unwrap_or(false) {
                    break;
                }
                cx.background_executor().timer(SHOW).await;
            }
        })
        .detach();
        cx.notify();
    }

    fn take_found(&mut self, found: Vec<FileHits>, search: &Search, done: bool) {
        let view = &mut self.search;
        if !found.is_empty() {
            view.found.extend(found);
            view.found.sort_by(|a, b| a.name.cmp(&b.name));
        }
        view.full = search.full.load(Ordering::Relaxed);
        if done {
            view.running = None;
            view.searched = true;
        }
    }

    fn stop_search(&mut self, cx: &mut Context<Self>) {
        self.search.stop();
        self.search.searched = true;
        cx.notify();
    }

    // The searches before

    /// The query was of use: it is offered again, also in the next run.
    pub(super) fn remember_search(&mut self, cx: &mut Context<Self>) {
        let query = self.search.query.read(cx).value().to_string();
        let Some(project) = &self.project else {
            return;
        };
        if query.trim().is_empty() || self.search.recent.first() == Some(&query) {
            return;
        }
        let data = config::shared(cx).read(cx).data.clone();
        remembered::change(&data, &project.folder, |notes| {
            notes.searched(&query);
            self.search.recent.clone_from(&notes.searches);
        });
    }

    /// Up and Down in the field go through the searches before.
    pub(super) fn recall_search(
        &mut self,
        older: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = self.search.query.read(cx).value();
        let at = self.search.recent.iter().position(|query| *query == *now);
        let next = match (at, older) {
            (None, true) => Some(0),
            (None, false) => return,
            (Some(at), true) => Some((at + 1).min(self.search.recent.len() - 1)),
            (Some(at), false) => at.checked_sub(1),
        };
        // Below the newest one is the empty field.
        let query = next.and_then(|index| self.search.recent.get(index));
        self.search_for(query.cloned().unwrap_or_default(), window, cx);
    }

    fn search_for(&mut self, query: String, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .query
            .update(cx, |input, cx| input.set_value(query, window, cx));
        self.search_soon(Duration::ZERO, cx);
    }

    // Replacing

    fn ask_to_replace(&mut self, cx: &mut Context<Self>) {
        if self.search.found.is_empty() {
            return;
        }
        let files: Vec<String> = self
            .search
            .found
            .iter()
            .map(|file| format!("{}: {}", file.name, file.count))
            .collect();
        self.show_dialog(
            Dialog::ReplaceInFiles {
                files,
                count: self.search.count(),
                with: self.search.with.read(cx).value().to_string(),
            },
            cx,
        );
    }

    // Drawing

    pub(super) fn search_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let view = &self.search;
        let toggle = |change: fn(&mut SearchView)| {
            cx.listener(move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx| {
                change(&mut this.search);
                this.search_soon(Duration::ZERO, cx);
            })
        };
        let arrow = if view.replacing {
            "chevron-down"
        } else {
            "chevron-right"
        };
        let fields = div()
            .p(u(12.))
            .flex()
            .flex_col()
            .flex_none()
            .gap(u(6.))
            .border_b_1()
            .border_color(hsla(p.line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(2.))
                    .child(
                        icon_button("search.replace", arrow, "Replace", cx)
                            .ml(u(-6.))
                            .size(u(20.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.search.replacing = !this.search.replacing;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .key_context("Searches")
                            .flex_1()
                            .min_w_0()
                            .child(field(&view.query, view.wrong.is_some(), window, cx)),
                    ),
            )
            .when(view.replacing, |fields| {
                fields.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(6.))
                        .child(field(&view.with, false, window, cx))
                        .child(
                            button("Replace all...", cx)
                                .on_click(cx.listener(|this, _, _, cx| this.ask_to_replace(cx))),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .gap(u(6.))
                    .child(
                        chip("search.case", "Aa", "Match case", view.case, cx)
                            .on_click(toggle(|view| view.case = !view.case)),
                    )
                    .child(
                        chip("search.word", "ab", "Whole words", view.word, cx)
                            .on_click(toggle(|view| view.word = !view.word)),
                    )
                    .child(
                        chip("search.regex", ".*", "Regular expression", view.regex, cx)
                            .on_click(toggle(|view| view.regex = !view.regex)),
                    )
                    .child(div().flex_1())
                    .child(
                        chip(
                            "search.around",
                            "lines",
                            "Two lines above every match and two below. Without it they show while the pointer rests on a match",
                            config::settings(cx).search_around,
                            cx,
                        )
                        .on_click(|_, _, cx| {
                            config::update(cx, |settings| {
                                settings.search_around = !settings.search_around;
                            });
                        }),
                    ),
            )
            .child(field(&view.include, false, window, cx))
            .child(field(&view.exclude, false, window, cx));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.sidebar_head("Search".into(), cx))
            .child(fields)
            .children(self.search_summary(cx))
            .child(self.search_results(cx))
    }

    /// How much was found, or why nothing was.
    fn search_summary(&self, cx: &mut Context<Self>) -> Option<Div> {
        let p = palette(cx);
        let view = &self.search;
        let line = div()
            .px(u(12.))
            .py(u(6.))
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(u(6.))
            .text_size(u(11.))
            .text_color(hsla(p.muted))
            .font_features(tabular_numbers())
            .debug_selector(|| "search.summary".into());
        if let Some(why) = &view.wrong {
            return Some(line.text_color(hsla(p.remove)).child(why.clone()));
        }
        if let Some(running) = &view.running {
            let files = grouped(running.files.load(Ordering::Relaxed));
            return Some(
                line.child(format!("{} in {files} files so far", grouped(view.count())))
                    .child(
                        text_button("Stop", cx)
                            .on_click(cx.listener(|this, _, _, cx| this.stop_search(cx))),
                    ),
            );
        }
        if view.full {
            return Some(line.text_color(hsla(p.remove)).child(format!(
                "Stopped at {} matches. A longer query shows the rest.",
                grouped(view.count())
            )));
        }
        if view.found.is_empty() {
            return None;
        }
        let count = view.count();
        let matches = if count == 1 { "match" } else { "matches" };
        let files = view.found.len();
        let of = if files == 1 { "file" } else { "files" };
        Some(line.child(format!(
            "{} {matches} in {} {of}",
            grouped(count),
            grouped(files)
        )))
    }

    fn search_results(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let view = &self.search;
        let area = div()
            .id("search-results")
            .debug_selector(|| "search-results".into())
            .flex_1()
            .min_h_0()
            .relative();
        let asked = !view.query.read(cx).value().is_empty();
        if self.project.is_none() {
            return area.child(
                div()
                    .p(u(14.))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(u(10.))
                    .child(
                        div()
                            .text_color(hsla(p.muted))
                            .child("The search looks through an open folder."),
                    )
                    .child(button("Open folder...", cx).on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(Run(Cmd::OpenFolder)), cx);
                    })),
            );
        }
        if !asked && !view.recent.is_empty() {
            return area.child(self.recent_searches(cx));
        }
        if asked && view.searched && view.found.is_empty() && view.wrong.is_none() {
            return area.child(self.nothing_found(cx));
        }
        let rows = Rc::new(view.rows(config::settings(cx).search_around));
        let list = uniform_list(
            "search-rows",
            rows.len(),
            cx.processor(move |this, range: Range<usize>, _, cx| {
                rows[range]
                    .iter()
                    .filter_map(|row| match row {
                        Row::File(file) => Some(this.found_file(this.search.found.get(*file)?, cx)),
                        Row::Line(index, place, stands) => {
                            let file = this.search.found.get(*index)?;
                            Some(match place {
                                Place::Hit(hit) => {
                                    let place = (*index, *hit);
                                    this.found_hit(file, place, file.hits.get(*hit)?, *stands, cx)
                                }
                                Place::Near(near) => {
                                    this.found_near(file, file.near.get(*near)?, *stands, cx)
                                }
                            })
                        }
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&view.scroll)
        .size_full();
        area.child(list).vertical_scrollbar(&view.scroll)
    }

    fn recent_searches(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let rows = self.search.recent.iter().map(|query| {
            let wanted = query.clone();
            let selector = format!("recent-search.{query}");
            div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector)
                .h(u(24.))
                .px(u(14.))
                .flex()
                .items_center()
                .cursor_pointer()
                .hover(move |style| style.bg(p.hover()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.search_for(wanted.clone(), window, cx);
                    this.search.focus(window, cx);
                }))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(mono(cx))
                        .child(query.clone()),
                )
        });
        div()
            .pt(u(8.))
            .child(
                div()
                    .px(u(14.))
                    .pb(u(4.))
                    .text_size(u(11.))
                    .text_color(hsla(p.muted))
                    .child("Searched for before"),
            )
            .children(rows)
    }

    fn nothing_found(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let view = &self.search;
        let narrowed = [&view.include, &view.exclude]
            .iter()
            .any(|input| !input.read(cx).value().is_empty())
            || view.case
            || view.word
            || view.regex;
        let files = self.project.as_ref().map_or(0, |p| p.files.len());
        div()
            .p(u(14.))
            .flex()
            .flex_col()
            .items_start()
            .gap(u(6.))
            .debug_selector(|| "search.nothing".into())
            .child(format!("No matches in {} files", grouped(files)))
            .child(
                div()
                    .text_color(hsla(p.muted))
                    .child("Files that git ignores are not searched."),
            )
            .when(narrowed, |column| {
                column.child(button("Clear filters", cx).mt(u(4.)).on_click(cx.listener(
                    |this, _, window, cx| {
                        let view = &mut this.search;
                        (view.case, view.word, view.regex) = (false, false, false);
                        for input in [view.include.clone(), view.exclude.clone()] {
                            input.update(cx, |input, cx| input.set_value("", window, cx));
                        }
                        this.search_soon(Duration::ZERO, cx);
                    },
                )))
            })
    }

    fn found_file(&self, file: &FileHits, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let path = file.path.clone();
        let folded = self.search.folded.contains(&path);
        let (folder, name) = file.name.rsplit_once('/').unwrap_or(("", &file.name));
        let mark = self.mark_of(&path);
        let selector = format!("found.{}", file.name);
        div()
            .id(SharedString::from(file.name.clone()))
            .debug_selector(move || selector)
            .h(u(24.))
            .w_full()
            .px(u(10.))
            .flex()
            .items_center()
            .gap(u(4.))
            .cursor_pointer()
            .hover(move |style| style.bg(p.hover()))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.search.folded.remove(&path) {
                    this.search.folded.insert(path.clone());
                }
                cx.notify();
            }))
            .child(drawing(
                if folded {
                    "chevron-right"
                } else {
                    "chevron-down"
                },
                14.,
                hsla(p.muted),
            ))
            .child(file_icon(name, cx))
            .child(div().flex_none().child(name.to_string()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(u(11.))
                    .text_color(hsla(p.muted))
                    .child(if file.unsaved {
                        format!("{folder}, unsaved")
                    } else {
                        folder.to_string()
                    }),
            )
            .children(mark.map(|mark| change_letter(mark, cx)))
            .child(
                div()
                    .text_size(u(11.))
                    .text_color(hsla(p.muted))
                    .font_features(tabular_numbers())
                    .child(grouped(file.count)),
            )
    }

    /// A match. `place` is where it is among the files that were found.
    fn found_hit(
        &self,
        file: &FileHits,
        place: (usize, usize),
        hit: &Hit,
        stands: Stands,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let length = hit.at.first().map_or(0, ExactSizeIterator::len);
        let target = Target {
            line: hit.line,
            columns: hit.column..hit.column + length,
        };
        let selector = format!("hit.{}.{}", file.name, hit.line + 1);
        let (text, at) = matched(hit, stands.indent);
        let row = self
            .found_line(file, selector, target, stands, cx)
            .child(line_text().child(lit(&text, &at, match_style(cx))));
        if config::settings(cx).search_around {
            return row;
        }
        let view = cx.weak_entity();
        row.tooltip(move |window, cx| {
            let shown = view.read_with(cx, |this, _| {
                let file = this.search.found.get(place.0)?;
                Some(card_of(file, file.hits.get(place.1)?))
            });
            let shown = Rc::new(shown.ok().flatten().unwrap_or_default());
            Tooltip::element(move |_, cx| card(&shown, cx)).build(window, cx)
        })
    }

    fn found_near(
        &self,
        file: &FileHits,
        near: &Near,
        stands: Stands,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let target = Target {
            line: near.line,
            columns: 0..0,
        };
        let selector = format!("near.{}.{}", file.name, near.line + 1);
        let text = beside(near, stands.indent);
        self.found_line(file, selector, target, stands, cx)
            .child(line_text().text_color(hsla(palette(cx).muted)).child(text))
    }

    /// A line of a file with its number; a click goes there.
    fn found_line(
        &self,
        file: &FileHits,
        selector: String,
        target: Target,
        stands: Stands,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let path = file.path.clone();
        let line = target.line + 1;
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .h(u(24.))
            .w_full()
            .pl(u(14.))
            .pr(u(8.))
            .flex()
            .items_center()
            .gap(u(8.))
            .font_family(mono(cx))
            .text_size(u(11.))
            .when(stands.apart, |row| {
                row.border_t_1().border_color(hsla(p.line))
            })
            .cursor_pointer()
            .hover(move |style| style.bg(p.hover()))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let preview = event.click_count() < 2;
                this.remember_search(cx);
                this.open_at(&path, preview, Some(target.clone()), window, cx);
            }))
            .child(line_number(line, p.muted))
    }

    /// The sheet that lists what a replace would change.
    pub(super) fn replace_sheet(
        &self,
        files: &[String],
        count: usize,
        with: &str,
        cx: &mut Context<Self>,
    ) -> (Div, Stateful<Div>) {
        let p = palette(cx);
        let found = self.search.query.read(cx).value();
        let into = if with.is_empty() {
            "nothing".to_string()
        } else {
            format!("\"{with}\"")
        };
        let body = div()
            .flex()
            .flex_col()
            .gap(u(10.))
            .child(format!(
                "\"{found}\" becomes {into} in {} places of {} files.",
                grouped(count),
                grouped(files.len())
            ))
            .child(super::dialogs::item_list(files, cx))
            .child(div().text_color(hsla(p.muted)).child(
                "Open files change in their tabs and stay unsaved; the others are written to the disk. Undo brings them back.",
            ));
        let accept = main_button("Replace", false, cx);
        (body, accept)
    }
}

fn line_number(line: usize, ink: u32) -> Div {
    div()
        .w(u(34.))
        .flex_none()
        .text_right()
        .text_color(hsla(ink))
        .child(line.to_string())
}

fn line_text() -> Div {
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
}

/// What shows while the pointer rests on a match: the lines around it.
fn card(shown: &[Shown], cx: &App) -> Div {
    let p = palette(cx);
    div()
        .debug_selector(|| "search.card".into())
        .max_w(u(620.))
        .overflow_hidden()
        .py(u(2.))
        .flex()
        .flex_col()
        .font_family(mono(cx))
        .text_size(u(11.))
        .children(shown.iter().map(|shown| {
            let is_match = !shown.at.is_empty();
            div()
                .h(u(18.))
                .flex()
                .items_center()
                .gap(u(8.))
                .when(!is_match, |line| line.text_color(hsla(p.muted)))
                .child(line_number(shown.line + 1, p.muted))
                .child(div().whitespace_nowrap().child(lit(
                    &shown.text,
                    &shown.at,
                    match_style(cx),
                )))
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    fn hit(line: usize, indent: usize) -> Hit {
        Hit {
            line,
            text: "journal".into(),
            at: std::iter::once(0..7).collect(),
            column: indent,
            indent,
        }
    }

    fn near(line: usize, indent: usize, text: &str) -> Near {
        Near {
            line,
            text: text.into(),
            indent,
        }
    }

    fn file() -> FileHits {
        FileHits {
            path: PathBuf::from("a.rs"),
            name: "a.rs".into(),
            hits: vec![hit(2, 8), hit(3, 12), hit(9, 4)],
            near: vec![near(1, 4, "if open {"), near(4, 4, "}"), near(10, 0, "")],
            count: 3,
            unsaved: false,
        }
    }

    #[test]
    fn lines_that_follow_each_other_stand_together() {
        let rows = rows_around(0, &file());
        let line = |place, apart, indent| Row::Line(0, place, Stands { apart, indent });
        assert_eq!(
            rows,
            [
                line(Place::Near(0), false, 4),
                line(Place::Hit(0), false, 4),
                line(Place::Hit(1), false, 4),
                line(Place::Near(1), false, 4),
                line(Place::Hit(2), true, 4),
                line(Place::Near(2), false, 4),
            ]
        );
    }

    #[test]
    fn a_card_keeps_the_shape_of_the_text() {
        let file = file();
        let card = card_of(&file, &file.hits[0]);
        let shown: Vec<(usize, &str)> = card.iter().map(|s| (s.line, s.text.as_str())).collect();
        assert_eq!(
            shown,
            [
                (1, "if open {"),
                (2, "    journal"),
                (3, "        journal"),
                (4, "}")
            ]
        );
        assert_eq!(card[2].at[0], 8..15);
        assert_eq!(kept(400, 0), 40);
    }
}

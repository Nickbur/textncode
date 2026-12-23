//! A comparison of two or three folders in a tab (spec 18.2 and 18.3): the
//! trees side by side, read beside the window, following the disk; copying,
//! deleting and making the sides alike.

use super::act::Act;
use super::command::Do;
use super::controls::{chip, file_icon, folder_icon, icon_button, text_button};
use super::dialogs::Question;
use super::motion::{FreshRows, fresh_row, key};
use super::reviewing::{Stop, beside, contents_beside, view_label, viewed_mark};
use super::tabs::Content;
use super::theme::{hsla, palette, u};
use super::{Workbench, config};
use crate::files::choice::{Choice, topmost};
use crate::files::compare::{
    BASE, Compared, Item, Kind, LEFT, Leaving, Likeness, RIGHT, Row, State,
};
use crate::files::{copying, human_size, listed, name_of};
use crate::git::job::Job;
use crate::git::review::Viewed;
use crate::text::sameness::{Leniency, Lenient, patterns};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant, SystemTime};

/// How often the window hears from the reading and from the disk.
const LOOK: Duration = Duration::from_millis(200);
/// Changes on the disk come in bursts; the comparison waits for a pause.
const QUIET: Duration = Duration::from_millis(600);
/// The width of the size and of the date of a side.
const SIZE: f32 = 64.;
const DATE: f32 = 118.;
/// The column of three sides that says what happened against the base.
const HAPPENED: f32 = 100.;

/// Which rows are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shows {
    pub same: bool,
    pub different: bool,
    pub only: [bool; 2],
    /// What `.gitignore` and the settings leave out, faded.
    pub left_out: bool,
}

impl Default for Shows {
    fn default() -> Shows {
        Shows {
            same: false,
            different: true,
            only: [true; 2],
            left_out: false,
        }
    }
}

impl Shows {
    fn wants(&self, state: &State) -> bool {
        match state {
            State::Pending => true,
            State::Same => self.same,
            State::Only(side) => self.only[(*side).min(1)],
            State::Different | State::Unreadable(_) | State::Changed { .. } => self.different,
        }
    }
}

/// What the reading beside the window tells.
enum Heard {
    Listed(Compared),
    Judged(usize, State),
}

pub(crate) struct FoldersTab {
    pub sides: Vec<PathBuf>,
    pub compared: Compared,
    /// The state of every item, folders from what they hold.
    states: Vec<State>,
    pub open: HashSet<String>,
    pub shows: Shows,
    /// By size and date instead of what the files hold.
    pub quick: bool,
    /// What the states of `compared` were decided by: the switch above, the
    /// settings of what is no difference and their patterns. Other rules
    /// decide every file anew.
    judged_by: Option<(bool, Leniency, String)>,
    /// The files that were viewed (spec 8.8).
    pub marks: Viewed,
    /// The paths of the files that differ, from the top to the bottom, until
    /// something is another way.
    order: std::cell::OnceCell<Vec<String>>,
    viewed: std::cell::OnceCell<HashSet<String>>,
    pub choice: Choice,
    pub focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// The rows a folder that opened brought, which fade in.
    fresh: FreshRows,
    job: Option<Arc<Job>>,
    heard: Option<Receiver<Heard>>,
    /// The disk changed and the comparison waits for a pause since then.
    changed_since: Option<Instant>,
    disk: Receiver<()>,
    _watcher: Option<RecommendedWatcher>,
}

impl FoldersTab {
    pub(super) fn new(sides: Vec<PathBuf>, cx: &mut App) -> FoldersTab {
        let (send, disk) = channel();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if event.is_ok_and(|event| !event.kind.is_access()) {
                let _ = send.send(());
            }
        })
        .ok()
        .map(|mut watcher| {
            for side in &sides {
                if let Err(e) = watcher.watch(side, RecursiveMode::Recursive) {
                    // The error names the folder: the paths of the user stay out
                    // of the log (spec 13).
                    log::warn!("a side of a comparison is not watched: {:?}", e.kind);
                }
            }
            watcher
        });
        let data = &config::shared(cx).read(cx).data;
        let marks = beside(&sides)
            .and_then(|(first, others)| {
                let mut notes = crate::remembered::of(data, &first);
                notes.beside.remove(&others)
            })
            .unwrap_or_default();
        FoldersTab {
            compared: Compared::empty(&sides),
            marks,
            order: std::cell::OnceCell::new(),
            viewed: std::cell::OnceCell::new(),
            sides,
            states: Vec::new(),
            open: HashSet::new(),
            shows: Shows::default(),
            quick: config::settings(cx).compare_quick,
            judged_by: None,
            choice: Choice::default(),
            fresh: FreshRows::default(),
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::default(),
            job: None,
            heard: None,
            changed_since: None,
            disk,
            _watcher: watcher,
        }
    }

    /// The sides are still being read.
    #[cfg(test)]
    pub fn is_reading(&self) -> bool {
        self.heard.is_some()
    }

    /// The paths of the rows on the screen, with their states.
    #[cfg(test)]
    pub fn shown(&self) -> Vec<(String, State)> {
        self.rows()
            .into_iter()
            .map(|row| (self.compared.items[row.item].path.clone(), row.state))
            .collect()
    }

    /// "harbor - harbor-fork", the names of the folders.
    pub fn title(&self) -> String {
        let names: Vec<String> = self.sides.iter().map(|side| name_of(side)).collect();
        names.join(" - ")
    }

    /// The files that differ, in the order of the rows.
    pub fn files_that_differ(&self) -> &[String] {
        self.order.get_or_init(|| {
            // Nothing was read yet.
            if self.states.is_empty() {
                return Vec::new();
            }
            let differences = self.compared.differences(&self.states);
            let paths = differences.into_iter();
            paths
                .map(|item| self.compared.items[item].path.clone())
                .collect()
        })
    }

    /// What two compared files are called here, when they lie on both sides
    /// under one name.
    pub fn path_of(&self, files: &[PathBuf]) -> Option<String> {
        let mut inside = files.iter().zip(&self.sides).map(|(file, side)| {
            let inside = file.strip_prefix(side).ok()?;
            Some(inside.to_string_lossy().replace('\\', "/"))
        });
        let first = inside.next()??;
        let is_same = inside.all(|path| path.as_ref() == Some(&first));
        (is_same && files.len() > 1 && self.compared.find(&first).is_some()).then_some(first)
    }

    /// The files that are as they were viewed.
    fn viewed(&self) -> &HashSet<String> {
        self.viewed.get_or_init(|| {
            if self.marks.is_empty() {
                return HashSet::new();
            }
            let items = self.compared.items.iter();
            items
                .filter(|item| !item.is_folder())
                .filter(|item| self.marks.has(&item.path, &contents_beside(item)))
                .map(|item| item.path.clone())
                .collect()
        })
    }

    pub fn is_viewed(&self, path: &str) -> bool {
        self.viewed().contains(path)
    }

    pub fn change_marks(&mut self, change: impl FnOnce(&mut Viewed)) {
        change(&mut self.marks);
        self.viewed.take();
    }

    /// The files of the picked rows, those in picked folders among them.
    fn picked_files(&self) -> Vec<String> {
        let picked: Vec<&str> = self
            .picked()
            .into_iter()
            .map(|item| self.compared.items[item].path.as_str())
            .collect();
        let is_picked = |path: &str| {
            picked.iter().any(|picked| {
                let inside = path.strip_prefix(picked);
                inside.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
        };
        let files = self.files_that_differ().iter();
        files.filter(|path| is_picked(path)).cloned().collect()
    }

    fn is_three(&self) -> bool {
        self.sides.len() > BASE
    }

    /// The sides in the order of the screen: the base in the middle.
    fn shown_sides(&self) -> Vec<usize> {
        if self.is_three() {
            vec![LEFT, BASE, RIGHT]
        } else {
            vec![LEFT, RIGHT]
        }
    }

    /// Bring a row into view, for the keys.
    pub(super) fn scroll_to(&self, index: usize) {
        self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
    }

    pub(super) fn rows(&self) -> Vec<Row> {
        let shows = self.shows;
        self.compared
            .rows(&self.states, &self.open, &|state| shows.wants(state))
    }

    /// What making alike is about: everything, or the picked rows.
    fn alike_items(&self, whole: bool) -> Vec<usize> {
        let picked = self.picked();
        if whole || picked.is_empty() {
            vec![0]
        } else {
            picked
        }
    }

    /// The items the commands are about: the chosen rows, or the current one.
    fn picked(&self) -> Vec<usize> {
        let chosen: Vec<PathBuf> = self
            .rows()
            .into_iter()
            .map(|row| PathBuf::from(&self.compared.items[row.item].path))
            .filter(|path| self.choice.has(path))
            .collect();
        let paths = if chosen.is_empty() {
            self.choice
                .current()
                .map(Path::to_path_buf)
                .into_iter()
                .collect()
        } else {
            topmost(&chosen)
        };
        paths
            .iter()
            .filter_map(|path| self.compared.find(&path.to_string_lossy()))
            .collect()
    }
}

/// What a side is called in a menu.
fn side_name(side: usize) -> &'static str {
    match side {
        LEFT => "the left",
        RIGHT => "the right",
        _ => "the base",
    }
}

/// "14 Dec 2026, 09:41".
fn written(time: SystemTime) -> String {
    jiff::Timestamp::try_from(time).map_or_else(
        |_| String::new(),
        |time| {
            time.to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime("%-d %b %Y, %H:%M")
                .to_string()
        },
    )
}

impl Workbench {
    /// Compare folders in a tab, or bring the tab of these sides to the front.
    pub(super) fn compare_folders(
        &mut self,
        sides: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.tabs().find_map(|tab| match &tab.content {
            Content::Folders(folders) if folders.sides == sides => Some(tab.id),
            _ => None,
        });
        if let Some(id) = open {
            self.wait_on(id);
            self.show_tab(id, window, cx);
            return;
        }
        let tab = FoldersTab::new(sides, cx);
        let focus = tab.focus.clone();
        let id = self.add(Content::Folders(Box::new(tab)), false, window, cx);
        window.focus(&focus, cx);
        self.read_folders(id, cx);
        self.listen_to_folders(id, cx);
    }

    pub(super) fn folders_mut(&mut self, id: u64) -> Option<&mut FoldersTab> {
        match self.tab_mut(id).map(|tab| &mut tab.content) {
            Some(Content::Folders(folders)) => Some(folders),
            _ => None,
        }
    }

    pub(super) fn folders(&self, id: u64) -> Option<&FoldersTab> {
        match self.tab(id).map(|tab| &tab.content) {
            Some(Content::Folders(folders)) => Some(folders),
            _ => None,
        }
    }

    /// `Compare again`: every file is read anew, also those that look as they
    /// did.
    fn compare_folders_again(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(tab) = self.folders_mut(id) {
            tab.judged_by = None;
        }
        self.read_folders(id, cx);
    }

    /// Read both sides again beside the window; what is as it was keeps its
    /// state, as long as it was decided by the same rules.
    pub(super) fn read_folders(&mut self, id: u64, cx: &mut Context<Self>) {
        let settings = config::settings(cx).clone();
        let mut rules = settings.compare.clone();
        let mut written = settings.compare_patterns.clone();
        let lenient = match Lenient::new(rules.clone(), &patterns(&written)) {
            Ok(lenient) => lenient,
            Err(why) => {
                self.notify(
                    format!("A pattern of Compare is no regular expression: {why}"),
                    None,
                    cx,
                );
                rules.patterns = false;
                written.clear();
                Lenient::new(rules.clone(), &[])
                    .unwrap_or_else(|_| unreachable!("no patterns, no error"))
            }
        };
        let Some(tab) = self.folders_mut(id) else {
            return;
        };
        if let Some(job) = tab.job.take() {
            job.stop();
        }
        let rules = Some((tab.quick, rules, written));
        let before = if tab.judged_by == rules {
            tab.compared.clone()
        } else {
            Compared::empty(&tab.sides)
        };
        tab.judged_by = rules;
        let likeness = Likeness {
            quick: tab.quick,
            lenient,
        };
        let leaving = Leaving {
            list: settings.compare_leave_out.clone(),
            show: tab.shows.left_out,
        };
        let sides = tab.sides.clone();
        let job = Arc::new(Job::default());
        let (send, heard) = channel();
        tab.heard = Some(heard);
        tab.job = Some(job.clone());
        let label = format!("Comparing {}", tab.title());
        let working = job.clone();
        std::thread::spawn(move || {
            let mut compared = Compared::list(&sides, &leaving);
            compared.keep_known(&before);
            let waiting = compared.waiting();
            if send.send(Heard::Listed(compared.clone())).is_err() {
                return;
            }
            let total = waiting.len() as u64;
            for (done, item) in waiting.into_iter().enumerate() {
                if working.is_stopped() {
                    return;
                }
                working.reach(done as u64, total);
                let state = compared.judge(item, &likeness);
                if send.send(Heard::Judged(item, state)).is_err() {
                    return;
                }
            }
        });
        self.show_slow_work(label, &job, cx);
    }

    /// Hear the reading and the disk while the tab is there.
    pub(super) fn listen_to_folders(&mut self, id: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK).await;
                let goes_on = this.update(cx, |this, cx| this.hear_folders(id, cx));
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    /// Take what came; `false` once the tab is closed.
    pub(super) fn hear_folders(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.folders_mut(id) else {
            return false;
        };
        let mut changed = false;
        let mut ended = false;
        if let Some(heard) = &tab.heard {
            loop {
                match heard.try_recv() {
                    Ok(Heard::Listed(compared)) => {
                        tab.compared = compared;
                        changed = true;
                    }
                    Ok(Heard::Judged(item, state)) => {
                        if let Some(own) = tab.compared.items.get_mut(item) {
                            own.state = state;
                        }
                        changed = true;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        ended = true;
                        break;
                    }
                }
            }
        }
        if changed {
            tab.states = tab.compared.states();
            tab.order.take();
            tab.viewed.take();
            cx.notify();
        }
        if tab.disk.try_iter().count() > 0 {
            tab.changed_since = Some(Instant::now());
        }
        let job = if ended {
            tab.heard = None;
            tab.job.take()
        } else {
            None
        };
        let again = tab.heard.is_none()
            && tab
                .changed_since
                .is_some_and(|since| since.elapsed() >= QUIET);
        if again {
            tab.changed_since = None;
        }
        if let Some(job) = job {
            self.done_working(&job, cx);
        }
        if again {
            self.read_folders(id, cx);
        }
        true
    }

    pub(super) fn folders_view(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(tab) = self.folders(id) else {
            return div();
        };
        let p = palette(cx);
        let rows = Rc::new(tab.rows());
        let path_key = |row: &Row| key(&tab.compared.items[row.item].path);
        let keys: Vec<u64> = rows.iter().map(path_key).collect();
        self.take_rows(
            move |this| this.folders(id).map(|tab| &tab.fresh),
            keys.iter().copied(),
            cx,
        );
        let sides = tab.shown_sides();
        let has_keys = tab.focus.is_focused(window);
        let count = rows.len();
        let list = uniform_list(
            "folders",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|index| {
                        let view = this.folders_row(id, &rows[index], has_keys, cx);
                        let fresh = this.folders(id).map(|tab| &tab.fresh);
                        fresh_row(view, keys[index], fresh)
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&tab.scroll)
        .size_full();
        let scroll = tab.scroll.clone();
        let paths: Vec<Div> = sides
            .iter()
            .map(|side| super::compare_view::side_heading(&tab.sides[*side], *side == BASE, cx))
            .collect();
        let against = tab.is_three().then(|| {
            div()
                .w(u(HAPPENED))
                .flex_none()
                .px(u(10.))
                .text_color(hsla(p.muted))
                .child("Against base")
        });
        let empty = (count == 0 && tab.heard.is_none()).then(|| {
            div()
                .p(u(14.))
                .text_color(hsla(p.muted))
                .debug_selector(|| "folders.alike".into())
                .child("No differences")
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&tab.focus)
            .key_context("Compare Folders")
            .child(self.folders_head(id, cx))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .h(u(24.))
                    .items_center()
                    .border_b_1()
                    .border_color(hsla(p.line))
                    .children(paths)
                    .children(against),
            )
            .children(empty)
            .child(
                div()
                    .id("folders-area")
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(list)
                    .vertical_scrollbar(&scroll),
            )
    }

    fn folders_head(&self, id: u64, cx: &mut Context<Self>) -> Div {
        let Some(tab) = self.folders(id) else {
            return div();
        };
        let p = palette(cx);
        let counts = tab.compared.counts(&tab.states);
        let mut said = Vec::new();
        if tab.is_three() {
            said.push(format!("{} changed on the left", counts.changed[0]));
            said.push(format!("{} on the right", counts.changed[1]));
            said.push(format!("{} in conflict", counts.conflicts));
        } else {
            said.push(format!("{} different", counts.different));
            said.push(format!("{} only on the left", counts.only[0]));
            said.push(format!("{} only on the right", counts.only[1]));
        }
        if counts.pending > 0 {
            said.push(format!("{} not compared yet", counts.pending));
        }
        if tab.quick {
            said.push("by size and date".into());
        }
        let viewed = if tab.marks.is_empty() {
            0
        } else {
            let files = tab.files_that_differ().iter();
            files.filter(|path| tab.is_viewed(path)).count()
        };
        if viewed > 0 {
            said.push(format!("{viewed} viewed"));
        }
        let shows = tab.shows;
        let toggle = |change: fn(&mut FoldersTab)| {
            cx.listener(move |this: &mut Workbench, _: &ClickEvent, _, cx| {
                if let Some(tab) = this.folders_mut(id) {
                    change(tab);
                    cx.notify();
                }
            })
        };
        let filters = [
            chip(
                "folders.same",
                "same",
                "Show the same files",
                shows.same,
                cx,
            )
            .on_click(toggle(|tab| tab.shows.same = !tab.shows.same)),
            chip(
                "folders.different",
                "different",
                "Show what differs",
                shows.different,
                cx,
            )
            .on_click(toggle(|tab| tab.shows.different = !tab.shows.different)),
            chip(
                "folders.only-left",
                "left only",
                "Show what only the left has",
                shows.only[0],
                cx,
            )
            .on_click(toggle(|tab| tab.shows.only[0] = !tab.shows.only[0])),
            chip(
                "folders.only-right",
                "right only",
                "Show what only the right has",
                shows.only[1],
                cx,
            )
            .on_click(toggle(|tab| tab.shows.only[1] = !tab.shows.only[1])),
        ];
        let reread = |change: fn(&mut FoldersTab)| {
            cx.listener(move |this: &mut Workbench, _: &ClickEvent, _, cx| {
                if let Some(tab) = this.folders_mut(id) {
                    change(tab);
                }
                this.read_folders(id, cx);
            })
        };
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(u(6.))
            .px(u(12.))
            .py(u(6.))
            .border_b_1()
            .border_color(hsla(p.line))
            .child(
                div()
                    .debug_selector(|| "folders.counts".into())
                    .mr(u(6.))
                    .text_color(hsla(p.muted))
                    .child(said.join(", ")),
            )
            .children(if tab.is_three() {
                Vec::new()
            } else {
                filters.into()
            })
            .child(
                chip(
                    "folders.left-out",
                    "left out",
                    "Show what .gitignore and the settings leave out",
                    shows.left_out,
                    cx,
                )
                .on_click(reread(|tab| tab.shows.left_out = !tab.shows.left_out)),
            )
            .child(
                chip(
                    "folders.quick",
                    "size and date",
                    "Compare by size and date, without reading the files",
                    tab.quick,
                    cx,
                )
                .on_click(reread(|tab| tab.quick = !tab.quick)),
            )
            .child(div().flex_1())
            .when(!tab.is_three(), |head| {
                head.child(text_button("Right like left", cx).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.act(Act::CompareAlike(id, LEFT, RIGHT, true), window, cx);
                    },
                )))
                .child(text_button("Left like right", cx).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.act(Act::CompareAlike(id, RIGHT, LEFT, true), window, cx);
                    },
                )))
            })
            .when(!tab.is_three(), |head| {
                head.child(text_button("Save as patch", cx).on_click(
                    cx.listener(move |this, _, window, cx| this.save_folders_patch(id, window, cx)),
                ))
            })
            .child(
                icon_button("folders.previous", "up", "Previous difference", cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.turn_folders(id, false, cx))),
            )
            .child(
                icon_button("folders.next", "down", "Next difference", cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.turn_folders(id, true, cx))),
            )
            .child(
                icon_button("folders.swap", "sync", "Swap left and right", cx).on_click(
                    cx.listener(move |this, _, window, cx| this.swap_folders(id, window, cx)),
                ),
            )
            .child(
                icon_button("folders.again", "refresh", "Compare again", cx).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.compare_folders_again(id, cx);
                    },
                )),
            )
    }

    fn folders_row(
        &self,
        id: u64,
        row: &Row,
        has_keys: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(tab) = self.folders(id) else {
            return div().id("gone");
        };
        let p = palette(cx);
        let item = &tab.compared.items[row.item];
        let path = PathBuf::from(&item.path);
        let chosen = tab.choice.has(&path);
        let current = has_keys && tab.choice.current() == Some(path.as_path());
        let cells = tab
            .shown_sides()
            .into_iter()
            .map(|side| {
                let present = item.sides[side].as_ref();
                let colour = match (&row.state, present) {
                    (_, None) => hsla(p.muted),
                    (State::Pending, _) => hsla(p.muted),
                    (State::Same, _) => hsla(p.text),
                    (State::Only(_), _) => hsla(p.add),
                    (State::Changed { left, right, .. }, _) => {
                        let changed = match side {
                            LEFT => *left,
                            RIGHT => *right,
                            _ => false,
                        };
                        if !changed {
                            hsla(p.text)
                        } else if row.state.is_conflict() {
                            hsla(p.remove)
                        } else {
                            hsla(p.change)
                        }
                    }
                    _ => hsla(p.change),
                };
                self.folders_cell(row, item, side, colour, !tab.is_three(), cx)
            })
            .collect::<Vec<_>>();
        let happened = tab.is_three().then(|| {
            let said = tab
                .compared
                .happened(row.item, &row.state)
                .unwrap_or_default();
            let colour = if said == "conflict" {
                p.remove
            } else {
                p.muted
            };
            let selector = format!("folders.happened.{}", item.path);
            div()
                .debug_selector(move || selector)
                .w(u(HAPPENED))
                .flex_none()
                .px(u(10.))
                .truncate()
                .text_size(u(11.))
                .text_color(hsla(colour))
                .child(said)
        });
        let selector = format!("folders.row.{}", item.path);
        let is_viewed = !row.opens && tab.is_viewed(&item.path);
        let opens = row.opens;
        let (click_path, menu_path) = (path.clone(), path.clone());
        div()
            .id(SharedString::from(format!("row-{}", item.path)))
            .debug_selector(move || selector)
            .h(u(25.))
            .w_full()
            .relative()
            .flex()
            .items_center()
            .when(row.left_out, |view| view.opacity(0.5))
            .when(is_viewed, |view| {
                view.child(
                    div()
                        .absolute()
                        .left(u(3.))
                        .h_full()
                        .flex()
                        .items_center()
                        .child(viewed_mark(cx)),
                )
            })
            .when(chosen, |view| view.bg(p.chosen()))
            .when(!chosen, |view| view.hover(move |style| style.bg(p.hover())))
            .when(current, |view| {
                view.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border_1()
                        .border_color(hsla(p.accent).opacity(0.7)),
                )
            })
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.press_folders_row(id, &path, event.modifiers, window, cx);
                }),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.click_folders_row(id, &click_path, opens, event.click_count(), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if let Some(tab) = this.folders_mut(id)
                        && !tab.choice.has(&menu_path)
                    {
                        tab.choice.click(&menu_path, false);
                    }
                    this.folders_menu(id, event.position, window, cx);
                }),
            )
            .children(cells)
            .children(happened)
    }

    /// One side of a row; `dated` is off where three sides leave no room for
    /// the time of the last change.
    fn folders_cell(
        &self,
        row: &Row,
        item: &Item,
        side: usize,
        colour: Hsla,
        dated: bool,
        cx: &App,
    ) -> Div {
        let (name, present) = (item.name.as_str(), item.sides[side].as_ref());
        let p = palette(cx);
        let cell = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .gap(u(4.))
            .pl(u(10. + 14. * row.depth as f32))
            .pr(u(10.))
            .border_r_1()
            .border_color(hsla(p.line));
        let Some(present) = present else {
            return cell.bg(hsla(p.text).opacity(0.03));
        };
        let is_folder = present.kind == Kind::Folder;
        let arrow = super::change_rows::arrow_place(
            row.opens.then_some(row.open),
            format!("folders.arrow.{side}.{name}"),
            cx,
        );
        let icon = if is_folder {
            folder_icon(name, row.open, cx)
        } else {
            file_icon(name, cx)
        };
        let small = |text: String, width: f32| {
            div()
                .w(u(width))
                .flex_none()
                .text_right()
                .text_size(u(11.))
                .text_color(hsla(p.muted))
                .child(text)
        };
        cell.child(arrow)
            .child(icon)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(colour)
                    .child(name.to_string()),
            )
            .child(small(
                if present.unreadable || matches!(row.state, State::Unreadable(_)) {
                    "unreadable".into()
                } else if is_folder {
                    String::new()
                } else {
                    human_size(present.size)
                },
                SIZE,
            ))
            .when(dated, |cell| {
                cell.child(small(
                    present.modified.map(written).unwrap_or_default(),
                    DATE,
                ))
            })
    }

    fn press_folders_row(
        &mut self,
        id: u64,
        path: &Path,
        with: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.folders_mut(id) else {
            return;
        };
        window.focus(&tab.focus.clone(), cx);
        let secondary = with.secondary(cx);
        if with.shift {
            let order: Vec<PathBuf> = tab
                .rows()
                .into_iter()
                .map(|row| PathBuf::from(&tab.compared.items[row.item].path))
                .collect();
            tab.choice.reach(path, &order);
        } else if secondary {
            tab.choice.add(path);
        } else {
            tab.choice.click(path, false);
        }
        cx.notify();
    }

    fn click_folders_row(
        &mut self,
        id: u64,
        path: &Path,
        opens: bool,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = path.to_string_lossy().into_owned();
        let Some(tab) = self.folders_mut(id) else {
            return;
        };
        if opens {
            if !tab.open.remove(&name) {
                tab.open.insert(name);
            }
            cx.notify();
        } else if clicks > 1 {
            self.open_folders_row(id, window, cx);
        }
    }

    /// Two files open as a comparison; a file one side alone has opens.
    pub(super) fn open_folders_row(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.folders(id) else {
            return;
        };
        let Some(item) = tab.picked().first().copied() else {
            return;
        };
        let compared = &tab.compared;
        let files: Vec<PathBuf> = tab
            .shown_sides()
            .into_iter()
            .filter(|side| {
                compared.items[item].sides[*side]
                    .as_ref()
                    .is_some_and(|present| present.kind == Kind::File)
            })
            .map(|side| compared.path_of(item, side))
            .collect();
        match files.as_slice() {
            [one] => self.open(one, false, window, cx),
            [] => {}
            several => {
                let paths = several.to_vec();
                self.act(Act::Compare(paths), window, cx);
            }
        }
    }

    fn folders_menu(
        &mut self,
        id: u64,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.folders(id) else {
            return;
        };
        let picked = tab.picked();
        let compared = &tab.compared;
        let has = |side: usize| {
            picked
                .iter()
                .any(|item| compared.items[*item].sides[side].is_some())
        };
        let act = |act: Act| Box::new(Do(act));
        let sides = tab.shown_sides();
        let mut menu = NativeMenu::new().menu("Compare or open", act(Act::CompareOpen(id)));
        let files = tab.picked_files();
        if !files.is_empty() {
            let is_viewed = files.iter().all(|path| tab.is_viewed(path));
            let stop = |path: String| Stop::Beside { tab: id, path };
            let stops = files.into_iter().map(stop).collect();
            let view = act(Act::View(stops, !is_viewed));
            menu = menu.menu(view_label(is_viewed), view);
        }
        menu = menu.separator();
        for from in &sides {
            for to in &sides {
                if from == to {
                    continue;
                }
                let label = if tab.is_three() {
                    format!("Copy {} to {}", side_name(*from), side_name(*to))
                } else {
                    format!("Copy to {}", side_name(*to))
                };
                menu = menu.menu_with_disabled(
                    label,
                    !has(*from),
                    act(Act::CompareCopy(id, *from, *to)),
                );
            }
        }
        menu = menu.separator();
        for from in &sides {
            for to in &sides {
                if from != to && (!tab.is_three() || *from != BASE) {
                    let label = format!("Make {} like {}", side_name(*to), side_name(*from));
                    menu = menu.menu(label, act(Act::CompareAlike(id, *from, *to, false)));
                }
            }
        }
        menu = menu.separator();
        for side in &sides {
            let label = format!("Delete on {}", side_name(*side));
            menu = menu.menu_with_disabled(label, !has(*side), act(Act::CompareDelete(id, *side)));
        }
        menu = menu.separator();
        for side in &sides {
            let label = format!(
                "Show {} in {}",
                side_name(*side),
                super::tabs::reveal_place()
            );
            menu = menu.menu_with_disabled(label, !has(*side), act(Act::CompareReveal(id, *side)));
        }
        menu.show(at, window, cx);
    }

    /// Copy what is picked from one side onto the other, beside the window.
    pub(super) fn copy_across(&mut self, id: u64, from: usize, to: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.folders(id) else {
            return;
        };
        let items = tab.compared.copying(&tab.picked(), &tab.states, from, to);
        let pairs = self.pairs(id, &items, from, to);
        self.copy_pairs(id, pairs, cx);
    }

    fn pairs(&self, id: u64, items: &[usize], from: usize, to: usize) -> Vec<(PathBuf, PathBuf)> {
        let Some(tab) = self.folders(id) else {
            return Vec::new();
        };
        let compared = &tab.compared;
        items
            .iter()
            .map(|item| (compared.path_of(*item, from), compared.path_of(*item, to)))
            .collect()
    }

    fn copy_pairs(&mut self, id: u64, pairs: Vec<(PathBuf, PathBuf)>, cx: &mut Context<Self>) {
        if pairs.is_empty() {
            return;
        }
        let froms: Vec<PathBuf> = pairs.iter().map(|(from, _)| from.clone()).collect();
        let job = Arc::new(Job::default());
        self.show_slow_work(format!("Copying {}", crate::files::named(&froms)), &job, cx);
        let watched = job.clone();
        let work = cx.background_spawn(async move {
            copying::copy_over(&pairs, &mut |done, of| {
                watched.reach(done, of);
                !watched.is_stopped()
            })
        });
        cx.spawn(async move |this, cx| {
            let carried = work.await;
            let _ = this.update(cx, |this, cx| {
                this.done_working(&job, cx);
                this.tell_refused("copy", carried.refused, cx);
                if carried.stopped {
                    this.notify("Copying was stopped", None, cx);
                }
                this.read_folders(id, cx);
            });
        })
        .detach();
    }

    /// What making a side alike would do, as a question that lists it.
    pub(super) fn ask_alike(
        &self,
        id: u64,
        from: usize,
        to: usize,
        whole: bool,
    ) -> Option<Question> {
        let tab = self.folders(id)?;
        let items = tab.alike_items(whole);
        let (copy, delete) = tab.compared.alike(&items, &tab.states, from, to);
        let line = |kind: &str, item: &usize| format!("{kind} {}", tab.compared.items[*item].path);
        let mut lines: Vec<String> = copy.iter().map(|item| line("copy", item)).collect();
        lines.extend(delete.iter().map(|item| line("delete", item)));
        let text = if lines.is_empty() {
            format!("{} is like {} already.", side_name(to), side_name(from))
        } else {
            format!(
                "{} files or folders are copied and {} deleted on {}. What is replaced or deleted goes to the {} first.",
                copy.len(),
                delete.len(),
                side_name(to),
                super::act::trash_name()
            )
        };
        Some(Question {
            title: format!("Make {} like {}", side_name(to), side_name(from)),
            text,
            items: lines,
            accept: "Make alike",
            typed: None,
            danger: true,
            tick: None,
            other: None,
            then: Act::CompareAlikeNow(id, from, to, whole),
        })
    }

    pub(super) fn make_alike(
        &mut self,
        id: u64,
        from: usize,
        to: usize,
        whole: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.folders(id) else {
            return;
        };
        let items = tab.alike_items(whole);
        let (copy, delete) = tab.compared.alike(&items, &tab.states, from, to);
        let doomed: Vec<PathBuf> = delete
            .iter()
            .map(|item| tab.compared.path_of(*item, to))
            .collect();
        let pairs = self.pairs(id, &copy, from, to);
        // On a volume that takes `README.md` and `Readme.md` for one name, the
        // file a copy goes to can be one that is to be deleted: it stays, and
        // the copy writes over it.
        let doomed: Vec<PathBuf> = doomed
            .into_iter()
            .filter(|path| {
                let is_written = |(_, to): &(PathBuf, PathBuf)| {
                    same_file::is_same_file(path, to).unwrap_or(false)
                };
                !pairs.iter().any(is_written)
            })
            .collect();
        if !doomed.is_empty() {
            self.delete(doomed, cx);
        }
        self.copy_pairs(id, pairs, cx);
    }

    /// The picked items of a side, for deleting and showing them.
    pub(super) fn picked_on(&self, id: u64, side: usize) -> Vec<PathBuf> {
        let Some(tab) = self.folders(id) else {
            return Vec::new();
        };
        tab.picked()
            .into_iter()
            .filter(|item| tab.compared.items[*item].sides[side].is_some())
            .map(|item| tab.compared.path_of(item, side))
            .collect()
    }

    pub(super) fn open_picked(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.open_folders_row(id, window, cx);
    }

    /// Compare the files of a row in place of the ones compared before it, on
    /// the way from file to file.
    pub(super) fn open_beside(
        &mut self,
        id: u64,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.folders_mut(id) else {
            return;
        };
        let Some(item) = tab.compared.find(path) else {
            return;
        };
        for folder in tab.compared.above(item) {
            tab.open.insert(folder);
        }
        tab.choice.go(Path::new(path));
        if let Some(index) = tab.rows().iter().position(|row| row.item == item) {
            tab.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        }
        let files: Vec<PathBuf> = (0..tab.sides.len())
            .filter(|side| tab.compared.items[item].sides[*side].is_some())
            .map(|side| tab.compared.path_of(item, side))
            .collect();
        let is_list = self.active_folders() == Some(id);
        match files.as_slice() {
            // From the list one only goes to the next row.
            _ if is_list => cx.notify(),
            [] => {}
            [one] => self.open(one, true, window, cx),
            _ => self.compare_files(files, true, window, cx),
        }
    }

    /// To the next file that differs, opening the folders above it.
    pub(super) fn turn_folders(&mut self, id: u64, forward: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.folders_mut(id) else {
            return;
        };
        let differences = tab.compared.differences(&tab.states);
        if differences.is_empty() {
            return;
        }
        let now = tab
            .choice
            .current()
            .and_then(|path| tab.compared.find(&path.to_string_lossy()));
        let at = now.and_then(|now| differences.iter().position(|item| *item == now));
        let next = match (at, forward) {
            (Some(at), true) => (at + 1) % differences.len(),
            (Some(at), false) => (at + differences.len() - 1) % differences.len(),
            (None, true) => 0,
            (None, false) => differences.len() - 1,
        };
        let item = differences[next];
        for folder in tab.compared.above(item) {
            tab.open.insert(folder);
        }
        let path = PathBuf::from(&tab.compared.items[item].path);
        tab.choice.go(&path);
        if let Some(index) = tab.rows().iter().position(|row| row.item == item) {
            tab.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    /// `Alt+Right` and `Alt+Left` in the comparison in front.
    pub(super) fn copy_in_comparison(&mut self, rightward: bool, cx: &mut Context<Self>) {
        let (from, to) = if rightward {
            (LEFT, RIGHT)
        } else {
            (RIGHT, LEFT)
        };
        if let Some(id) = self.active_folders() {
            self.copy_across(id, from, to, cx);
        }
    }

    /// The comparison of folders in front, by the number of its tab.
    pub(super) fn active_folders(&self) -> Option<u64> {
        let tab = self.active_tab()?;
        matches!(tab.content, Content::Folders(_)).then_some(tab.id)
    }

    fn save_folders_patch(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.folders(id) else {
            return;
        };
        let (compared, states) = (tab.compared.clone(), tab.states.clone());
        let folder = tab.sides[LEFT].parent().map(Path::to_path_buf);
        // Every file that differs is read: not on the way of the window.
        let making = cx.background_spawn(async move { compared.patch(&states) });
        cx.spawn_in(window, async move |this, cx| {
            let patch = making.await;
            let named =
                |paths: &[String]| listed(&paths.iter().map(PathBuf::from).collect::<Vec<_>>());
            let _ = this.update_in(cx, |this, window, cx| {
                if !patch.unread.is_empty() {
                    let said =
                        format!("Couldn't read {}: no patch was saved", named(&patch.unread));
                    this.notify(said, None, cx);
                    return;
                }
                let note = (!patch.large.is_empty())
                    .then(|| format!("too large to be in it: {}", named(&patch.large)));
                this.save_patch(patch.bytes, folder, note, window, cx);
            });
        })
        .detach();
    }

    /// Ask where a patch goes and write it there. `note` says what it leaves
    /// out.
    pub(super) fn save_patch(
        &mut self,
        patch: Vec<u8>,
        folder: Option<PathBuf>,
        note: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let asking = super::files::ask(super::files::Asked::Place, folder, "changes.patch", window);
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = asking.await else {
                return;
            };
            let written = std::fs::write(&path, patch);
            let saved = match note {
                Some(note) => format!("Saved as {}; {note}", name_of(&path)),
                None => format!("Saved as {}", name_of(&path)),
            };
            let _ = this.update(cx, |this, cx| match written {
                Ok(()) => this.notify(saved, None, cx),
                Err(e) => this.notify(
                    format!(
                        "Couldn't save the patch: {}",
                        crate::files::disk::reason(&e)
                    ),
                    None,
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Left and right change places, in a tab of their own.
    fn swap_folders(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut sides) = self.folders(id).map(|tab| tab.sides.clone()) else {
            return;
        };
        sides.swap(LEFT, RIGHT);
        self.close_now(&[id], window, cx);
        self.compare_folders(sides, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn the_filters_say_which_rows_are_shown() {
        let shows = Shows::default();
        assert!(!shows.wants(&State::Same) && shows.wants(&State::Pending));
        assert!(shows.wants(&State::Different) && shows.wants(&State::Only(RIGHT)));
        let shows = Shows {
            only: [false, true],
            ..Shows::default()
        };
        assert!(!shows.wants(&State::Only(LEFT)) && shows.wants(&State::Only(RIGHT)));
        assert_eq!(side_name(BASE), "the base");
        assert!(written(SystemTime::UNIX_EPOCH).contains("1970"));
    }
}

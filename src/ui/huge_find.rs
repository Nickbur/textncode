//! Finding and replacing in a file that is read in parts (spec 3.5). The
//! search goes through the whole file in the background, from what is on the
//! screen on, and the count grows while it does.

use super::dialogs::{Dialog, Question};
use super::huge_editor::{HugeEditor, MOST_CARETS, Marks};
use super::huge_tab::{Busy, HugeTab};
use super::{Workbench, act::Act};
use crate::files::{counted, grouped};
use crate::huge::document::{Selection, Text};
use crate::huge::pieces::Change;
use crate::huge::search;
use crate::text::matcher::{self, Query};
use gpui_kit::*;
use regex::Regex;
use std::ops::{ControlFlow, Range};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// More matches than this are only counted.
const KEPT: usize = 1_000_000;

/// How often the count is drawn again while it grows.
const LOOK: Duration = Duration::from_millis(100);

/// After a change of the text the search waits for the next one.
const PAUSE: Duration = Duration::from_millis(300);

/// A search through the whole text, shared with the thread that does it.
#[derive(Debug, Default)]
struct Run {
    is_stopped: AtomicBool,
    is_done: AtomicBool,
    count: AtomicU64,
    /// How much of the text was looked through.
    read: AtomicU64,
    /// The matches from where the search began, and those before that place.
    places: Mutex<[Vec<Range<u64>>; 2]>,
    marks: Arc<Marks>,
}

impl Run {
    fn places(&self) -> MutexGuard<'_, [Vec<Range<u64>>; 2]> {
        self.places
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Look through the text from `origin` to the end, and then what is before
    /// it.
    fn go(&self, text: &Text, regex: &Regex, within: Range<u64>, origin: u64) {
        let origin = origin.clamp(within.start, within.end);
        let sides = [(0, origin..within.end), (1, within.start..origin)];
        for (side, range) in sides {
            let before = self.read.load(Ordering::Relaxed);
            let start = range.start;
            let mut found = Vec::new();
            let searched = search::each_match(text, regex, range, |hit, reached| {
                if let Some(hit) = hit {
                    self.count.fetch_add(1, Ordering::Relaxed);
                    self.marks.set(hit.range.start, text.len());
                    found.push(hit.range);
                    return ControlFlow::Continue(());
                }
                self.keep(side, &mut found);
                self.read.store(before + reached - start, Ordering::Relaxed);
                if self.is_stopped.load(Ordering::Relaxed) {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            });
            self.keep(side, &mut found);
            if let Err(e) = searched {
                log::warn!("the search ended early: {e}");
                return;
            }
            if self.is_stopped.load(Ordering::Relaxed) {
                return;
            }
        }
        self.is_done.store(true, Ordering::Release);
    }

    fn keep(&self, side: usize, found: &mut Vec<Range<u64>>) {
        let mut places = self.places();
        let room = KEPT.saturating_sub(places[0].len() + places[1].len());
        found.truncate(room);
        places[side].append(found);
    }

    /// Every match is known by its place.
    fn knows_all(&self) -> bool {
        self.is_done.load(Ordering::Acquire) && self.count.load(Ordering::Relaxed) <= KEPT as u64
    }

    /// The number of a match, from 0.
    fn rank(&self, hit: &Range<u64>) -> Option<usize> {
        let [after, before] = &*self.places();
        let at = |places: &[Range<u64>]| {
            places
                .binary_search_by_key(&hit.start, |place| place.start)
                .ok()
        };
        at(before).or_else(|| Some(before.len() + at(after)?))
    }

    /// The next match from a place on, or the last one before it; at an end of
    /// the text it goes on at the other.
    fn nearest(&self, at: u64, forward: bool) -> Option<Range<u64>> {
        let [after, before] = &*self.places();
        let count = before.len() + after.len();
        let get = |index: usize| {
            before
                .get(index)
                .or_else(|| after.get(index - before.len()))
        };
        let is_before = |place: &Range<u64>| place.start < at;
        let next = before.partition_point(is_before) + after.partition_point(is_before);
        let index = if forward {
            next.checked_rem(count)?
        } else {
            (next + count).checked_sub(1)?.checked_rem(count)?
        };
        get(index).cloned()
    }
}

/// What the find bar shows of a file that is read in parts.
#[derive(Default)]
pub(crate) struct Hunt {
    run: Option<Arc<Run>>,
    /// Stops the way to the next match when another one is wanted.
    way: Arc<AtomicBool>,
    /// Replacements that wait for a yes.
    ready: Option<Ready>,
}

struct Ready {
    version: u64,
    changes: Vec<Change>,
    text: Text,
}

impl Hunt {
    pub fn stop(&mut self) {
        if let Some(run) = self.run.take() {
            run.is_stopped.store(true, Ordering::Relaxed);
        }
        self.way.store(true, Ordering::Relaxed);
        self.ready = None;
    }
}

impl Drop for Hunt {
    fn drop(&mut self) {
        self.stop();
    }
}

impl HugeTab {
    /// "12 of 3,456", or how far the search is.
    pub(super) fn found(&self, cx: &App) -> String {
        let Some(run) = &self.hunt.run else {
            return String::new();
        };
        let editor = self.editor.read(cx);
        let count = run.count.load(Ordering::Relaxed) as usize;
        if !run.is_done.load(Ordering::Acquire) {
            let length = editor.text().len().max(1);
            let share = run.read.load(Ordering::Relaxed) as f64 / length as f64;
            return format!(
                "{} found, {}%",
                grouped(count),
                (share * 100.).min(99.) as u32
            );
        }
        if count == 0 {
            return "No matches".into();
        }
        let rank = editor.hit.as_ref().filter(|_| run.knows_all());
        match rank.and_then(|hit| run.rank(hit)) {
            Some(rank) => format!("{} of {}", grouped(rank + 1), grouped(count)),
            None => format!("{} found", grouped(count)),
        }
    }

    /// The search is through and there is nothing.
    pub(super) fn found_nothing(&self) -> bool {
        self.hunt.run.as_ref().is_some_and(|run| {
            run.is_done.load(Ordering::Acquire) && run.count.load(Ordering::Relaxed) == 0
        })
    }
}

impl Workbench {
    fn far_query(&self, cx: &App) -> Option<(Query, Regex)> {
        let query = self.find.asked(cx);
        let regex = query.compile().ok().filter(|_| !query.text.is_empty())?;
        Some((query, regex))
    }

    /// The words to look for and the part of the text to look in, from what is
    /// selected.
    pub(super) fn chosen_far(&self, cx: &App) -> Option<(Range<u64>, String)> {
        let editor = self.huge()?.editor.read(cx);
        let range = editor.main().range();
        let text = editor.text();
        let is_inside = text.line_at(range.start).end >= range.end;
        // Nobody looks for a whole line of any length.
        let is_word = is_inside && range.end - range.start < 10_000;
        let chosen = if is_word {
            text.read(range.clone())
        } else {
            String::new()
        };
        Some((range, chosen))
    }

    /// Look for the matches in the active tab.
    pub(super) fn hunt(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active_tab().map(|tab| tab.id) else {
            return;
        };
        let query = self.find.asked(cx);
        self.find.wrong = None;
        let regex = if query.text.is_empty() {
            None
        } else {
            match query.compile() {
                Ok(regex) => Some(regex),
                Err(why) => {
                    self.find.wrong = Some(why);
                    None
                }
            }
        };
        let within = self.find.within.clone();
        let within = within.map(|range| range.start as u64..range.end as u64);
        let Some(huge) = self.huge_tab_mut(id) else {
            return;
        };
        huge.hunt.stop();
        let (text, origin) = huge.editor.update(cx, |editor, cx| {
            editor.wanted = regex.clone();
            editor.within = within.clone();
            (editor.hit, editor.marks) = (None, None);
            cx.notify();
            (editor.text().clone(), editor.top)
        });
        cx.notify();
        let Some(regex) = regex else {
            return;
        };
        let run = Arc::new(Run::default());
        huge.hunt.run = Some(run.clone());
        huge.editor
            .update(cx, |editor, _| editor.marks = Some(run.marks.clone()));
        let within = within.map_or(0..text.len(), |range| {
            range.start.min(text.len())..range.end.min(text.len())
        });
        cx.background_spawn({
            let run = run.clone();
            async move { run.go(&text, &regex, within, origin) }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK).await;
                let is_done = run.is_done.load(Ordering::Acquire);
                let is_seen = this.update(cx, |_, cx| cx.notify()).is_ok();
                if is_done || !is_seen || run.is_stopped.load(Ordering::Relaxed) {
                    return;
                }
            }
        })
        .detach();
    }

    /// The text changed under an open find bar.
    pub(super) fn hunt_again(&mut self, id: u64, cx: &mut Context<Self>) {
        let is_shown = self.find.open && self.active_tab().is_some_and(|tab| tab.id == id);
        let Some(huge) = self.huge_tab_mut(id) else {
            return;
        };
        huge.hunt.stop();
        huge.editor.update(cx, |editor, _| {
            (editor.hit, editor.marks) = (None, None);
        });
        if !is_shown {
            return;
        }
        let version = huge.editor.read(cx).document.version();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let _ = this.update(cx, |this, cx| {
                let still = this.find.open
                    && this.active_tab().is_some_and(|tab| tab.id == id)
                    && this.huge_tab(id).is_some_and(|huge| {
                        huge.hunt.run.is_none()
                            && huge.editor.read(cx).document.version() == version
                    });
                if still {
                    this.hunt(cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn end_hunt(&mut self, cx: &mut Context<Self>) {
        for huge in self.tabs_mut().filter_map(super::tabs::Tab::huge_tab_mut) {
            huge.hunt.stop();
            huge.editor.update(cx, |editor, cx| {
                (editor.wanted, editor.within) = (None, None);
                (editor.hit, editor.marks) = (None, None);
                cx.notify();
            });
        }
    }

    /// Go to the next match or the one before. `here` counts one that begins at
    /// the caret as the next.
    pub(super) fn step_far(&mut self, forward: bool, here: bool, cx: &mut Context<Self>) {
        let Some((_, regex)) = self.far_query(cx) else {
            return;
        };
        let Some(huge) = self.huge_mut() else {
            return;
        };
        let editor = huge.editor.clone();
        let (text, at, within) = {
            let editor = editor.read(cx);
            let range = editor.main().range();
            let at = if forward && !here {
                range.end
            } else {
                range.start
            };
            let within = editor.within.clone().unwrap_or(0..editor.text().len());
            (editor.text().clone(), at, within)
        };
        huge.hunt.way.store(true, Ordering::Relaxed);
        let known = huge.hunt.run.as_ref().filter(|run| run.knows_all());
        if let Some(run) = known {
            let hit = run.nearest(at, forward);
            editor.update(cx, |editor, cx| editor.show_hit(hit, cx));
            cx.notify();
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        huge.hunt.way = stop.clone();
        let version = editor.read(cx).document.version();
        let looking = cx.background_spawn({
            let stop = stop.clone();
            async move {
                let is_stopped = || stop.load(Ordering::Relaxed);
                search::nearest(&text, &regex, within, at, forward, is_stopped)
            }
        });
        cx.spawn(async move |this, cx| {
            let found = looking.await;
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let hit = found.unwrap_or_else(|e| {
                log::warn!("the search ended early: {e}");
                None
            });
            editor.update(cx, |editor, cx| {
                if editor.document.version() == version {
                    editor.show_hit(hit, cx);
                }
            });
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    pub(super) fn replace_one_far(&mut self, cx: &mut Context<Self>) {
        let Some((query, regex)) = self.far_query(cx) else {
            return;
        };
        let with = self.find.with.read(cx).value();
        let Some(editor) = self.huge().map(|huge| huge.editor.clone()) else {
            return;
        };
        let Some(hit) = editor.read(cx).hit.clone() else {
            return self.step_far(true, true, cx);
        };
        let new = {
            // What a group or an anchor needs stands around the match.
            let text = editor.read(cx).text();
            let line = text.line_at(hit.start);
            let from = text.floor(hit.start.saturating_sub(10_000)).max(line.start);
            let to = text.floor(hit.end + 10_000);
            let inside = (hit.start - from) as usize..(hit.end - from) as usize;
            matcher::replacement(&query, &regex, &text.read(from..to), &inside, &with)
        };
        editor.update(cx, |editor, cx| editor.replace(hit, &new, cx));
        self.step_far(true, true, cx);
    }

    /// Work out every replacement in the background, and ask then (spec 3.5).
    pub(super) fn replace_far(&mut self, cx: &mut Context<Self>) {
        let Some((query, _)) = self.far_query(cx) else {
            return;
        };
        let with = self.find.with.read(cx).value().to_string();
        let Some(id) = self.active_tab().map(|tab| tab.id) else {
            return;
        };
        let Some(huge) = self.huge_tab_mut(id).filter(|huge| huge.busy.is_none()) else {
            return;
        };
        huge.busy = Some(Busy::Replacing);
        let name = huge.name.clone();
        let (text, within, version) = huge.editor.update(cx, |editor, _| {
            editor.is_locked = true;
            let within = editor.within.clone().unwrap_or(0..editor.text().len());
            (editor.text().clone(), within, editor.document.version())
        });
        let job = self.begin_working(format!("Replacing in {name}"), cx);
        let replacing = cx.background_spawn({
            let job = job.clone();
            async move {
                let end = within.end;
                let changes = search::replacements(&text, &query, within, &with, |reached| {
                    job.reach(reached, end);
                    !job.is_stopped()
                })?;
                std::io::Result::Ok(changes.map(|changes| {
                    let text = text.changed(&changes);
                    Ready {
                        version,
                        changes,
                        text,
                    }
                }))
            }
        });
        cx.spawn(async move |this, cx| {
            let ready = replacing.await;
            let _ = this.update(cx, |this, cx| {
                this.done_working(&job, cx);
                this.ask_then_replace(id, ready, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn ask_then_replace(
        &mut self,
        id: u64,
        ready: std::io::Result<Option<Ready>>,
        cx: &mut Context<Self>,
    ) {
        let Some(huge) = self.huge_tab_mut(id) else {
            return;
        };
        huge.busy = None;
        huge.editor.update(cx, |editor, _| editor.is_locked = false);
        let ready = match ready {
            Ok(Some(ready)) => ready,
            Ok(None) => return cx.notify(),
            Err(e) => {
                let why = crate::files::disk::reason(&e);
                self.notify(format!("Couldn't replace: {why}"), None, cx);
                return;
            }
        };
        let count = ready.changes.len();
        if count == 0 {
            self.notify("No matches", None, cx);
            return;
        }
        let name = huge.name.clone();
        huge.hunt.ready = Some(ready);
        let matches = counted(count, "match", "matches");
        let with = self.find.with.read(cx).value();
        let (text, accept) = if with.is_empty() {
            (format!("Delete {matches} in {name}?"), "Delete")
        } else {
            (
                format!("Replace {matches} in {name} with \"{with}\"?"),
                "Replace",
            )
        };
        let question = Question {
            title: "Replace all".into(),
            text,
            items: Vec::new(),
            accept,
            typed: None,
            danger: false,
            tick: None,
            other: None,
            then: Act::ReplaceFar(id),
        };
        self.show_dialog(Dialog::Ask(Box::new(question)), cx);
    }

    /// The answer was yes.
    pub(super) fn replace_now(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(huge) = self.huge_tab_mut(id) else {
            return;
        };
        let version = huge.editor.read(cx).document.version();
        let Some(ready) = huge.hunt.ready.take().filter(|r| r.version == version) else {
            return;
        };
        let count = ready.changes.len();
        huge.editor.update(cx, |editor, cx| {
            editor.adopt(ready.changes, ready.text, cx);
        });
        self.find.within = None;
        let places = counted(count, "place", "places");
        self.notify(format!("Replaced in {places}"), None, cx);
    }

    /// Every match becomes a cursor, as many as can be followed.
    pub(super) fn select_matches_far(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, regex)) = self.far_query(cx) else {
            return;
        };
        self.cursors_at(regex, true, window, cx);
    }

    /// The word at the caret, and each next place it stands in.
    pub(super) fn add_next_far(&mut self, skip: bool, _: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.huge().map(|huge| huge.editor.clone()) else {
            return;
        };
        let state = editor.read(cx);
        let last = state.main().range();
        if last.is_empty() {
            let word = state.chosen_word();
            return editor.update(cx, |editor, cx| editor.select_range(word, cx));
        }
        let Some(regex) = same(state, &last) else {
            return;
        };
        let (text, version) = (state.text().clone(), state.document.version());
        let before = state.selections.clone();
        let looking = cx.background_spawn(async move {
            let whole = 0..text.len();
            search::nearest(&text, &regex, whole, last.end, true, || false)
        });
        cx.spawn(async move |_, cx| {
            let Ok(Some(next)) = looking.await else {
                return;
            };
            editor.update(cx, |editor, cx| {
                if editor.document.version() == version && editor.selections == before {
                    editor.add_selection(next, skip, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn add_all_far(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.huge().map(|huge| huge.editor.read(cx)) else {
            return;
        };
        if let Some(regex) = same(editor, &editor.chosen_word()) {
            self.cursors_at(regex, false, window, cx);
        }
    }

    fn cursors_at(
        &mut self,
        regex: Regex,
        closes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.huge().map(|huge| huge.editor.clone()) else {
            return;
        };
        let (text, within, version) = {
            let editor = editor.read(cx);
            let within = editor.within.clone().unwrap_or(0..editor.text().len());
            (editor.text().clone(), within, editor.document.version())
        };
        let looking = cx.background_spawn(async move {
            let mut found = Vec::new();
            let searched = search::each_match(&text, &regex, within, |hit, _| {
                found.extend(hit.map(|hit| Selection {
                    anchor: hit.range.start,
                    head: hit.range.end,
                }));
                if found.len() > MOST_CARETS {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            });
            searched.map(|()| found)
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(found) = looking.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if found.len() > MOST_CARETS {
                    let most = grouped(MOST_CARETS);
                    this.notify(
                        format!("There are more than {most} matches; Replace all changes them"),
                        None,
                        cx,
                    );
                    return;
                }
                if found.is_empty() || editor.read(cx).document.version() != version {
                    return;
                }
                editor.update(cx, |editor, cx| editor.select(found, cx));
                if closes {
                    this.close_find(window, cx);
                }
            });
        })
        .detach();
    }
}

/// What finds the same words again, in the same case.
fn same(editor: &HugeEditor, range: &Range<u64>) -> Option<Regex> {
    /// Longer than this nothing is looked for word by word.
    const LONGEST: u64 = 10_000;
    if range.is_empty() || range.end - range.start > LONGEST {
        return None;
    }
    let query = Query {
        text: editor.text().read(range.clone()),
        case: true,
        word: false,
        regex: false,
    };
    query.compile().ok()
}

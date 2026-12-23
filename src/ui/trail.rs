//! The way of the caret through the files, back and forward (spec 4.8).

use super::tabs::Target;
use super::{Workbench, editing};
use gpui_kit::component::input::EditorState;
use gpui_kit::*;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Places nearer than this to each other are one: typing goes from line to
/// line.
const NEAR: usize = 10;
/// Whoever leaves a place sooner has only come by.
const REST: Duration = Duration::from_millis(800);
const MOST: usize = 60;
/// A file that takes longer to open is not waited for.
const PATIENCE: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Spot {
    /// A text without a file is known by its tab.
    pub path: Option<PathBuf>,
    pub tab: u64,
    /// From 0.
    pub line: usize,
    /// Bytes in the line.
    pub column: usize,
}

impl Spot {
    fn is_near(&self, other: &Spot) -> bool {
        self.is_in_file_of(other) && self.line.abs_diff(other.line) < NEAR
    }

    fn is_in_file_of(&self, other: &Spot) -> bool {
        match (&self.path, &other.path) {
            (Some(a), Some(b)) => a == b,
            (None, None) => self.tab == other.tab,
            _ => false,
        }
    }
}

/// The places in the order they were visited, and the one the caret is at.
#[derive(Default)]
pub(crate) struct Trail {
    spots: Vec<Spot>,
    at: usize,
    since: Option<Instant>,
    /// On the way to a place, which has to be opened first: where the caret is
    /// until then is no place of its own.
    going: Option<(Spot, Instant)>,
    /// The next place is a jump: the one before it is kept, however short the
    /// stay was.
    jumps: bool,
}

impl Trail {
    /// The caret stands somewhere.
    pub fn stands(&mut self, spot: Spot, now: Instant) {
        if let Some((there, since)) = &self.going {
            let is_there = spot.is_near(there);
            if !is_there && now.duration_since(*since) < PATIENCE {
                return;
            }
            self.going = None;
        }
        let rested = self
            .since
            .is_none_or(|since| now.duration_since(since) >= REST);
        let Some(here) = self.spots.get_mut(self.at) else {
            self.spots.push(spot);
            self.since = Some(now);
            return;
        };
        if here.is_near(&spot) {
            *here = spot;
            return;
        }
        self.since = Some(now);
        if !std::mem::take(&mut self.jumps) && !rested {
            *here = spot;
            // Two places that became neighbours can be the same one.
            if self.at > 0 && self.spots[self.at - 1].is_near(&self.spots[self.at]) {
                self.spots.remove(self.at);
                self.at -= 1;
            }
            return;
        }
        // Going on from here leaves the way that was gone back.
        self.spots.truncate(self.at + 1);
        self.spots.push(spot);
        if self.spots.len() > MOST {
            self.spots.remove(0);
        }
        self.at = self.spots.len() - 1;
    }

    pub fn is_about_to_jump(&mut self) {
        self.jumps = true;
    }

    /// The next place in a direction, when there is one.
    pub fn go(&mut self, forward: bool, now: Instant) -> Option<Spot> {
        let next = if forward {
            self.at + 1
        } else {
            self.at.checked_sub(1)?
        };
        let spot = self.spots.get(next)?.clone();
        self.at = next;
        // Whoever goes on from here at once came by on purpose.
        self.since = now.checked_sub(REST);
        self.going = Some((spot.clone(), now));
        Some(spot)
    }

    /// A place that is not there any more.
    pub fn drop_here(&mut self, forward: bool) {
        self.spots.remove(self.at);
        self.going = None;
        if forward {
            self.at = self.at.saturating_sub(1);
        }
    }

    /// A file has another name.
    pub fn moved(&mut self, old: &std::path::Path, new: &std::path::Path) {
        for path in self.spots.iter_mut().filter_map(|spot| spot.path.as_mut()) {
            if let Ok(inside) = path.strip_prefix(old) {
                *path = if inside.as_os_str().is_empty() {
                    new.to_path_buf()
                } else {
                    new.join(inside)
                };
            }
        }
    }
}

impl Workbench {
    /// Note where the caret of the active text is.
    pub(super) fn note_spot(&mut self, cx: &App) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let super::tabs::Content::Text(text) = &tab.content else {
            return;
        };
        let (line, column) = place_of(&text.editor, cx);
        let spot = Spot {
            path: text.path.clone(),
            tab: tab.id,
            line,
            column,
        };
        self.trail.stands(spot, Instant::now());
    }

    /// To the place the caret was at before, or back again.
    pub(super) fn walk(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.note_spot(cx);
        while let Some(spot) = self.trail.go(forward, Instant::now()) {
            let target = Target {
                line: spot.line,
                columns: spot.column..spot.column,
            };
            match &spot.path {
                Some(path) if path.is_file() => {
                    let path = path.clone();
                    self.open_at(&path, true, Some(target), window, cx);
                    return;
                }
                None if self.tab(spot.tab).is_some() => {
                    self.show_tab(spot.tab, window, cx);
                    self.go_to(Some(target), window, cx);
                    return;
                }
                _ => self.trail.drop_here(forward),
            }
        }
    }
}

fn place_of(editor: &Entity<EditorState>, cx: &App) -> (usize, usize) {
    let editor = editor.read(cx);
    editing::line_and_column(editor.text(), editor.cursor())
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    fn spot(file: &str, line: usize) -> Spot {
        Spot {
            path: Some(file.into()),
            tab: 1,
            line,
            column: 0,
        }
    }

    struct Walk(Trail, Instant);

    impl Walk {
        fn new() -> Walk {
            Walk(Trail::default(), Instant::now())
        }

        fn after(&mut self, milliseconds: u64, file: &str, line: usize) {
            self.1 += Duration::from_millis(milliseconds);
            self.0.stands(spot(file, line), self.1);
        }

        /// Go, and get there.
        fn go(&mut self, forward: bool) -> Option<(String, usize)> {
            let spot = self.0.go(forward, self.1)?;
            self.0.stands(spot.clone(), self.1);
            Some((spot.path?.display().to_string(), spot.line))
        }
    }

    #[test]
    fn the_way_to_a_place_is_no_place() {
        let mut walk = Walk::new();
        walk.after(0, "a", 0);
        walk.after(2000, "b", 0);
        walk.0.go(false, walk.1).unwrap();
        // The file was left at another line, and the caret goes on from there.
        walk.after(10, "a", 90);
        walk.after(10, "a", 0);
        assert_eq!(walk.go(true), at("b", 0));
        // A file that never opened is given up.
        walk.0.go(false, walk.1).unwrap();
        walk.after(4000, "c", 0);
        assert_eq!(walk.go(false), at("a", 0));
    }

    fn at(file: &str, line: usize) -> Option<(String, usize)> {
        Some((file.to_string(), line))
    }

    #[test]
    fn one_goes_back_over_the_places_one_stayed_at() {
        let mut walk = Walk::new();
        walk.after(0, "a", 0);
        walk.after(2000, "a", 4);
        walk.after(2000, "a", 300);
        walk.after(2000, "b", 7);
        assert_eq!(walk.go(false), at("a", 300));
        assert_eq!(walk.go(false), at("a", 4), "typing took it along");
        assert_eq!(walk.go(false), None);
        assert_eq!(walk.go(true), at("a", 300));
        // Another way from here on.
        walk.after(2000, "c", 1);
        assert_eq!(walk.go(true), None);
        assert_eq!(walk.go(false), at("a", 300));
    }

    #[test]
    fn places_one_only_came_by_are_left_out() {
        let mut walk = Walk::new();
        walk.after(0, "a", 0);
        for page in 1..9 {
            walk.after(if page == 1 { 2000 } else { 100 }, "a", page * 40);
        }
        assert_eq!(walk.go(false), at("a", 0));
        assert_eq!(walk.go(true), at("a", 320));
        // A jump keeps where it came from, however soon.
        walk.after(2000, "b", 5);
        walk.0.is_about_to_jump();
        walk.after(10, "c", 5);
        assert_eq!(walk.go(false), at("b", 5));
        // Down and up again is no way at all.
        let mut walk = Walk::new();
        walk.after(0, "a", 0);
        walk.after(2000, "a", 40);
        walk.after(100, "a", 3);
        assert_eq!(walk.go(false), None);
    }

    #[test]
    fn files_that_moved_are_followed_and_old_places_go() {
        let mut walk = Walk::new();
        for number in 0..MOST + 5 {
            walk.after(2000, &format!("in/{number}"), 0);
        }
        assert_eq!(walk.0.spots.len(), MOST);
        walk.0.moved("in".as_ref(), "out".as_ref());
        let (file, _) = walk.go(false).unwrap();
        assert!(file.starts_with("out"), "{file}");
        walk.0.drop_here(false);
        assert_eq!(walk.0.spots.len(), MOST - 1);
        let mut untitled = spot("a", 0);
        untitled.path = None;
        assert!(!untitled.is_near(&spot("a", 0)));
        assert!(untitled.is_near(&untitled.clone()));
    }
}

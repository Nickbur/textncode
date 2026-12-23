//! Several windows at once, each with a folder of its own (spec 2.2): which of
//! them takes what another launch, Explorer or Finder hands over, and how all of
//! them quit together.

use super::dialogs::{Dialog, Leave};
use super::{Workbench, config, open_window, settings_window, workbenches};
use crate::instance::{Waiter, Wish};
use gpui_kit::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

/// The window that was used last. While another program is in front, none of
/// ours is active.
struct Front(WeakEntity<Workbench>);

impl Global for Front {}

/// A file that has no tab by then gets none.
const TO_OPEN: Duration = Duration::from_secs(60);

/// How long what other launches ask for waits for a window that can't be
/// reached: as long as a second launch waits to be heard (`instance::claim`).
const HOLD: Duration = Duration::from_secs(10);

/// Whether every window can be reached now. While the system holds one (the
/// menu of its window, or a drag of its frame on Windows) it can't be changed,
/// and [`workbenches`] passes it over: a file would open in a new window, and
/// a quit wouldn't ask about that window's unsaved text.
pub fn all_reachable(cx: &mut App) -> bool {
    cx.windows()
        .into_iter()
        .all(|window| window.update(cx, |_, _, _| ()).is_ok())
}

/// What other launches ask for waits while a window can't be reached: their
/// requests stay on the disk until the next look. Never for longer than
/// [`HOLD`], so a window that stays held up stops nothing for good.
#[derive(Debug, Default)]
pub struct Holding(Option<std::time::Instant>);

impl Holding {
    /// Whether to leave what came for the next look.
    pub fn waits(&mut self, is_reachable: bool, now: std::time::Instant) -> bool {
        if is_reachable {
            self.0 = None;
            return false;
        }
        let since = *self.0.get_or_insert(now);
        now.duration_since(since) < HOLD
    }
}

/// Files another launch waits for, until their tabs are there. Which window
/// takes a file is decided later, and reading it takes a moment.
#[derive(Default)]
struct Awaited(HashMap<PathBuf, Vec<Rc<Waiter>>>);

impl Global for Awaited {}

/// The launch behind `token` goes on when the tabs of these files are closed.
pub fn expect(paths: &[PathBuf], token: Option<PathBuf>, cx: &mut App) {
    let Some(waiter) = token.map(Waiter::new) else {
        return;
    };
    for path in paths.iter().filter(|path| !path.is_dir()) {
        await_file(path, vec![waiter.clone()], cx);
    }
    // The window may be closed before the file has its tab.
    let waiter = Rc::downgrade(&waiter);
    cx.spawn(async move |cx| {
        cx.background_executor().timer(TO_OPEN).await;
        cx.update(|cx| {
            for waiters in cx.default_global::<Awaited>().0.values_mut() {
                waiters.retain(|known| !std::ptr::eq(Rc::as_ptr(known), waiter.as_ptr()));
            }
        });
    })
    .detach();
}

pub(super) fn await_file(path: &Path, waiters: Vec<Rc<Waiter>>, cx: &mut App) {
    let awaited = cx.default_global::<Awaited>();
    awaited
        .0
        .entry(path.to_path_buf())
        .or_default()
        .extend(waiters);
}

/// What became of the wish to quit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quitting {
    Done,
    /// A large file is being saved; it can be tried again.
    Waits,
    /// The user is asked about unsaved files first.
    Asks,
}

/// What matters of a window when a path looks for one.
#[derive(Clone, Debug, Default)]
pub(super) struct Place {
    pub folder: Option<PathBuf>,
    /// It shows no folder and has nothing open.
    pub is_free: bool,
}

/// Windows that are there, by their number, and new ones behind them.
type Shares = Vec<(usize, Vec<PathBuf>)>;

/// Give every path to a window: a folder to the one that shows it, to a free
/// one or to a new one, a file to the window of its folder or to the one used
/// last. `apart` asks for new windows only.
pub(super) fn share(
    mut windows: Vec<Place>,
    front: Option<usize>,
    paths: Vec<PathBuf>,
    apart: bool,
) -> Shares {
    let there = windows.len();
    let (folders, files): (Vec<PathBuf>, Vec<PathBuf>) =
        paths.into_iter().partition(|path| path.is_dir());
    let mut shares: Shares = Vec::new();
    let mut give = |window: usize, path: PathBuf| match shares.iter_mut().find(|s| s.0 == window) {
        Some(share) => share.1.push(path),
        None => shares.push((window, vec![path])),
    };
    for folder in folders {
        let known = windows
            .iter()
            .position(|place| !apart && place.folder.as_ref() == Some(&folder));
        let free = front
            .into_iter()
            .chain(0..there)
            .find(|window| !apart && windows[*window].is_free);
        let window = known.or(free).unwrap_or(windows.len());
        let place = Place {
            folder: Some(folder.clone()),
            is_free: false,
        };
        match windows.get_mut(window) {
            Some(taken) => *taken = place,
            None => windows.push(place),
        }
        give(window, folder);
    }
    for file in files {
        let deepest = |(_, place): &(usize, &Place)| {
            let folder = place
                .folder
                .as_ref()
                .filter(|folder| file.starts_with(folder));
            folder.map(|folder| folder.components().count())
        };
        let near = windows
            .iter()
            .enumerate()
            .skip(if apart { there } else { 0 })
            .filter(|window| deepest(window).is_some())
            .max_by_key(deepest)
            .map(|(window, _)| window);
        let other = if apart {
            (windows.len() > there).then_some(there)
        } else {
            front.or_else(|| windows.len().checked_sub(1))
        };
        let window = near.or(other).unwrap_or(windows.len());
        if window == windows.len() {
            windows.push(Place::default());
        }
        give(window, file);
    }
    shares
}

/// Do what another launch was asked for.
pub fn receive(wish: Wish, cx: &mut App) -> Option<Quitting> {
    // macOS puts the window of a program that isn't in front behind the one
    // that is, the terminal the launch came from; Windows has its own way
    // (`instance::pass_on_the_front`).
    if matches!(wish, Wish::Open { .. } | Wish::Compare { .. }) {
        cx.activate(true);
    }
    match wish {
        // Started once more, the program opens one more window.
        Wish::Open { paths, .. } if paths.is_empty() => {
            open_window(Vec::new(), cx);
            None
        }
        Wish::Open { paths, apart, wait } => {
            expect(&paths, wait, cx);
            let windows = workbenches(cx);
            let places = windows.iter().map(|window| window.read(cx).as_place());
            let places = places.collect();
            let last = front(&windows, cx);
            for (window, paths) in share(places, last, paths, apart) {
                match windows.get(window) {
                    Some(window) => show(window, paths, cx),
                    None => open_window(paths, cx),
                }
            }
            None
        }
        Wish::Compare { paths, how, wait } => {
            let wait = wait.map(Waiter::new);
            let windows = workbenches(cx);
            let in_front = front(&windows, cx).and_then(|window| windows.get(window).cloned());
            match in_front {
                Some(workbench) => {
                    let handle = workbench.read(cx).window;
                    let _ = handle.update(cx, |_, window, cx| {
                        window.activate_window();
                        workbench.update(cx, |this, cx| {
                            this.receive_compare(paths, how, wait, window, cx)
                        });
                    });
                }
                None => super::show_window(None, None, cx, move |this, window, cx| {
                    this.receive_compare(paths, how, wait, window, cx);
                }),
            }
            None
        }
        Wish::Quit => Some(quit(cx)),
        // The installer's own launches do these.
        Wish::RegisterTypes | Wish::RemoveTypes => None,
    }
}

/// The number of the window that was used last.
pub(super) fn front(windows: &[Entity<Workbench>], cx: &App) -> Option<usize> {
    let last = cx.try_global::<Front>().and_then(|front| front.0.upgrade());
    last.and_then(|last| windows.iter().position(|window| *window == last))
        .or_else(|| windows.len().checked_sub(1))
}

/// Bring a window to the front and open paths in it.
fn show(workbench: &Entity<Workbench>, paths: Vec<PathBuf>, cx: &mut App) {
    let handle = workbench.read(cx).window;
    let _ = handle.update(cx, |_, window, cx| {
        window.activate_window();
        workbench.update(cx, |this, cx| {
            let shown = this.folder().cloned();
            let new = paths
                .into_iter()
                .filter(|path| Some(path) != shown.as_ref());
            this.open_paths(new.collect(), window, cx);
        });
    });
}

/// Quit with everything kept for the next start. What can't be kept is asked
/// about, window by window.
pub fn quit(cx: &mut App) -> Quitting {
    let windows = workbenches(cx);
    if let Some(busy) = windows.iter().find(|window| window.read(cx).is_saving()) {
        busy.clone()
            .update(cx, |this, cx| this.waits_for_saving(cx));
        return Quitting::Waits;
    }
    let asks = windows
        .iter()
        .find(|window| !window.read(cx).would_lose(cx).is_empty());
    if let Some(window) = asks.cloned() {
        show(&window, Vec::new(), cx);
        window.update(cx, |this, cx| this.ask_before_quitting(cx));
        return Quitting::Asks;
    }
    write_down(cx);
    cx.quit();
    Quitting::Done
}

/// Write down what every window holds: its tabs and unsaved text, the drafts
/// of its messages and where it stands. Also when the program is quit past
/// [`quit`]: from the Dock or the menu of macOS, or when the user logs out.
pub fn write_down(cx: &mut App) {
    for window in workbenches(cx) {
        window.update(cx, |this, cx| {
            this.keep_session_now(cx);
            this.keep_drafts(cx);
            this.put_down_writing(cx);
        });
    }
    super::frame::write(cx);
}

/// How many windows there are beside the Settings window.
pub(super) fn count(cx: &App) -> usize {
    let windows = cx.windows();
    let own = windows
        .iter()
        .filter(|window| !settings_window::is_it(**window, cx));
    own.count()
}

impl Workbench {
    /// A tab is there for a file: a launch that waits for the file waits for
    /// the tab from now on.
    pub(super) fn take_waiters(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(path) = self.tab(id).and_then(|tab| tab.path()) else {
            return;
        };
        let Some(waiters) = cx
            .try_global::<Awaited>()
            .filter(|awaited| awaited.0.contains_key(path))
            .map(|_| path.to_path_buf())
            .and_then(|path| cx.global_mut::<Awaited>().0.remove(&path))
        else {
            return;
        };
        self.waiters.entry(id).or_default().extend(waiters);
        self.notify("Another program waits until this tab is closed", None, cx);
    }

    /// Remember that this window was used last.
    pub(super) fn came_to_front(&self, window: &Window, cx: &mut Context<Self>) {
        if window.is_window_active() {
            cx.set_global(Front(cx.weak_entity()));
            super::motion::follow(cx);
            super::frame::used(self.frame, cx);
            self.check_cut(cx);
        }
    }

    /// The folder this window shows.
    fn folder(&self) -> Option<&PathBuf> {
        self.project.as_ref().map(|project| &project.folder)
    }

    fn as_place(&self) -> Place {
        Place {
            folder: self.folder().cloned(),
            is_free: self.folder().is_none()
                && self
                    .tabs()
                    .all(|tab| tab.path().is_none() && !tab.is_dirty()),
        }
    }

    /// The unsaved tabs the next start wouldn't bring back.
    pub(super) fn would_lose(&self, cx: &App) -> Vec<u64> {
        let keeps = config::settings(cx).restore_unsaved && self.keeper.is_some();
        self.tabs()
            .filter(|tab| tab.is_dirty() && !(keeps && tab.is_kept()))
            .map(|tab| tab.id)
            .collect()
    }

    pub(super) fn ask_before_quitting(&mut self, cx: &mut Context<Self>) {
        let dirty = self.would_lose(cx);
        let question = Dialog::Unsaved {
            close: dirty.clone(),
            dirty,
            leave: Leave::Program,
        };
        self.show_dialog(question, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    fn at(folder: &std::path::Path) -> Place {
        Place {
            folder: Some(folder.to_path_buf()),
            is_free: false,
        }
    }

    #[test]
    fn what_comes_waits_for_a_held_window_a_while_at_most() {
        let mut holding = Holding::default();
        let start = std::time::Instant::now();
        assert!(!holding.waits(true, start));
        assert!(holding.waits(false, start));
        assert!(holding.waits(false, start + HOLD / 2));
        assert!(
            !holding.waits(false, start + HOLD),
            "it isn't held up for good"
        );
        // Once the window is free, the next hold counts anew.
        assert!(!holding.waits(true, start + HOLD));
        assert!(holding.waits(false, start + HOLD * 2));
    }

    #[test]
    fn every_folder_gets_a_window_of_its_own() {
        let home = Folder::new("receiving");
        let [a, b, c] = ["a", "b", "c"].map(|name| {
            home.write(&format!("{name}/x.txt"), "");
            home.0.join(name)
        });
        let shared = |windows: &[Place], front, paths: &[&PathBuf]| {
            let paths = paths.iter().map(|path| (*path).clone()).collect();
            share(windows.to_vec(), front, paths, false)
        };
        let free = Place {
            folder: None,
            is_free: true,
        };
        // The folder is open, another one isn't, and a third comes with it.
        let windows = [at(&a), at(&b)];
        assert_eq!(shared(&windows, Some(1), &[&a]), [(0, vec![a.clone()])]);
        assert_eq!(
            shared(&windows, Some(0), &[&c, &home.0]),
            [(2, vec![c.clone()]), (3, vec![home.0.clone()])]
        );
        // An empty window is used, but only once.
        let windows = [at(&a), free.clone()];
        assert_eq!(
            shared(&windows, Some(0), &[&b, &c]),
            [(1, vec![b.clone()]), (2, vec![c.clone()])]
        );
        // One with open files and no folder is left alone.
        let busy = Place::default();
        assert_eq!(shared(&[busy], Some(0), &[&a]), [(1, vec![a.clone()])]);
        assert_eq!(shared(&[], None, &[&a]), [(0, vec![a])]);
    }

    #[test]
    fn a_file_goes_to_the_window_of_its_folder() {
        let home = Folder::new("receiving-files");
        let inner = home.write("inner/x.txt", "");
        let outer = home.write("y.txt", "");
        let elsewhere = Folder::new("receiving-else").write("z.txt", "");
        let windows = vec![at(&home.0), Place::default(), at(&home.0.join("inner"))];
        let paths = vec![inner.clone(), outer.clone(), elsewhere.clone()];
        assert_eq!(
            share(windows, Some(1), paths.clone(), false),
            [
                (2, vec![inner.clone()]),
                (0, vec![outer.clone()]),
                (1, vec![elsewhere.clone()])
            ]
        );
        assert_eq!(
            share(Vec::new(), None, paths, false),
            [(0, vec![inner, outer, elsewhere])]
        );
    }

    #[test]
    fn new_windows_are_opened_when_asked_for() {
        let home = Folder::new("receiving-apart");
        let file = home.write("a/x.txt", "");
        let a = home.0.join("a");
        let b = home.write("b/y.txt", "").parent().unwrap().to_path_buf();
        let windows = vec![at(&a)];
        let all = vec![a.clone(), b.clone(), file.clone()];
        assert_eq!(
            share(windows.clone(), Some(0), all, true),
            [(1, vec![a, file.clone()]), (2, vec![b])]
        );
        assert_eq!(
            share(windows, Some(0), vec![file.clone()], true),
            [(1, vec![file])]
        );
    }
}

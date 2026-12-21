//! Files and folders of the tree cut, copied and pasted through the clipboard
//! of the system (spec 7.2 and 7.3).

use super::Workbench;
use super::tree_keys::Done;
use crate::files::choice::topmost;
use crate::files::clipboard;
use crate::files::copying::{self, Carried};
use crate::files::{listed, named};
use crate::git::job::Job;
use gpui_kit::*;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What was cut, faded in every window until it is pasted.
#[derive(Default)]
struct Cut(HashSet<PathBuf>);

impl Global for Cut {}

pub(super) fn is_cut(path: &Path, cx: &App) -> bool {
    cx.try_global::<Cut>()
        .is_some_and(|cut| cut.0.contains(path))
}

fn mark_cut(paths: &[PathBuf], cx: &mut App) {
    cx.set_global(Cut(paths.iter().cloned().collect()));
    cx.refresh_windows();
}

fn has_cut(cx: &App) -> bool {
    cx.try_global::<Cut>().is_some_and(|cut| !cut.0.is_empty())
}

/// "is" or "are".
fn to_be(paths: &[PathBuf]) -> &'static str {
    if paths.len() == 1 { "is" } else { "are" }
}

impl Workbench {
    pub(super) fn tree_has_keys(&self, window: &Window) -> bool {
        self.tree.focus.is_focused(window)
    }

    pub(super) fn give_keys_to_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.tree.focus, cx);
    }

    pub(super) fn put_on_clipboard(
        &mut self,
        paths: Vec<PathBuf>,
        cut: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths = topmost(&paths);
        match clipboard::put(&paths, cut) {
            Ok(()) => mark_cut(if cut { &paths } else { &[] }, cx),
            Err(why) => self.notify(
                format!("Couldn't put them on the clipboard: {why}"),
                None,
                cx,
            ),
        }
        self.give_keys_to_tree(window, cx);
    }

    /// Paste the files of the clipboard into a folder, or into the folder of a
    /// file.
    pub(super) fn paste_into(&mut self, place: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.give_keys_to_tree(window, cx);
        let Some(held) = clipboard::held().filter(|held| !held.paths.is_empty()) else {
            self.notify("The clipboard holds no files", None, cx);
            return;
        };
        let mut folder = match place.parent() {
            Some(parent) if !place.is_dir() => parent.to_path_buf(),
            _ => place.to_path_buf(),
        };
        let (paths, gone): (Vec<_>, Vec<_>) = held
            .paths
            .iter()
            .cloned()
            .partition(|path| std::fs::symlink_metadata(path).is_ok());
        if !gone.is_empty() {
            let said = format!("{} {} not there any more", listed(&gone), to_be(&gone));
            self.notify(said, None, cx);
        }
        let mut paths = topmost(&paths);
        if held.cut {
            // Already where it is to go.
            paths.retain(|path| *path != folder && path.parent() != Some(folder.as_path()));
        } else if paths.contains(&folder)
            && let Some(parent) = folder.parent()
        {
            // A folder pasted into itself is copied beside itself.
            folder = parent.to_path_buf();
        }
        let (inside, paths): (Vec<_>, Vec<_>) =
            paths.into_iter().partition(|path| folder.starts_with(path));
        if !inside.is_empty() {
            let said = format!("A folder can't go into itself: {}", listed(&inside));
            self.notify(said, None, cx);
        }
        if held.cut {
            clipboard::forget(&held.paths);
            mark_cut(&[], cx);
            let moved = self.move_all(paths, &folder, cx);
            if !moved.is_empty() {
                self.tree.choice.show(&moved);
            }
        } else {
            self.carry(paths, Some(folder), false, cx);
        }
    }

    /// Copy, or move to another drive, beside the window: a folder may be
    /// large. It can be stopped.
    pub(super) fn carry(
        &mut self,
        paths: Vec<PathBuf>,
        folder: Option<PathBuf>,
        moving: bool,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        let verb = if moving { "Moving" } else { "Copying" };
        let job = Arc::new(Job::default());
        self.show_slow_work(format!("{verb} {}", named(&paths)), &job, cx);
        let watched = job.clone();
        let work = cx.background_spawn(async move {
            let mut go_on = |done, of| {
                watched.reach(done, of);
                !watched.is_stopped()
            };
            copying::carry(&paths, folder.as_deref(), moving, &mut go_on)
        });
        cx.spawn(async move |this, cx| {
            let carried = work.await;
            let _ = this.update(cx, |this, cx| {
                this.done_working(&job, cx);
                this.carried(carried, moving, cx);
            });
        })
        .detach();
    }

    pub(super) fn carried(&mut self, carried: Carried, moving: bool, cx: &mut Context<Self>) {
        let Carried {
            made,
            taken,
            refused,
            stopped,
        } = carried;
        if !taken.is_empty() {
            let said = format!("{} {} already there", listed(&taken), to_be(&taken));
            self.notify(said, None, cx);
        }
        self.tell_refused(if moving { "move" } else { "copy" }, refused, cx);
        if stopped {
            let verb = if moving { "Moving" } else { "Copying" };
            self.notify(format!("{verb} was stopped"), None, cx);
        }
        let new: Vec<PathBuf> = made.iter().map(|(_, to)| to.clone()).collect();
        if moving {
            self.after_renaming(&made, cx);
        } else if !new.is_empty() {
            self.remember_done(Done::Copied(new.clone()));
        }
        if !moving && let Some(project) = &mut self.project {
            project.tree.refresh();
            for path in &new {
                project.tree.reveal(path);
            }
            self.look(cx);
        }
        if !new.is_empty() {
            self.tree.choice.show(&new);
        }
        cx.notify();
    }

    /// Files dropped from Explorer or Finder on the tree are copied there.
    pub(super) fn drop_files(
        &mut self,
        paths: Vec<PathBuf>,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.give_keys_to_tree(window, cx);
        self.carry(paths, Some(folder), false, cx);
    }

    /// Escape while files are cut: nothing is cut any more.
    pub(super) fn forget_cut(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        if !has_cut(cx) || !self.tree_has_keys(window) {
            return false;
        }
        if let Some(held) = clipboard::held().filter(|held| held.cut) {
            clipboard::forget(&held.paths);
        }
        mark_cut(&[], cx);
        true
    }

    /// The window comes to the front: the clipboard may hold something else
    /// by now, and then nothing is cut.
    pub(super) fn check_cut(&self, cx: &mut Context<Self>) {
        if !has_cut(cx) {
            return;
        }
        let still = clipboard::held()
            .filter(|held| held.cut)
            .is_some_and(|held| {
                let held: HashSet<PathBuf> = held.paths.into_iter().collect();
                cx.try_global::<Cut>().is_some_and(|cut| cut.0 == held)
            });
        if !still {
            mark_cut(&[], cx);
        }
    }
}

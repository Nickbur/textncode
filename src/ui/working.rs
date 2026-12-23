//! What git is doing right now: the words in the status bar, how far it is,
//! and the button that stops it (spec 9.1); and the repositories it talks to a
//! server for, or reads, whose icons turn meanwhile.

use super::Workbench;
use super::controls::button;
use super::motion::ring;
use super::theme::u;
use crate::git::job::Job;
use gpui_kit::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// How often the words are looked at again.
const LOOK: Duration = Duration::from_millis(200);
/// Work that takes less is not told, and its icon doesn't turn: it would only
/// flicker.
const SLOW: Duration = Duration::from_millis(400);

/// What git does to a repository that turns an icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Busy {
    /// Fetch, pull, push or sync: the sync buttons turn.
    Remote,
    /// Its status is read again: the refresh button of the section turns.
    Reading,
}

/// The repositories git works on in one way, each with how many pieces of
/// that work go on there.
#[derive(Debug, Default)]
pub(crate) struct Waits {
    waits: HashMap<PathBuf, Wait>,
    /// Tells a wait from one that began later at the same place.
    begun: u64,
}

#[derive(Debug)]
struct Wait {
    count: usize,
    number: u64,
    /// It has lasted long enough to be shown.
    shown: bool,
}

impl Waits {
    /// The number of the wait when it is a new one.
    fn begin(&mut self, root: &Path) -> Option<u64> {
        if let Some(wait) = self.waits.get_mut(root) {
            wait.count += 1;
            return None;
        }
        self.begun += 1;
        let wait = Wait {
            count: 1,
            number: self.begun,
            shown: false,
        };
        self.waits.insert(root.to_path_buf(), wait);
        Some(self.begun)
    }

    /// Whether what is shown changes.
    fn show(&mut self, root: &Path, number: u64) -> bool {
        match self.waits.get_mut(root) {
            Some(wait) if wait.number == number => !std::mem::replace(&mut wait.shown, true),
            _ => false,
        }
    }

    /// Whether what is shown changes.
    fn end(&mut self, root: &Path) -> bool {
        let Some(wait) = self.waits.get_mut(root) else {
            return false;
        };
        wait.count -= 1;
        if wait.count > 0 {
            return false;
        }
        self.waits.remove(root).is_some_and(|wait| wait.shown)
    }

    fn shows(&self, root: &Path) -> bool {
        self.waits.get(root).is_some_and(|wait| wait.shown)
    }

    fn shows_any(&self) -> bool {
        self.waits.values().any(|wait| wait.shown)
    }
}

#[derive(Clone)]
pub(crate) struct Working {
    /// "Pushing tides".
    pub label: SharedString,
    pub job: Arc<Job>,
}

impl Workbench {
    fn waits(&mut self, busy: Busy) -> &mut Waits {
        match busy {
            Busy::Remote => &mut self.remote_work,
            Busy::Reading => &mut self.reading,
        }
    }

    /// git begins to work on a repository. Each begin has its end in
    /// [`Workbench::end_busy`].
    pub(super) fn begin_busy(&mut self, busy: Busy, root: &Path, cx: &mut Context<Self>) {
        let Some(number) = self.waits(busy).begin(root) else {
            return;
        };
        let root = root.to_path_buf();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SLOW).await;
            let _ = this.update(cx, |this, cx| {
                if this.waits(busy).show(&root, number) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn end_busy(&mut self, busy: Busy, root: &Path, cx: &mut Context<Self>) {
        if self.waits(busy).end(root) {
            cx.notify();
        }
    }

    /// Whether the icons of a repository turn for this work.
    pub(super) fn turns(&self, busy: Busy, root: &Path) -> bool {
        match busy {
            Busy::Remote => self.remote_work.shows(root),
            Busy::Reading => self.reading.shows(root),
        }
    }

    /// Whether some repository is read for a while now.
    pub(super) fn reads_any(&self) -> bool {
        self.reading.shows_any()
    }

    /// Show a piece of work until [`Workbench::done_working`] is told that it
    /// ended.
    pub(super) fn begin_working(
        &mut self,
        label: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Arc<Job> {
        let job = Arc::new(Job::default());
        self.show_working(label.into(), &job, cx);
        job
    }

    /// The same for work that is mostly over before anybody could read what it
    /// is. It is told to [`Workbench::done_working`] in any case.
    pub(super) fn show_slow_work(&self, label: String, job: &Arc<Job>, cx: &mut Context<Self>) {
        let job = Arc::downgrade(job);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SLOW).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(job) = job.upgrade().filter(|job| !job.is_over()) {
                    this.show_working(label.into(), &job, cx);
                }
            });
        })
        .detach();
    }

    fn show_working(&mut self, label: SharedString, job: &Arc<Job>, cx: &mut Context<Self>) {
        self.working = Some(Working {
            label,
            job: job.clone(),
        });
        cx.notify();
        let watched = job.clone();
        cx.spawn(async move |this, cx| {
            let mut shown = (None, false);
            loop {
                cx.background_executor().timer(LOOK).await;
                let now = (watched.step(), watched.can_stop());
                let goes_on = this.update(cx, |this, cx| {
                    if now != shown {
                        cx.notify();
                    }
                    this.is_working_on(&watched)
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
                shown = now;
            }
        })
        .detach();
    }

    fn is_working_on(&self, job: &Arc<Job>) -> bool {
        self.working
            .as_ref()
            .is_some_and(|working| Arc::ptr_eq(&working.job, job))
    }

    /// Another piece of work may have begun in the meantime; its words stay.
    pub(super) fn done_working(&mut self, job: &Arc<Job>, cx: &mut Context<Self>) {
        job.end();
        if self.is_working_on(job) {
            self.working = None;
            cx.notify();
        }
    }

    pub(super) fn working_part(&self, cx: &mut Context<Self>) -> Option<Div> {
        let working = self.working.as_ref()?;
        // git waits for the user then, and the status says so.
        if self.waiting_tab(&self.root()).is_some() {
            return None;
        }
        let said = match working.job.step() {
            Some(step) => format!("{}: {step}", working.label),
            None => format!("{}...", working.label),
        };
        let stop = working.job.can_stop().then(|| {
            button("Stop", cx)
                .h(u(18.))
                .px(u(6.))
                .text_size(u(11.))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(working) = &this.working {
                        working.job.stop();
                    }
                    cx.notify();
                }))
        });
        Some(
            div()
                .px(u(8.))
                .flex()
                .items_center()
                .gap(u(8.))
                .debug_selector(|| "status.working".into())
                .child(ring(12., cx))
                .child(said)
                .children(stop),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn a_wait_shows_once_it_lasts_and_ends_with_its_last_piece() {
        let mut waits = Waits::default();
        let root = Path::new("/port/tides");
        let first = waits.begin(root).unwrap();
        assert_eq!(waits.begin(root), None, "one more piece of the same wait");
        assert!(!waits.shows(root) && !waits.shows_any());
        assert!(waits.show(root, first));
        assert!(!waits.show(root, first), "shown already");
        assert!(waits.shows(root) && waits.shows_any());
        assert!(!waits.end(root), "a piece goes on");
        assert!(waits.end(root));
        assert!(!waits.shows(root) && !waits.end(root));
        // The timer of a wait that ended shows no later one.
        let second = waits.begin(root).unwrap();
        assert!(!waits.show(root, first));
        assert!(waits.show(root, second));
        // A wait too short to be shown changes nothing when it ends.
        let other = Path::new("/port/mail");
        waits.begin(other);
        assert!(!waits.end(other));
    }
}

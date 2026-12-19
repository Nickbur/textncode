//! What git is doing right now: the words in the status bar, how far it is,
//! and the button that stops it (spec 9.1).

use super::Workbench;
use super::controls::button;
use super::theme::u;
use crate::git::job::Job;
use gpui_kit::*;
use std::sync::Arc;
use std::time::Duration;

/// How often the words are looked at again.
const LOOK: Duration = Duration::from_millis(200);
/// Work that takes less is not told.
const SLOW: Duration = Duration::from_millis(400);

#[derive(Clone)]
pub(crate) struct Working {
    /// "Pushing tides".
    pub label: SharedString,
    pub job: Arc<Job>,
}

impl Workbench {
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
                .child(said)
                .children(stop),
        )
    }
}

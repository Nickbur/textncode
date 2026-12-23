//! Newer versions: the question once a day, the notice in the window, the row
//! in Settings and the way to the new version (spec 13).

use super::controls::button;
use super::notices::Offered;
use super::receiving::{self, Quitting};
use super::theme::{hsla, palette, u};
use super::{Workbench, config, workbenches};
use crate::settings::Settings;
use crate::update::{self, Available, Feed};
use gpui_kit::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// How often it is looked whether it is time to ask. A computer that slept
/// through the moment asks soon after.
const LOOK: Duration = Duration::from_secs(15 * 60);

/// How often the share of the download is shown anew.
const TELL: Duration = Duration::from_millis(200);

/// Where the question about a newer version stands, for all windows.
#[derive(Clone, Debug, Default)]
pub(super) enum Updates {
    #[default]
    NotAsked,
    Asking,
    Latest,
    /// With what is in the way, if somebody tried to install it.
    Found(Box<Available>, Option<&'static str>),
    /// How much of it is there, in percent.
    Loading(String, u64),
    Failed(String),
}

impl Updates {
    fn line(&self) -> String {
        match self {
            Updates::NotAsked => VERSION.into(),
            Updates::Asking => "Asking GitHub...".into(),
            Updates::Latest => format!("{VERSION} is the latest version"),
            Updates::Found(found, None) => format!("Version {} is out", found.version),
            Updates::Found(found, Some(why)) => format!("Version {} is out. {why}", found.version),
            Updates::Loading(version, share) => format!("Downloading version {version}: {share}%"),
            Updates::Failed(why) => format!("No update: {why}"),
        }
    }
}

struct Shared(Entity<Updates>);

impl Global for Shared {}

pub(super) fn shared(cx: &mut App) -> Entity<Updates> {
    if let Some(shared) = cx.try_global::<Shared>() {
        return shared.0.clone();
    }
    let updates = cx.new(|_| Updates::default());
    cx.set_global(Shared(updates.clone()));
    updates
}

fn tell(updates: Updates, cx: &mut App) {
    shared(cx).update(cx, |known, cx| {
        *known = updates;
        cx.notify();
    });
}

/// Whether it is time to ask again.
fn is_due(settings: &Settings, now: i64) -> bool {
    let since = now - settings.updates_asked;
    // A clock that was set back would put it off for good.
    settings.updates && !(0..settings.updates_every.seconds()).contains(&since)
}

fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

/// Ask now and then, as long as the program runs.
pub fn watch(cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            cx.update(|cx| {
                if is_due(config::settings(cx), now()) {
                    ask(Feed::official(), true, cx);
                }
            });
            cx.background_executor().timer(LOOK).await;
        }
    })
    .detach();
}

/// Ask for a newer version. When nobody waits for the answer (`quiet`), only a
/// newer version is worth a word; what goes wrong goes to the log.
pub(super) fn ask(feed: Feed, quiet: bool, cx: &mut App) {
    let before = shared(cx).read(cx).clone();
    if matches!(before, Updates::Asking | Updates::Loading(..)) {
        return;
    }
    tell(Updates::Asking, cx);
    let answer = cx.background_spawn(async move { update::check(&feed, VERSION) });
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| {
            if answer.is_ok() {
                config::update(cx, |settings| settings.updates_asked = now());
            }
            let updates = match answer {
                Ok(Some(found)) => {
                    if quiet {
                        announce(&found.version, cx);
                    }
                    Updates::Found(Box::new(found), None)
                }
                Ok(None) => Updates::Latest,
                Err(e) => {
                    log::warn!("no answer about updates: {e}");
                    if quiet { before } else { Updates::Failed(e) }
                }
            };
            tell(updates, cx);
        });
    })
    .detach();
}

/// Say it in the window that is used.
fn announce(version: &str, cx: &mut App) {
    let windows = workbenches(cx);
    if let Some(window) = receiving::front(&windows, cx).and_then(|at| windows.get(at)) {
        window.update(cx, |this, cx| {
            let said = format!("{} {version} is out", crate::config::PRODUCT_NAME);
            this.notify(said, Some(Offered::Update), cx);
        });
    }
}

/// The button of the notice and of the row in Settings.
pub(super) fn go_on(cx: &mut App) {
    if update::can_install() {
        install(cx);
    } else if let Updates::Found(found, _) = shared(cx).read(cx) {
        cx.open_url(&update::release_page(&found.version));
    }
}

/// What the button does: a copy the installer didn't put there is updated the
/// way it came.
pub(super) fn next_step() -> &'static str {
    if update::can_install() {
        "Install and restart"
    } else {
        "Download page"
    }
}

/// What has to be settled before everything quits.
fn obstacle(cx: &mut App) -> Option<&'static str> {
    let windows = workbenches(cx);
    let windows: Vec<&Workbench> = windows.iter().map(|window| window.read(cx)).collect();
    if windows.iter().any(|window| window.is_saving()) {
        Some("Wait until the large file is saved")
    } else if windows
        .iter()
        .any(|window| !window.would_lose(cx).is_empty())
    {
        Some("Save your files first")
    } else {
        None
    }
}

/// Download the new version, check it, put it in place and quit; it opens by
/// itself, with every window as it was.
pub(super) fn install(cx: &mut App) {
    let Updates::Found(found, _) = shared(cx).read(cx).clone() else {
        return;
    };
    if let Some(why) = obstacle(cx) {
        tell(Updates::Found(found, Some(why)), cx);
        return;
    }
    let version = found.version.clone();
    tell(Updates::Loading(version.clone(), 0), cx);
    let share = Arc::new(AtomicU64::new(0));
    let work = cx.background_spawn({
        let (share, found) = (share.clone(), found.clone());
        async move {
            let bytes = update::download(&found, |done, of| {
                share.store(done * 100 / of.max(1), Ordering::Relaxed);
            })?;
            update::start_install(&found, bytes)
        }
    });
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(TELL).await;
            let goes_on = cx.update(|cx| {
                let is_loading = matches!(shared(cx).read(cx), Updates::Loading(..));
                if is_loading {
                    let share = share.load(Ordering::Relaxed).min(100);
                    tell(Updates::Loading(version.clone(), share), cx);
                }
                is_loading
            });
            if !goes_on {
                return;
            }
        }
    })
    .detach();
    cx.spawn(async move |cx| {
        let outcome = work.await;
        cx.update(|cx| match outcome {
            Ok(()) => {
                log::info!("the new version is being put in place");
                leave(found, cx);
            }
            Err(e) => {
                log::warn!("the update was not installed: {e}");
                tell(Updates::Failed(e), cx);
            }
        });
    })
    .detach();
}

/// Quit so that the new version comes. Something may have turned up during the
/// download that keeps a window open, and then the button has to come back.
pub(super) fn leave(found: Box<Available>, cx: &mut App) {
    let why = match receiving::quit(cx) {
        Quitting::Done => return,
        Quitting::Waits => "Wait until the large file is saved",
        Quitting::Asks => "Save your files first",
    };
    tell(Updates::Found(found, Some(why)), cx);
}

/// What is known about a newer version, with the button that goes on.
pub(super) fn row(cx: &mut App) -> Div {
    let p = palette(cx);
    let updates = shared(cx).read(cx).clone();
    let failed = matches!(updates, Updates::Failed(_) | Updates::Found(_, Some(_)));
    let button = match updates {
        Updates::Asking | Updates::Loading(..) => None,
        Updates::Found(..) => Some(button(next_step(), cx).on_click(|_, _, cx| go_on(cx))),
        _ => Some(button("Check now", cx).on_click(|_, _, cx| ask(Feed::official(), false, cx))),
    };
    div()
        .debug_selector(|| "updates".into())
        .min_h(u(36.))
        .flex()
        .items_center()
        .gap(u(12.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(hsla(if failed { p.remove } else { p.muted }))
                .child(updates.line()),
        )
        .children(button)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Every;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn the_line_says_where_the_question_stands() {
        assert!(Updates::default().line().ends_with(VERSION));
        assert!(Updates::Asking.line().contains("GitHub"));
        assert!(Updates::Latest.line().starts_with(VERSION));
        assert!(Updates::Loading("1.2.0".into(), 43).line().ends_with("43%"));
        let failed = Updates::Failed("no connection to GitHub".into());
        assert_eq!(failed.line(), "No update: no connection to GitHub");
    }

    #[test]
    fn the_question_comes_as_often_as_it_is_set() {
        let day = 24 * 60 * 60;
        let mut settings = Settings::default();
        assert!(is_due(&settings, now()), "nobody has asked yet");
        settings.updates_asked = 10 * day;
        assert!(!is_due(&settings, 10 * day + 100));
        assert!(is_due(&settings, 11 * day));
        assert!(is_due(&settings, 9 * day), "the clock was set back");
        settings.updates_every = Every::Week;
        assert!(!is_due(&settings, 16 * day));
        assert!(is_due(&settings, 17 * day));
        settings.updates = false;
        assert!(!is_due(&settings, 100 * day));
    }
}

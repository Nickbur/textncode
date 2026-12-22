//! The settings as all windows share them: a change in the Settings window
//! shows everywhere at once and is written to the disk.

use super::earlier::Shelved;
use super::{command, frame, menus, pictures, theme};
use crate::config;
use crate::notes::Book;
use crate::settings::{Repairs, Settings};
use gpui_kit::*;
use std::path::PathBuf;

pub struct Config {
    pub settings: Settings,
    /// The folder with the settings and the sessions.
    pub data: PathBuf,
    shelf: Shelved,
    notes: Book,
    /// What was wrong with the settings when they were read, told once.
    pub repairs: Repairs,
}

struct Shared(Entity<Config>);

impl Global for Shared {}

/// Read the settings and make them known to the app.
pub fn install(data: PathBuf, cx: &mut App) {
    let path = config::settings_path(&data);
    let (mut settings, mut repairs) = Settings::load(&path);
    // Commands come and go as well.
    settings.keys.retain(|name, _| {
        let is_known = command::all().any(|cmd| cmd.name() == *name);
        if !is_known {
            repairs.unknown.push(format!("the key of {name}"));
        }
        is_known
    });
    if repairs.are_settled()
        && let Err(e) = settings.save(&path)
    {
        log::warn!("the settings can't be written: {e}");
    }
    command::rebind(settings.keys.clone(), cx);
    theme::apply(cx, &settings);
    let shared = cx.new(|_| Config {
        settings,
        shelf: Shelved::new(config::versions_dir(&data)),
        notes: Book::open(config::notes_path(&data)),
        data,
        repairs,
    });
    cx.set_global(Shared(shared));
    frame::install(cx);
    menus::install(cx);
    pictures::install(cx);
}

pub fn shared(cx: &App) -> Entity<Config> {
    cx.global::<Shared>().0.clone()
}

pub(super) fn shelf(cx: &App) -> Shelved {
    cx.global::<Shared>().0.read(cx).shelf.clone()
}

pub fn notes(cx: &App) -> Book {
    cx.global::<Shared>().0.read(cx).notes.clone()
}

pub fn settings(cx: &App) -> &Settings {
    &cx.global::<Shared>().0.read(cx).settings
}

/// Change the settings; every window hears of it.
pub fn update(cx: &mut App, change: impl FnOnce(&mut Settings)) {
    let shared = shared(cx);
    let before = shared.read(cx).settings.clone();
    shared.update(cx, |config, cx| {
        change(&mut config.settings);
        if config.settings == before {
            return;
        }
        if let Err(e) = config.settings.save(&config::settings_path(&config.data)) {
            log::error!("cannot save the settings: {e}");
        }
        cx.notify();
    });
    let now = settings(cx).clone();
    if now.keys != before.keys {
        command::rebind(now.keys.clone(), cx);
        // The menus show the keys.
        menus::install(cx);
    }
    let look = |settings: &Settings| {
        (
            settings.appearance,
            settings.scale.to_bits(),
            (
                settings.font.clone(),
                settings.font_size,
                settings.line_height,
            ),
            (
                settings.bracket_colors,
                settings.mark_trailing,
                settings.mark_words,
                settings.show_colors,
            ),
        )
    };
    if look(&now) != look(&before) {
        theme::apply(cx, &now);
        cx.refresh_windows();
    }
}

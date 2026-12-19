//! The settings as all windows share them: a change in the Settings window
//! shows everywhere at once and is written to the disk.

use super::{command, frame, menus, pictures, theme};
use crate::config;
use crate::settings::Settings;
use gpui_kit::*;
use std::path::PathBuf;

pub struct Config {
    pub settings: Settings,
    /// The folder with the settings and the sessions.
    pub data: PathBuf,
    /// Settings that had to be repaired when they were read, told once.
    pub repaired: Vec<&'static str>,
}

struct Shared(Entity<Config>);

impl Global for Shared {}

/// Read the settings and make them known to the app.
pub fn install(data: PathBuf, cx: &mut App) {
    let (settings, repaired) = Settings::load(&config::settings_path(&data));
    command::rebind(settings.keys.clone(), cx);
    theme::apply(cx, &settings);
    let shared = cx.new(|_| Config {
        settings,
        data,
        repaired,
    });
    cx.set_global(Shared(shared));
    frame::install(cx);
    menus::install(cx);
    pictures::install(cx);
}

pub fn shared(cx: &App) -> Entity<Config> {
    cx.global::<Shared>().0.clone()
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

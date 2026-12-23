//! text\ncode: a text and code editor for Windows and macOS with git review
//! built in.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
#[cfg(any(windows, test))]
mod associations;
mod config;
mod earlier;
mod files;
mod git;
mod huge;
mod instance;
mod journal;
mod keeping;
mod logging;
mod notes;
mod npm;
mod remembered;
#[cfg(debug_assertions)]
mod scenario;
#[cfg(all(windows, test))]
mod scratch_registry;
mod session;
mod settings;
mod terminal;
#[cfg(test)]
mod testing;
mod text;
mod ui;
mod update;
mod window_frame;

use anyhow::Result;
use gpui_kit::{AsyncApp, QuitMode};
use instance::Wish;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use ui::receiving::{self, Quitting};

/// How often the program looks for what another launch hands over.
const LOOK: Duration = Duration::from_millis(200);

/// How long `--quit` waits for the running copy.
const QUIT_WAIT: Duration = Duration::from_secs(20);

fn main() -> Result<()> {
    let mut arguments = std::env::args_os().skip(1);
    if arguments
        .next()
        .is_some_and(|first| first == git::editor::FLAG)
    {
        let file = PathBuf::from(arguments.next().unwrap_or_default());
        std::process::exit(i32::from(!git::editor::ask(&file)));
    }
    let mut wish = instance::wish_from_args(std::env::args_os().skip(1));
    #[cfg(windows)]
    match wish {
        Wish::RegisterTypes => return associations::install(&std::env::current_exe()?),
        Wish::RemoveTypes => return associations::remove(&std::env::current_exe()?),
        _ => {}
    }
    #[cfg(debug_assertions)]
    let stage = scenario::from_args(std::env::args())?;
    #[cfg(debug_assertions)]
    let sandbox = stage
        .as_ref()
        .map(|stage| stage.data.clone())
        .or_else(scenario::data_folder);
    #[cfg(not(debug_assertions))]
    let sandbox: Option<PathBuf> = None;
    let data = match &sandbox {
        Some(folder) => folder.clone(),
        None => config::data_dir()?,
    };
    // A scenario is a program of its own next to the running one. The guard is
    // held until the process ends.
    let mut _guard = None;
    if sandbox.is_none() {
        let id = config::instance_id(&data);
        // `--wait`: this launch lasts as long as what it asked for is open,
        // which the running program deletes a file to tell.
        let mut waits = None;
        if let Some(token) = wish.wait().filter(|token| token.as_os_str().is_empty()) {
            *token = instance::token(&data)?;
            waits = Some(token.clone());
        }
        _guard = instance::claim(&id, &data, &wish)?;
        if let Some(token) = &waits {
            if _guard.take().is_some() {
                // Nothing runs yet: the program starts on its own with what
                // was asked for, and this launch only waits.
                let mut args: Vec<std::ffi::OsString> = std::env::args_os()
                    .skip(1)
                    .filter(|arg| arg != "--wait")
                    .collect();
                args.splice(0..0, ["--done".into(), token.clone().into_os_string()]);
                instance::start_apart(args)?;
            }
            instance::wait_for(&id, token, QUIT_WAIT);
            return Ok(());
        }
        if _guard.is_none() {
            let is_gone = wish != Wish::Quit || instance::wait_for_exit(&id, QUIT_WAIT);
            anyhow::ensure!(is_gone, "the running copy did not quit");
            return Ok(());
        }
        // Left over from a run that ended badly.
        let _ = instance::take(&data);
    }
    // A comparison asked for on the first launch comes after the windows.
    let (mut paths, apart, wait, comparing) = match wish {
        Wish::Open { paths, apart, wait } => (paths, apart, wait, None),
        compare @ Wish::Compare { .. } => (Vec::new(), false, None, Some(compare)),
        // Nothing runs, so there is nothing to quit.
        _ => return Ok(()),
    };
    if let Some(folder) = &sandbox {
        // The values of the switches of debug builds are no files.
        paths.retain(|path| path.exists() && path != folder);
    }
    logging::init(&data);
    let application = gpui_kit::application().with_assets(assets::Assets);
    // macOS hands files opened from Finder to the app as an event, on the first
    // launch as well as later ones.
    let dropped: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    application.on_open_urls({
        let dropped = dropped.clone();
        move |urls| {
            let paths = instance::paths_from_urls(&urls);
            dropped
                .lock()
                .expect("no thread panics with it")
                .extend(paths);
        }
    });
    application.run(move |cx| {
        gpui_kit::init(cx);
        gpui_kit::component::set_locale("en");
        // There is no tray and nothing to do without a window.
        cx.set_quit_mode(QuitMode::LastWindowClosed);
        ui::config::install(data.clone(), cx);
        ui::follow_system_motion(cx);
        #[cfg(debug_assertions)]
        if let Some(stage) = stage {
            stage.begin(cx);
            cx.activate(true);
            return;
        }
        // macOS ends the program past `receiving::quit` when it is quit from the
        // Dock or at a logout; nothing can be asked then, but all is written.
        cx.on_app_quit(|cx| {
            receiving::write_down(cx);
            async {}
        })
        .detach();
        receiving::expect(&paths, wait, cx);
        ui::restore_windows(paths, apart, comparing, cx);
        // Started from a terminal, macOS leaves the program behind it.
        cx.activate(true);
        if sandbox.is_none() {
            ui::updates::watch(cx);
        }
        cx.spawn(async move |cx| listen(&data, &dropped, cx).await)
            .detach();
    });
    Ok(())
}

/// Do what other launches and Finder ask for, as long as the program runs.
async fn listen(data: &Path, dropped: &Mutex<Vec<PathBuf>>, cx: &mut AsyncApp) {
    let mut is_quitting = false;
    let mut holding = receiving::Holding::default();
    loop {
        cx.background_executor().timer(LOOK).await;
        let is_reachable = cx.update(receiving::all_reachable);
        if holding.waits(is_reachable, std::time::Instant::now()) {
            continue;
        }
        let mut wishes = instance::take(data);
        let paths = std::mem::take(&mut *dropped.lock().expect("no thread panics with it"));
        if !paths.is_empty() {
            wishes.push(Wish::Open {
                paths,
                apart: false,
                wait: None,
            });
        }
        if is_quitting {
            wishes.push(Wish::Quit);
        }
        for wish in wishes {
            let quits = cx.update(|cx| receiving::receive(wish, cx));
            if let Some(quits) = quits {
                is_quitting = quits == Quitting::Waits;
            }
        }
    }
}

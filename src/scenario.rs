//! Debug scenarios: `textncode --scenario <name>` opens the window in a state
//! that is hard to reach by hand, for the design review and its screenshots.
//! Release builds have none of this.
//!
//! A scenario works in a folder of its own in the system's temp folder, on a
//! small project with a real git history and a real remote beside it, so every
//! command can be tried. It never touches the owner's settings or tabs.

use crate::git::Git;
use crate::session::Store;
use crate::settings::{Appearance, Settings};
use crate::text::columns::Way;
use crate::text::lines::LineCommand;
use crate::ui::command::Cmd;
use crate::ui::{Section, Workbench, config, show_window};
use anyhow::{Context as _, Result, bail};
use gpui_kit::{App, Context, Window};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Every step waits for the one before to show.
const PAUSE: Duration = Duration::from_millis(450);

type Step = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);

/// What a scenario begins with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Setting {
    /// The project with a few changed files.
    Busy,
    /// Nothing changed since the last commit.
    Clean,
    /// A merge stopped at a conflict.
    Conflict,
    /// A folder with several repositories, the busy one among them.
    Several,
    /// The same files without git.
    Plain,
    /// No folder at all.
    Nothing,
}

struct Scenario {
    name: &'static str,
    setting: Setting,
    /// Opened before the steps, relative to the project.
    files: &'static [&'static str],
    steps: &'static [Step],
}

pub struct Stage {
    /// Where the settings and the sessions of this run are kept.
    pub data: PathBuf,
    pub folder: Option<PathBuf>,
    pub files: Vec<PathBuf>,
    pub steps: &'static [Step],
}

const STORE: &str = "src/ledger/store.rs";

fn run(cmd: Cmd) -> impl Fn(&mut Workbench, &mut Window, &mut Context<Workbench>) {
    move |this, window, cx| this.run(cmd, window, cx)
}

const fn scenario(
    name: &'static str,
    setting: Setting,
    files: &'static [&'static str],
    steps: &'static [Step],
) -> Scenario {
    Scenario {
        name,
        setting,
        files,
        steps,
    }
}

#[rustfmt::skip]
const SCENARIOS: &[Scenario] = &[
    scenario("editor", Setting::Busy, &["README.md", "src/berth.rs", STORE], &[
        |this, window, cx| this.put_caret(45, 0, window, cx),
        |this, window, cx| this.type_text("    /// Bookings that are not on the disk yet.\n    pub fn waiting(&self) -> usize {\n        self.pending\n    }\n\n", window, cx),
    ]),
    scenario("clean", Setting::Clean, &[STORE], &[]),
    scenario("welcome", Setting::Nothing, &[], &[]),
    scenario("welcome-folder", Setting::Busy, &[], &[]),
    scenario("split", Setting::Busy, &["src/tide.rs", STORE], &[
        |this, window, cx| run(Cmd::Split)(this, window, cx),
    ]),
    scenario("find", Setting::Busy, &[STORE], &[
        |this, window, cx| run(Cmd::Find)(this, window, cx),
        |this, window, cx| this.type_query("flush", window, cx),
    ]),
    scenario("replace", Setting::Busy, &[STORE], &[
        |this, window, cx| run(Cmd::Replace)(this, window, cx),
        |this, window, cx| this.type_query("pending", window, cx),
    ]),
    scenario("cursors", Setting::Busy, &[STORE], &[
        |this, window, cx| this.put_caret(40, 18, window, cx),
        |this, window, cx| run(Cmd::AddNext)(this, window, cx),
        |this, window, cx| run(Cmd::AddNext)(this, window, cx),
        |this, window, cx| run(Cmd::AddNext)(this, window, cx),
    ]),
    scenario("comment", Setting::Clean, &["src/berth.rs"], &[
        |this, window, cx| this.put_caret(28, 4, window, cx),
        |this, window, cx| run(Cmd::Line(LineCommand::Comment))(this, window, cx),
    ]),
    scenario("blame", Setting::Busy, &["src/tide.rs"], &[
        |this, window, cx| run(Cmd::Blame)(this, window, cx),
    ]),
    scenario("finder", Setting::Busy, &[STORE], &[
        |this, window, cx| run(Cmd::GoToFile)(this, window, cx),
        |this, window, cx| this.type_in_palette("led", window, cx),
    ]),
    scenario("palette", Setting::Busy, &[STORE], &[
        |this, window, cx| run(Cmd::Palette)(this, window, cx),
        |this, window, cx| this.type_in_palette(">line", window, cx),
    ]),
    scenario("symbols", Setting::Busy, &[STORE], &[
        |this, window, cx| run(Cmd::GoToSymbol)(this, window, cx),
    ]),
    scenario("project-symbols", Setting::Busy, &[STORE], &[
        |this, window, cx| run(Cmd::GoToProjectSymbol)(this, window, cx),
        |_, _, _| {},
        |this, window, cx| this.type_in_palette("#flu", window, cx),
    ]),
    scenario("columns", Setting::Clean, &["src/berth.rs"], &[
        |this, window, cx| this.put_caret(7, 8, window, cx),
        |this, window, cx| (0..4).for_each(|_| run(Cmd::Columns(Way::Down))(this, window, cx)),
        |this, window, cx| (0..4).for_each(|_| run(Cmd::Columns(Way::Right))(this, window, cx)),
    ]),
    scenario("colors", Setting::Clean, &["web/berths.css"], &[
        |this, window, cx| this.put_caret(19, 0, window, cx),
        |this, window, cx| run(Cmd::Fold)(this, window, cx),
    ]),
    scenario("open-files", Setting::Busy, &["README.md", "src/tide.rs", STORE], &[
        |_, _, cx| config::update(cx, |settings| settings.open_files_folded = false),
        |this, window, cx| this.type_text("// berths\n", window, cx),
    ]),
    scenario("searches", Setting::Busy, &[STORE], &[
        |this, window, cx| run(Cmd::FindInProject)(this, window, cx),
        |this, window, cx| this.search_before(&["tide", "fn flush", "booking"], window, cx),
    ]),
    scenario("search", Setting::Busy, &[STORE], &[
        |this, window, cx| run(Cmd::FindInProject)(this, window, cx),
        |this, window, cx| this.type_search("booking", window, cx),
    ]),
    scenario("search-lines", Setting::Busy, &[STORE], &[
        |_, _, cx| config::update(cx, |settings| settings.search_around = true),
        |this, window, cx| run(Cmd::FindInProject)(this, window, cx),
        |this, window, cx| this.type_search("booking", window, cx),
    ]),
    scenario("search-empty", Setting::Busy, &[STORE], &[
        |this, window, cx| run(Cmd::FindInProject)(this, window, cx),
        |this, window, cx| this.type_search("lighthouse keeper", window, cx),
    ]),
    scenario("changes", Setting::Busy, &[STORE], &[
        |this, window, cx| this.show(Section::Changes, window, cx),
    ]),
    scenario("several", Setting::Several, &["harbor/src/ledger/store.rs"], &[
        |this, window, cx| this.show(Section::Changes, window, cx),
    ]),
    scenario("branches", Setting::Several, &["harbor/src/ledger/store.rs"], &[
        |this, window, cx| this.show(Section::Changes, window, cx),
        |this, window, cx| run(Cmd::SwitchBranch)(this, window, cx),
    ]),
    scenario("vue", Setting::Clean, &["web/package.json", "web/Berths.vue"], &[
        |this, window, cx| this.put_caret(15, 12, window, cx),
    ]),
    scenario("diff", Setting::Busy, &[STORE], &[
        |this, window, cx| this.show(Section::Changes, window, cx),
        |this, window, cx| run(Cmd::DiffFile)(this, window, cx),
    ]),
    scenario("history", Setting::Busy, &[], &[
        |this, window, cx| run(Cmd::History)(this, window, cx),
    ]),
    scenario("history-filter", Setting::Busy, &[], &[
        |this, window, cx| run(Cmd::History)(this, window, cx),
        |this, _, cx| this.filter_graph("src", 30, cx),
    ]),
    scenario("rebase", Setting::Clean, &[], &[
        |this, window, cx| this.show(Section::Changes, window, cx),
        |this, window, cx| this.rearrange("HEAD~5", window, cx),
    ]),
    scenario("rebase-stopped", Setting::Clean, &[STORE], &[
        |this, window, cx| this.show(Section::Changes, window, cx),
        |this, _, cx| this.stop_in_a_rebase(cx),
    ]),
    scenario("pushing", Setting::Busy, &[STORE], &[
        |this, window, cx| this.show(Section::Changes, window, cx),
        |this, _, cx| this.seem_to_push(cx),
    ]),
    scenario("new-tag", Setting::Busy, &[], &[
        |this, window, cx| run(Cmd::History)(this, window, cx),
        |this, window, cx| this.tag_head("v0.4.0", window, cx),
    ]),
    scenario("commit", Setting::Busy, &[], &[
        |this, window, cx| run(Cmd::History)(this, window, cx),
        |this, _, cx| this.choose_row(4, cx),
    ]),
    scenario("author", Setting::Busy, &["src/berth.rs"], &[
        |this, window, cx| this.put_caret(6, 18, window, cx),
    ]),
    scenario("line-history", Setting::Clean, &[STORE], &[
        |this, window, cx| this.put_caret(39, 10, window, cx),
        |this, window, cx| run(Cmd::LineHistory)(this, window, cx),
    ]),
    scenario("file-history", Setting::Busy, &["src/tide.rs"], &[
        |this, window, cx| run(Cmd::FileHistory)(this, window, cx),
    ]),
    scenario("reflog", Setting::Busy, &[], &[
        |this, window, cx| run(Cmd::Reflog)(this, window, cx),
    ]),
    scenario("conflict", Setting::Conflict, &[], &[
        |this, window, cx| this.show(Section::Changes, window, cx),
        |this, window, cx| this.merge_first(window, cx),
    ]),
    scenario("abort", Setting::Conflict, &[], &[
        |this, window, cx| this.show(Section::Changes, window, cx),
        |this, window, cx| run(Cmd::AbortOperation)(this, window, cx),
    ]),
    scenario("markdown", Setting::Busy, &["docs/berths.md"], &[
        |this, window, cx| run(Cmd::Preview)(this, window, cx),
    ]),
    scenario("markdown-aside", Setting::Busy, &["docs/berths.md"], &[
        |this, window, cx| run(Cmd::PreviewAside)(this, window, cx),
        |this, window, cx| this.put_caret(44, 0, window, cx),
    ]),
    scenario("svg", Setting::Clean, &["docs/harbor.svg"], &[
        |this, window, cx| run(Cmd::PreviewAside)(this, window, cx),
    ]),
    scenario("picture", Setting::Busy, &["docs/quay.png"], &[]),
    scenario("picture-diff", Setting::Busy, &["docs/quay.png"], &[
        |this, window, cx| this.show(Section::Changes, window, cx),
        |this, window, cx| run(Cmd::DiffFile)(this, window, cx),
    ]),
    scenario("review", Setting::Busy, &[STORE], &[
        |this, window, cx| this.show(Section::Changes, window, cx),
        |this, window, cx| run(Cmd::DiffFile)(this, window, cx),
        |this, window, cx| run(Cmd::ViewedAndOn)(this, window, cx),
        |this, window, cx| run(Cmd::ViewedAndOn)(this, window, cx),
    ]),
    scenario("notes", Setting::Busy, &[STORE], &[
        |this, _, cx| this.write_notes(cx),
        |this, window, cx| run(Cmd::DiffFile)(this, window, cx),
        |this, window, cx| this.show(Section::Notes, window, cx),
    ]),
    scenario("note-field", Setting::Busy, &[STORE], &[
        |this, _, cx| this.write_notes(cx),
        |this, window, cx| run(Cmd::DiffFile)(this, window, cx),
        |this, window, cx| run(Cmd::AddNote)(this, window, cx),
    ]),
    scenario("note-card", Setting::Clean, &[STORE], &[
        |this, _, cx| this.write_notes(cx),
        |this, window, cx| this.show(Section::Notes, window, cx),
        |this, window, cx| this.go_to_note(2, window, cx),
    ]),
    scenario("compare-branches", Setting::Clean, &[], &[
        |this, window, cx| this.show(Section::Changes, window, cx),
        |this, window, cx| this.compare_the_branches(window, cx),
    ]),
    scenario("compare-copy", Setting::Clean, &[STORE], &[
        |this, window, cx| run(Cmd::ShowCompare)(this, window, cx),
        |this, window, cx| this.compare_a_copy(window, cx),
    ]),
    scenario("kept-copies", Setting::Busy, &["src/tide.rs"], &[
        |this, _, cx| this.touch_outside("// The table ends with the year.\n", cx),
        |this, _, cx| this.touch_outside("// The next one comes in December.\n", cx),
        |_, _, _| {},
        |this, window, cx| run(Cmd::FileHistory)(this, window, cx),
    ]),
    scenario("words", Setting::Clean, &["src/berth.rs", STORE], &[
        |this, window, cx| this.put_caret(38, 0, window, cx),
        |this, window, cx| this.type_text("        let ", window, cx),
        |this, window, cx| this.type_text("b", window, cx),
        |this, window, cx| this.type_text("o", window, cx),
        |this, window, cx| this.type_text("o", window, cx),
    ]),
    scenario("scripts", Setting::Busy, &["web/package.json"], &[
        |this, window, cx| this.show(Section::Scripts, window, cx),
    ]),
    scenario("run-script", Setting::Busy, &[STORE], &[
        |this, window, cx| run(Cmd::RunScript)(this, window, cx),
    ]),
    scenario("no-git", Setting::Plain, &["README.md"], &[
        |this, window, cx| this.show(Section::Changes, window, cx),
    ]),
    scenario("huge", Setting::Busy, &["visits-2026.log"], &[
        |this, window, cx| this.put_caret(400_000, 0, window, cx),
        |this, window, cx| this.type_text("The gauge of berth 4 was read by hand from here on.\n", window, cx),
    ]),
    scenario("huge-find", Setting::Busy, &["visits-2026.log"], &[
        |this, window, cx| this.put_caret(250_000, 0, window, cx),
        |this, window, cx| run(Cmd::Find)(this, window, cx),
        |this, window, cx| this.type_query("berth 5", window, cx),
        |_, _, _| {},
    ]),
    scenario("huge-replace", Setting::Busy, &["visits-2026.log"], &[
        |this, window, cx| run(Cmd::Replace)(this, window, cx),
        |this, window, cx| this.type_query("berth 5", window, cx),
        |this, window, cx| run(Cmd::ReplaceAll)(this, window, cx),
        |_, _, _| {},
    ]),
    scenario("huge-diff", Setting::Busy, &["gauges.txt"], &[
        |this, window, cx| run(Cmd::DiffFile)(this, window, cx),
        |_, _, _| {},
        |_, _, _| {},
        |_, _, _| {},
    ]),
    scenario("huge-line", Setting::Busy, &["positions.json"], &[
        |this, window, cx| this.put_caret(0, 2_000, window, cx),
        |this, window, cx| run(Cmd::AddNext)(this, window, cx),
        |this, window, cx| run(Cmd::AddNext)(this, window, cx),
    ]),
    scenario("changed-on-disk", Setting::Busy, &["src/berth.rs"], &[
        |this, window, cx| this.put_caret(10, 0, window, cx),
        |this, window, cx| this.type_text("    /// Of the quay wall, in metres.\n", window, cx),
        |this, _, cx| this.touch_outside("// the port office was here\n", cx),
    ]),
    scenario("deleted", Setting::Busy, &["src/berth.rs"], &[
        |this, _, cx| this.lose_outside(cx),
    ]),
    scenario("binary", Setting::Busy, &["harbor.db"], &[]),
    scenario("unsaved", Setting::Busy, &["README.md"], &[
        |this, window, cx| this.put_caret(1, 0, window, cx),
        |this, window, cx| this.type_text("\nThe season opens on 1 April.\n", window, cx),
        |this, window, cx| run(Cmd::CloseTab)(this, window, cx),
    ]),
    scenario("switch-blocked", Setting::Busy, &[STORE], &[
        |this, window, cx| this.show(Section::Changes, window, cx),
        |this, window, cx| this.switch_into_trouble(window, cx),
    ]),
    scenario("git-error", Setting::Busy, &[STORE], &[
        |this, window, cx| this.show(Section::Changes, window, cx),
        |this, window, cx| this.merge_into_trouble(window, cx),
    ]),
    scenario("sign-in", Setting::Busy, &[STORE], &[
        |this, _, cx| this.ask_who_it_is(cx),
    ]),
    scenario("old-git", Setting::Plain, &["README.md"], &[
        |this, window, cx| this.show(Section::Changes, window, cx),
        |this, _, cx| this.have_an_old_git(cx),
    ]),
    scenario("pick", Setting::Clean, &[STORE], &[
        |this, window, cx| run(Cmd::CherryPick)(this, window, cx),
    ]),
    scenario("long-name", Setting::Clean, &["notes/minutes of the meeting with the port office about the dredging of berths 5 and 6, second draft.md", STORE], &[]),
    scenario("settings", Setting::Busy, &[STORE], &[
        |this, window, cx| run(Cmd::Settings)(this, window, cx),
    ]),
    scenario("about", Setting::Busy, &[STORE], &[
        |this, window, cx| run(Cmd::About)(this, window, cx),
    ]),
];

/// Every scenario by name.
#[cfg(test)]
pub fn names() -> impl Iterator<Item = &'static str> {
    SCENARIOS.iter().map(|scenario| scenario.name)
}

/// The scenario named on the command line, prepared. `--theme dark` and
/// `--scale 1.5` go with it.
pub fn from_args(args: impl IntoIterator<Item = String>) -> Result<Option<Stage>> {
    let args: Vec<String> = args.into_iter().collect();
    let value = |flag: &str| {
        let at = args.iter().position(|arg| arg == flag)?;
        Some(args.get(at + 1).cloned().unwrap_or_default())
    };
    let Some(name) = value("--scenario") else {
        return Ok(None);
    };
    let Some(scenario) = SCENARIOS.iter().find(|scenario| scenario.name == name) else {
        let names: Vec<_> = SCENARIOS.iter().map(|scenario| scenario.name).collect();
        bail!("no scenario \"{name}\"; there are: {}", names.join(", "));
    };
    let appearance = match value("--theme").as_deref() {
        None => Appearance::System,
        Some("dark") => Appearance::Dark,
        Some("light") => Appearance::Light,
        Some(other) => bail!("no theme \"{other}\": dark or light"),
    };
    let scale = match value("--scale") {
        None => 1.,
        Some(scale) => scale.parse().context("a scale is a number like 1.5")?,
    };
    let stage = prepare(scenario)?;
    let settings = Settings {
        appearance,
        scale,
        // The remote is a folder; nothing new comes by itself.
        fetch_seconds: 0,
        recent_folders: stage.folder.iter().cloned().collect(),
        ..Settings::default()
    };
    settings.save(&crate::config::settings_path(&stage.data))?;
    Ok(Some(stage))
}

/// `--data <folder>` keeps the settings and tabs of a run apart from the
/// usual ones.
pub fn data_folder() -> Option<PathBuf> {
    let mut args = std::env::args().skip_while(|arg| arg != "--data").skip(1);
    args.next().map(PathBuf::from)
}

fn prepare(scenario: &'static Scenario) -> Result<Stage> {
    let place = std::env::temp_dir().join(format!("textncode-{}{}", scenario.name, own()));
    if place.exists() {
        std::fs::remove_dir_all(&place)
            .with_context(|| format!("{} is still in use", place.display()))?;
    }
    let data = place.join("data");
    let lost = || format!("{} is gone", place.display());
    std::fs::create_dir_all(&data).with_context(lost)?;
    let place = crate::files::plain(&place.canonicalize().with_context(lost)?);
    let folder = match scenario.setting {
        Setting::Several => place.join("port"),
        _ => place.join("harbor"),
    };
    match scenario.setting {
        Setting::Several => port(&folder)?,
        Setting::Nothing => {
            return Ok(Stage {
                data,
                folder: None,
                files: Vec::new(),
                steps: scenario.steps,
            });
        }
        Setting::Plain => lay_out(&folder)?,
        Setting::Clean => history(&place, &folder)?,
        Setting::Busy => {
            history(&place, &folder)?;
            work(&folder)?;
        }
        Setting::Conflict => {
            history(&place, &folder)?;
            clash(&folder)?;
        }
    }
    for name in scenario.files {
        match *name {
            "visits-2026.log" => write(&folder, name, &log_of_visits())?,
            "gauges.txt" => {
                let gauges = log_of_visits();
                write(&folder, name, &gauges)?;
                git(&folder, Author::Iryna, 1, &["add", name])?;
                git(
                    &folder,
                    Author::Iryna,
                    1,
                    &["commit", "--quiet", "--message", "The gauges of the year"],
                )?;
                // Corrected by hand in three places.
                let changed = gauges
                    .replacen("Nordlys", "Nordlys II", 1)
                    .replacen(
                        "2026-11-14T20:12:35Z  berth 6",
                        "2026-11-14T20:12:35Z  berth 1",
                        1,
                    )
                    .replacen("2026-11-23T15:41:29Z", "2026-11-23T15:41:30Z", 1);
                write(&folder, name, &changed)?;
            }
            "positions.json" => write(&folder, name, &line_of_positions())?,
            "harbor.db" => std::fs::write(folder.join(name), [0, 0, 1, 0, 1, 0, 16, 16, 0, 0])?,
            "docs/quay.png" => {
                let picture = include_bytes!("../assets/icon.png");
                let place = folder.join("docs").join("quay.png");
                image::load_from_memory(picture)?
                    .thumbnail(160, 160)
                    .save(&place)?;
                git(&folder, Author::Tom, 2, &["add", name])?;
                let message = "Draw the quay";
                git(
                    &folder,
                    Author::Tom,
                    2,
                    &["commit", "--quiet", "--message", message, "--", name],
                )?;
                std::fs::write(&place, picture)?;
            }
            long if long.len() > 60 => write(&folder, long, "# Dredging\n\nThe second draft.\n")?,
            _ => {}
        }
    }
    Ok(Stage {
        data,
        files: scenario
            .files
            .iter()
            .map(|name| name.split('/').fold(folder.clone(), |p, part| p.join(part)))
            .collect(),
        folder: Some(folder),
        steps: scenario.steps,
    })
}

/// The same scenario starts in the same folder, so the runs of a design review
/// leave one behind and not many.
#[cfg(not(test))]
fn own() -> String {
    String::new()
}

/// Tests prepare the same scenarios at the same time: each has a folder of its
/// own.
#[cfg(test)]
fn own() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("-{}-{number}", std::process::id())
}

impl Stage {
    pub fn begin(self, cx: &mut App) {
        let sessions = crate::config::sessions_dir(&config::shared(cx).read(cx).data);
        let store = Store::new(&sessions).ok();
        show_window(store, None, cx, move |workbench, window, cx| {
            workbench.open_paths(self.folder.into_iter().collect(), window, cx);
            let (files, steps) = (self.files, self.steps);
            cx.spawn_in(window, async move |this, cx| {
                // git answers when it can; the steps need to know the project.
                for _ in 0..40 {
                    cx.background_executor().timer(PAUSE / 4).await;
                    if this
                        .read_with(cx, |this, _| this.knows_project())
                        .unwrap_or(true)
                    {
                        break;
                    }
                }
                for file in files {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.open_paths(vec![file], window, cx);
                    });
                    cx.background_executor().timer(PAUSE / 3).await;
                }
                for step in steps {
                    cx.background_executor().timer(PAUSE).await;
                    let _ = this.update_in(cx, step);
                }
            })
            .detach();
        });
    }
}

// The project

const FILES: &[(&str, &str)] = &[
    ("README.md", include_str!("scenario/harbor/README.md")),
    ("Cargo.toml", include_str!("scenario/harbor/Cargo.toml")),
    (
        ".editorconfig",
        include_str!("scenario/harbor/editorconfig"),
    ),
    (".gitignore", "/target\n*.log\n"),
    ("src/main.rs", include_str!("scenario/harbor/src/main.rs")),
    ("src/berth.rs", include_str!("scenario/harbor/src/berth.rs")),
    ("src/tide.rs", include_str!("scenario/harbor/src/tide.rs")),
    (
        "src/ledger/mod.rs",
        include_str!("scenario/harbor/src/ledger/mod.rs"),
    ),
    (STORE, include_str!("scenario/harbor/src/ledger/store.rs")),
    (
        "src/ledger/restore.rs",
        include_str!("scenario/harbor/src/ledger/restore.rs"),
    ),
    (
        "tests/ledger.rs",
        include_str!("scenario/harbor/tests/ledger.rs"),
    ),
    (
        "docs/berths.md",
        include_str!("scenario/harbor/docs/berths.md"),
    ),
    (
        "docs/harbor.svg",
        include_str!("scenario/harbor/docs/harbor.svg"),
    ),
    ("web/app.ts", include_str!("scenario/harbor/web/app.ts")),
    (
        "web/Berths.vue",
        include_str!("scenario/harbor/web/Berths.vue"),
    ),
    (
        "web/berths.css",
        include_str!("scenario/harbor/web/berths.css"),
    ),
    (
        "web/package.json",
        include_str!("scenario/harbor/web/package.json"),
    ),
    // Under another name here: the lockfiles of npm are never versioned.
    (
        "web/package-lock.json",
        include_str!("scenario/harbor/web/lock.json"),
    ),
    (
        "web/tsconfig.json",
        include_str!("scenario/harbor/web/tsconfig.json"),
    ),
    (
        "web/tsconfig.build.json",
        include_str!("scenario/harbor/web/tsconfig.build.json"),
    ),
    (
        "web/index.html",
        include_str!("scenario/harbor/web/index.html"),
    ),
];

const TODO: &str = include_str!("scenario/harbor/notes/todo.md");

fn source(name: &str) -> &'static str {
    FILES
        .iter()
        .find(|(known, _)| *known == name)
        .map_or("", |(_, text)| text)
}

fn write(folder: &Path, name: &str, text: &str) -> Result<()> {
    let path = name
        .split('/')
        .fold(folder.to_path_buf(), |path, part| path.join(part));
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, text).with_context(|| format!("cannot write {}", path.display()))
}

fn lay_out(folder: &Path) -> Result<()> {
    for (name, text) in FILES {
        write(folder, name, text)?;
    }
    write(folder, "tides.csv", &tides())
}

/// Four tides a day for the last days of the year.
fn tides() -> String {
    let mut table = String::new();
    for day in 15..=31 {
        for tide in 0..4 {
            let minutes = (day * 49 + tide * 372) % 1440;
            let high = if tide % 2 == 0 { 3.4 } else { 0.6 };
            let height = high + f64::from(day % 7) * 0.1;
            table.push_str(&format!(
                "2026-12-{day},{:02}:{:02},{height:.1}\n",
                minutes / 60,
                minutes % 60
            ));
        }
    }
    table
}

/// A log above the size the editor colours and folds.
/// Enough to be read in parts.
fn log_of_visits() -> String {
    const SHIPS: [&str; 5] = ["Albatros", "Nordlys", "Santa Rosa", "Kittiwake", "Ostara"];
    let mut log = String::new();
    let mut seconds = 0u64;
    while log.len() < 34 * 1024 * 1024 {
        seconds += 17 + seconds % 23;
        let (hour, minute) = (seconds / 3600 % 24, seconds / 60 % 60);
        let day = 1 + seconds / 86_400 % 28;
        log.push_str(&format!(
            "2026-11-{day:02}T{hour:02}:{minute:02}:{:02}Z  berth {}  {:<11} {:>5.1} m  {}\n",
            seconds % 60,
            1 + seconds % 6,
            SHIPS[(seconds % 5) as usize],
            8. + (seconds % 240) as f64 / 10.,
            if seconds.is_multiple_of(3) {
                "arrived"
            } else {
                "left"
            },
        ));
    }
    log
}

/// Everything in one line, as programs write it for each other.
fn line_of_positions() -> String {
    const PLACES: [&str; 4] = ["Одеса", "Tromsø", "A Coruña", "Gdańsk"];
    let rows = (0..9_000).map(|row| {
        let (north, east) = (4_300 + row * 7 % 2_600, row * 13 % 3_100);
        format!(
            r#"{{"place":"{}","at":[{}.{:02},{}.{:02}],"berths":{}}}"#,
            PLACES[row % 4],
            north / 100,
            north % 100,
            east / 100,
            east % 100,
            1 + row % 9
        )
    });
    format!("[{}]", rows.collect::<Vec<_>>().join(","))
}

// Its history

#[derive(Clone, Copy)]
enum Author {
    Iryna,
    Marek,
    Tom,
}

impl Author {
    fn name(self) -> (&'static str, &'static str) {
        match self {
            Author::Iryna => ("Iryna Kovalenko", "iryna@example.com"),
            Author::Marek => ("Marek Dvorak", "marek@example.com"),
            Author::Tom => ("Tom Hale", "tom@example.com"),
        }
    }
}

/// git by one of the authors, `hours` ago.
fn git(folder: &Path, author: Author, hours: i64, args: &[&str]) -> Result<()> {
    let (name, email) = author.name();
    let time = jiff::Timestamp::now().as_second() - hours * 3600 - 1260;
    let date = format!("{time} +0000");
    let output = Command::new("git")
        .current_dir(folder)
        .args(args)
        .env("GIT_AUTHOR_NAME", name)
        .env("GIT_AUTHOR_EMAIL", email)
        .env("GIT_COMMITTER_NAME", name)
        .env("GIT_COMMITTER_EMAIL", email)
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
        .output()
        .context("a scenario needs git")?;
    if !output.status.success() {
        bail!(
            "git {}: {}{}",
            args.join(" "),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(())
}

fn history(place: &Path, folder: &Path) -> Result<()> {
    use Author::{Iryna, Marek, Tom};
    std::fs::create_dir_all(folder)?;
    let commit = |author: Author, hours: i64, message: &str, files: &[(&str, String)]| {
        for (name, text) in files {
            write(folder, name, text)?;
        }
        git(folder, author, hours, &["add", "--all"])?;
        git(folder, author, hours, &["commit", "--quiet", "-m", message])
    };
    let run = |author: Author, hours: i64, args: &[&str]| git(folder, author, hours, args);
    let whole = |name: &'static str| (name, source(name).to_string());

    run(Iryna, 400, &["init", "--quiet", "--initial-branch=main"])?;
    for (key, value) in [
        ("user.name", "Iryna Kovalenko"),
        ("user.email", "iryna@example.com"),
        ("commit.gpgsign", "false"),
        ("tag.gpgsign", "false"),
        ("core.autocrlf", "false"),
    ] {
        run(Iryna, 400, &["config", key, value])?;
    }
    let readme = source("README.md")
        .split("\n## Tides")
        .next()
        .unwrap_or_default()
        .to_string();
    let main = source("src/main.rs")
        .replace("mod ledger;\n", "")
        .replace("use ledger::Ledger;\n", "");
    let tide = source("src/tide.rs").replace(
        "\npub fn lowest(day: &str) -> Result<f32> {\n    of(day)?\n        .iter()\n        .map(|tide| tide.height)\n        .reduce(f32::min)\n        .context(\"the table ends before this day\")\n}\n",
        "",
    );
    commit(
        Iryna,
        390,
        "First commit",
        &[
            ("README.md", readme.clone()),
            whole("Cargo.toml"),
            whole(".editorconfig"),
            whole(".gitignore"),
            ("src/main.rs", "fn main() {}\n".into()),
        ],
    )?;
    commit(
        Iryna,
        371,
        "Read the tide table",
        &[("src/tide.rs", tide), ("tides.csv", tides())],
    )?;
    commit(
        Iryna,
        348,
        "List the free berths",
        &[whole("src/berth.rs"), ("src/main.rs", main)],
    )?;
    run(Iryna, 347, &["tag", "v0.1.0"])?;

    run(Marek, 340, &["switch", "--quiet", "-c", "feature/ledger"])?;
    let store = source(STORE);
    let first_store = store
        .replace("/// How long a booking may wait in memory.\nconst FLUSH_EVERY: Duration = Duration::from_millis(500);\n\n", "")
        .replace("        if self.last_flush.elapsed() >= FLUSH_EVERY {\n            self.flush()?;\n        }\n", "")
        .replace(", flushed at most twice a second", "");
    commit(
        Marek,
        322,
        "Keep the bookings in a ledger",
        &[whole("src/ledger/mod.rs"), (STORE, first_store)],
    )?;
    commit(
        Marek,
        298,
        "Flush the ledger at most twice a second",
        &[whole(STORE)],
    )?;
    run(Iryna, 290, &["switch", "--quiet", "main"])?;
    commit(
        Iryna,
        276,
        "Tell the lowest tide of a day",
        &[whole("src/tide.rs")],
    )?;
    run(
        Iryna,
        250,
        &["merge", "--quiet", "--no-ff", "--no-edit", "feature/ledger"],
    )?;
    commit(
        Marek,
        226,
        "Restore the ledger after a crash\n\nA crash can tear only the last line: the file is written from the front\nand synced in whole lines. The torn line is dropped, the rest is kept.",
        &[whole("src/ledger/restore.rs"), whole("src/main.rs")],
    )?;
    run(
        Tom,
        220,
        &["switch", "--quiet", "-c", "fix/night-of-25-hours"],
    )?;
    commit(
        Tom,
        202,
        "Count the night the clocks change",
        &[whole("README.md")],
    )?;
    run(Iryna, 200, &["switch", "--quiet", "main"])?;
    commit(
        Iryna,
        178,
        "Show the free berths on a web page",
        &[
            whole("docs/berths.md"),
            whole("docs/harbor.svg"),
            whole("web/app.ts"),
            whole("web/index.html"),
            whole("web/Berths.vue"),
            whole("web/package.json"),
            whole("web/berths.css"),
            whole("web/package-lock.json"),
            whole("web/tsconfig.json"),
            whole("web/tsconfig.build.json"),
        ],
    )?;
    run(
        Iryna,
        154,
        &[
            "merge",
            "--quiet",
            "--no-ff",
            "--no-edit",
            "fix/night-of-25-hours",
        ],
    )?;
    run(Iryna, 153, &["tag", "v0.2.0"])?;

    run(Tom, 140, &["switch", "--quiet", "-c", "feature/mail"])?;
    commit(
        Tom,
        118,
        "Send the booking by mail",
        &[("src/mail.rs", "pub fn send(ship: &str, berth: u16) {\n    println!(\"{ship} goes to berth {berth}\");\n}\n".into())],
    )?;
    commit(
        Tom,
        96,
        "Take the sender from the settings",
        &[("src/mail.rs", "pub fn send(from: &str, ship: &str, berth: u16) {\n    println!(\"{from}: {ship} goes to berth {berth}\");\n}\n".into())],
    )?;
    run(
        Marek,
        90,
        &["switch", "--quiet", "-c", "rework/store", "main"],
    )?;
    commit(
        Marek,
        71,
        "Flush after every tenth booking",
        &[(
            STORE,
            store.replace(
                "if self.last_flush.elapsed() >= FLUSH_EVERY {",
                "if self.pending >= 10 {",
            ),
        )],
    )?;
    run(Iryna, 60, &["switch", "--quiet", "main"])?;
    commit(
        Iryna,
        47,
        "Test a ledger with a torn last line",
        &[whole("tests/ledger.rs")],
    )?;

    // The remote: a bare copy with one commit this one hasn't seen.
    let origin = place.join("origin.git");
    let (origin_text, colleague) = (origin.to_string_lossy(), place.join("colleague"));
    git(
        place,
        Iryna,
        46,
        &["clone", "--quiet", "--bare", "harbor", "origin.git"],
    )?;
    run(Iryna, 46, &["remote", "add", "origin", &origin_text])?;
    run(Iryna, 46, &["fetch", "--quiet", "origin"])?;
    run(
        Iryna,
        46,
        &["branch", "--quiet", "--set-upstream-to=origin/main", "main"],
    )?;
    git(
        place,
        Tom,
        20,
        &["clone", "--quiet", "origin.git", "colleague"],
    )?;
    write(
        &colleague,
        "web/style.css",
        "li {\n  font-size: 1.25rem;\n}\n",
    )?;
    git(&colleague, Tom, 20, &["add", "--all"])?;
    git(
        &colleague,
        Tom,
        20,
        &["commit", "--quiet", "-m", "Larger type for the quay"],
    )?;
    git(&colleague, Tom, 20, &["push", "--quiet"])?;

    commit(
        Iryna,
        23,
        "Sort the berths by depth",
        &[(
            "src/berth.rs",
            source("src/berth.rs").replace(
                "the deepest first.",
                "the deepest first: it fits every ship.",
            ),
        )],
    )
}

/// The whole port office: the busy repository between four others.
fn port(folder: &Path) -> Result<()> {
    use Author::{Iryna, Marek, Tom};
    let harbor = folder.join("harbor");
    history(folder, &harbor)?;
    work(&harbor)?;
    // The remote and the colleague's copy stand beside the folder.
    for name in ["origin.git", "colleague"] {
        let aside = folder.with_file_name(format!("port-{name}"));
        std::fs::rename(folder.join(name), &aside)
            .with_context(|| format!("{name} can't go to {}", aside.display()))?;
        if name == "origin.git" {
            let address = aside.to_string_lossy();
            git(
                &harbor,
                Iryna,
                1,
                &["remote", "set-url", "origin", &address],
            )?;
        }
    }
    let begin = |name: &str, author: Author, files: &[(&str, &str)]| {
        let place = folder.join(name);
        for (file, text) in files {
            write(&place, file, text)?;
        }
        git(
            &place,
            author,
            600,
            &["init", "--quiet", "--initial-branch=main"],
        )?;
        for (key, value) in [
            ("user.name", "Iryna Kovalenko"),
            ("user.email", "iryna@example.com"),
            ("commit.gpgsign", "false"),
            ("core.autocrlf", "false"),
        ] {
            git(&place, author, 600, &["config", key, value])?;
        }
        git(&place, author, 590, &["add", "--all"])?;
        git(
            &place,
            author,
            590,
            &["commit", "--quiet", "-m", "First commit"],
        )?;
        Ok::<_, anyhow::Error>(place)
    };
    // Behind its remote by two commits, on another branch.
    let mail = begin(
        "mail",
        Tom,
        &[("README.md", "# Mail\n"), ("src/send.ts", "export {};\n")],
    )?;
    let remote = folder.with_file_name("port-mail.git");
    let address = remote.to_string_lossy().into_owned();
    git(&mail, Tom, 500, &["switch", "--quiet", "-c", "develop"])?;
    for (hours, text) in [(400, "one"), (300, "two")] {
        write(&mail, "src/send.ts", &format!("export const {text} = 1;\n"))?;
        git(
            &mail,
            Tom,
            hours,
            &["commit", "--quiet", "--all", "-m", &format!("Say {text}")],
        )?;
    }
    git(
        &mail,
        Tom,
        200,
        &["clone", "--quiet", "--bare", ".", &address],
    )?;
    git(&mail, Tom, 200, &["remote", "add", "origin", &address])?;
    git(&mail, Tom, 200, &["fetch", "--quiet", "origin"])?;
    git(
        &mail,
        Tom,
        200,
        &["branch", "--quiet", "--set-upstream-to=origin/develop"],
    )?;
    git(&mail, Tom, 200, &["reset", "--quiet", "--hard", "HEAD~2"])?;
    // No remote, one new file.
    let tides = begin(
        "tides",
        Marek,
        &[("2026.csv", "day,low,high\n"), ("README.md", "# Tides\n")],
    )?;
    write(&tides, "2027.csv", "day,low,high\n")?;
    // Nothing to do.
    begin(
        "website",
        Iryna,
        &[
            ("index.html", "<h1>The port</h1>\n"),
            ("css/main.css", "h1 {\n    margin: 0;\n}\n"),
        ],
    )?;
    // A branch nobody has seen, with a remote that waits for it.
    let pilots = begin("pilots", Marek, &[("README.md", "# Pilots\n")])?;
    let remote = folder.with_file_name("port-pilots.git");
    let address = remote.to_string_lossy().into_owned();
    git(
        &pilots,
        Marek,
        100,
        &["clone", "--quiet", "--bare", ".", &address],
    )?;
    git(&pilots, Marek, 100, &["remote", "add", "origin", &address])?;
    git(
        &pilots,
        Marek,
        100,
        &["switch", "--quiet", "-c", "feature/night-shift"],
    )?;
    write(&pilots, "shifts.md", "# Night shift\n")?;
    git(&pilots, Marek, 90, &["add", "--all"])?;
    git(
        &pilots,
        Marek,
        90,
        &["commit", "--quiet", "-m", "Plan the night shift"],
    )
}

/// What is on the table right now: one file staged, two changed, one new, and
/// something set aside.
fn work(folder: &Path) -> Result<()> {
    let now = Author::Iryna;
    write(
        folder,
        "web/app.ts",
        &source("web/app.ts").replace("toFixed(1)", "toFixed(2)"),
    )?;
    git(
        folder,
        now,
        8,
        &["stash", "push", "--quiet", "-m", "two digits for the depth"],
    )?;
    write(
        folder,
        "src/tide.rs",
        &source("src/tide.rs").replace(
            "the table ends before this day",
            "the port office has no table for this day",
        ),
    )?;
    git(folder, now, 2, &["add", "src/tide.rs"])?;
    let store = source(STORE)
        .replace(
            "        self.file.write_all(line.as_bytes())?;\n        self.file.write_all(b\"\\n\")?;\n        self.pending += 1;\n",
            "        // One write: a crash between two would leave a line without its end.\n        self.file.write_all(format!(\"{line}\\n\").as_bytes())?;\n        self.pending = self.pending.saturating_add(1);\n",
        )
        .replace(
            "    pub fn path(&self) -> &Path {\n        &self.path\n    }\n",
            "    pub fn path(&self) -> &Path {\n        &self.path\n    }\n\n    /// Whether a crash now would lose a booking.\n    pub fn is_waiting(&self) -> bool {\n        self.pending > 0\n    }\n",
        );
    write(folder, STORE, &store)?;
    write(
        folder,
        "README.md",
        &source("README.md").replace(
            "Every line is one booking or\none change of it, so the file can be read and repaired by hand.",
            "Every line is one booking or\none change of it, so the file can be read, searched and repaired by hand.",
        ),
    )?;
    write(folder, "notes/todo.md", TODO)
}

/// A merge of two opinions about the same lines.
fn clash(folder: &Path) -> Result<()> {
    let now = Author::Iryna;
    let store = source(STORE)
        .replace("from_millis(500)", "from_millis(250)")
        .replace(
            "if self.last_flush.elapsed() >= FLUSH_EVERY {",
            "if self.last_flush.elapsed() >= FLUSH_EVERY || self.pending > 50 {",
        );
    write(folder, STORE, &store)?;
    git(
        folder,
        now,
        3,
        &[
            "commit",
            "--quiet",
            "--all",
            "-m",
            "Flush sooner when many bookings wait",
        ],
    )?;
    let repository = Git::discover(folder).context("the folder was just made one")?;
    match repository.change(&["merge", "rework/store"]) {
        Err(error) if error.said.contains("CONFLICT") => Ok(()),
        Err(error) => bail!("{error}"),
        Ok(_) => bail!("the two branches were meant to clash"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage(name: &str) -> Result<Option<Stage>> {
        from_args(["textncode", "--scenario", name, "--theme", "dark"].map(String::from))
    }

    fn clear(stage: &Stage) {
        let place = stage.data.parent().unwrap();
        // Read-only objects of git can't be deleted on Windows as they are.
        let _ = std::fs::remove_dir_all(place);
    }

    #[test]
    fn every_scenario_has_a_name_of_its_own() {
        let mut names: Vec<_> = names().collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
        let error = stage("nope").err().unwrap().to_string();
        assert!(error.contains("editor") && error.contains("conflict"));
        assert!(from_args(["textncode".to_string()]).unwrap().is_none());
        let theme = ["textncode", "--scenario", "welcome", "--theme", "pink"];
        assert!(from_args(theme.map(String::from)).is_err());
    }

    #[test]
    fn the_busy_project_has_something_of_everything() {
        let stage = stage("changes").unwrap().unwrap();
        let folder = stage.folder.clone().unwrap();
        let git = Git::discover(&folder).unwrap();
        let status = crate::git::status::Status::read(&git).unwrap();
        assert_eq!((status.staged.len(), status.changed.len()), (1, 2));
        assert_eq!((status.untracked.len(), status.ahead), (1, 1));
        let refs = crate::git::refs::Refs::read(&git).unwrap();
        assert_eq!((refs.tags.len(), refs.stash.len()), (2, 1));
        assert!(refs.local().count() >= 5);
        // The replacements above go by text: each has to have found its place.
        let diff = git.read(&["diff", "--stat"]).unwrap();
        assert!(
            diff.contains("store.rs") && diff.contains("README.md"),
            "{diff}"
        );
        let store = std::fs::read_to_string(folder.join(STORE)).unwrap();
        assert!(store.contains("saturating_add") && store.contains("is_waiting"));
        clear(&stage);
    }

    #[test]
    fn the_merge_stops_at_one_file() {
        let stage = stage("conflict").unwrap().unwrap();
        let git = Git::discover(stage.folder.as_ref().unwrap()).unwrap();
        let status = crate::git::status::Status::read(&git).unwrap();
        assert_eq!(status.conflicts.len(), 1);
        assert_eq!(status.conflicts[0].name, STORE);
        clear(&stage);
    }
}

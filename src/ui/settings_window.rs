//! The Settings window (spec 10): one column of sections, a filter, the
//! keyboard table with its recorder, About. Every control works at once.

use super::command::{self, Cmd};
use super::config;
use super::controls::{button, drawing, field, hint, key_caps, switch, text_button};
use super::files::{Asked, ask};
use super::theme::{CONTROL, hsla, mono, palette, u};
use super::title_bar;
use crate::assets::LOGO;
use crate::config::{PRODUCT_NAME, folders_path, sessions_dir};
use crate::files::disk::reason;
use crate::files::{human_size, name_of};
use crate::git::Unfit;
use crate::session::Store;
use crate::settings::{
    Appearance, Every, FETCH_INTERVALS, FONT_SIZES, MergeMode, PullMode, SCALES, Settings,
    TAB_WIDTHS, TreeOrder,
};
use crate::terminal;
use crate::text::encoding::{Charset, LineEnding};
use crate::window_frame::Opening;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// The sections in their order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Appearance,
    Editor,
    Files,
    Search,
    Git,
    Compare,
    Npm,
    Keyboard,
    Updates,
    About,
}

impl Page {
    const ALL: [Page; 10] = [
        Page::Appearance,
        Page::Editor,
        Page::Files,
        Page::Search,
        Page::Git,
        Page::Compare,
        Page::Npm,
        Page::Keyboard,
        Page::Updates,
        Page::About,
    ];

    fn title(self) -> &'static str {
        match self {
            Page::Appearance => "Appearance",
            Page::Editor => "Editor",
            Page::Files => "Files",
            Page::Search => "Search",
            Page::Git => "Git",
            Page::Compare => "Compare",
            Page::Npm => "npm",
            Page::Keyboard => "Keyboard",
            Page::Updates => "Updates",
            Page::About => "About",
        }
    }
}

/// A setting that is on or off.
type Flag = fn(&mut Settings) -> &mut bool;

/// A setting that is written by hand.
type Words = fn(&mut Settings) -> &mut String;

#[derive(Clone, Copy)]
enum Control {
    Switch(Flag),
    /// A choice from a menu.
    Choice(Choice),
    Text(Words),
    Theme,
    Recovery,
    TryTerminal,
    /// text\ncode as git difftool and mergetool (spec 18.6), or as the editor
    /// git opens for messages (spec 3.8).
    GitTold(Told),
    /// What is known about a newer version.
    Updates,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Scale,
    FontSize,
    LineHeight,
    TabWidth,
    Encoding,
    Ending,
    Pull,
    Merge,
    Fetch,
    Cap,
    Order,
    Terminal,
    Updates,
}

/// The terminals of this computer, looked for once.
static TERMINALS: LazyLock<Vec<terminal::Terminal>> = LazyLock::new(terminal::found);

const SYSTEM: &str = "System";

const HEIGHTS: [u32; 12] = [16, 18, 20, 22, 24, 26, 28, 30, 32, 36, 40, 48];

const CAPS: [usize; 4] = [5_000, 20_000, 50_000, 200_000];

impl Choice {
    fn options(self) -> Vec<String> {
        match self {
            Choice::Scale => SCALES
                .iter()
                .map(|scale| format!("{:.0}%", scale * 100.))
                .collect(),
            Choice::FontSize => FONT_SIZES.map(|size| format!("{size} px")).collect(),
            Choice::LineHeight => HEIGHTS.map(|height| format!("{height} px")).to_vec(),
            Choice::TabWidth => TAB_WIDTHS.iter().map(ToString::to_string).collect(),
            Choice::Encoding => Charset::OFFERED
                .iter()
                .map(|charset| charset.name().to_string())
                .collect(),
            Choice::Ending => ["LF", "CRLF"].map(String::from).to_vec(),
            Choice::Pull => ["Merge", "Rebase", "Only fast-forward"]
                .map(String::from)
                .to_vec(),
            Choice::Merge => [
                "As git is set up",
                "Always a merge commit",
                "Only fast-forward",
            ]
            .map(String::from)
            .to_vec(),
            Choice::Fetch => FETCH_INTERVALS.map(interval).to_vec(),
            Choice::Updates => ["Every day", "Every week", "Every month"]
                .map(String::from)
                .to_vec(),
            Choice::Cap => CAPS.map(crate::files::grouped).to_vec(),
            Choice::Order => TreeOrder::ALL
                .map(|order| order.label().to_string())
                .to_vec(),
            Choice::Terminal => std::iter::once(SYSTEM)
                .chain(TERMINALS.iter().map(|terminal| terminal.name))
                .chain(std::iter::once(terminal::CUSTOM))
                .map(String::from)
                .collect(),
        }
    }

    fn now(self, settings: &Settings) -> String {
        match self {
            Choice::Scale => format!("{:.0}%", settings.scale * 100.),
            Choice::FontSize => format!("{} px", settings.font_size),
            Choice::LineHeight => format!("{} px", settings.line_height),
            Choice::TabWidth => settings.tab_width.to_string(),
            Choice::Encoding => settings.charset().name().to_string(),
            Choice::Ending => settings.ending.name().to_string(),
            Choice::Pull => {
                let index = PullMode::ALL.iter().position(|mode| *mode == settings.pull);
                self.options()[index.unwrap_or_default()].clone()
            }
            Choice::Merge => {
                let index = MergeMode::ALL
                    .iter()
                    .position(|mode| *mode == settings.merge);
                self.options()[index.unwrap_or_default()].clone()
            }
            Choice::Fetch => interval(settings.fetch_seconds),
            Choice::Updates => {
                let index = Every::ALL
                    .iter()
                    .position(|every| *every == settings.updates_every);
                self.options()[index.unwrap_or_default()].clone()
            }
            Choice::Cap => crate::files::grouped(settings.search_cap),
            Choice::Order => settings.tree_order.label().into(),
            Choice::Terminal if settings.terminal.is_empty() => SYSTEM.into(),
            Choice::Terminal => settings.terminal.clone(),
        }
    }

    fn set(self, settings: &mut Settings, index: usize) {
        match self {
            Choice::Scale => settings.scale = SCALES[index],
            Choice::FontSize => settings.font_size = FONT_SIZES.start() + index as u32,
            Choice::LineHeight => settings.line_height = HEIGHTS[index],
            Choice::TabWidth => settings.tab_width = TAB_WIDTHS[index],
            Choice::Encoding => settings.encoding = Charset::OFFERED[index].name().to_string(),
            Choice::Ending => settings.ending = [LineEnding::Lf, LineEnding::Crlf][index],
            Choice::Pull => settings.pull = PullMode::ALL[index],
            Choice::Merge => settings.merge = MergeMode::ALL[index],
            Choice::Fetch => settings.fetch_seconds = FETCH_INTERVALS[index],
            Choice::Updates => settings.updates_every = Every::ALL[index],
            Choice::Cap => settings.search_cap = CAPS[index],
            Choice::Order => settings.tree_order = TreeOrder::ALL[index],
            Choice::Terminal => {
                settings.terminal = match index {
                    0 => String::new(),
                    _ => self.options().swap_remove(index),
                }
            }
        }
    }
}

fn interval(seconds: u32) -> String {
    match seconds {
        0 => "Never".into(),
        60 => "Every minute".into(),
        _ => format!("Every {} minutes", seconds / 60),
    }
}

struct Setting {
    page: Page,
    label: &'static str,
    about: &'static str,
    control: Control,
}

const fn row(page: Page, label: &'static str, about: &'static str, control: Control) -> Setting {
    Setting {
        page,
        label,
        about,
        control,
    }
}

/// The wheel zooms with the key that stands for Ctrl on each system.
const WHEEL_ZOOM: &str = if cfg!(target_os = "macos") {
    "Cmd and the wheel change the text size"
} else {
    "Ctrl and the wheel change the text size"
};

#[rustfmt::skip]
const SETTINGS: &[Setting] = &[
    row(Page::Appearance, "Theme", "System follows the operating system", Control::Theme),
    row(Page::Appearance, "Interface scale", "Everything but the text of files", Control::Choice(Choice::Scale)),
    row(Page::Appearance, "Window title", "${folderName}, ${activeEditorShort}, ${activeEditorMedium}, ${activeEditorLong}, ${appName}", Control::Text(|s| &mut s.window_title)),
    row(Page::Appearance, "Tabs in several rows", "Off means one row that scrolls", Control::Switch(|s| &mut s.tab_rows)),

    row(Page::Editor, "Font", "The first one that this computer has", Control::Text(|s| &mut s.font)),
    row(Page::Editor, "Text size", "The text of files and diffs", Control::Choice(Choice::FontSize)),
    row(Page::Editor, "Line height", "From one line to the next", Control::Choice(Choice::LineHeight)),
    row(Page::Editor, "Zoom with the wheel", WHEEL_ZOOM, Control::Switch(|s| &mut s.wheel_zoom)),
    row(Page::Editor, "Word wrap", "Long lines go on below instead of past the edge", Control::Switch(|s| &mut s.word_wrap)),
    row(Page::Editor, "Minimap", "The whole file small at the right", Control::Switch(|s| &mut s.minimap)),
    row(Page::Editor, "Indent guides", "Thin lines between the levels", Control::Switch(|s| &mut s.indent_guides)),
    row(Page::Editor, "Colored brackets", "A color for each depth, and a guide for the pair around the caret", Control::Switch(|s| &mut s.bracket_colors)),
    row(Page::Editor, "Rulers", "Lines at these columns", Control::Text(|s| &mut s.rulers)),
    row(Page::Editor, "Show whitespace", "Spaces and tabs as marks", Control::Switch(|s| &mut s.show_whitespace)),
    row(Page::Editor, "Show control characters", "By their names, in place of nothing", Control::Switch(|s| &mut s.show_control)),
    row(Page::Editor, "Mark spaces at the end of a line", "", Control::Switch(|s| &mut s.mark_trailing)),
    row(Page::Editor, "Show colors", "The first letter of #ff8800 or rgb() stands on its color", Control::Switch(|s| &mut s.show_colors)),
    row(Page::Editor, "Mark TODO and FIXME", "", Control::Switch(|s| &mut s.mark_words)),
    row(Page::Editor, "Author of the line", "Who changed the line of the caret last, and when", Control::Switch(|s| &mut s.line_author)),
    row(Page::Editor, "Smooth scrolling and caret", "Off when the system asks for less motion", Control::Switch(|s| &mut s.smooth)),
    row(Page::Editor, "Close brackets and quotes", "Typing one adds the other", Control::Switch(|s| &mut s.auto_close)),
    row(Page::Editor, "Edit both HTML tags", "The closing tag follows the opening one", Control::Switch(|s| &mut s.linked_tags)),
    row(Page::Editor, "Offer words while typing", "Those of the open files; Tab takes one", Control::Switch(|s| &mut s.offer_words)),
    row(Page::Editor, "Indent with spaces", "Off means a tab; a file's own indent goes first", Control::Switch(|s| &mut s.spaces)),
    row(Page::Editor, "Indent width", "For files that don't show one", Control::Choice(Choice::TabWidth)),
    row(Page::Editor, "Respect .editorconfig", "Indent, trimming and the last line from the project", Control::Switch(|s| &mut s.editorconfig)),
    row(Page::Editor, "Simplify large files", "No colors above 4 MB. Files above 32 MB never have them", Control::Switch(|s| &mut s.simplify_large)),

    row(Page::Files, "Bring back unsaved tabs", "After quitting and after a crash", Control::Switch(|s| &mut s.restore_unsaved)),
    row(Page::Files, "Keep earlier versions", "Of files that are not committed yet, for two weeks; they are in the history of the file", Control::Switch(|s| &mut s.keep_versions)),
    row(Page::Files, "Kept between two runs", "Unsaved text, earlier versions, messages of commits nobody made, marks of viewed files, old searches", Control::Recovery),
    row(Page::Files, "Start with an empty tab", "When there is nothing to bring back", Control::Switch(|s| &mut s.start_empty)),
    row(Page::Files, "Trim trailing spaces on save", "Where .editorconfig says nothing", Control::Switch(|s| &mut s.trim_on_save)),
    row(Page::Files, "Tabs to spaces on save", "In files that are indented with spaces", Control::Switch(|s| &mut s.spaces_on_save)),
    row(Page::Files, "Files that keep their tabs", "", Control::Text(|s| &mut s.keep_tabs)),
    row(Page::Files, "Language by name", "A pattern and the name of a language", Control::Text(|s| &mut s.file_types)),
    row(Page::Files, "Nest related files", "package-lock.json under package.json", Control::Switch(|s| &mut s.nest)),
    row(Page::Files, "What is nested", "$1 is what the star stands for", Control::Text(|s| &mut s.nesting)),
    row(Page::Files, "Nest tests", "app.test.ts under app.ts, in any language", Control::Switch(|s| &mut s.nest_tests)),
    row(Page::Files, "Sort the tree by", "Folders always stand first", Control::Choice(Choice::Order)),
    row(Page::Files, "List of open files", "Below the tree, folded at first", Control::Switch(|s| &mut s.open_files)),
    row(Page::Files, "Show ignored files", "Faded, when git leaves them out", Control::Switch(|s| &mut s.show_ignored)),
    row(Page::Files, "Line endings of new files", "Existing files keep theirs", Control::Choice(Choice::Ending)),
    row(Page::Files, "Encoding when in doubt", "For old files that don't tell theirs", Control::Choice(Choice::Encoding)),
    row(Page::Files, "Ask before deleting", "Deleted files go to the trash either way", Control::Switch(|s| &mut s.confirm_delete)),
    row(Page::Files, "Ask before moving", "When something is dragged in the tree", Control::Switch(|s| &mut s.confirm_move)),

    row(Page::Search, "Leave out", "Files that are never searched", Control::Text(|s| &mut s.search_leave_out)),
    row(Page::Search, "Match case", "A capital letter in the query does it too", Control::Switch(|s| &mut s.search_case)),
    row(Page::Search, "Regular expressions", "How a new window starts", Control::Switch(|s| &mut s.search_regex)),
    row(Page::Search, "Search unsaved text", "Open tabs as they are, not as they were saved", Control::Switch(|s| &mut s.search_unsaved)),
    row(Page::Search, "Lines around a match", "Two above it and two below, in the results of a project", Control::Switch(|s| &mut s.search_around)),
    row(Page::Search, "Stop after", "Matches in one search of a project", Control::Choice(Choice::Cap)),

    row(Page::Git, "Commit everything", "When nothing is staged", Control::Switch(|s| &mut s.commit_all)),
    row(Page::Git, "Pull", "How your commits and the remote's come together", Control::Choice(Choice::Pull)),
    row(Page::Git, "Merge", "When the branch could just move on", Control::Choice(Choice::Merge)),
    row(Page::Git, "Push tags along", "Those with a message, when their commits are pushed", Control::Switch(|s| &mut s.push_tags)),
    row(Page::Git, "Ask before syncing", "Sync pulls and then pushes", Control::Switch(|s| &mut s.confirm_sync)),
    row(Page::Git, "Fetch by itself", "Looks for new commits, changes no files", Control::Choice(Choice::Fetch)),
    row(Page::Git, "Prune on fetch", "Remote branches that are gone from the server go here too", Control::Switch(|s| &mut s.prune)),
    row(Page::Git, "Prune tags as well", "Deletes every tag the server doesn't have, your own unsent ones too", Control::Switch(|s| &mut s.prune_tags)),
    row(Page::Git, "Look in the folders above", "A folder inside a repository shows that repository", Control::Switch(|s| &mut s.parent_repository)),
    row(Page::Git, "Leave out spaces", "Changes of spaces and tabs alone don't show in comparisons", Control::Switch(|s| &mut s.overlook.spaces)),
    row(Page::Git, "Leave out blank lines", "The same for lines without text", Control::Switch(|s| &mut s.overlook.blank)),
    row(Page::Git, "Color moved blocks", "Lines that only moved have a color of their own", Control::Switch(|s| &mut s.overlook.moved)),
    row(Page::Git, "Go to the next conflict", "After one is solved", Control::Switch(|s| &mut s.next_conflict)),
    row(Page::Git, "Delete unmerged branches", "How the question about a branch starts", Control::Switch(|s| &mut s.force_branch)),
    row(Page::Git, "Ask before discarding", "Undo brings them back until the window closes", Control::Switch(|s| &mut s.confirm_discard)),
    row(Page::Git, "Type the branch for a hard reset", "When it would leave commits behind", Control::Switch(|s| &mut s.typed_reset)),
    row(Page::Git, "Use for git difftool and mergetool", "Writes text\\ncode into the global settings of git", Control::GitTold(Told::Tool)),
    row(Page::Git, "Edit messages of git here", "For git in a terminal: writes text\\ncode into its global settings as the editor", Control::GitTold(Told::Editor)),

    row(Page::Compare, "Leave out of folders", "Besides what .gitignore leaves out", Control::Text(|s| &mut s.compare_leave_out)),
    row(Page::Compare, "Folders by size and date", "Quick, without reading the files", Control::Switch(|s| &mut s.compare_quick)),
    row(Page::Compare, "Line endings and encoding", "CRLF, LF and a byte order mark are no difference", Control::Switch(|s| &mut s.compare.endings)),
    row(Page::Compare, "Spaces", "How many spaces and tabs is no difference", Control::Switch(|s| &mut s.compare.spaces)),
    row(Page::Compare, "Blank lines", "Blank lines are no difference", Control::Switch(|s| &mut s.compare.blank)),
    row(Page::Compare, "Case", "Hello and hello are the same", Control::Switch(|s| &mut s.compare.case)),
    row(Page::Compare, "Lines by pattern", "Lines that match a pattern below are no difference", Control::Switch(|s| &mut s.compare.patterns)),
    row(Page::Compare, "Patterns", "Regular expressions, apart by ;", Control::Text(|s| &mut s.compare_patterns)),
    row(Page::Compare, "Moved blocks", "Lines that only moved have a color of their own", Control::Switch(|s| &mut s.compare_moved)),

    row(Page::Npm, "Terminal", "Where scripts run", Control::Choice(Choice::Terminal)),
    row(Page::Npm, "Custom program", "When Custom is chosen", Control::Text(|s| &mut s.terminal_program)),
    row(Page::Npm, "Its arguments", "{folder} and {command} are filled in", Control::Text(|s| &mut s.terminal_arguments)),
    row(Page::Npm, "Try it", "Runs npm --version in your data folder", Control::TryTerminal),

    row(Page::Updates, "Look for a newer version", "Asks GitHub, and tells you when there is one", Control::Switch(|s| &mut s.updates)),
    row(Page::Updates, "How often", "", Control::Choice(Choice::Updates)),
    row(Page::Updates, "This version", "", Control::Updates),
];

/// An option picked from a menu.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = textncode, no_json)]
struct Pick(usize, usize);

pub(super) struct SettingsWindow {
    focus: FocusHandle,
    filter: Entity<InputState>,
    /// The command whose new keys are waited for.
    recording: Option<(Cmd, Subscription)>,
    said: Option<String>,
    /// The next press deletes what is kept.
    clearing: bool,
    /// How much is kept between two runs, once that is counted.
    kept: Option<u64>,
    /// The lines for git are shown; the next press writes them.
    telling: Option<Told>,
    /// The section the next press sets back.
    resetting: Option<Page>,
    scroll: ScrollHandle,
    /// The section to bring into view with the next frame.
    go_to: Option<Page>,
    /// The fields of the settings that are written by hand, by their rows.
    fields: BTreeMap<usize, Entity<InputState>>,
    _subscriptions: Vec<Subscription>,
}

/// What git is told to do with this program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Told {
    Tool,
    Editor,
}

/// The keys of the global settings of git and their values. git runs the
/// commands through its shell, so the path has forward slashes.
fn git_lines(told: Told, exe: &std::path::Path) -> Vec<(String, String)> {
    let exe = exe.display().to_string().replace('\\', "/");
    if told == Told::Editor {
        return vec![("core.editor".into(), format!("\"{exe}\" --wait"))];
    }
    [
        ("diff.tool", "textncode".to_string()),
        (
            "difftool.textncode.cmd",
            format!("\"{exe}\" --diff --wait \"$LOCAL\" \"$REMOTE\""),
        ),
        ("merge.tool", "textncode".to_string()),
        (
            "mergetool.textncode.cmd",
            format!("\"{exe}\" --merge --wait \"$LOCAL\" \"$REMOTE\" \"$BASE\" \"$MERGED\""),
        ),
        ("mergetool.textncode.trustExitCode", "false".to_string()),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_string(), value))
    .collect()
}

/// What stands there, when it is another program.
fn read_from_git(key: &str, place: &[String]) -> Option<String> {
    let read = std::process::Command::new("git")
        .arg("config")
        .args(place)
        .args(["--get", key])
        .output()
        .ok()?;
    let value = String::from_utf8_lossy(&read.stdout).trim().to_string();
    (!value.is_empty() && !value.contains("textncode")).then_some(value)
}

/// Write the lines with git itself, to `place`: its global settings, or a file
/// of a test's own.
fn write_to_git(lines: &[(String, String)], place: &[String]) -> Result<(), String> {
    for (key, value) in lines {
        let done = std::process::Command::new("git")
            .arg("config")
            .args(place)
            .args([key, value])
            .output()
            .map_err(|e| e.to_string())?;
        if !done.status.success() {
            return Err(String::from_utf8_lossy(&done.stderr).trim().to_string());
        }
    }
    Ok(())
}

/// The one Settings window there is.
struct Opened(AnyWindowHandle, WeakEntity<SettingsWindow>);

impl Global for Opened {}

pub(super) fn is_it(window: AnyWindowHandle, cx: &App) -> bool {
    cx.try_global::<Opened>()
        .is_some_and(|opened| opened.0.window_id() == window.window_id())
}

/// Open the window at a section, or bring the open one to the front.
pub(super) fn open(page: Page, cx: &mut App) {
    let opened = cx
        .try_global::<Opened>()
        .map(|opened| (opened.0, opened.1.clone()));
    if let Some((window, view)) = opened {
        let shown = window.update(cx, |_, window, cx| {
            window.activate_window();
            view.update(cx, |this, cx| {
                this.go_to = Some(page);
                cx.notify();
            })
        });
        if matches!(shown, Ok(Ok(()))) {
            return;
        }
    }
    let scale = config::settings(cx).scale;
    let standard = size(px(760. * scale), px(720. * scale));
    let opening = Opening::new(super::frame::over(standard, cx), standard, cx);
    let options = WindowOptions {
        window_bounds: Some(opening.bounds),
        display_id: opening.display,
        window_min_size: Some(size(px(560.), px(400.))),
        titlebar: Some(TitlebarOptions {
            title: Some(format!("Settings - {PRODUCT_NAME}").into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(10.), px(10.))),
        }),
        app_owns_titlebar_drag: true,
        ..Default::default()
    };
    let task = gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| SettingsWindow::new(page, window, cx))
    });
    cx.spawn(async move |cx| match task.await {
        Ok((window, view)) => {
            cx.update(|cx| cx.set_global(Opened(window, view.downgrade())));
        }
        Err(e) => log::error!("cannot open the settings: {e}"),
    })
    .detach();
}

/// Keys that dialogs and lists need for themselves.
const TAKEN: [&str; 6] = ["enter", "escape", "tab", "shift-tab", "up", "down"];

impl SettingsWindow {
    pub(super) fn new(page: Page, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter settings and keys"));
        let typed = cx.subscribe(&filter, |_, _, _: &InputEvent, cx| cx.notify());
        let changed = cx.observe_in(&config::shared(cx), window, |this, _, window, cx| {
            this.fill_fields(window, cx);
            cx.notify();
        });
        let mut settings = config::settings(cx).clone();
        let updates = super::updates::shared(cx);
        let found = cx.observe(&updates, |_, _, cx| cx.notify());
        let mut subscriptions = vec![typed, changed, found];
        let mut fields = BTreeMap::new();
        for (index, setting) in SETTINGS.iter().enumerate() {
            let Control::Text(words) = setting.control else {
                continue;
            };
            let value = words(&mut settings).clone();
            let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
            subscriptions.push(
                cx.subscribe(&input, move |_, input, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        let typed = input.read(cx).value().to_string();
                        config::update(cx, |settings| *words(settings) = typed);
                    }
                }),
            );
            fields.insert(index, input);
        }
        let lost = cx.on_focus_lost(window, |this, window, cx| window.focus(&this.focus, cx));
        subscriptions.push(lost);
        filter.update(cx, |input, cx| input.focus(window, cx));
        Self::count_kept(cx);
        SettingsWindow {
            kept: None,
            focus: cx.focus_handle(),
            filter,
            recording: None,
            said: None,
            telling: None,
            clearing: false,
            resetting: None,
            scroll: ScrollHandle::new(),
            go_to: (page != Page::Appearance).then_some(page),
            fields,
            _subscriptions: subscriptions,
        }
    }

    /// Bring the fields up to settings that were changed somewhere else.
    fn fill_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut settings = config::settings(cx).clone();
        for (index, input) in &self.fields {
            let Control::Text(words) = SETTINGS[*index].control else {
                continue;
            };
            let value = words(&mut settings).clone();
            if input.read(cx).value() != value {
                input.update(cx, |input, cx| input.set_value(value, window, cx));
            }
        }
    }

    /// The first press shows the lines, the second one writes them.
    fn tell_git(&mut self, told: Told, cx: &mut Context<Self>) {
        if self.telling != Some(told) {
            self.telling = Some(told);
            cx.notify();
            return;
        }
        self.telling = None;
        let exe = std::env::current_exe().unwrap_or_default();
        // A test must not change the settings of the computer it runs on.
        let place = if cfg!(test) {
            let file = config::shared(cx).read(cx).data.join("gitconfig");
            vec!["--file".to_string(), file.display().to_string()]
        } else {
            vec!["--global".to_string()]
        };
        let editor = read_from_git("core.editor", &place);
        self.said = Some(match (write_to_git(&git_lines(told, &exe), &place), told) {
            (Ok(()), Told::Tool) => "git difftool and git mergetool open text\\ncode now".into(),
            (Ok(()), Told::Editor) => match editor {
                Some(before) => format!("git opens text\\ncode for messages now, and not {before}"),
                None => "git opens text\\ncode for messages now".into(),
            },
            (Err(why), _) => format!("git refused: {why}"),
        });
        cx.notify();
    }

    fn try_terminal(&mut self, cx: &mut Context<Self>) {
        let data = config::shared(cx).read(cx).data.clone();
        self.said = super::scripts::run_in_terminal(&data, Some("npm --version"), cx)
            .err()
            .map(|error| error.to_string());
        cx.notify();
    }

    // The keyboard

    fn record(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        let listening = cx.intercept_keystrokes(move |event, _, cx| {
            let keys = event.keystroke.clone();
            let _ = view.update(cx, |this, cx| this.take_keys(&keys, cx));
            cx.stop_propagation();
        });
        window.focus(&self.focus, cx);
        self.recording = Some((cmd, listening));
        self.said = None;
        cx.notify();
    }

    fn take_keys(&mut self, keystroke: &Keystroke, cx: &mut Context<Self>) {
        let Some((cmd, _)) = self.recording.take() else {
            return;
        };
        cx.notify();
        let keys = keystroke.unparse(command::HOST);
        match keys.as_str() {
            "escape" => return,
            "backspace" | "delete" => {
                config::update(cx, |settings| {
                    settings.keys.insert(cmd.name(), String::new());
                });
                return;
            }
            taken if TAKEN.contains(&taken) => {
                self.said = Some("Lists and dialogs need this key: press another one.".into());
                return;
            }
            _ => {}
        }
        let other = command::taken_by(&keys, cmd);
        config::update(cx, |settings| {
            // A key means one thing: the command it belonged to goes without.
            if let Some(other) = other {
                settings.keys.insert(other.name(), String::new());
            }
            settings.keys.insert(cmd.name(), keys.clone());
        });
        self.said = other.map(|other| {
            let label = other.label().trim_end_matches("...");
            format!(
                "{} was \"{label}\", which has no key now.",
                command::pretty(&keys)
            )
        });
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.clearing = !self.clearing;
        if !self.clearing {
            super::clear_kept(cx);
            Self::count_kept(cx);
        }
        cx.notify();
    }

    /// Off the main thread: the copies may be in use, and there can be many.
    fn count_kept(cx: &mut Context<Self>) {
        let data = config::shared(cx).read(cx).data.clone();
        let shelf = config::shelf(cx);
        let counting = cx.background_spawn(async move {
            let notes = std::fs::metadata(folders_path(&data)).map_or(0, |meta| meta.len());
            Store::size(&sessions_dir(&data)) + notes + shelf.open().size()
        });
        cx.spawn(async move |this, cx| {
            let kept = counting.await;
            let _ = this.update(cx, |this, cx| {
                this.kept = Some(kept);
                cx.notify();
            });
        })
        .detach();
    }

    /// The first press asks, the second one does it.
    fn reset_section(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.resetting.take() == Some(page) {
            config::update(cx, |settings| reset(settings, page));
        } else {
            self.resetting = Some(page);
        }
        cx.notify();
    }

    fn export_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asking = ask(Asked::Place, None, "textncode-keys.json", window);
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = asking.await else {
                return;
            };
            let written = serde_json::to_vec_pretty(&command::table())
                .map_err(std::io::Error::from)
                .and_then(|bytes| std::fs::write(&path, bytes));
            let name = name_of(&path);
            let _ = this.update(cx, |this, cx| {
                this.said = Some(match written {
                    Ok(()) => format!("The keys are in {name}"),
                    Err(e) => format!("Couldn't write {name}: {}", reason(&e)),
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn import_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asking = ask(Asked::File, None, "", window);
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = asking.await else {
                return;
            };
            let read = std::fs::read(&path)
                .map_err(|e| reason(&e))
                .and_then(|bytes| {
                    serde_json::from_slice(&bytes)
                        .map_err(|_| "it is no file with keys".to_string())
                });
            let name = name_of(&path);
            let _ = this.update(cx, |this, cx| {
                this.said = Some(match read {
                    Ok(table) => {
                        let (own, strange) = command::from_table(table);
                        config::update(cx, |settings| settings.keys = own);
                        if strange.is_empty() {
                            format!("The keys are those of {name} now")
                        } else {
                            format!(
                                "Taken from {name}, but not understood: {}",
                                strange.join(", ")
                            )
                        }
                    }
                    Err(why) => format!("Couldn't read {name}: {why}"),
                });
                cx.notify();
            });
        })
        .detach();
    }

    // Drawing

    fn fits(&self, texts: &[&str], cx: &App) -> bool {
        let typed = self.filter.read(cx).value().trim().to_lowercase();
        typed.is_empty()
            || texts
                .iter()
                .any(|text| text.to_lowercase().contains(&typed))
    }

    fn section(&self, page: Page, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let body: Vec<AnyElement> = match page {
            Page::Keyboard => self.keyboard(cx),
            Page::About if self.fits(&["About", "version", "licence"], cx) => {
                vec![about(cx).into_any_element()]
            }
            Page::About => Vec::new(),
            _ => {
                let shown: Vec<_> = SETTINGS
                    .iter()
                    .enumerate()
                    .filter(|(_, setting)| {
                        setting.page == page
                            && self.fits(&[setting.label, setting.about, page.title()], cx)
                    })
                    .collect();
                shown
                    .into_iter()
                    .map(|(index, setting)| {
                        self.setting_row(index, setting, window, cx)
                            .into_any_element()
                    })
                    .collect()
            }
        };
        if body.is_empty() {
            return None;
        }
        Some(
            div()
                .debug_selector(move || format!("page.{}", page.title()))
                .flex()
                .flex_col()
                .pt(u(18.))
                .child(
                    div()
                        .h(u(28.))
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(page.title()),
                        )
                        .when(page == Page::Keyboard, |head| {
                            head.child(text_button("Export...", cx).on_click(
                                cx.listener(|this, _, window, cx| this.export_keys(window, cx)),
                            ))
                            .child(
                                text_button("Import...", cx).on_click(
                                    cx.listener(|this, _, window, cx| this.import_keys(window, cx)),
                                ),
                            )
                        })
                        .when(page != Page::About, |head| {
                            let label = if self.resetting == Some(page) {
                                "Press again to reset"
                            } else {
                                "Reset"
                            };
                            let name = format!("reset.{}", page.title());
                            head.child(
                                text_button(label, cx)
                                    .id(page.title())
                                    .debug_selector(move || name)
                                    .tooltip(hint("Set the whole section back to standard"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.reset_section(page, cx);
                                    })),
                            )
                        }),
                )
                .children(body),
        )
    }

    fn setting_row(
        &self,
        index: usize,
        setting: &'static Setting,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let mut settings = config::settings(cx).clone();
        let control = match setting.control {
            Control::Switch(flag) => {
                let on = *flag(&mut settings);
                switch(setting.label, on, cx, move |on, _, cx| {
                    config::update(cx, |settings| *flag(settings) = on);
                })
                .into_any_element()
            }
            Control::Choice(choice) => {
                let now = choice.now(&settings);
                div()
                    .id(setting.label)
                    .debug_selector(move || setting.label.to_string())
                    .h(u(26.))
                    .min_w(u(96.))
                    .pl(u(10.))
                    .pr(u(6.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(u(8.))
                    .rounded(CONTROL)
                    .border_1()
                    .border_color(hsla(p.input))
                    .hover(move |style| style.bg(p.hover()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |_, event: &ClickEvent, window, cx| {
                        let now = choice.now(config::settings(cx));
                        let mut menu = NativeMenu::new();
                        for (place, option) in choice.options().into_iter().enumerate() {
                            let on = option == now;
                            menu = menu.menu_with_check(option, on, Box::new(Pick(index, place)));
                        }
                        menu.show(event.position(), window, cx);
                    }))
                    .child(now)
                    .child(drawing("chevron-down", 12., hsla(p.muted)))
                    .into_any_element()
            }
            Control::Theme => theme_choice(settings.appearance, cx).into_any_element(),
            Control::Text(_) => div()
                .w(u(280.))
                .flex_none()
                .debug_selector(move || setting.label.to_string())
                .child(field(&self.fields[&index], false, window, cx))
                .into_any_element(),
            Control::Updates => super::updates::row(cx).into_any_element(),
            Control::GitTold(told) => {
                let is_asked = self.telling == Some(told);
                let lines = git_lines(told, &std::env::current_exe().unwrap_or_default());
                let shown = lines
                    .iter()
                    .map(|(key, value)| div().child(format!("git config --global {key} {value}")));
                // The lines name the program's path: they wrap instead of
                // pushing the button out of the window.
                div()
                    .w(u(320.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(u(4.))
                    .child(
                        button(
                            if is_asked {
                                "Press again to write"
                            } else {
                                "Use text\\ncode"
                            },
                            cx,
                        )
                        .debug_selector(move || format!("git.{told:?}"))
                        .on_click(cx.listener(move |this, _, _, cx| this.tell_git(told, cx))),
                    )
                    .when(is_asked, |column| {
                        column.child(
                            div()
                                .debug_selector(|| "git-tool.lines".into())
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(u(2.))
                                .font_family(super::theme::mono(cx))
                                .text_size(u(11.))
                                .children(shown),
                        )
                    })
                    .into_any_element()
            }
            Control::TryTerminal => button("Open terminal", cx)
                .on_click(cx.listener(|this, _, _, cx| this.try_terminal(cx)))
                .into_any_element(),
            Control::Recovery => {
                let size = self.kept.map(human_size).unwrap_or_default();
                let label = if self.clearing {
                    "Press again to clear"
                } else {
                    "Clear"
                };
                div()
                    .flex()
                    .items_center()
                    .gap(u(12.))
                    .child(div().text_color(hsla(p.muted)).child(size))
                    .child(
                        button(label, cx)
                            .tooltip(hint("What the open windows show stays"))
                            .on_click(cx.listener(|this, _, _, cx| this.clear(cx))),
                    )
                    .into_any_element()
            }
        };
        div()
            .min_h(u(40.))
            .py(u(7.))
            .flex()
            .items_center()
            .gap(u(16.))
            .border_b_1()
            .border_color(hsla(p.line))
            .child(div().w(u(200.)).flex_none().child(setting.label))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(u(11.))
                    .text_color(hsla(p.muted))
                    .child(setting.about),
            )
            .child(control)
    }

    fn keyboard(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = palette(cx);
        let own = config::settings(cx).keys.clone();
        command::all()
            .filter(|cmd| {
                let key = cmd.key().unwrap_or_default();
                self.fits(&[cmd.label(), &key, "Keyboard"], cx)
            })
            .map(|cmd| {
                let waits = self
                    .recording
                    .as_ref()
                    .is_some_and(|(known, _)| *known == cmd);
                let changed = own.contains_key(&cmd.name());
                let selector = format!("keys.{}", cmd.label());
                let keys = match cmd.key() {
                    _ if waits => div()
                        .text_color(hsla(p.accent))
                        .child("Press the keys. Backspace leaves none.")
                        .into_any_element(),
                    Some(key) => key_caps(&key, cx).into_any_element(),
                    None => div()
                        .text_color(hsla(p.muted))
                        .child("none")
                        .into_any_element(),
                };
                div()
                    .id(SharedString::from(cmd.name()))
                    .debug_selector(move || selector)
                    .h(u(30.))
                    .ml(u(-8.))
                    .px(u(8.))
                    .flex()
                    .items_center()
                    .gap(u(16.))
                    .rounded(CONTROL)
                    .hover(move |style| style.bg(p.hover()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| this.record(cmd, window, cx)))
                    .child(div().w(u(260.)).flex_none().child(cmd.label()))
                    .child(div().flex_1().child(keys))
                    .when(changed, |row| {
                        row.child(
                            text_button("Standard", cx)
                                .id(SharedString::from(format!("standard.{}", cmd.name())))
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    config::update(cx, |settings| {
                                        settings.keys.remove(&cmd.name());
                                    });
                                }),
                        )
                    })
                    .into_any_element()
            })
            .collect()
    }
}

/// Put a section back to what it was when the program was new.
fn reset(settings: &mut Settings, page: Page) {
    let mut standard = Settings::default();
    if page == Page::Keyboard {
        settings.keys.clear();
    }
    for setting in SETTINGS.iter().filter(|setting| setting.page == page) {
        match setting.control {
            Control::Switch(flag) => *flag(settings) = *flag(&mut standard),
            Control::Choice(choice) => {
                let now = choice.now(&standard);
                if let Some(index) = choice.options().iter().position(|option| *option == now) {
                    choice.set(settings, index);
                }
            }
            Control::Text(words) => words(settings).clone_from(words(&mut standard)),
            Control::Theme => settings.appearance = standard.appearance,
            Control::Recovery | Control::TryTerminal | Control::GitTold(_) | Control::Updates => {}
        }
    }
}

fn theme_choice(now: Appearance, cx: &App) -> Div {
    let p = palette(cx);
    let options = Appearance::ALL.into_iter().zip(["System", "Dark", "Light"]);
    div()
        .flex()
        .rounded(CONTROL)
        .border_1()
        .border_color(hsla(p.input))
        .overflow_hidden()
        .children(options.map(|(appearance, label)| {
            div()
                .id(label)
                .debug_selector(move || format!("theme.{label}"))
                .h(u(24.))
                .px(u(10.))
                .flex()
                .items_center()
                .when(now == appearance, |view| view.bg(p.chosen()))
                .when(now != appearance, |view| {
                    view.text_color(hsla(p.muted))
                        .hover(move |style| style.bg(p.hover()))
                })
                .cursor_pointer()
                .on_click(move |_, _, cx| {
                    config::update(cx, |settings| settings.appearance = appearance);
                })
                .child(label)
        }))
}

/// The licenses of everything in the program that others made.
const NOTICES: [(&str, &str); 3] = [
    ("THIRD-PARTY-NOTICES", "Rust crates"),
    ("assets/grammars.LICENSE", "Grammars of the languages"),
    ("assets/file-icons.LICENSE", "Icons of files"),
];

/// A file of the repository as it was in this version.
fn in_repository(file: &str) -> String {
    let repository = env!("CARGO_PKG_REPOSITORY");
    format!("{repository}/blob/v{}/{file}", env!("CARGO_PKG_VERSION"))
}

fn about(cx: &App) -> Div {
    let p = palette(cx);
    let data = config::shared(cx).read(cx).data.clone();
    let git = match (crate::git::unfit(), crate::git::version()) {
        (Some(Unfit::Old(version)), _) => format!("git {version}, too old"),
        (_, Some(version)) => format!("git {version}"),
        (_, None) => "git not found".into(),
    };
    let name = div()
        .text_size(u(18.))
        .font_family(mono(cx))
        .child(PRODUCT_NAME);
    let version = div()
        .text_color(hsla(p.muted))
        .child(format!("Version {}, {git}", env!("CARGO_PKG_VERSION")));
    let heading = div()
        .flex()
        .items_center()
        .gap(u(14.))
        .child(img(LOGO).size(u(52.)).flex_none())
        .child(
            div()
                .flex()
                .flex_col()
                .gap(u(2.))
                .child(name)
                .child(version),
        );
    let row = || div().flex().flex_wrap().items_center().gap(u(8.));
    let notices = NOTICES.map(|(file, label)| {
        button(label, cx).on_click(move |_, _, cx| cx.open_url(&in_repository(file)))
    });
    div()
        .flex()
        .flex_col()
        .gap(u(12.))
        .child(heading)
        .child("A text and code editor that keeps what you type and shows what changed. Free and open source, MIT or Apache-2.0, by Mykola Burakov.")
        .child(
            row()
                .child(
                    button("Documentation", cx)
                        .on_click(|_, _, cx| cx.open_url(&in_repository("README.md"))),
                )
                .child(
                    button("Source code", cx)
                        .on_click(|_, _, cx| cx.open_url(env!("CARGO_PKG_REPOSITORY"))),
                )
                .child(
                    button("Folder with your data", cx)
                        .on_click(move |_, _, cx| cx.reveal_path(&data)),
                ),
        )
        .child(
            row()
                .child(
                    div()
                        .text_color(hsla(p.muted))
                        .child("Licenses of what others made:"),
                )
                .children(notices),
        )
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        if let Some(page) = self.go_to.take() {
            let shown = Page::ALL.iter().position(|known| *known == page);
            self.scroll.scroll_to_top_of_item(shown.unwrap_or_default());
        }
        let sections: Vec<Div> = Page::ALL
            .iter()
            .filter_map(|page| self.section(*page, window, cx))
            .collect();
        let nothing = sections.is_empty();
        let frame = div()
            .size_full()
            .flex()
            .flex_col()
            .map(super::keep_focus)
            .child(title_bar::bar(
                format!("Settings - {PRODUCT_NAME}"),
                None,
                window,
                cx,
            ))
            .child(
                div()
                    .px(u(24.))
                    .pt(u(14.))
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(u(8.))
                    .child(field(&self.filter, false, window, cx))
                    .children(self.said.clone().map(|said| {
                        div()
                            .debug_selector(|| "settings.said".into())
                            .text_color(hsla(p.remove))
                            .child(said)
                    })),
            )
            .child(
                div()
                    .id("sections")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("sections-list")
                            .size_full()
                            .px(u(24.))
                            .pb(u(24.))
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .children(sections)
                            .when(nothing, |list| {
                                list.child(
                                    div()
                                        .pt(u(24.))
                                        .text_color(hsla(p.muted))
                                        .child("No setting fits"),
                                )
                            }),
                    )
                    .vertical_scrollbar(&self.scroll),
            );
        div()
            .id("settings")
            .key_context("Settings")
            .track_focus(&self.focus)
            .size_full()
            .bg(hsla(p.bg))
            .text_color(hsla(p.text))
            .font_family(".SystemUIFont")
            .text_size(u(12.))
            .on_action(cx.listener(|_, Pick(index, place): &Pick, _, cx| {
                if let Some(Control::Choice(choice)) = SETTINGS.get(*index).map(|s| s.control) {
                    let place = *place;
                    config::update(cx, |settings| choice.set(settings, place));
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, _| {
                if event.keystroke.key == "escape" && this.recording.is_none() {
                    window.remove_window();
                }
            }))
            .child(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn every_choice_can_be_made_and_is_shown() {
        for setting in SETTINGS {
            let Control::Choice(choice) = setting.control else {
                continue;
            };
            let mut settings = Settings::default();
            for (index, option) in choice.options().iter().enumerate() {
                choice.set(&mut settings, index);
                assert_eq!(choice.now(&settings), *option, "{}", setting.label);
            }
        }
    }

    #[test]
    fn a_section_is_reset_without_the_others() {
        let mut settings = Settings {
            word_wrap: false,
            rulers: "10".into(),
            tab_width: 8,
            fetch_seconds: 0,
            ..Settings::default()
        };
        settings.keys.insert("Save".into(), String::new());
        reset(&mut settings, Page::Editor);
        assert!(settings.word_wrap && settings.tab_width == 4);
        assert_eq!(settings.rulers, "80, 120");
        assert_eq!(settings.fetch_seconds, 0);
        reset(&mut settings, Page::Git);
        reset(&mut settings, Page::Keyboard);
        assert_eq!(settings, Settings::default());
    }

    #[test]
    fn labels_are_different_and_every_page_has_rows() {
        let mut labels: Vec<&str> = SETTINGS.iter().map(|setting| setting.label).collect();
        let count = labels.len();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), count);
        for page in &Page::ALL[..6] {
            assert!(SETTINGS.iter().any(|setting| setting.page == *page));
        }
    }
}

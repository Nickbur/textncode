//! The user's settings, kept as JSON in the data folder (spec 10). The
//! Settings window is the only place they are edited; the file is checked when
//! it is read.

use crate::text::encoding::{Charset, LineEnding};
use crate::text::sameness::{Leniency, Overlooked};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// How many folders and files the welcome screen remembers (spec 2.6).
pub const RECENT: usize = 10;

pub const SCALES: [f32; 6] = [0.9, 1., 1.1, 1.25, 1.5, 1.75];
pub const FONT_SIZES: std::ops::RangeInclusive<u32> = 9..=32;
pub const LINE_HEIGHTS: std::ops::RangeInclusive<u32> = 12..=60;
pub const TAB_WIDTHS: [usize; 4] = [2, 3, 4, 8];
/// Seconds between automatic fetches; 0 turns them off.
pub const FETCH_INTERVALS: [u32; 5] = [0, 60, 180, 600, 1800];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    System,
    #[default]
    Dark,
    Light,
}

impl Appearance {
    pub const ALL: [Appearance; 3] = [Appearance::System, Appearance::Dark, Appearance::Light];

    /// The choice that overrides the system's, if any.
    pub fn forced_dark(self) -> Option<bool> {
        match self {
            Appearance::System => None,
            Appearance::Dark => Some(true),
            Appearance::Light => Some(false),
        }
    }
}

/// How often it is asked for a newer version (spec 10.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Every {
    #[default]
    Day,
    Week,
    Month,
}

impl Every {
    pub const ALL: [Every; 3] = [Every::Day, Every::Week, Every::Month];

    pub fn seconds(self) -> i64 {
        let days = match self {
            Every::Day => 1,
            Every::Week => 7,
            Every::Month => 30,
        };
        days * 24 * 60 * 60
    }
}

/// How Pull brings the two sides together (spec 9.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PullMode {
    #[default]
    Merge,
    Rebase,
    FastForward,
}

impl PullMode {
    pub const ALL: [PullMode; 3] = [PullMode::Merge, PullMode::Rebase, PullMode::FastForward];

    pub fn flag(self) -> &'static str {
        match self {
            PullMode::Merge => "--no-rebase",
            PullMode::Rebase => "--rebase",
            PullMode::FastForward => "--ff-only",
        }
    }
}

/// Whether a merge that needs no commit of its own gets one (spec 8.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeMode {
    /// What the configuration of git says.
    #[default]
    Git,
    Commit,
    FastForward,
}

impl MergeMode {
    pub const ALL: [MergeMode; 3] = [MergeMode::Git, MergeMode::Commit, MergeMode::FastForward];

    pub fn flag(self) -> Option<&'static str> {
        match self {
            MergeMode::Git => None,
            MergeMode::Commit => Some("--no-ff"),
            MergeMode::FastForward => Some("--ff-only"),
        }
    }
}

/// The order of the tree (spec 7.2). Folders stand first in all of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TreeOrder {
    #[default]
    Name,
    /// By the ending, then by name.
    Type,
    /// What was changed last stands first.
    Modified,
}

impl TreeOrder {
    pub const ALL: [TreeOrder; 3] = [TreeOrder::Name, TreeOrder::Type, TreeOrder::Modified];

    pub fn label(self) -> &'static str {
        match self {
            TreeOrder::Name => "Name",
            TreeOrder::Type => "Type",
            TreeOrder::Modified => "Last change",
        }
    }
}

/// Where the details of a commit stand in the graph, and how large they are.
/// Each of the two places keeps sizes of its own.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CommitPanel {
    /// Right of the commits instead of below them.
    pub aside: bool,
    pub height: f32,
    pub width: f32,
    /// The part the message takes below the commits; the files have the rest.
    pub about_below: f32,
    /// The same right of the commits.
    pub about_aside: f32,
}

impl Default for CommitPanel {
    fn default() -> CommitPanel {
        CommitPanel {
            aside: false,
            height: 230.,
            width: 420.,
            about_below: 0.5,
            about_aside: 0.4,
        }
    }
}

impl CommitPanel {
    pub const LEAST_HEIGHT: f32 = 120.;
    pub const LEAST_WIDTH: f32 = 240.;
    /// The message and the files both stay in sight.
    pub const ABOUT: std::ops::RangeInclusive<f32> = 0.15..=0.85;

    /// The part of the message where the details stand now.
    pub fn about(&self) -> f32 {
        if self.aside {
            self.about_aside
        } else {
            self.about_below
        }
    }

    pub fn set_about(&mut self, part: f32) {
        let part = part.clamp(*Self::ABOUT.start(), *Self::ABOUT.end());
        if self.aside {
            self.about_aside = part;
        } else {
            self.about_below = part;
        }
    }

    fn is_whole(&self) -> bool {
        (Self::LEAST_HEIGHT..=10_000.).contains(&self.height)
            && (Self::LEAST_WIDTH..=10_000.).contains(&self.width)
            && Self::ABOUT.contains(&self.about_below)
            && Self::ABOUT.contains(&self.about_aside)
    }
}

const WINDOW_TITLE: &str =
    "${folderName}: ${activeEditorShort} | ${activeEditorMedium} - ${appName}";

const FONTS: &str = if cfg!(target_os = "macos") {
    "SF Mono, Menlo"
} else {
    "Consolas, Cascadia Mono"
};

const NESTING: &str = "*.ts: $1.js, $1.typegen.ts; *.js: $1.js.map, $1.min.js, $1.d.ts; *.jsx: $1.js; \
*.tsx: $1.ts, $1.typegen.ts; tsconfig.json: tsconfig.*.json; package.json: package-lock.json; \
*.mts: $1.typegen.ts; *.cts: $1.typegen.ts";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub appearance: Appearance,
    /// The size of everything but the editor's text.
    pub scale: f32,
    /// What the title of a window is put together from, see `title.rs`.
    pub window_title: String,
    /// Tabs that don't fit go on in a second row instead of scrolling.
    pub tab_rows: bool,
    /// Font families, the first one that is there is taken.
    pub font: String,
    pub font_size: u32,
    pub line_height: u32,
    pub wheel_zoom: bool,
    pub spaces: bool,
    pub tab_width: usize,
    pub editorconfig: bool,
    pub word_wrap: bool,
    pub minimap: bool,
    pub indent_guides: bool,
    pub bracket_colors: bool,
    /// Columns with a line, such as "80, 120".
    pub rulers: String,
    pub auto_close: bool,
    /// The closing tag of HTML changes together with the opening one.
    pub linked_tags: bool,
    /// Words of the open files while others are typed.
    pub offer_words: bool,
    /// Copies of the files that are not committed yet.
    pub keep_versions: bool,
    pub trim_on_save: bool,
    pub spaces_on_save: bool,
    /// Files whose tabs stay tabs.
    pub keep_tabs: String,
    pub show_whitespace: bool,
    pub show_control: bool,
    /// TODO, FIXME and spaces at the end of a line.
    pub mark_words: bool,
    /// A colour in the code shows what it looks like.
    pub show_colors: bool,
    pub mark_trailing: bool,
    pub smooth: bool,
    pub line_author: bool,
    /// Large files go without colours, folding and the minimap.
    pub simplify_large: bool,
    pub restore_unsaved: bool,
    /// A window with nothing to bring back starts with an empty tab.
    pub start_empty: bool,
    /// The encoding of a file whose bytes point to none.
    pub encoding: String,
    /// The line endings of new files.
    pub ending: LineEnding,
    /// Languages by name, such as "*.tpl = HTML".
    pub file_types: String,
    pub nest: bool,
    /// Which file hides which: "package.json: package-lock.json".
    pub nesting: String,
    /// A test hides under the file it is about.
    pub nest_tests: bool,
    pub show_ignored: bool,
    pub tree_order: TreeOrder,
    /// The open tabs as a list below the tree.
    pub open_files: bool,
    pub open_files_folded: bool,
    pub confirm_delete: bool,
    pub confirm_move: bool,
    /// A commit with nothing staged takes everything.
    pub commit_all: bool,
    pub confirm_sync: bool,
    /// A folder inside a repository shows that repository.
    pub parent_repository: bool,
    pub prune: bool,
    /// git can't tell a tag that is gone from the server from one that was
    /// never sent there, and deletes both.
    pub prune_tags: bool,
    pub next_conflict: bool,
    pub force_branch: bool,
    /// Changed files as folders instead of a list.
    pub changes_tree: bool,
    pub pull: PullMode,
    pub merge: MergeMode,
    /// Tags with a message go along with the commits they name.
    pub push_tags: bool,
    pub fetch_seconds: u32,
    pub overlook: Overlooked,
    pub confirm_discard: bool,
    /// A hard reset waits until the branch name is typed.
    pub typed_reset: bool,
    pub search_case: bool,
    pub search_regex: bool,
    pub search_unsaved: bool,
    /// The lines above and below each match stand in the results.
    pub search_around: bool,
    /// Files every search of a project leaves out.
    pub search_leave_out: String,
    pub search_cap: usize,
    /// Left out of folder comparisons, besides what `.gitignore` leaves out.
    pub compare_leave_out: String,
    /// Folders compared by size and time instead of what the files hold.
    pub compare_quick: bool,
    /// What does not count as a difference.
    pub compare: Leniency,
    /// Regular expressions for lines that never count.
    pub compare_patterns: String,
    pub compare_moved: bool,
    /// The sides of the last comparisons, the newest first.
    pub compare_recent: Vec<Vec<PathBuf>>,
    /// Where npm scripts run: the name of a terminal, see `terminal.rs`.
    pub terminal: String,
    pub terminal_program: String,
    pub terminal_arguments: String,
    pub updates: bool,
    pub updates_every: Every,
    /// When GitHub has answered last, in seconds since 1970.
    pub updates_asked: i64,
    pub sidebar_width: f32,
    pub commit_panel: CommitPanel,
    pub recent_folders: Vec<PathBuf>,
    pub recent_files: Vec<PathBuf>,
    /// The user's own keys by the name of their command; an empty one takes
    /// the standard key away.
    pub keys: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            appearance: Appearance::default(),
            scale: 1.,
            window_title: WINDOW_TITLE.into(),
            tab_rows: true,
            font: FONTS.into(),
            font_size: 18,
            line_height: 26,
            wheel_zoom: true,
            spaces: true,
            tab_width: 4,
            editorconfig: true,
            word_wrap: true,
            minimap: true,
            indent_guides: true,
            bracket_colors: true,
            rulers: "80, 120".into(),
            auto_close: true,
            linked_tags: true,
            offer_words: true,
            keep_versions: true,
            trim_on_save: true,
            spaces_on_save: true,
            keep_tabs: "*.go, Makefile, *.mk".into(),
            show_whitespace: true,
            show_control: true,
            mark_words: true,
            show_colors: true,
            mark_trailing: true,
            smooth: true,
            line_author: true,
            simplify_large: false,
            restore_unsaved: true,
            start_empty: true,
            encoding: Charset::UTF8.name().to_string(),
            ending: LineEnding::default(),
            file_types: "*.tpl = HTML".into(),
            nest: true,
            nesting: NESTING.into(),
            nest_tests: true,
            show_ignored: true,
            tree_order: TreeOrder::default(),
            open_files: true,
            open_files_folded: true,
            confirm_delete: false,
            confirm_move: false,
            commit_all: true,
            confirm_sync: false,
            parent_repository: false,
            prune: true,
            prune_tags: false,
            next_conflict: true,
            force_branch: true,
            changes_tree: true,
            pull: PullMode::default(),
            merge: MergeMode::default(),
            push_tags: false,
            fetch_seconds: 180,
            overlook: Overlooked::default(),
            confirm_discard: true,
            typed_reset: true,
            search_case: false,
            search_regex: false,
            search_unsaved: true,
            search_around: false,
            search_leave_out: "node_modules, vendor".into(),
            search_cap: 50_000,
            compare_leave_out: "node_modules, target, dist, build, .DS_Store".into(),
            compare_quick: false,
            compare: Leniency::default(),
            compare_patterns: String::new(),
            compare_moved: false,
            compare_recent: Vec::new(),
            terminal: String::new(),
            terminal_program: String::new(),
            terminal_arguments: String::new(),
            updates: true,
            updates_every: Every::default(),
            updates_asked: 0,
            sidebar_width: 260.,
            commit_panel: CommitPanel::default(),
            recent_folders: Vec::new(),
            recent_files: Vec::new(),
            keys: BTreeMap::new(),
        }
    }
}

/// What was wrong with the saved settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Repairs {
    /// They were out of range and are what they are at first.
    pub standard: Vec<&'static str>,
    /// Names in the file that mean nothing here, from an older or a newer
    /// version.
    pub unknown: Vec<String>,
}

impl Repairs {
    /// Nothing of the file could be read.
    fn whole() -> Repairs {
        Repairs {
            standard: vec![WHOLE_FILE],
            unknown: Vec::new(),
        }
    }

    /// Whether the file should be written anew, so that this is told only once.
    /// One that can't be read at all may still be mended by hand.
    pub fn are_settled(&self) -> bool {
        let is_whole = self.standard == [WHOLE_FILE];
        !is_whole && !(self.standard.is_empty() && self.unknown.is_empty())
    }
}

const WHOLE_FILE: &str = "the settings file";

/// The names in a file that the settings don't have, those inside of a group as
/// "group.name". The keys of the commands are no names of settings.
fn unknown(file: &Value) -> Vec<String> {
    let known = serde_json::to_value(Settings::default()).unwrap_or_default();
    let (Some(file), Some(known)) = (file.as_object(), known.as_object()) else {
        return Vec::new();
    };
    let mut unknown = Vec::new();
    for (name, value) in file {
        match (value, known.get(name)) {
            (_, None) => unknown.push(name.clone()),
            (Value::Object(inner), Some(Value::Object(group))) if name != "keys" => {
                let strange = inner.keys().filter(|key| !group.contains_key(*key));
                unknown.extend(strange.map(|key| format!("{name}.{key}")));
            }
            _ => {}
        }
    }
    unknown
}

impl Settings {
    /// The saved settings, with what had to be repaired. A missing file means a
    /// first launch.
    pub fn load(path: &Path) -> (Settings, Repairs) {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return (Settings::default(), Repairs::default());
            }
            Err(e) => {
                log::warn!("the settings can't be read: {e}");
                return (Settings::default(), Repairs::whole());
            }
        };
        let file = serde_json::from_str::<Value>(&text);
        let read = file.and_then(|file| {
            let unknown = unknown(&file);
            Ok((serde_json::from_value::<Settings>(file)?, unknown))
        });
        match read {
            Ok((mut settings, unknown)) => {
                let standard = settings.repair();
                (settings, Repairs { standard, unknown })
            }
            Err(e) => {
                log::warn!("the settings can't be read: {e}");
                (Settings::default(), Repairs::whole())
            }
        }
    }

    fn repair(&mut self) -> Vec<&'static str> {
        let standard = Settings::default();
        let mut repaired = Vec::new();
        let mut check = |name, ok: bool, repair: &mut dyn FnMut()| {
            if !ok {
                repair();
                repaired.push(name);
            }
        };
        check(
            "interface scale",
            (0.5..=3.).contains(&self.scale),
            &mut || {
                self.scale = standard.scale;
            },
        );
        check(
            "font size",
            FONT_SIZES.contains(&self.font_size),
            &mut || {
                self.font_size = standard.font_size;
            },
        );
        check(
            "line height",
            LINE_HEIGHTS.contains(&self.line_height),
            &mut || {
                self.line_height = standard.line_height;
            },
        );
        check(
            "indent width",
            (1..=16).contains(&self.tab_width),
            &mut || {
                self.tab_width = standard.tab_width;
            },
        );
        check(
            "encoding",
            Charset::named(&self.encoding).is_some(),
            &mut || self.encoding.clone_from(&standard.encoding),
        );
        check("search limit", self.search_cap > 0, &mut || {
            self.search_cap = standard.search_cap;
        });
        check(
            "sidebar width",
            (200. ..=480.).contains(&self.sidebar_width),
            &mut || self.sidebar_width = standard.sidebar_width,
        );
        check(
            "sizes in Git Graph",
            self.commit_panel.is_whole(),
            &mut || {
                self.commit_panel = CommitPanel {
                    aside: self.commit_panel.aside,
                    ..standard.commit_panel
                };
            },
        );
        repaired
    }

    /// Written under a temporary name and renamed, so a crash never leaves
    /// half a file.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let temp = path.with_extension("json.tmp");
        std::fs::write(&temp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(&temp, path)?;
        Ok(())
    }

    /// The text a step larger or smaller, with its lines.
    pub fn zoom(&mut self, step: i32) {
        let size = self.font_size.saturating_add_signed(step);
        if FONT_SIZES.contains(&size) {
            let standard = Settings::default();
            let height = size * standard.line_height / standard.font_size;
            self.font_size = size;
            self.line_height = height.clamp(*LINE_HEIGHTS.start(), *LINE_HEIGHTS.end());
        }
    }

    /// The columns of the rulers; what is not a number is passed over.
    pub fn ruler_columns(&self) -> Vec<usize> {
        items(&self.rulers)
            .filter_map(|column| column.parse().ok())
            .filter(|column| (1..=1000).contains(column))
            .collect()
    }

    pub fn charset(&self) -> Charset {
        Charset::named(&self.encoding).unwrap_or(Charset::UTF8)
    }

    pub fn remember_folder(&mut self, folder: &Path) {
        remember(&mut self.recent_folders, folder);
    }

    pub fn remember_file(&mut self, file: &Path) {
        remember(&mut self.recent_files, file);
    }
}

/// The parts of a setting that lists several things: "a, b".
pub fn items(list: &str) -> impl Iterator<Item = &str> {
    list.split([',', ';'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
}

fn remember(list: &mut Vec<PathBuf>, path: &Path) {
    list.retain(|known| known != path);
    list.insert(0, path.to_path_buf());
    list.truncate(RECENT);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn settings_survive_a_restart() {
        let folder = Folder::new("settings");
        let path = folder.0.join("settings.json");
        let settings = Settings {
            appearance: Appearance::Light,
            scale: 1.25,
            rulers: "100".into(),
            pull: PullMode::Rebase,
            keys: BTreeMap::from([("Save".to_string(), "ctrl-alt-s".to_string())]),
            ..Settings::default()
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), (settings, Repairs::default()));
    }

    #[test]
    fn a_missing_damaged_or_older_file_falls_back_to_defaults() {
        let folder = Folder::new("settings-damaged");
        let path = folder.0.join("settings.json");
        assert_eq!(
            Settings::load(&path),
            (Settings::default(), Repairs::default())
        );
        std::fs::write(&path, "{ not json").unwrap();
        let broken = Settings::load(&path).1;
        assert_eq!(broken.standard, ["the settings file"]);
        assert!(!broken.are_settled(), "it is left as it is");
        assert_eq!(Settings::load(&folder.0).1, broken);
        std::fs::write(&path, r#"{"appearance":"light"}"#).unwrap();
        let (older, repairs) = Settings::load(&path);
        assert_eq!(older.appearance, Appearance::Light);
        assert_eq!((older.tab_width, repairs), (4, Repairs::default()));
    }

    #[test]
    fn names_nobody_knows_are_told() {
        let folder = Folder::new("settings-unknown");
        let path = folder.0.join("settings.json");
        let text = r#"{"font_size":20,"gone":1,"overlook":{"spaces":true,"colour":1},"keys":{"Save":"f2"}}"#;
        std::fs::write(&path, text).unwrap();
        let (settings, repairs) = Settings::load(&path);
        assert_eq!((settings.font_size, settings.overlook.spaces), (20, true));
        assert_eq!(repairs.unknown, ["gone", "overlook.colour"]);
        assert!(repairs.standard.is_empty() && repairs.are_settled());
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path).1, Repairs::default());
    }

    #[test]
    fn values_out_of_range_are_repaired_and_named() {
        let folder = Folder::new("settings-repair");
        let path = folder.0.join("settings.json");
        let text = r#"{"scale":40,"font_size":2,"line_height":3,"tab_width":0,"encoding":"klingon","search_cap":0,"sidebar_width":9,"commit_panel":{"width":-4,"about_aside":3}}"#;
        std::fs::write(&path, text).unwrap();
        let (settings, repaired) = Settings::load(&path);
        assert_eq!(settings, Settings::default());
        assert_eq!(repaired.standard.len(), 8);
        assert_eq!(settings.charset(), Charset::UTF8);
    }

    #[test]
    fn the_last_opened_stands_first_and_the_list_is_short() {
        let mut settings = Settings::default();
        for name in 0..12 {
            settings.remember_folder(Path::new(&format!("f{name}")));
        }
        settings.remember_folder(Path::new("f5"));
        settings.remember_file(Path::new("a.txt"));
        assert_eq!(settings.recent_folders.len(), RECENT);
        assert_eq!(settings.recent_folders[0], Path::new("f5"));
        assert_eq!(settings.recent_files, [Path::new("a.txt")]);
    }

    #[test]
    fn zooming_takes_the_lines_along_and_stops_at_the_ends() {
        let mut settings = Settings::default();
        settings.zoom(2);
        assert_eq!((settings.font_size, settings.line_height), (20, 28));
        for _ in 0..40 {
            settings.zoom(-1);
        }
        assert_eq!(settings.font_size, *FONT_SIZES.start());
        assert_eq!(settings.line_height, 13);
    }

    #[test]
    fn columns_of_rulers_are_read_from_a_list() {
        let with = |rulers: &str| Settings {
            rulers: rulers.into(),
            ..Settings::default()
        };
        assert_eq!(Settings::default().ruler_columns(), [80, 120]);
        assert_eq!(with("72; 100,").ruler_columns(), [72, 100]);
        assert!(with("wide, 0, 99999, -4").ruler_columns().is_empty());
    }

    #[test]
    fn each_place_of_the_details_keeps_its_own_sizes() {
        let mut panel = CommitPanel::default();
        panel.set_about(0.3);
        panel.aside = true;
        assert!((panel.about() - 0.4).abs() < f32::EPSILON);
        panel.set_about(7.);
        assert!((panel.about() - 0.85).abs() < f32::EPSILON);
        panel.aside = false;
        assert!((panel.about() - 0.3).abs() < f32::EPSILON);
    }

    #[test]
    fn every_choice_means_one_thing() {
        assert_eq!(
            Appearance::ALL.map(Appearance::forced_dark),
            [None, Some(true), Some(false)]
        );
        assert_eq!(
            PullMode::ALL.map(PullMode::flag),
            ["--no-rebase", "--rebase", "--ff-only"]
        );
    }
}

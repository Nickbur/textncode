//! The list that opens over the window (spec 6.3): files, commands, lines,
//! symbols, and every other choice made from a list: encodings, languages,
//! branches. The first character of the query picks what is listed.

use super::act::Act;
use super::command::{self, Cmd};
use super::controls::{change_letter, drawing, field, file_icon, key_caps, lit, steady_scrollbar};
use super::history_filter::Narrow;
use super::huge_tab::Place;
use super::motion::{From, appear};
use super::tabs::Target;
use super::theme::{POPOVER, hsla, palette, tabular_numbers, u};
use super::{Workbench, config, editing};
use crate::files::grouped;
use crate::files::symbols::Index;
use crate::git::Git;
use crate::git::refs::{Branch, Tag};
use crate::git::status::Change;
use crate::text::encoding::Charset;
use crate::text::fuzzy::{self, Fit};
use crate::text::{language, outline};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const ROW: f32 = 28.;
/// Rows on the screen at once. When there are more, half of the next one shows
/// that the list goes on.
const SHOWN: usize = 12;
/// What stands above the list, and the room left below it.
const AROUND: f32 = 116.;
/// The row of tabs above a list that has them.
const TABS: f32 = 30.;

/// What the list offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Offer {
    Files,
    Commands,
    Lines,
    Symbols,
    /// Those of every file.
    ProjectSymbols,
    Languages,
    SaveEncodings,
    OpenEncodings,
    Indents,
    Branches,
    MergeBranches,
    /// With a commit of its own.
    MergeCommits,
    RebaseBranches,
    DeleteBranches,
    /// Where a new branch begins.
    BranchFrom,
    /// A commit, branch or tag to stand on without a branch.
    Detach,
    CheckOutTags,
    PushTags,
    DeleteTags,
    Repositories,
    Scripts,
    /// The oldest commit an interactive rebase changes.
    RebaseFrom,
    /// A commit of another branch, to be made here as well.
    CherryPick,
    /// The filters of the graph.
    Authors,
    HistoryPaths,
    HistoryBranches,
    /// What the current branch is compared with, or one file of it.
    CompareBranches,
    FileBranches,
    /// The sides of an open comparison of branches, by its tab.
    BetweenFrom(u64),
    BetweenTo(u64),
    /// What lies in one folder with a file.
    Neighbours,
    /// The places that define one name.
    Definitions,
}

impl Offer {
    /// Those that the first character switches between.
    fn of_prefix(query: &str) -> Option<(Offer, &str)> {
        let mut letters = query.chars();
        let offer = match letters.next()? {
            '>' => Offer::Commands,
            ':' => Offer::Lines,
            '@' => Offer::Symbols,
            '#' => Offer::ProjectSymbols,
            _ => return None,
        };
        Some((offer, letters.as_str()))
    }

    fn prefix(self) -> &'static str {
        match self {
            Offer::Commands => ">",
            Offer::Lines => ":",
            Offer::Symbols => "@",
            Offer::ProjectSymbols => "#",
            _ => "",
        }
    }

    /// Branches and tags, a tab for each kind.
    fn has_kinds(self) -> bool {
        matches!(
            self,
            Offer::Branches
                | Offer::MergeBranches
                | Offer::MergeCommits
                | Offer::RebaseBranches
                | Offer::DeleteBranches
                | Offer::BranchFrom
                | Offer::Detach
                | Offer::HistoryBranches
                | Offer::CompareBranches
                | Offer::FileBranches
                | Offer::BetweenFrom(_)
                | Offer::BetweenTo(_)
        )
    }

    fn has_prefix(self) -> bool {
        matches!(
            self,
            Offer::Files | Offer::Commands | Offer::Lines | Offer::Symbols | Offer::ProjectSymbols
        )
    }

    fn placeholder(self) -> &'static str {
        match self {
            Offer::Languages => "Choose a language",
            Offer::SaveEncodings => "Save with encoding",
            Offer::OpenEncodings => "Reopen with encoding",
            Offer::Indents => "Choose the indentation",
            Offer::Branches => "Switch to a branch or a tag",
            Offer::RebaseBranches => "Put the commits of this branch on top of",
            Offer::DeleteBranches => "Delete a branch",
            Offer::BranchFrom => "The new branch begins at",
            Offer::Detach => "Check out without a branch",
            Offer::Repositories => "Choose a repository",
            Offer::Scripts => "Run an npm script",
            Offer::RebaseFrom => "The oldest commit to change",
            Offer::CherryPick => "The commit of another branch to pick",
            Offer::Authors => "Show the commits of",
            Offer::HistoryPaths => "Show the commits that changed a file or a folder",
            Offer::HistoryBranches => "Show the commits of a branch",
            Offer::CompareBranches => "Compare this branch with",
            Offer::FileBranches => "Compare the file with its version in",
            Offer::BetweenFrom(_) => "Compare with",
            Offer::BetweenTo(_) => "The branch to look at",
            Offer::Neighbours => "Open something from this folder",
            Offer::Definitions => "Choose the definition to go to",
            Offer::CheckOutTags => "Check out a tag",
            Offer::PushTags => "Push a tag",
            Offer::DeleteTags => "Delete a tag",
            Offer::MergeBranches | Offer::MergeCommits => "Merge a branch into the current one",
            _ => "File name, > commands, : line, @ symbol, # symbol of the project",
        }
    }
}

/// The tabs of a list of branches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Local,
    Remote,
    Tags,
}

impl Kind {
    const ALL: [Kind; 3] = [Kind::Local, Kind::Remote, Kind::Tags];

    fn title(self) -> &'static str {
        match self {
            Kind::Local => "Local",
            Kind::Remote => "Remote",
            Kind::Tags => "Tags",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Choice {
    Run(Cmd),
    Do(Act),
    File(PathBuf),
    Line(usize),
    /// A line of some file.
    Place(PathBuf, usize),
    /// Another list in place of this one.
    Offer(Offer),
    Repository(usize),
}

#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub text: String,
    /// The folder of a file, the kind of a symbol.
    pub note: String,
    keys: Option<String>,
    mark: Option<Change>,
    icon: Icon,
    at: Vec<Range<usize>>,
    pub choice: Choice,
}

/// What stands before the words of a row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Icon {
    #[default]
    None,
    /// The type of the file the words name.
    File,
    Own(&'static str),
}

impl Item {
    pub fn new(text: impl Into<String>, choice: Choice) -> Item {
        Item {
            text: text.into(),
            note: String::new(),
            keys: None,
            mark: None,
            icon: Icon::None,
            at: Vec::new(),
            choice,
        }
    }

    /// With the icon that the files of this name have.
    pub fn of_file(mut self) -> Item {
        self.icon = Icon::File;
        self
    }

    pub fn icon(mut self, icon: &'static str) -> Item {
        self.icon = Icon::Own(icon);
        self
    }

    /// The letters that fit what was typed.
    pub fn at(mut self, at: &[usize]) -> Item {
        self.at = runs(&self.text, at);
        self
    }

    pub fn note(mut self, note: impl Into<String>) -> Item {
        self.note = note.into();
        self
    }
}

/// The rows of the list. A project can have a hundred thousand files and
/// symbols: theirs are made into items when they are drawn or chosen.
#[derive(Debug)]
pub(crate) enum Rows {
    Items(Vec<Item>),
    Files(Arc<Vec<String>>, Vec<(usize, Fit)>),
    Symbols(Arc<Index>, Vec<(usize, Fit)>),
}

impl Rows {
    pub fn len(&self) -> usize {
        match self {
            Rows::Items(items) => items.len(),
            Rows::Files(_, fits) | Rows::Symbols(_, fits) => fits.len(),
        }
    }
}

pub(crate) struct PaletteView {
    pub offer: Offer,
    pub query: Entity<InputState>,
    pub rows: Rows,
    /// The tabs with the number of rows that fit in each. There are none when
    /// the list has one kind only.
    pub kinds: Vec<(Kind, usize)>,
    /// The tab that shows.
    pub kind: Kind,
    /// The tab that was chosen. Typing shows another one while nothing fits in
    /// it.
    wanted: Kind,
    pub chosen: usize,
    /// Rows that git has to be asked for, once it has answered.
    waited: Option<Vec<Item>>,
    scroll: UniformListScrollHandle,
    /// Where the caret was: going through lines and symbols moves it, Escape
    /// puts it back.
    from: Option<Range<usize>>,
    _typed: Subscription,
}

/// The letters that matched as runs of bytes.
pub(super) fn runs(text: &str, at: &[usize]) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    for start in at {
        let width = text[*start..].chars().next().map_or(1, char::len_utf8);
        match runs.last_mut() {
            Some(last) if last.end == *start => last.end += width,
            _ => runs.push(*start..*start + width),
        }
    }
    runs
}

/// What the list of branches offers besides going to one.
fn branch_actions() -> Vec<Item> {
    vec![
        Item::new("Create new branch...", Choice::Run(Cmd::NewBranch)).icon("plus"),
        Item::new(
            "Create new branch from...",
            Choice::Offer(Offer::BranchFrom),
        )
        .icon("plus"),
        Item::new("Check out detached...", Choice::Offer(Offer::Detach)).icon("commit"),
    ]
}

/// What the graph can show instead of one branch.
fn every_branch() -> Vec<Item> {
    let of = |rev: Option<String>| Choice::Do(Act::Narrow(Narrow::Branch(rev)));
    vec![
        Item::new("All branches", of(None)).icon("graph"),
        Item::new("Current branch", of(Some("HEAD".into()))).icon("graph"),
    ]
}

/// The commit of a tag, and the first line of its message when it has one.
fn tag_note(tag: &Tag) -> String {
    if tag.text.is_empty() {
        tag.hash.clone()
    } else {
        format!("{}, {}", tag.hash, tag.text)
    }
}

/// The items that fit the query, the best first.
pub(super) fn ranked(query: &str, items: Vec<Item>) -> Vec<Item> {
    let fits = fuzzy::rank(query, items.iter().map(|item| item.text.as_str()));
    let mut items: Vec<Option<Item>> = items.into_iter().map(Some).collect();
    fits.into_iter()
        .filter_map(|(index, fit)| items[index].take().map(|item| item.at(&fit.at)))
        .collect()
}

/// How high the list is, with `room` for it in the window.
fn height(count: usize, room: f32) -> f32 {
    let rows = if count > SHOWN {
        SHOWN as f32 + 0.5
    } else {
        count as f32
    };
    (ROW * rows).min(room.max(ROW * 1.5))
}

impl Workbench {
    pub(super) fn offer(&mut self, offer: Offer, window: &mut Window, cx: &mut Context<Self>) {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(offer.placeholder()));
        let typed = cx.subscribe_in(&query, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.fill_palette(window, cx);
            }
        });
        query.update(cx, |input, cx| {
            input.set_value(offer.prefix(), window, cx);
            input.focus(window, cx);
        });
        self.palette = Some(PaletteView {
            offer,
            query,
            rows: Rows::Items(Vec::new()),
            kinds: Vec::new(),
            kind: Kind::Local,
            wanted: Kind::Local,
            chosen: 0,
            waited: None,
            scroll: UniformListScrollHandle::new(),
            from: self
                .text()
                .map(|tab| tab.editor.read(cx).selected_range())
                .or_else(|| {
                    let range = self.huge()?.editor.read(cx).main().range();
                    Some(range.start as usize..range.end as usize)
                }),
            _typed: typed,
        });
        self.fill_palette(window, cx);
    }

    /// Encodings are chosen in two steps: what for, then which.
    pub(super) fn pick_encoding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_file = self.active_tab().is_some_and(|tab| tab.path().is_some());
        if has_file {
            self.offer(Offer::OpenEncodings, window, cx);
        } else {
            self.offer(Offer::SaveEncodings, window, cx);
        }
    }

    /// A list whose rows git is asked for; they come while it is open.
    pub(super) fn offer_later(
        &mut self,
        offer: Offer,
        window: &mut Window,
        cx: &mut Context<Self>,
        read: impl FnOnce(&Git) -> Vec<Item> + Send + 'static,
    ) {
        let Some(git) = self.repository().cloned() else {
            return;
        };
        self.offer(offer, window, cx);
        let list = self.palette.as_ref().map(|view| view.query.entity_id());
        let reading = cx.background_spawn(async move { read(&git) });
        cx.spawn_in(window, async move |this, cx| {
            let items = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Another list may be open by now.
                let view = this
                    .palette
                    .as_mut()
                    .filter(|view| Some(view.query.entity_id()) == list);
                if let Some(view) = view {
                    view.waited = Some(items);
                    this.fill_palette(window, cx);
                }
            });
        })
        .detach();
    }

    /// A list whose rows are known, with one of them chosen.
    pub(super) fn offer_items(
        &mut self,
        offer: Offer,
        items: Vec<Item>,
        chosen: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.offer(offer, window, cx);
        if let Some(view) = &mut self.palette {
            view.waited = Some(items);
        }
        self.fill_palette(window, cx);
        if let Some(view) = &mut self.palette {
            view.chosen = chosen;
            view.scroll.scroll_to_item(chosen, ScrollStrategy::Center);
        }
    }

    fn waited_items(&self) -> Vec<Item> {
        let waited = self.palette.as_ref().and_then(|view| view.waited.clone());
        waited.unwrap_or_default()
    }

    pub(super) fn offers(&self, offer: Offer) -> bool {
        self.palette
            .as_ref()
            .is_some_and(|view| view.offer == offer)
    }

    pub(super) fn fill_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &self.palette else {
            return;
        };
        let typed = view.query.read(cx).value().to_string();
        let (offer, query) = if view.offer.has_prefix() {
            Offer::of_prefix(&typed).unwrap_or((Offer::Files, typed.as_str()))
        } else {
            (view.offer, typed.as_str())
        };
        let wanted = view.wanted;
        if offer.has_kinds() {
            let (items, kinds, kind) = self.divided(offer, query, wanted);
            if let Some(view) = &mut self.palette {
                view.rows = Rows::Items(items);
                view.kinds = kinds;
                view.kind = kind;
                view.chosen = 0;
                view.scroll.scroll_to_item(0, ScrollStrategy::Top);
            }
            cx.notify();
            return;
        }
        let items = match offer {
            Offer::Files | Offer::ProjectSymbols => Vec::new(),
            Offer::Commands => ranked(query, self.command_items()),
            Offer::Lines => self.line_items(query, cx),
            Offer::Symbols => ranked(query, self.symbol_items(cx)),
            Offer::Languages => ranked(query, language_items()),
            Offer::SaveEncodings => ranked(query, encoding_items(false)),
            Offer::OpenEncodings => ranked(query, encoding_items(true)),
            Offer::Indents => ranked(query, indent_items()),
            Offer::CheckOutTags | Offer::PushTags | Offer::DeleteTags => {
                ranked(query, self.tag_items(offer))
            }
            Offer::Repositories => ranked(query, self.repository_items()),
            Offer::Scripts => ranked(query, self.script_items()),
            Offer::Authors
            | Offer::RebaseFrom
            | Offer::CherryPick
            | Offer::Neighbours
            | Offer::Definitions => ranked(query, self.waited_items()),
            Offer::HistoryPaths => self.path_items(query),
            // Those with tabs were filled above.
            _ => Vec::new(),
        };
        let rows = match offer {
            Offer::Files => self.file_rows(query, cx),
            Offer::ProjectSymbols => {
                self.read_project_symbols(window, cx);
                self.project_symbol_rows(query)
            }
            _ => Rows::Items(items),
        };
        if let Some(view) = &mut self.palette {
            view.offer = offer;
            view.rows = rows;
            view.chosen = 0;
            view.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        if offer == Offer::Lines || (offer == Offer::Symbols && !query.is_empty()) {
            self.peek(window, cx);
        }
        cx.notify();
    }

    /// A row of the open list.
    pub(super) fn offered(&self, index: usize) -> Option<Item> {
        match &self.palette.as_ref()?.rows {
            Rows::Items(items) => items.get(index).cloned(),
            Rows::Files(names, fits) => {
                let (place, fit) = fits.get(index)?;
                self.file_item(names.get(*place)?, fit)
            }
            Rows::Symbols(symbols, fits) => {
                let (place, fit) = fits.get(index)?;
                self.project_symbol(symbols.at(*place)?, fit)
            }
        }
    }

    fn file_rows(&self, query: &str, cx: &App) -> Rows {
        let Some(project) = &self.project else {
            let recent = &config::settings(cx).recent_files;
            let items = recent.iter().map(|path| {
                Item::new(crate::files::name_of(path), Choice::File(path.clone())).note(
                    path.parent()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default(),
                )
            });
            return Rows::Items(ranked(query, items.collect()));
        };
        let names = project.files.clone();
        let fits = if query.trim().is_empty() {
            // Before anything is typed the last files stand first: they are
            // what one goes back to.
            let recent = config::settings(cx).recent_files.iter();
            let recent: Vec<usize> = recent
                .filter_map(|path| {
                    let name = crate::files::relative(&project.folder, path);
                    names.binary_search(&name).ok()
                })
                .collect();
            let others = (0..names.len()).filter(|place| !recent.contains(place));
            let places = recent.iter().copied().chain(others);
            places.map(|place| (place, Fit::default())).collect()
        } else {
            fuzzy::rank(query, names.iter().map(String::as_str))
        };
        Rows::Files(names, fits)
    }

    fn file_item(&self, name: &str, fit: &Fit) -> Option<Item> {
        let folder = self.project.as_ref()?.folder.clone();
        let cut = name.rfind('/').map_or(0, |at| at + 1);
        let path = name.split('/').fold(folder, |path, part| path.join(part));
        let at: Vec<usize> = fit.at.iter().filter_map(|at| at.checked_sub(cut)).collect();
        Some(Item {
            mark: self.mark_of(&path),
            icon: Icon::File,
            ..Item::new(&name[cut..], Choice::File(path))
                .at(&at)
                .note(name[..cut].trim_end_matches('/'))
        })
    }

    fn command_items(&self) -> Vec<Item> {
        command::all()
            .filter(|cmd| *cmd != Cmd::Palette && self.can(*cmd))
            .map(|cmd| Item {
                keys: cmd.key(),
                ..Item::new(cmd.label(), Choice::Run(cmd))
            })
            .collect()
    }

    fn line_items(&self, query: &str, cx: &App) -> Vec<Item> {
        use gpui_kit::component::input::RopeExt as _;
        let last = match (self.text(), self.huge()) {
            (Some(tab), _) => tab.editor.read(cx).text().lines_len(),
            // Nobody knows yet how many lines there will be.
            (_, Some(huge)) if huge.reading(cx).is_some() => usize::MAX,
            (_, Some(huge)) => huge.editor.read(cx).text().lines() as usize,
            _ => return Vec::new(),
        };
        match query.trim().parse::<usize>() {
            Ok(line) => {
                let line = line.clamp(1, last);
                vec![Item::new(
                    format!("Go to line {line}"),
                    Choice::Line(line - 1),
                )]
            }
            Err(_) => Vec::new(),
        }
    }

    fn symbol_items(&self, cx: &App) -> Vec<Item> {
        let Some(tab) = self.text() else {
            return Vec::new();
        };
        outline::of(&tab.text(cx), tab.language)
            .into_iter()
            .map(|symbol| Item::new(symbol.name, Choice::Line(symbol.line)).note(symbol.kind))
            .collect()
    }

    /// The rows of one kind of branches, the tabs of all kinds, and the kind that
    /// shows.
    fn divided(
        &self,
        offer: Offer,
        query: &str,
        wanted: Kind,
    ) -> (Vec<Item>, Vec<(Kind, usize)>, Kind) {
        let is_typed = !query.trim().is_empty();
        let commands = match offer {
            Offer::Branches => branch_actions(),
            Offer::HistoryBranches => ranked(query, every_branch()),
            _ => Vec::new(),
        };
        let mut lists: Vec<(Kind, Vec<Item>)> = Kind::ALL
            .into_iter()
            .map(|kind| (kind, self.branch_items(offer, kind)))
            // The first tab has the commands, so it is there without branches.
            .filter(|(kind, items)| {
                !items.is_empty() || (*kind == Kind::Local && !commands.is_empty())
            })
            .map(|(kind, items)| (kind, ranked(query, items)))
            .collect();
        let fits = |kind: Kind| {
            let list = lists.iter().find(|(known, _)| *known == kind);
            list.is_some_and(|(_, items)| !items.is_empty())
        };
        let shown = if (is_typed || commands.is_empty()) && !fits(wanted) {
            Kind::ALL.into_iter().find(|kind| fits(*kind))
        } else {
            None
        };
        let shown = shown.unwrap_or(wanted);
        let mut kinds: Vec<(Kind, usize)> = lists
            .iter()
            .map(|(kind, items)| (*kind, items.len()))
            .collect();
        if kinds.len() < 2 {
            kinds.clear();
        }
        let list = lists.iter_mut().find(|(kind, _)| *kind == shown);
        let mut items = list.map_or_else(Vec::new, |(_, items)| std::mem::take(items));
        if shown == Kind::Local || items.is_empty() {
            // They stand on top until something is typed, and below what fits
            // after that.
            let at = if is_typed { items.len() } else { 0 };
            items.splice(at..at, commands);
        }
        (items, kinds, shown)
    }

    fn branch_items(&self, offer: Offer, kind: Kind) -> Vec<Item> {
        let Some(refs) = self.refs() else {
            return Vec::new();
        };
        let item = |name: &str, icon: &'static str, note: String| {
            let name = name.to_string();
            let act = match offer {
                Offer::MergeBranches => Act::MergeBranch(name.clone()),
                Offer::MergeCommits => Act::MergeCommit(name.clone()),
                Offer::RebaseBranches => Act::RebaseOnto(name.clone()),
                Offer::DeleteBranches => Act::DeleteBranch(name.clone()),
                Offer::BranchFrom => Act::BranchFrom(name.clone()),
                Offer::Detach => Act::CheckOut(name.clone()),
                Offer::HistoryBranches => Act::Narrow(Narrow::Branch(Some(name.clone()))),
                Offer::CompareBranches => Act::CompareWithBranch(name.clone()),
                Offer::FileBranches => Act::FileInBranch(name.clone()),
                Offer::BetweenFrom(tab) => Act::BetweenFrom(tab, name.clone()),
                Offer::BetweenTo(tab) => Act::BetweenTo(tab, name.clone()),
                _ => Act::Switch(name.clone()),
            };
            Item::new(name, Choice::Do(act)).icon(icon).note(note)
        };
        match kind {
            Kind::Local => {
                // The branch one is on can be the beginning of another one and
                // has commits to show, not more.
                let own = matches!(
                    offer,
                    Offer::BranchFrom
                        | Offer::Detach
                        | Offer::HistoryBranches
                        | Offer::BetweenFrom(_)
                        | Offer::BetweenTo(_)
                );
                refs.local()
                    .filter(|branch| own || !branch.current)
                    .map(|branch| item(&branch.name, "branch", branch.hash.clone()))
                    .collect()
            }
            Kind::Remote if offer != Offer::DeleteBranches => {
                let remote = refs.branches.iter().filter(|branch| branch.remote);
                let note = |branch: &Branch| match refs.here_as(&branch.name) {
                    Some(own) if offer == Offer::Branches => {
                        format!("{}, here as {}", branch.hash, own.name)
                    }
                    _ => branch.hash.clone(),
                };
                remote
                    .map(|branch| item(&branch.name, "cloud", note(branch)))
                    .collect()
            }
            Kind::Tags if !matches!(offer, Offer::DeleteBranches | Offer::HistoryBranches) => {
                let tags = refs.tags.iter();
                tags.map(|tag| item(&tag.name, "tag", tag_note(tag)))
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    fn tag_items(&self, offer: Offer) -> Vec<Item> {
        let tags = self.refs().into_iter().flat_map(|refs| &refs.tags);
        tags.map(|tag| {
            let name = tag.name.clone();
            let act = match offer {
                Offer::PushTags => Act::PushTag(name),
                Offer::DeleteTags => Act::DeleteTag(name),
                _ => Act::CheckOut(name),
            };
            let item = Item::new(tag.name.clone(), Choice::Do(act)).icon("tag");
            item.note(tag_note(tag))
        })
        .collect()
    }

    fn repository_items(&self) -> Vec<Item> {
        self.repositories()
            .iter()
            .enumerate()
            .map(|(index, repository)| {
                let status = repository.status.as_ref();
                let branch = status.map(crate::git::status::Status::head);
                let count = status.map_or(0, crate::git::status::Status::count);
                let note = match (branch, count) {
                    (None, _) => String::new(),
                    (Some(branch), 0) => branch,
                    (Some(branch), 1) => format!("{branch}, 1 change"),
                    (Some(branch), count) => format!("{branch}, {count} changes"),
                };
                Item::new(repository.name.clone(), Choice::Repository(index))
                    .icon("repository")
                    .note(note)
            })
            .collect()
    }

    /// Every script of the project; those of the open file's package come
    /// first.
    fn script_items(&self) -> Vec<Item> {
        let open = self.active_tab().and_then(|tab| tab.path());
        let mut packages: Vec<_> = self
            .packages()
            .iter()
            .map(|package| (package, package.path.parent().unwrap_or(&package.path)))
            .collect();
        packages.sort_by_key(|(_, folder)| !open.is_some_and(|open| open.starts_with(folder)));
        packages
            .into_iter()
            .flat_map(|(package, folder)| {
                package.scripts.iter().map(move |script| {
                    let run = Act::RunScript(folder.to_path_buf(), script.name.clone());
                    Item::new(script.name.clone(), Choice::Do(run))
                        .icon("play")
                        .note(format!("{}: {}", package.name, script.runs))
                })
            })
            .collect()
    }

    /// Show the line of the chosen row while the list is still open.
    fn peek(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::input::RopeExt as _;
        let Some(view) = &self.palette else {
            return;
        };
        let Some(Choice::Line(line)) = self.offered(view.chosen).map(|item| item.choice) else {
            return;
        };
        if let Some(huge) = self.huge_mut() {
            let place = Place {
                line: line as u64,
                ..Place::default()
            };
            huge.go_to(place, cx);
            return;
        }
        let Some(editor) = self.text().map(|tab| tab.editor.clone()) else {
            return;
        };
        editor.update(cx, |editor, cx| {
            let start = editor.text().line_start_offset(line);
            editor.set_selected_range(start..start, cx);
        });
        editing::center(&editor, line, cx);
    }

    /// Show another tab of the list. What was typed stays.
    fn show_kind(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &mut self.palette else {
            return;
        };
        view.wanted = kind;
        let query = view.query.clone();
        query.update(cx, |query, cx| query.focus(window, cx));
        self.fill_palette(window, cx);
    }

    /// The next tab or the one before, past those where nothing fits.
    pub(super) fn turn_kind(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &self.palette else {
            return;
        };
        let is_typed = !view.query.read(cx).value().trim().is_empty();
        let open = |(kind, count): &&(Kind, usize)| *kind == view.kind || *count > 0 || !is_typed;
        let kinds: Vec<Kind> = view
            .kinds
            .iter()
            .filter(open)
            .map(|(kind, _)| *kind)
            .collect();
        let Some(at) = kinds.iter().position(|kind| *kind == view.kind) else {
            return;
        };
        let step = if on { 1 } else { kinds.len() - 1 };
        let next = kinds[(at + step) % kinds.len()];
        if next != view.kind {
            self.show_kind(next, window, cx);
        }
    }

    /// The tabs of a list of branches, each with the number of what fits.
    fn kind_tabs(&self, view: &PaletteView, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let is_typed = !view.query.read(cx).value().trim().is_empty();
        let tab = |(kind, count): &(Kind, usize)| {
            let (kind, count) = (*kind, *count);
            let shown = kind == view.kind;
            let is_open = shown || count > 0 || !is_typed;
            let ink = hsla(if shown { p.text } else { p.muted });
            div()
                .id(kind.title())
                .debug_selector(move || format!("kind.{}", kind.title()))
                .h_full()
                .px(u(10.))
                .flex()
                .items_center()
                .gap(u(6.))
                .border_b_2()
                .border_color(if shown {
                    hsla(p.tab)
                } else {
                    transparent_black()
                })
                .text_color(if is_open { ink } else { ink.opacity(0.5) })
                .when(is_open, |tab| {
                    tab.cursor_pointer()
                        .when(!shown, |tab| tab.hover(move |style| style.bg(p.hover())))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.show_kind(kind, window, cx);
                        }))
                })
                .child(kind.title())
                .child(
                    div()
                        .text_size(u(11.))
                        .font_features(tabular_numbers())
                        .text_color(hsla(p.muted).opacity(if is_open { 1. } else { 0.5 }))
                        .child(grouped(count)),
                )
        };
        div()
            .h(u(TABS))
            .px(u(8.))
            .mb(u(4.))
            .flex()
            .gap(u(4.))
            .border_b_1()
            .border_color(hsla(p.line))
            .children(view.kinds.iter().map(tab))
    }

    pub(super) fn move_in_palette(
        &mut self,
        down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = &mut self.palette else {
            return;
        };
        let count = view.rows.len();
        if count == 0 {
            return;
        }
        let step = if down { 1 } else { count - 1 };
        view.chosen = (view.chosen + step) % count;
        view.scroll
            .scroll_to_item(view.chosen, ScrollStrategy::Center);
        self.peek(window, cx);
        cx.notify();
    }

    pub(super) fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.palette.take() else {
            return;
        };
        if let (Some(range), Some(huge)) = (&view.from, self.huge()) {
            let range = range.start as u64..range.end as u64;
            huge.editor.clone().update(cx, |editor, cx| {
                if editor.main().range() != range {
                    editor.select_range(range, cx);
                }
            });
        }
        if let (Some(range), Some(tab)) = (view.from, self.text())
            && tab.editor.read(cx).selected_range() != range
        {
            let editor = tab.editor.clone();
            editor.update(cx, |editor, cx| editor.set_selected_range(range, cx));
            editing::show_caret(&editor, window, cx);
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    pub(super) fn accept_in_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.palette.as_ref().map_or(0, |view| view.chosen);
        let item = self.offered(chosen);
        if self.palette.take().is_none() {
            return;
        }
        self.focus_active(window, cx);
        cx.notify();
        let Some(item) = item else {
            return;
        };
        match item.choice {
            Choice::Run(cmd) => self.run(cmd, window, cx),
            Choice::Do(act) => self.act(act, window, cx),
            Choice::Offer(offer) => self.offer(offer, window, cx),
            Choice::Repository(index) => self.turn_to(index, cx),
            Choice::File(path) => self.open(&path, false, window, cx),
            Choice::Place(path, line) => {
                let target = Target {
                    line,
                    columns: 0..0,
                };
                self.open_at(&path, false, Some(target), window, cx);
            }
            Choice::Line(line) => {
                let path = self.active_tab().and_then(|tab| tab.path());
                let Some(path) = path.map(Path::to_path_buf) else {
                    if let Some(editor) = self.text().map(|tab| tab.editor.clone()) {
                        editing::show_caret(&editor, window, cx);
                    }
                    return;
                };
                let target = Target {
                    line,
                    columns: 0..0,
                };
                self.open_at(&path, false, Some(target), window, cx);
            }
        }
    }

    pub(super) fn palette_view(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Deferred> {
        let view = self.palette.as_ref()?;
        let p = palette(cx);
        let count = view.rows.len();
        let nothing = match view.offer {
            Offer::Files if self.project.is_none() && count == 0 => {
                "Open a folder to find its files"
            }
            Offer::Lines => "Type the number of a line",
            Offer::Symbols => "No symbols in this file",
            Offer::ProjectSymbols => self.no_symbols(view.query.read(cx).value().trim()),
            Offer::Authors | Offer::RebaseFrom | Offer::CherryPick if view.waited.is_none() => {
                "Reading the history..."
            }
            Offer::CherryPick if view.query.read(cx).value().is_empty() => {
                "This branch has every commit of the others"
            }
            _ => "Nothing fits",
        };
        let scale = window.rem_size() / px(16.);
        let has_tabs = !view.kinds.is_empty();
        let tabs = has_tabs.then(|| self.kind_tabs(view, cx));
        let above = if has_tabs { AROUND + TABS + 4. } else { AROUND };
        let room = window.viewport_size().height / px(1.) / scale - above;
        let rows = uniform_list(
            "palette-rows",
            count,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                let chosen = this.palette.as_ref().map(|view| view.chosen);
                range
                    .filter_map(|index| Some((index, this.offered(index)?)))
                    .map(|(index, item)| this.palette_row(index, &item, Some(index) == chosen, cx))
                    .collect()
            }),
        )
        .track_scroll(&view.scroll)
        .h(u(height(count, room)));
        let panel = div()
            .debug_selector(|| "palette".into())
            .occlude()
            .w(u(620.))
            .max_w_full()
            .rounded(POPOVER)
            .border_1()
            .border_color(hsla(p.input))
            .bg(hsla(p.panel))
            .shadow_lg()
            .flex()
            .flex_col()
            .child(
                div()
                    .key_context("List")
                    .p(u(8.))
                    .child(field(&view.query, false, window, cx)),
            )
            .children(tabs)
            .when(count == 0, |panel| {
                panel.child(
                    div()
                        .px(u(16.))
                        .pb(u(12.))
                        .text_color(hsla(p.muted))
                        .child(nothing),
                )
            })
            .when(count > 0, |panel| {
                panel.child(
                    div()
                        .id("palette-list")
                        .relative()
                        .pb(u(6.))
                        .child(rows)
                        .child(steady_scrollbar("palette-bar", &view.scroll)),
                )
            });
        Some(deferred(
            div()
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(u(44.))
                .px(u(20.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_palette(window, cx)),
                )
                .child(appear(
                    panel.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                    "palette-appear",
                    From::Above,
                )),
        ))
    }

    fn palette_row(
        &self,
        index: usize,
        item: &Item,
        chosen: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let style = HighlightStyle {
            color: Some(hsla(p.accent)),
            font_weight: Some(FontWeight::SEMIBOLD),
            ..HighlightStyle::default()
        };
        div()
            .id(("palette-row", index))
            .debug_selector(move || format!("palette.{index}"))
            .h(u(ROW))
            .w_full()
            .px(u(6.))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(view) = &mut this.palette {
                    view.chosen = index;
                }
                this.accept_in_palette(window, cx);
            }))
            .child(
                div()
                    .size_full()
                    .px(u(10.))
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .rounded(super::theme::CONTROL)
                    .when(chosen, |row| row.bg(p.chosen()))
                    .when(!chosen, |row| row.hover(move |style| style.bg(p.hover())))
                    .children(match item.icon {
                        Icon::None => None,
                        Icon::File => Some(file_icon(&item.text, cx).into_any_element()),
                        Icon::Own(name) => {
                            Some(drawing(name, 14., hsla(p.muted)).into_any_element())
                        }
                    })
                    .child(div().flex_none().child(lit(&item.text, &item.at, style)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(u(11.))
                            .text_color(hsla(p.muted))
                            .child(item.note.clone()),
                    )
                    .children(item.mark.map(|mark| change_letter(mark, cx)))
                    .children(item.keys.as_ref().map(|keys| key_caps(keys, cx))),
            )
    }
}

fn language_items() -> Vec<Item> {
    language::LANGUAGES
        .iter()
        .map(|language| Item::new(language.name, Choice::Do(Act::Language(language.name))))
        .collect()
}

fn encoding_items(reopen: bool) -> Vec<Item> {
    let mut items: Vec<Item> = Charset::OFFERED
        .iter()
        .map(|charset| {
            let act = if reopen {
                Act::ReopenWith(*charset)
            } else {
                Act::SaveWith(*charset)
            };
            Item::new(charset.name(), Choice::Do(act)).note(alphabet(charset.name()))
        })
        .collect();
    if reopen {
        items.push(Item::new(
            "Save with another encoding...",
            Choice::Offer(Offer::SaveEncodings),
        ));
    }
    items
}

/// Where an encoding comes from: its number tells nobody.
fn alphabet(name: &str) -> &'static str {
    match name {
        "UTF-8" => "every alphabet",
        "UTF-16LE" | "UTF-16BE" => "every alphabet, used by some Windows programs",
        "windows-1252" => "Western European",
        "windows-1251" => "Cyrillic, Windows",
        "windows-1250" | "ISO-8859-2" => "Central European",
        "KOI8-U" => "Cyrillic, old Unix",
        "IBM866" => "Cyrillic, DOS",
        "Shift_JIS" | "EUC-JP" => "Japanese",
        "GBK" => "Simplified Chinese",
        "Big5" => "Traditional Chinese",
        "EUC-KR" => "Korean",
        _ => "",
    }
}

fn indent_items() -> Vec<Item> {
    let spaces = [2, 3, 4, 8].map(|width| (true, width, format!("Spaces: {width}")));
    let tabs = [2, 4, 8].map(|width| (false, width, format!("Tabs, {width} wide")));
    let mut items: Vec<Item> = spaces
        .into_iter()
        .chain(tabs)
        .map(|(spaces, width, name)| Item::new(name, Choice::Do(Act::Indent(spaces, width))))
        .collect();
    for command in [
        crate::text::lines::LineCommand::ToSpaces,
        crate::text::lines::LineCommand::ToTabs,
    ] {
        let cmd = Cmd::Line(command);
        items.push(Item::new(cmd.label(), Choice::Run(cmd)).note("the selected lines"));
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn the_first_character_picks_the_list() {
        assert_eq!(Offer::of_prefix(">wrap"), Some((Offer::Commands, "wrap")));
        assert_eq!(Offer::of_prefix(":12"), Some((Offer::Lines, "12")));
        assert_eq!(Offer::of_prefix("@"), Some((Offer::Symbols, "")));
        assert_eq!(Offer::of_prefix("main.rs"), None);
        assert_eq!(Offer::of_prefix(""), None);
    }

    #[test]
    fn a_longer_list_shows_half_a_row_and_fits_the_window() {
        let rows = |count, room| height(count, room) / ROW;
        assert!((rows(3, 900.) - 3.).abs() < 0.01);
        assert!((rows(SHOWN, 900.) - 12.).abs() < 0.01);
        assert!((rows(SHOWN + 1, 900.) - 12.5).abs() < 0.01);
        assert!((rows(5000, 900.) - 12.5).abs() < 0.01);
        assert!(height(5000, 200.) <= 200.);
        assert!((rows(5000, -50.) - 1.5).abs() < 0.01);
    }

    #[test]
    fn matched_letters_join_into_runs() {
        assert_eq!(runs("store", &[0, 1, 3]), [0..2, 3..4]);
        assert_eq!(runs("їжак", &[0, 2]), vec![0..4]);
    }

    #[test]
    fn every_encoding_says_whose_it_is() {
        assert_eq!(encoding_items(true).len(), Charset::OFFERED.len() + 1);
        for charset in Charset::OFFERED {
            assert!(!alphabet(charset.name()).is_empty(), "{}", charset.name());
        }
        assert_eq!(indent_items().len(), 9);
    }
}

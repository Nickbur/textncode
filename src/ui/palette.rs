//! The list that opens over the window (spec 6.3): files, commands, lines,
//! symbols, and every other choice made from a list: encodings, languages,
//! branches. The first character of the query picks what is listed.

use super::act::Act;
use super::command::{self, Cmd};
use super::controls::{change_letter, drawing, field, file_icon, key_caps, lit};
use super::huge_tab::Place;
use super::tabs::Target;
use super::theme::{POPOVER, hsla, palette, u};
use super::{Workbench, config, editing};
use crate::git::Git;
use crate::git::status::Change;
use crate::text::encoding::Charset;
use crate::text::{fuzzy, language, outline};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// As many rows as anybody reads; the rest is found by typing on.
pub(super) const ROWS: usize = 200;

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
    Repositories,
    Scripts,
    /// The oldest commit an interactive rebase changes.
    RebaseFrom,
    /// The filters of the graph.
    Authors,
    HistoryPaths,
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
            Offer::Authors => "Show the commits of",
            Offer::HistoryPaths => "Show the commits that changed a file or a folder",
            Offer::MergeBranches | Offer::MergeCommits => "Merge a branch into the current one",
            _ => "File name, > commands, : line, @ symbol, # symbol of the project",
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

pub(crate) struct PaletteView {
    pub offer: Offer,
    pub query: Entity<InputState>,
    pub items: Vec<Item>,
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
fn branch_actions() -> [Item; 3] {
    [
        Item::new("Create new branch...", Choice::Run(Cmd::NewBranch)).icon("plus"),
        Item::new(
            "Create new branch from...",
            Choice::Offer(Offer::BranchFrom),
        )
        .icon("plus"),
        Item::new("Check out detached...", Choice::Offer(Offer::Detach)).icon("commit"),
    ]
}

/// The items that fit the query, the best first.
pub(super) fn ranked(query: &str, items: Vec<Item>) -> Vec<Item> {
    let fits = fuzzy::rank(query, items.iter().map(|item| item.text.as_str()), ROWS);
    fits.into_iter()
        .map(|(index, fit)| {
            let item = &items[index];
            Item {
                at: runs(&item.text, &fit.at),
                ..item.clone()
            }
        })
        .collect()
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
            items: Vec::new(),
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
        let items = match offer {
            Offer::Files => self.file_items(query, cx),
            Offer::Commands => ranked(query, self.command_items()),
            Offer::Lines => self.line_items(query, cx),
            Offer::Symbols => ranked(query, self.symbol_items(cx)),
            Offer::ProjectSymbols => {
                self.read_project_symbols(window, cx);
                self.project_symbol_items(query)
            }
            Offer::Languages => ranked(query, language_items()),
            Offer::SaveEncodings => ranked(query, encoding_items(false)),
            Offer::OpenEncodings => ranked(query, encoding_items(true)),
            Offer::Indents => ranked(query, indent_items()),
            Offer::Branches => {
                let mut items = ranked(query, self.branch_items(offer));
                // What can be done besides stands on top until something is
                // typed, and below what fits after that.
                let at = if query.trim().is_empty() {
                    0
                } else {
                    items.len()
                };
                items.splice(at..at, branch_actions());
                items
            }
            Offer::MergeBranches
            | Offer::MergeCommits
            | Offer::RebaseBranches
            | Offer::DeleteBranches
            | Offer::BranchFrom
            | Offer::Detach => ranked(query, self.branch_items(offer)),
            Offer::Repositories => ranked(query, self.repository_items()),
            Offer::Scripts => ranked(query, self.script_items()),
            Offer::Authors | Offer::RebaseFrom => ranked(query, self.waited_items()),
            Offer::HistoryPaths => self.path_items(query),
        };
        if let Some(view) = &mut self.palette {
            view.offer = offer;
            view.items = items;
            view.chosen = 0;
            view.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        if offer == Offer::Lines || (offer == Offer::Symbols && !query.is_empty()) {
            self.peek(window, cx);
        }
        cx.notify();
    }

    fn file_items(&self, query: &str, cx: &App) -> Vec<Item> {
        let Some(project) = &self.project else {
            let recent = &config::settings(cx).recent_files;
            let items = recent.iter().map(|path| {
                Item::new(crate::files::name_of(path), Choice::File(path.clone())).note(
                    path.parent()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default(),
                )
            });
            return ranked(query, items.collect());
        };
        // Before anything is typed the open tabs and the last files stand
        // first: they are what one goes back to.
        let names: Vec<&String> = if query.trim().is_empty() {
            let recent = config::settings(cx)
                .recent_files
                .iter()
                .filter_map(|path| {
                    let name = crate::files::relative(&project.folder, path);
                    project.files.binary_search(&name).ok()
                })
                .map(|index| &project.files[index]);
            let mut names: Vec<&String> = recent.collect();
            let known = names.clone();
            names.extend(project.files.iter().filter(|name| !known.contains(name)));
            names.truncate(ROWS);
            names
        } else {
            project.files.iter().collect()
        };
        fuzzy::rank(query, names.iter().map(|name| name.as_str()), ROWS)
            .into_iter()
            .map(|(index, fit)| {
                let name = names[index];
                let cut = name.rfind('/').map_or(0, |at| at + 1);
                let path = name
                    .split('/')
                    .fold(project.folder.clone(), |path, part| path.join(part));
                let mark = self.mark_of(&path);
                let at: Vec<usize> = fit.at.iter().filter_map(|at| at.checked_sub(cut)).collect();
                Item {
                    mark,
                    icon: Icon::File,
                    at: runs(&name[cut..], &at),
                    ..Item::new(&name[cut..], Choice::File(path))
                        .note(name[..cut].trim_end_matches('/'))
                }
            })
            .collect()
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

    fn branch_items(&self, offer: Offer) -> Vec<Item> {
        let Some(refs) = self.refs() else {
            return Vec::new();
        };
        let local: Vec<&str> = refs.local().map(|branch| branch.name.as_str()).collect();
        let act = |name: String| match offer {
            Offer::MergeBranches => Act::MergeBranch(name),
            Offer::MergeCommits => Act::MergeCommit(name),
            Offer::RebaseBranches => Act::RebaseOnto(name),
            Offer::DeleteBranches => Act::DeleteBranch(name),
            Offer::BranchFrom => Act::BranchFrom(name),
            Offer::Detach => Act::CheckOut(name),
            _ => Act::Switch(name),
        };
        // The branch one is on can be the beginning of another one, not more.
        let own = matches!(offer, Offer::BranchFrom | Offer::Detach);
        let branches = refs
            .branches
            .iter()
            .filter(|branch| own || !branch.current)
            .filter(|branch| !(branch.remote && offer == Offer::DeleteBranches))
            // A remote branch that is here already would be listed twice.
            .filter(|branch| {
                let name = branch.name.split_once('/').map(|(_, name)| name);
                offer != Offer::Branches
                    || !branch.remote
                    || !name.is_some_and(|name| local.contains(&name))
            })
            .map(|branch| {
                let (icon, note) = if branch.remote {
                    ("cloud", format!("remote branch at {}", branch.hash))
                } else {
                    ("branch", branch.hash.clone())
                };
                Item::new(branch.name.clone(), Choice::Do(act(branch.name.clone())))
                    .icon(icon)
                    .note(note)
            });
        let tags = refs
            .tags
            .iter()
            .filter(|_| !matches!(offer, Offer::DeleteBranches))
            .map(|tag| {
                Item::new(tag.name.clone(), Choice::Do(act(tag.name.clone())))
                    .icon("tag")
                    .note(if tag.text.is_empty() {
                        format!("tag at {}", tag.hash)
                    } else {
                        format!("tag at {}, {}", tag.hash, tag.text)
                    })
            });
        let mut items: Vec<Item> = branches.collect();
        // Local branches first, then those of the servers.
        items.sort_by_key(|item| item.icon == Icon::Own("cloud"));
        items.extend(tags);
        items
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
        let Some(Choice::Line(line)) = view.items.get(view.chosen).map(|item| &item.choice) else {
            return;
        };
        let line = *line;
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

    pub(super) fn move_in_palette(
        &mut self,
        down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = &mut self.palette else {
            return;
        };
        let count = view.items.len();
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
        let Some(view) = self.palette.take() else {
            return;
        };
        self.focus_active(window, cx);
        cx.notify();
        let Some(item) = view.items.get(view.chosen) else {
            return;
        };
        match item.choice.clone() {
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
        let count = view.items.len();
        let nothing = match view.offer {
            Offer::Files if self.project.is_none() && count == 0 => {
                "Open a folder to find its files"
            }
            Offer::Lines => "Type the number of a line",
            Offer::Symbols => "No symbols in this file",
            Offer::ProjectSymbols => self.no_symbols(view.query.read(cx).value().trim()),
            Offer::Authors | Offer::RebaseFrom if view.waited.is_none() => "Reading the history...",
            _ => "Nothing fits",
        };
        let rows = uniform_list(
            "palette-rows",
            count,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                let Some(view) = &this.palette else {
                    return Vec::new();
                };
                range
                    .filter_map(|index| Some((index, view.items.get(index)?)))
                    .map(|(index, item)| this.palette_row(index, item, index == view.chosen, cx))
                    .collect()
            }),
        )
        .track_scroll(&view.scroll)
        .h(u(28. * count.min(12) as f32));
        let scroll = view.scroll.clone();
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
                        .vertical_scrollbar(&scroll),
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
                .child(panel.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())),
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
            .h(u(28.))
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

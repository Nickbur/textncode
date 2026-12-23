//! Keeping the open tabs and their unsaved text, and bringing them back
//! (spec 3.6).

use super::notices::Offered;
use super::tabs::{Content, Group, Tab as OpenTab, content_of};
use super::text_tab::{Contents, TextTab, Trouble};
use super::{MAX_SIDEBAR, MIN_SIDEBAR, Section, Workbench, config};
use crate::files::disk::{self, Loaded, Stamp};
use crate::huge::{self, Opened};
use crate::journal::{self, Base, Entry};
use crate::keeping::{Keeper, KeptText, Unsaved};
use crate::session::{Found, Session, Tab};
use crate::text::editorconfig;
use crate::text::encoding::{Charset, Format};
use gpui_kit::component::input::Rope;
use gpui_kit::*;

impl Workbench {
    /// Write down the tabs and every text that isn't saved, in the background.
    pub(super) fn keep_session(&mut self, cx: &mut Context<Self>) {
        if let Some(keeper) = self.hand_over(cx) {
            cx.background_spawn(async move { keeper.write() }).detach();
        }
    }

    /// The same when there is no time left for that.
    pub(super) fn keep_session_now(&mut self, cx: &mut Context<Self>) {
        if let Some(keeper) = self.hand_over(cx) {
            keeper.write();
        }
    }

    /// Put the tabs as they are now into the queue of the keeper.
    fn hand_over(&mut self, cx: &mut Context<Self>) -> Option<Keeper> {
        let keeper = self.keeper.clone()?;
        let mut texts = Vec::new();
        let keep = config::settings(cx).restore_unsaved;
        let mut active = Vec::new();
        let mut groups = Vec::new();
        for group in &mut self.groups {
            let mut tabs = Vec::new();
            // Some tabs are not kept, so the active one gets another number.
            let mut last = 0;
            for (index, tab) in group.tabs.iter_mut().enumerate() {
                if let Content::Pair(pair) = &tab.content {
                    if index <= group.active {
                        last = tabs.len();
                    }
                    let mut kept = Tab {
                        name: pair.title(),
                        ..Tab::default()
                    };
                    for (side, text) in pair.sides.iter().enumerate() {
                        let Some((side_kept, unsaved)) = kept_text(text, keep, cx) else {
                            continue;
                        };
                        kept.sides.push(side_kept);
                        texts.extend(unsaved.map(|text| KeptText {
                            group: groups.len(),
                            index: tabs.len(),
                            tab: pair_key(tab.id, side),
                            side: Some(side),
                            text,
                        }));
                    }
                    if kept.sides.len() == 2 {
                        tabs.push(kept);
                    }
                    continue;
                }
                if let Some((kept, unsaved)) = kept_tab(tab, keep, cx) {
                    if index <= group.active {
                        last = tabs.len();
                    }
                    texts.extend(unsaved.map(|text| KeptText {
                        group: groups.len(),
                        index: tabs.len(),
                        tab: tab.id,
                        side: None,
                        text,
                    }));
                    tabs.push(kept);
                }
            }
            active.push(last);
            groups.push(tabs);
        }
        let session = Session {
            frame: self.frame,
            folder: self.project.as_ref().map(|project| project.folder.clone()),
            open_folders: self
                .project
                .iter()
                .flat_map(|project| project.tree.opened().cloned())
                .collect(),
            section: Section::ALL
                .iter()
                .position(|section| *section == self.section)
                .unwrap_or_default(),
            sidebar: self.sidebar,
            sidebar_width: self.sidebar_width,
            status_hidden: self.status_hidden,
            repositories: self.chosen_repositories(),
            active,
            groups,
            active_group: self.group,
            stacked: self.stacked,
            ratio: self.ratio,
        };
        keeper.keep(session, texts);
        Some(keeper)
    }

    /// Bring back what the last run had open.
    pub(crate) fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(store) = self.keeper.as_ref().map(|keeper| keeper.store().clone()) else {
            return;
        };
        let Some(session) = store.load() else {
            return;
        };
        if let Some(folder) = session.folder.filter(|folder| folder.is_dir()) {
            self.open_folder(folder, window, cx);
            if let Some(project) = &mut self.project {
                project.tree.reopen(session.open_folders);
                project.chosen = session.repositories.into_iter().collect();
            }
        }
        self.sidebar = session.sidebar;
        self.status_hidden = session.status_hidden;
        if (MIN_SIDEBAR..=MAX_SIDEBAR).contains(&session.sidebar_width) {
            self.sidebar_width = session.sidebar_width;
        }
        self.section = Section::ALL
            .get(session.section)
            .copied()
            .unwrap_or_default();
        self.stacked = session.stacked;
        if (0.2..=0.8).contains(&session.ratio) {
            self.ratio = session.ratio;
        }
        let mut unsaved = 0;
        let mut huge = Vec::new();
        let mut comparisons = Vec::new();
        let mut pairs = Vec::new();
        let mut groups = Vec::new();
        for (index, tabs) in session.groups.iter().enumerate() {
            let mut group = Group::default();
            for kept in tabs {
                if kept.sides.len() == 2 {
                    let mut texts = Vec::new();
                    for side in &kept.sides {
                        let found = side
                            .unsaved
                            .as_ref()
                            .and_then(|name| store.read_unsaved(name).ok());
                        let opened = open_kept(side, found, window, cx).into_iter().next();
                        if let Some(Content::Text(mut text)) = opened {
                            text.is_copy = text.path.is_none();
                            if side.copied {
                                text.saved = text.editor.read(cx).text().clone();
                                text.dirty = false;
                            }
                            texts.push(text);
                        }
                    }
                    if texts.len() == 2 {
                        let (right, left) = (texts.remove(1), texts.remove(0));
                        let pair = self.new_pair(left, right, window, cx);
                        let id = self.new_id();
                        let tab = OpenTab {
                            id,
                            preview: false,
                            content: Content::Pair(Box::new(pair)),
                        };
                        unsaved += usize::from(tab.is_dirty());
                        group.tabs.push(tab);
                        pairs.push(id);
                    }
                    // A side that can't come back takes the comparison with it;
                    // what was typed into the other one stays, in a tab.
                    for text in texts.into_iter().filter(|text| text.dirty) {
                        unsaved += 1;
                        group.tabs.push(OpenTab {
                            id: self.new_id(),
                            preview: false,
                            content: Content::Text(text),
                        });
                    }
                    continue;
                }
                if kept.picture {
                    let path = kept.path.as_ref().filter(|path| path.is_file());
                    if let Some(picture) = path.map(|path| self.new_picture(path, cx)) {
                        group.tabs.push(OpenTab {
                            id: self.new_id(),
                            preview: false,
                            content: Content::Picture(Box::new(picture)),
                        });
                    }
                    continue;
                }
                // It is read as soon as git has answered about the repository.
                if let Some(branches) = &kept.branches {
                    let between = super::between::BetweenTab::new(branches.clone(), cx);
                    group.tabs.push(OpenTab {
                        id: self.new_id(),
                        preview: false,
                        content: Content::Between(Box::new(between)),
                    });
                    continue;
                }
                // Folders are compared again: they may have changed meanwhile.
                if !kept.compare.is_empty() {
                    if kept.compare.iter().all(|side| side.is_dir()) {
                        let id = self.new_id();
                        let folders = super::folders::FoldersTab::new(kept.compare.clone(), cx);
                        group.tabs.push(OpenTab {
                            id,
                            preview: false,
                            content: Content::Folders(Box::new(folders)),
                        });
                        comparisons.push(id);
                    }
                    continue;
                }
                if kept.preview {
                    let path = kept.path.as_deref();
                    if let Some(preview) = path.and_then(|path| self.new_preview(path, cx)) {
                        group.tabs.push(OpenTab {
                            id: self.new_id(),
                            preview: false,
                            content: Content::Preview(Box::new(preview)),
                        });
                    }
                    continue;
                }
                let found = kept.unsaved.as_ref().and_then(|name| {
                    store
                        .read_unsaved(name)
                        .inspect_err(|e| log::error!("the unsaved text of a tab is lost: {e}"))
                        .ok()
                });
                for content in open_kept(kept, found, window, cx) {
                    let id = self.new_id();
                    let tab = OpenTab {
                        id,
                        preview: false,
                        content,
                    };
                    unsaved += usize::from(tab.is_dirty());
                    self.untitled += usize::from(tab.path().is_none());
                    huge.extend(tab.huge_tab().is_some().then_some(id));
                    group.tabs.push(tab);
                }
            }
            let last = group.tabs.len().saturating_sub(1);
            group.active = session.active.get(index).copied().unwrap_or(0).min(last);
            groups.push(group);
        }
        groups.retain(|group| !group.tabs.is_empty());
        groups.truncate(2);
        if !groups.is_empty() {
            self.groups = groups;
            self.group = session.active_group.min(self.groups.len() - 1);
        }
        for id in huge {
            self.read_rest(id, cx);
        }
        for id in comparisons {
            self.read_folders(id, cx);
            self.listen_to_folders(id, cx);
        }
        for id in pairs {
            self.compare_pair(id, cx);
        }
        self.focus_active(window, cx);
        self.read_bases(cx);
        if unsaved > 0 {
            let tabs = if unsaved == 1 { "tab" } else { "tabs" };
            self.notify(
                format!("Brought back {unsaved} unsaved {tabs}"),
                Some(Offered::ShowUnsaved),
                cx,
            );
        }
        cx.notify();
    }
}

/// A tab as it is written down, with its text when that is not saved. Diffs and
/// the history are opened again by hand: they show the present, not what was
/// looked at.
pub(super) fn kept_tab(
    tab: &mut OpenTab,
    keep: bool,
    cx: &mut App,
) -> Option<(Tab, Option<Unsaved>)> {
    match &mut tab.content {
        Content::Preview(preview) => Some((
            Tab {
                path: Some(preview.path.clone()),
                preview: true,
                ..Tab::default()
            },
            None,
        )),
        Content::Picture(picture) if picture.version.is_none() => Some((
            Tab {
                path: Some(picture.path.clone()),
                picture: true,
                ..Tab::default()
            },
            None,
        )),
        Content::Text(text) if text.waiting.is_none() => kept_text(text, keep, cx),
        Content::Huge(huge) => huge.kept(keep, cx),
        Content::Between(between) => Some((
            Tab {
                branches: Some(between.branches.clone()),
                name: between.title(),
                ..Tab::default()
            },
            None,
        )),
        Content::Folders(folders) => Some((
            Tab {
                compare: folders.sides.clone(),
                name: folders.title(),
                ..Tab::default()
            },
            None,
        )),
        _ => None,
    }
}

/// The keeper's name for a text of a comparison: apart from the numbers of
/// tabs, one for each side.
fn pair_key(tab: u64, side: usize) -> u64 {
    u64::MAX / 2 + tab * 2 + side as u64
}

fn kept_text(text: &TextTab, keep: bool, cx: &App) -> Option<(Tab, Option<Unsaved>)> {
    let editor = text.editor.read(cx);
    let is_only_here = text.dirty || text.is_copy;
    let unsaved = (is_only_here && keep).then(|| Unsaved::Whole(editor.text().clone()));
    if text.path.is_none() && unsaved.is_none() {
        return None;
    }
    let range = editor.selected_range();
    let tab = Tab {
        path: text.path.clone(),
        copied: text.is_copy && !text.dirty,
        name: text.name.clone(),
        size: text.stamp.map_or(0, |stamp| stamp.size),
        modified: text.stamp.and_then(|stamp| stamp.modified),
        selection: (range.start, range.end),
        scroll: editor.scroll_y_f64(),
        folded: text.folded(cx),
        encoding: text.format.charset.name().to_string(),
        mark: text.format.mark,
        ending: text.format.ending,
        language: Some(text.language.name.to_string()),
        ..Tab::default()
    };
    Some((tab, unsaved))
}

/// The tab that was kept, and one more for what was typed into a large file
/// that isn't the same any more.
pub(super) fn open_kept(
    kept: &Tab,
    unsaved: Option<Found>,
    window: &mut Window,
    cx: &mut Context<Workbench>,
) -> Vec<Content> {
    let charset = Charset::named(&kept.encoding);
    let fallback = config::settings(cx).charset();
    let opened = kept
        .path
        .as_ref()
        .and_then(|path| huge::open(path, charset, fallback, true).ok());
    let mut contents = Vec::new();
    match (opened, unsaved) {
        (Some(opened @ Opened::Parts { .. }), None) => {
            contents.extend(open_again(kept, opened, window, cx));
            if let Some(Content::Huge(huge)) = contents.first_mut() {
                huge.look_where(kept, cx);
            }
        }
        (opened, Some(Found::Parts(base, entries))) => {
            contents.extend(opened.and_then(|opened| open_again(kept, opened, window, cx)));
            match contents.first_mut() {
                Some(Content::Huge(huge)) if Base::of(huge.stamp) == base => {
                    huge.wait_for(kept, base, entries, cx);
                }
                _ => contents.extend(open_typed(kept, base, &entries, window, cx)),
            }
        }
        (opened, unsaved) => {
            let loaded = match opened {
                Some(Opened::Whole(loaded)) => Some(loaded),
                // It has become large since, and the text of the tab has not:
                // it is never read whole (spec 3.2). The tab says it changed.
                Some(Opened::Parts { .. }) => None,
                None => kept
                    .path
                    .as_ref()
                    .and_then(|path| disk::read(path, charset, fallback, true).ok()),
            };
            let unsaved = unsaved.map(|found| match found {
                Found::Whole(text) => text,
                Found::Parts(base, entries) => journal::typed(base, &entries),
            });
            let text = open_text(kept, unsaved, loaded, window, cx);
            contents.extend(text.map(|text| Content::Text(Box::new(text))));
        }
    }
    contents
}

fn open_again(
    kept: &Tab,
    opened: Opened,
    window: &mut Window,
    cx: &mut Context<Workbench>,
) -> Option<Content> {
    let path = kept.path.clone()?;
    let rules = editorconfig::rules_for(&path);
    Some(content_of(path, opened, rules, window, cx))
}

/// What was typed into a file that is another one now, in a tab of its own.
fn open_typed(
    kept: &Tab,
    base: Base,
    entries: &[Entry],
    window: &mut Window,
    cx: &mut Context<Workbench>,
) -> Option<Content> {
    let text = journal::typed(base, entries);
    if text.trim().is_empty() {
        return None;
    }
    let tab = Tab {
        name: format!("Typed in {}", kept.name),
        ..Tab::default()
    };
    let text = open_text(&tab, Some(text), None, window, cx)?;
    Some(Content::Text(Box::new(text)))
}

/// `unsaved` is the text of the tab when it was not saved, `loaded` its file.
fn open_text(
    kept: &Tab,
    unsaved: Option<String>,
    loaded: Option<Loaded>,
    window: &mut Window,
    cx: &mut Context<Workbench>,
) -> Option<TextTab> {
    let contents = match (&kept.path, loaded) {
        (Some(path), Some(loaded)) => {
            Contents::of_file(path.clone(), loaded, editorconfig::rules_for(path))
        }
        // The file is gone and nothing of it was unsaved.
        (Some(_), None) if unsaved.is_none() => return None,
        (path, _) => Contents {
            path: path.clone(),
            // A file that is there but wasn't read changed, and is not gone.
            stamp: path.as_deref().and_then(Stamp::of),
            ..Contents::untitled(
                kept.name.clone(),
                Format {
                    charset: Charset::named(&kept.encoding).unwrap_or(Charset::UTF8),
                    mark: kept.mark,
                    ending: kept.ending,
                    mixed: false,
                },
            )
        },
    };
    let on_disk = contents.stamp;
    let saved = contents.text.clone();
    let mut text = TextTab::new(
        Contents {
            text: unsaved.clone().unwrap_or(contents.text),
            ..contents
        },
        window,
        cx,
    );
    if unsaved.is_some() {
        text.saved = Rope::from(saved.as_str());
        text.dirty = true;
        text.stale = true;
        text.format.ending = kept.ending;
        text.format.mark = kept.mark;
        let known = Stamp {
            size: kept.size,
            modified: kept.modified,
        };
        if kept.path.is_some() && on_disk.is_none() {
            text.trouble = Some(Trouble::Deleted);
            // Something else may come to stand there.
            text.stamp = Some(known);
        } else if on_disk.is_some_and(|now| now != known) {
            text.trouble = Some(Trouble::ChangedOnDisk);
        }
    }
    // Lines of a text that has changed since are others.
    let is_same = on_disk.is_none_or(|now| now.size == kept.size && now.modified == kept.modified);
    if unsaved.is_some() || is_same {
        text.fold_later(kept.folded.clone(), window, cx);
    }
    let length = text.editor.read(cx).text().len();
    let (start, end) = (kept.selection.0.min(length), kept.selection.1.min(length));
    let scroll = kept.scroll;
    text.scroll_after.set(scroll);
    text.editor.update(cx, |editor, cx| {
        editor.set_selected_range(start.min(end)..end, cx);
        editor.set_scroll_y_f64(scroll, cx);
    });
    Some(text)
}

//! Tabs (spec 2.1): one or two groups of them, opened, moved, closed. A file
//! has one tab in a window.

use super::act::Act;
use super::command::{Cmd, Do};
use super::controls::{
    change_colour, change_letter, command_button, drawing, file_icon, folder_icon, hint,
    icon_button,
};
use super::dialogs::{Dialog, Leave};
use super::diff_sides::{Side, version};
use super::diff_tab::DiffTab;
use super::history::{HistoryTab, ReflogTab};
use super::huge_tab::{HugeTab, Packed, Place};
use super::merge::MergeTab;
use super::motion::{APPEAR, grow};
use super::preview::{self, PreviewTab};
use super::text_tab::{Contents, TextTab};
use super::theme::{hsla, palette, u};
use super::versions::{Subject, VersionsTab};
use super::{Drag, Workbench, config};
use crate::files::disk::{Kept, ReadError};
use crate::files::{human_size, logged, name_of};
use crate::huge::document::Text;
use crate::huge::save::{self, Failure};
use crate::huge::source::Original;
use crate::huge::{self, Opened};
use crate::text::editorconfig;
use gpui_kit::component::input::EditorState;
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// The height of a tab.
const TAB: f32 = 34.;

/// A file that is not text, or that can't be read.
pub(crate) struct Refused {
    pub path: PathBuf,
    pub why: String,
    /// It looks like something other than text and can be opened all the same.
    pub can_open: bool,
}

pub(crate) enum Content {
    Text(Box<TextTab>),
    /// A file that is read in parts.
    Huge(Box<HugeTab>),
    Diff(Box<DiffTab>),
    History(Box<HistoryTab>),
    Reflog(Box<ReflogTab>),
    Versions(Box<VersionsTab>),
    Preview(Box<PreviewTab>),
    Picture(Box<super::picture_tab::PictureTab>),
    Merge(Box<MergeTab>),
    /// Two branches, with the comparison of one file.
    Between(Box<super::between::BetweenTab>),
    /// Two or three folders side by side.
    Folders(Box<super::folders::FoldersTab>),
    /// Two files side by side, both of them edited.
    Pair(Box<super::pair::PairTab>),
    Refused(Refused),
}

pub(crate) struct Tab {
    pub id: u64,
    /// Opened by a single click; the next one takes its place.
    pub preview: bool,
    pub content: Content,
}

impl Tab {
    pub fn title(&self) -> String {
        match &self.content {
            Content::Text(text) if text.path.is_none() && !text.first_line.is_empty() => {
                text.first_line.clone()
            }
            Content::Text(text) => text.name.clone(),
            Content::Huge(huge) => huge.name.clone(),
            Content::Diff(diff) => diff.title(),
            Content::History(_) => "Git Graph".into(),
            Content::Versions(versions) => versions.title(),
            Content::Preview(preview) => format!("Preview {}", name_of(&preview.path)),
            Content::Picture(picture)
                if picture.version.is_none() && super::picture_tab::is_svg_file(&picture.path) =>
            {
                format!("Preview {}", picture.title())
            }
            Content::Picture(picture) => picture.title(),
            Content::Reflog(_) => "Reflog".into(),
            Content::Merge(merge) => format!("{} (merge)", name_of(Path::new(&merge.name))),
            Content::Between(between) => between.title(),
            Content::Folders(folders) => folders.title(),
            Content::Pair(pair) => pair.title(),
            Content::Refused(refused) => name_of(&refused.path),
        }
    }

    /// The icon that stands for what the tab shows.
    pub fn icon(&self, cx: &App) -> AnyElement {
        let own = |name: &str| drawing(name, 15., hsla(palette(cx).muted)).into_any_element();
        let file = |name: &str| file_icon(&name_of(Path::new(name)), cx).into_any_element();
        match &self.content {
            Content::Text(text) if text.path.is_none() => {
                let known = text.language.sample_name();
                file(known.as_deref().unwrap_or_default())
            }
            Content::Text(text) => file(&text.name),
            Content::Huge(huge) => file(&huge.name),
            Content::Diff(diff) => file(&diff.name),
            Content::History(_) => own("graph"),
            Content::Versions(versions) => match &versions.subject {
                Subject::Folder(name) => {
                    folder_icon(&name_of(Path::new(name)), false, cx).into_any_element()
                }
                subject => file(subject.name()),
            },
            Content::Preview(preview) => file(&name_of(&preview.path)),
            Content::Picture(picture) => file(&picture.title()),
            Content::Reflog(_) => own("reflog"),
            Content::Merge(merge) => file(&merge.name),
            Content::Between(_) => own("branch"),
            Content::Folders(_) => own("diff"),
            Content::Pair(pair) => file(&pair.sides[0].name),
            Content::Refused(refused) => file(&name_of(&refused.path)),
        }
    }

    pub fn path(&self) -> Option<&Path> {
        match &self.content {
            Content::Text(text) => text.path.as_deref(),
            Content::Huge(huge) => huge.path.as_deref(),
            Content::Refused(refused) => Some(&refused.path),
            // The file of an SVG is its text, wherever that is open.
            Content::Picture(picture)
                if picture.version.is_none() && !super::picture_tab::is_svg_file(&picture.path) =>
            {
                Some(&picture.path)
            }
            _ => None,
        }
    }

    /// The text of the tab; of a comparison of files, the side with the caret.
    pub fn text_tab(&self) -> Option<&TextTab> {
        match &self.content {
            Content::Text(text) => Some(text),
            Content::Pair(pair) => Some(&pair.sides[pair.focused]),
            _ => None,
        }
    }

    pub fn text_tab_mut(&mut self) -> Option<&mut TextTab> {
        match &mut self.content {
            Content::Text(text) => Some(text),
            Content::Pair(pair) => Some(&mut pair.sides[pair.focused]),
            _ => None,
        }
    }

    /// Every text of the tab: one, or both sides of a comparison of files.
    pub fn texts(&self) -> &[Box<TextTab>] {
        match &self.content {
            Content::Text(text) => std::slice::from_ref(text),
            Content::Pair(pair) => &pair.sides,
            _ => &[],
        }
    }

    pub fn texts_mut(&mut self) -> &mut [Box<TextTab>] {
        match &mut self.content {
            Content::Text(text) => std::slice::from_mut(text),
            Content::Pair(pair) => &mut pair.sides,
            _ => &mut [],
        }
    }

    /// The place among [`Tab::texts`] of the one the commands are about.
    pub fn side(&self) -> usize {
        match &self.content {
            Content::Pair(pair) => pair.focused,
            _ => 0,
        }
    }

    /// The comparison of git the tab shows, by itself or beside a list.
    pub fn diff(&self) -> Option<&DiffTab> {
        match &self.content {
            Content::Diff(diff) => Some(diff),
            Content::Between(between) => between.diff.as_deref(),
            _ => None,
        }
    }

    pub fn diff_mut(&mut self) -> Option<&mut DiffTab> {
        match &mut self.content {
            Content::Diff(diff) => Some(diff),
            Content::Between(between) => between.diff.as_deref_mut(),
            _ => None,
        }
    }

    pub fn huge_tab(&self) -> Option<&HugeTab> {
        match &self.content {
            Content::Huge(huge) => Some(huge),
            _ => None,
        }
    }

    pub fn huge_tab_mut(&mut self) -> Option<&mut HugeTab> {
        match &mut self.content {
            Content::Huge(huge) => Some(huge),
            _ => None,
        }
    }

    /// Whether the next start brings its unsaved text back.
    pub fn is_kept(&self) -> bool {
        match &self.content {
            Content::Text(text) => text.waiting.is_none(),
            Content::Huge(huge) => huge.path.is_some(),
            _ => false,
        }
    }

    pub fn is_dirty(&self) -> bool {
        match &self.content {
            Content::Text(text) => text.dirty,
            Content::Huge(huge) => huge.dirty,
            Content::Merge(merge) => merge.dirty,
            Content::Pair(pair) => pair.is_dirty(),
            _ => false,
        }
    }
}

#[derive(Default)]
pub(crate) struct Group {
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub scroll: ScrollHandle,
    /// Tabs closed just now, which give their place up over a short time.
    pub(super) gone: Vec<Gone>,
}

/// The place of a tab that was closed, while it shrinks away.
#[derive(Clone, Copy, Debug)]
pub(super) struct Gone {
    /// The tab it stood after; `None` at the start.
    after: Option<u64>,
    width: Pixels,
    number: u64,
}

/// A place in a file to go to once it is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Target {
    /// From 0.
    pub line: usize,
    /// Bytes in the line.
    pub columns: Range<usize>,
}

/// A tab on its way to another place.
pub(super) struct Dragged {
    id: u64,
    title: SharedString,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::controls::dragged_label(self.title.clone(), cx)
    }
}

/// What a file was once.
enum Version {
    Whole(String),
    Parts(Text),
    /// Something else than text.
    Bytes(Vec<u8>),
}

fn is_comparison(content: &Content) -> bool {
    match content {
        Content::Folders(_) | Content::Pair(_) | Content::Merge(_) => true,
        // Two pictures, or files too large to edit side by side.
        Content::Diff(diff) => matches!(diff.source, super::diff_sides::Source::Files { .. }),
        _ => false,
    }
}

type Reading = Task<Result<Side, crate::git::GitError>>;

fn reading_copy(number: u64, cx: &mut Context<Workbench>) -> Reading {
    let shelf = config::shelf(cx);
    cx.background_spawn(async move {
        let bytes = shelf.open().read(number);
        Ok(bytes.map_or(Side::Nothing, Side::Bytes))
    })
}

/// Wait for what a file was once, and go on with it.
fn with_version(
    reading: Reading,
    window: &mut Window,
    cx: &mut Context<Workbench>,
    then: impl FnOnce(&mut Workbench, Version, &mut Window, &mut Context<Workbench>) + 'static,
) {
    let fallback = config::settings(cx).charset();
    cx.spawn_in(window, async move |this, cx| {
        let side = reading.await;
        let _ = this.update_in(cx, |this, window, cx| match side {
            Ok(Side::Bytes(bytes)) if crate::text::encoding::is_binary(&bytes) => {
                then(this, Version::Bytes(bytes), window, cx);
            }
            Ok(side) if side.is_binary() => this.notify("Not a text file", None, cx),
            Ok(Side::Parts(_, text)) => then(this, Version::Parts(text), window, cx),
            Ok(Side::Bytes(bytes)) => {
                let text = crate::text::encoding::decode(&bytes, fallback).text;
                then(this, Version::Whole(text), window, cx);
            }
            Ok(Side::Nothing | Side::Module(_)) => {
                this.notify("This version is not there any more", None, cx)
            }
            Err(error) => this.refused(error, cx),
        });
    })
    .detach();
}

fn restore_read(path: PathBuf, reading: Reading, window: &mut Window, cx: &mut Context<Workbench>) {
    with_version(
        reading,
        window,
        cx,
        move |this, version, window, cx| match version {
            Version::Whole(text) => this.put_text(&path, text, "Put back", window, cx),
            Version::Parts(text) => this.put_parts(path, text, cx),
            Version::Bytes(bytes) => {
                this.put_bytes(&path, &bytes, "Put back", cx);
                this.look(cx);
            }
        },
    );
}

/// The tab for a file, the way it was opened.
pub(super) fn content_of(
    path: PathBuf,
    opened: Opened,
    rules: editorconfig::Rules,
    window: &mut Window,
    cx: &mut Context<Workbench>,
) -> Content {
    match opened {
        Opened::Whole(loaded) => {
            let contents = Contents::of_file(path, loaded, rules);
            Content::Text(Box::new(TextTab::new(contents, window, cx)))
        }
        Opened::Parts {
            original,
            read_only,
        } => {
            let packed = Packed::of_file(path, original, read_only, &rules, cx);
            Content::Huge(Box::new(HugeTab::unpack(packed, window, cx)))
        }
    }
}

impl Workbench {
    // Looking up

    pub(crate) fn active_tab(&self) -> Option<&Tab> {
        let group = &self.groups[self.group];
        group.tabs.get(group.active)
    }

    pub(crate) fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        let group = &mut self.groups[self.group];
        group.tabs.get_mut(group.active)
    }

    /// The file being edited, when the active tab is one.
    pub(crate) fn text(&self) -> Option<&TextTab> {
        self.active_tab().and_then(Tab::text_tab)
    }

    pub(crate) fn text_mut(&mut self) -> Option<&mut TextTab> {
        self.active_tab_mut().and_then(Tab::text_tab_mut)
    }

    pub(super) fn tabs(&self) -> impl Iterator<Item = &Tab> {
        self.groups.iter().flat_map(|group| &group.tabs)
    }

    pub(super) fn tabs_mut(&mut self) -> impl Iterator<Item = &mut Tab> {
        self.groups.iter_mut().flat_map(|group| &mut group.tabs)
    }

    pub(super) fn text_tabs(&self) -> impl Iterator<Item = &TextTab> {
        self.tabs().filter_map(Tab::text_tab)
    }

    pub(super) fn tab(&self, id: u64) -> Option<&Tab> {
        self.tabs().find(|tab| tab.id == id)
    }

    pub(super) fn tab_mut(&mut self, id: u64) -> Option<&mut Tab> {
        self.tabs_mut().find(|tab| tab.id == id)
    }

    /// A text of a tab, by its place among the texts of it.
    pub(super) fn text_at(&self, id: u64, side: usize) -> Option<&TextTab> {
        self.tab(id)?.texts().get(side).map(|text| &**text)
    }

    pub(super) fn text_at_mut(&mut self, id: u64, side: usize) -> Option<&mut TextTab> {
        self.tab_mut(id)?
            .texts_mut()
            .get_mut(side)
            .map(|text| &mut **text)
    }

    pub(super) fn tab_of_editor(&mut self, editor: &Entity<EditorState>) -> Option<&mut Tab> {
        self.tabs_mut().find(|tab| {
            tab.text_tab()
                .is_some_and(|text| text.editor.entity_id() == editor.entity_id())
        })
    }

    /// The group and the place in it of a tab.
    fn place(&self, fits: impl Fn(&Tab) -> bool) -> Option<(usize, usize)> {
        self.groups
            .iter()
            .enumerate()
            .find_map(|(group, held)| held.tabs.iter().position(&fits).map(|tab| (group, tab)))
    }

    pub(super) fn new_id(&mut self) -> u64 {
        self.tab_ids += 1;
        self.tab_ids
    }

    // Opening

    /// Show a file. A preview takes the place of the last preview.
    pub(crate) fn open(
        &mut self,
        path: &Path,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_at(path, preview, None, window, cx);
    }

    pub(super) fn open_at(
        &mut self,
        path: &Path,
        preview: bool,
        target: Option<Target>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.trail.is_about_to_jump();
        if let Some((group, index)) = self.place(|tab| tab.path() == Some(path)) {
            if !preview {
                self.groups[group].tabs[index].preview = false;
            }
            self.take_waiters(self.groups[group].tabs[index].id, cx);
            self.activate(group, index, window, cx);
            self.go_to(target, window, cx);
            return;
        }
        let fallback = config::settings(cx).charset();
        let group = self.group;
        let path = path.to_path_buf();
        let reading = cx.background_spawn({
            let path = path.clone();
            async move {
                let opened = huge::open(&path, None, fallback, false);
                (opened, editorconfig::rules_for(&path))
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let (opened, rules) = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Opened twice before the first one was there.
                if let Some((group, index)) = this.place(|tab| tab.path() == Some(path.as_path())) {
                    this.take_waiters(this.groups[group].tabs[index].id, cx);
                    return;
                }
                let content = match opened {
                    Ok(opened) => {
                        if !preview {
                            let path = path.clone();
                            config::update(cx, |settings| settings.remember_file(&path));
                        }
                        content_of(path, opened, rules, window, cx)
                    }
                    Err(ReadError::NotText(_)) if super::picture_tab::is_picture(&path) => {
                        if !preview {
                            config::update(cx, |settings| settings.remember_file(&path));
                        }
                        Content::Picture(Box::new(this.new_picture(&path, cx)))
                    }
                    Err(ReadError::NotText(size)) => Content::Refused(Refused {
                        why: format!("Not a text file, {}", human_size(size)),
                        can_open: true,
                        path,
                    }),
                    Err(ReadError::Failed(why)) => Content::Refused(Refused {
                        path,
                        why,
                        can_open: false,
                    }),
                };
                this.group = group.min(this.groups.len() - 1);
                let id = this.add(content, preview, window, cx);
                this.read_rest(id, cx);
                this.go_to(target, window, cx);
                this.read_bases(cx);
            });
        })
        .detach();
    }

    /// Open a file that doesn't look like text all the same.
    pub(super) fn open_anyway(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let fallback = config::settings(cx).charset();
        let Some(Content::Refused(refused)) = self.tab(id).map(|tab| &tab.content) else {
            return;
        };
        let path = refused.path.clone();
        let opened = match huge::open(&path, None, fallback, true) {
            Ok(opened) => opened,
            Err(e) => {
                log::warn!("cannot open {}: {e:?}", logged(&path));
                return;
            }
        };
        let content = content_of(path, opened, editorconfig::Rules::default(), window, cx);
        if let Some(tab) = self.tab_mut(id) {
            tab.content = content;
        }
        self.read_rest(id, cx);
        self.focus_active(window, cx);
    }

    pub(super) fn go_to(
        &mut self,
        target: Option<Target>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = target else {
            return;
        };
        self.trail.is_about_to_jump();
        if let Some(huge) = self.huge_mut() {
            let place = Place {
                line: target.line as u64,
                columns: target.columns.start as u64..target.columns.end as u64,
                top: None,
            };
            huge.go_to(place, cx);
            return;
        }
        let Some(text) = self.text() else {
            return;
        };
        let editor = text.editor.clone();
        editor.update(cx, |editor, cx| {
            use gpui_kit::component::input::RopeExt as _;
            let rope = editor.text();
            let line = target.line.min(rope.lines_len().saturating_sub(1));
            let start = rope.line_start_offset(line);
            let length = rope.line_len(line);
            let from = start + target.columns.start.min(length);
            let to = start + target.columns.end.min(length);
            editor.set_selected_range(from..to, cx);
            editor.unfold_at(editor.cursor_position(), cx);
            editor.focus(window, cx);
        });
        super::editing::center(&editor, target.line, cx);
        self.open_aimed_card(cx);
    }

    /// Put a new tab behind the active one, or in place of the last preview.
    pub(super) fn add(
        &mut self,
        content: Content,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self.new_id();
        // A launch that waits for a comparison waits for this tab.
        if is_comparison(&content) {
            self.wait_on(id);
        }
        let tab = Tab {
            id,
            preview,
            content,
        };
        let group = &mut self.groups[self.group];
        let old = group.tabs.iter().position(|tab| tab.preview);
        let index = match old.filter(|_| preview) {
            Some(index) => {
                group.tabs[index] = tab;
                index
            }
            None => {
                let index = (group.active + 1).min(group.tabs.len());
                group.tabs.insert(index, tab);
                index
            }
        };
        self.take_waiters(id, cx);
        self.activate(self.group, index, window, cx);
        id
    }

    pub(super) fn new_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.trail.is_about_to_jump();
        self.untitled += 1;
        let format = crate::text::encoding::Format {
            ending: config::settings(cx).ending,
            ..Default::default()
        };
        let contents = Contents::untitled(format!("Untitled-{}", self.untitled), format);
        let text = TextTab::new(contents, window, cx);
        self.add(Content::Text(Box::new(text)), false, window, cx);
    }

    /// A file as it was in a commit, to read and to copy from.
    pub(super) fn open_version(
        &mut self,
        rev: &str,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = format!("{} at {}", name_of(Path::new(name)), super::act::short(rev));
        let reading = self.reading_version(rev, name, cx);
        self.open_read(title, PathBuf::from(name), reading, window, cx);
    }

    /// The same for a copy that was kept (spec 8.10).
    pub(super) fn open_earlier(
        &mut self,
        number: u64,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = format!("{} (kept copy)", name_of(path));
        let reading = reading_copy(number, cx);
        self.open_read(title, path.to_path_buf(), reading, window, cx);
    }

    fn open_read(
        &mut self,
        title: String,
        of: PathBuf,
        reading: Reading,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        with_version(reading, window, cx, move |this, version, window, cx| {
            let content = match version {
                Version::Whole(text) => {
                    let contents = Contents {
                        text,
                        read_only: true,
                        named_like: Some(of),
                        ..Contents::untitled(title, Default::default())
                    };
                    Content::Text(Box::new(TextTab::new(contents, window, cx)))
                }
                Version::Parts(text) => {
                    let packed = Packed::of_version(title, &of, text.original().clone(), cx);
                    Content::Huge(Box::new(HugeTab::unpack(packed, window, cx)))
                }
                Version::Bytes(bytes) => {
                    match super::picture_tab::PictureTab::of_version(title, of, bytes, cx) {
                        Some(picture) => Content::Picture(Box::new(picture)),
                        None => {
                            this.notify("Not a text file", None, cx);
                            return;
                        }
                    }
                }
            };
            this.add(content, false, window, cx);
        });
    }

    /// Put a file back as it was in a commit.
    pub(super) fn restore_version(
        &mut self,
        rev: &str,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.path_in_repository(name) else {
            return;
        };
        let reading = self.reading_version(rev, name, cx);
        restore_read(path, reading, window, cx);
    }

    pub(super) fn restore_earlier(
        &mut self,
        number: u64,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        restore_read(path, reading_copy(number, cx), window, cx);
    }

    fn reading_version(&self, rev: &str, name: &str, cx: &mut Context<Self>) -> Reading {
        let Some(git) = self.repository().cloned() else {
            return Task::ready(Ok(Side::Nothing));
        };
        let (rev, name) = (rev.to_string(), name.to_string());
        cx.background_spawn(async move { version(&git, &rev, &name) })
    }

    /// A large file becomes what it was; the file that is there now can be
    /// brought back.
    fn put_parts(&mut self, path: PathBuf, text: Text, cx: &mut Context<Self>) {
        let fallback = config::settings(cx).charset();
        let name = name_of(&path);
        let job = self.begin_working(format!("Writing {name}"), cx);
        let writing = cx.background_spawn({
            let job = job.clone();
            async move {
                let before = Kept::of(&path);
                // The file keeps its encoding and the endings of its lines.
                let format = Original::open(&path, None, fallback)
                    .map_or_else(|_| text.original().format(), |now| now.format());
                let written = save::save(&text, &path, format, &mut |done| {
                    job.reach(done, text.len());
                    !job.is_stopped()
                });
                written.map(|_| (path, before))
            }
        });
        cx.spawn(async move |this, cx| {
            let written = writing.await;
            let _ = this.update(cx, |this, cx| {
                this.done_working(&job, cx);
                match written {
                    Ok(before) => {
                        if let Some(project) = &mut this.project {
                            project.discarded.push(vec![before]);
                        }
                        let undo = Some(super::notices::Offered::UndoDiscard);
                        this.notify("Put back the file", undo, cx);
                        this.reread_files(cx);
                        this.look(cx);
                    }
                    Err(Failure::Stopped) => {}
                    Err(Failure::Save(e)) => {
                        log::warn!("cannot write a large file: {e:?}");
                        this.notify(format!("Couldn't write {name}"), None, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// What git was told lately, in a tab of its own.
    pub(super) fn show_git_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut contents = Contents::untitled("git output".into(), Default::default());
        contents.text = crate::git::journal::text();
        let text = TextTab::new(contents, window, cx);
        self.add(Content::Text(Box::new(text)), false, window, cx);
    }

    /// An empty tab at the end of a group, for a double click on the free part
    /// of its row.
    fn new_at_the_end(&mut self, group: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.group = group.min(self.groups.len() - 1);
        let held = &mut self.groups[self.group];
        held.active = held.tabs.len().saturating_sub(1);
        self.new_file(window, cx);
    }

    pub(super) fn activate(
        &mut self,
        group: usize,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.group = group.min(self.groups.len() - 1);
        let held = &mut self.groups[self.group];
        held.active = index.min(held.tabs.len().saturating_sub(1));
        held.scroll.scroll_to_item(held.active);
        self.word_menu = None;
        self.note_spot(cx);
        self.focus_active(window, cx);
        self.active_changed(window, cx);
        self.settle(window, cx);
        cx.notify();
    }

    /// The find bar and the tree follow the active file.
    fn active_changed(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.aim_at_tab(cx);
        self.matches_changed(cx);
        if let Some(path) = self.active_tab().and_then(Tab::path).map(Path::to_path_buf) {
            self.follow(&path);
        }
    }

    pub(super) fn focus_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = match self.active_tab().map(|tab| &tab.content) {
            Some(Content::Text(text)) => text.editor.read(cx).focus_handle(cx),
            Some(Content::Huge(huge)) => huge.editor.read(cx).focus_handle(cx),
            Some(Content::Merge(merge)) => merge.result.read(cx).focus_handle(cx),
            Some(Content::Diff(diff)) => diff.state.read(cx).focus_handle(cx),
            Some(Content::Versions(versions)) => versions.focus.clone(),
            Some(Content::Between(between)) => between.focus.clone(),
            Some(Content::Preview(preview)) => preview.focus.clone(),
            Some(Content::Picture(picture)) => picture.focus.clone(),
            _ => self.focus.clone(),
        };
        window.focus(&handle, cx);
    }

    /// The user clicked into an editor: its group is the active one now.
    pub(super) fn focused_editor(&mut self, editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        self.focused_group(
            |tab| {
                tab.text_tab()
                    .is_some_and(|text| text.editor.entity_id() == editor.entity_id())
            },
            cx,
        );
    }

    pub(super) fn focused_group(&mut self, has: impl Fn(&Tab) -> bool, cx: &mut Context<Self>) {
        if let Some((group, _)) = self.place(has)
            && self.group != group
        {
            self.group = group;
            self.matches_changed(cx);
            cx.notify();
        }
    }

    // Moving

    pub(super) fn keep_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(tab) = self.tab_mut(id) {
            tab.preview = false;
            cx.notify();
        }
    }

    pub(super) fn turn(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let group = &self.groups[self.group];
        let count = group.tabs.len();
        if count > 1 {
            let step = if forward { 1 } else { count - 1 };
            let next = (group.active + step) % count;
            self.activate(self.group, next, window, cx);
        }
    }

    /// Open the second group with the active tab in it, or move the tab over
    /// when there are two already.
    pub(super) fn split(&mut self, stacked: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.stacked = stacked;
        if self.groups.len() == 1 && self.groups[0].tabs.len() < 2 {
            self.notify("Open a second tab to split the window", None, cx);
            return;
        }
        if let Some(id) = self
            .active_tab()
            .map(|tab| tab.id)
            .filter(|_| self.groups.len() == 1)
        {
            self.move_tab(id, window, cx);
        }
        cx.notify();
    }

    pub(super) fn move_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some((from, index)) = self.place(|tab| tab.id == id) else {
            return;
        };
        if self.groups.len() == 1 {
            if self.groups[0].tabs.len() < 2 {
                return;
            }
            self.groups.push(Group::default());
        }
        let to = 1 - from;
        let end = self.groups[to].tabs.len();
        self.move_to(from, index, to, end, window, cx);
    }

    fn move_to(
        &mut self,
        from: usize,
        index: usize,
        to: usize,
        before: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut tab = self.groups[from].tabs.remove(index);
        tab.preview = false;
        let id = tab.id;
        let left = self.groups[from].tabs.len();
        if self.groups[from].active >= left {
            self.groups[from].active = left.saturating_sub(1);
        }
        let shift = usize::from(from == to && index < before);
        let at = (before - shift).min(self.groups[to].tabs.len());
        self.groups[to].tabs.insert(at, tab);
        self.drop_empty_groups();
        if let Some((group, index)) = self.place(|tab| tab.id == id) {
            self.activate(group, index, window, cx);
        }
    }

    fn drop_empty_groups(&mut self) {
        if self.groups.len() > 1 {
            self.groups.retain(|group| !group.tabs.is_empty());
            if self.groups.is_empty() {
                self.groups.push(Group::default());
            }
            self.group = self.group.min(self.groups.len() - 1);
        }
    }

    // Closing

    pub(super) fn close_tabs(
        &mut self,
        ids: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dirty: Vec<u64> = ids
            .iter()
            .copied()
            .filter(|id| self.tab(*id).is_some_and(Tab::is_dirty))
            .collect();
        if dirty.is_empty() {
            self.close_now(&ids, window, cx);
        } else {
            let question = Dialog::Unsaved {
                dirty,
                close: ids,
                leave: Leave::Nothing,
            };
            self.show_dialog(question, cx);
        }
    }

    pub(super) fn close_now(&mut self, ids: &[u64], window: &mut Window, cx: &mut Context<Self>) {
        let moves = !cx.reduce_motion();
        for id in ids {
            let Some((group, index)) = self.place(|tab| tab.id == *id) else {
                continue;
            };
            let width = self.tab_widths.borrow_mut().remove(id);
            let number = self.next_motion();
            let held = &mut self.groups[group];
            if let Some(width) = width.filter(|_| moves) {
                let after = index.checked_sub(1).map(|before| held.tabs[before].id);
                // A tab closed with this one keeps its place for those after it.
                for gone in held.gone.iter_mut().filter(|gone| gone.after == Some(*id)) {
                    gone.after = after;
                }
                held.gone.push(Gone {
                    after,
                    width,
                    number,
                });
                self.forget_gone(number, cx);
            }
            let held = &mut self.groups[group];
            let tab = held.tabs.remove(index);
            self.waiters.remove(id);
            if held.active > index || held.active >= held.tabs.len() {
                held.active = held.active.saturating_sub(1);
            }
            // What git keeps for itself is gone soon.
            let own = |path: &&Path| !path.components().any(|part| part.as_os_str() == ".git");
            if let Some(path) = tab.path().filter(own) {
                self.closed.retain(|known| known != path);
                self.closed.push(path.to_path_buf());
            }
        }
        self.drop_empty_groups();
        self.focus_active(window, cx);
        self.active_changed(window, cx);
        self.settle(window, cx);
        cx.notify();
    }

    pub(super) fn next_motion(&mut self) -> u64 {
        self.motions += 1;
        self.motions
    }

    /// The place of a closed tab is free once it has shrunk away.
    fn forget_gone(&self, number: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(APPEAR).await;
            let _ = this.update(cx, |this, cx| {
                for group in &mut this.groups {
                    group.gone.retain(|gone| gone.number != number);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn close_others(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some((group, _)) = self.place(|tab| tab.id == id) else {
            return;
        };
        let others = self.groups[group].tabs.iter().map(|tab| tab.id);
        self.close_tabs(others.filter(|other| *other != id).collect(), window, cx);
    }

    pub(super) fn close_right(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some((group, index)) = self.place(|tab| tab.id == id) else {
            return;
        };
        let right = self.groups[group].tabs.iter().skip(index + 1);
        self.close_tabs(right.map(|tab| tab.id).collect(), window, cx);
    }

    pub(super) fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.closed.pop() {
            self.open(&path, false, window, cx);
        }
    }

    // Drawing

    /// The tabs and what the active one shows, for each group.
    pub(super) fn main_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let view = cx.weak_entity();
        let measure = canvas(
            move |bounds, _, cx| {
                let _ = view.update(cx, |this, _| this.main = bounds);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let area = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .relative()
            .flex()
            .when(self.stacked, Styled::flex_col)
            .child(measure);
        let ids: Vec<u64> = self.tabs().map(|tab| tab.id).collect();
        self.take_rows(|this| Some(&this.tab_fresh), ids, cx);
        if self.groups.len() == 1 {
            return area.child(self.group_view(0, window, cx));
        }
        // After this frame both sides know where their lines are.
        cx.defer_in(window, |this, window, cx| this.scroll_together(window, cx));
        let share = |part: f32, stacked: bool| {
            let side = div().min_w_0().min_h_0().flex();
            if stacked {
                side.w_full().h(relative(part))
            } else {
                side.h_full().w(relative(part))
            }
        };
        let stacked = self.stacked;
        let edge = div()
            .id("split-edge")
            .debug_selector(|| "split-edge".into())
            .flex_none()
            .bg(hsla(p.line))
            .map(|edge| {
                if stacked {
                    edge.h(px(1.)).w_full()
                } else {
                    edge.w(px(1.)).h_full()
                }
            })
            .child(self.grip("split-grip", stacked, Drag::Split, cx));
        area.child(share(self.ratio, stacked).child(self.group_view(0, window, cx)))
            .child(edge)
            .child(share(1. - self.ratio, stacked).child(self.group_view(1, window, cx)))
    }

    fn group_view(&mut self, group: usize, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let view = div()
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if this.group != group && group < this.groups.len() {
                        this.group = group;
                        this.matches_changed(cx);
                        cx.notify();
                    }
                }),
            );
        let active = self.groups[group].active;
        if self.groups[group].tabs.is_empty() {
            return view.child(self.welcome(cx));
        }
        let view = view.child(self.strip(group, window, cx));
        // The views need the whole window besides their tab, so the tab is
        // taken out while they are built.
        let id = self.groups[group].tabs[active].id;
        view.child(self.content_view(id, window, cx))
    }

    fn content_view(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let kind = self.tab(id).map(|tab| &tab.content);
        match kind {
            Some(Content::Text(_)) => self.text_view(id, window, cx),
            Some(Content::Huge(_)) => self.huge_view(id, window, cx),
            Some(Content::Diff(_)) => self.diff_view(id, window, cx),
            Some(Content::History(_)) => self.history_view(id, window, cx),
            Some(Content::Reflog(_)) => self.reflog_view(id, cx),
            Some(Content::Versions(_)) => self.versions_view(id, window, cx),
            Some(Content::Preview(_)) => self.preview_view(id, cx),
            Some(Content::Picture(_)) => self.picture_view(id, window, cx),
            Some(Content::Merge(_)) => self.merge_view(id, window, cx),
            Some(Content::Between(_)) => self.between_view(id, window, cx),
            Some(Content::Folders(_)) => self.folders_view(id, window, cx),
            Some(Content::Pair(_)) => self.pair_view(id, window, cx),
            Some(Content::Refused(refused)) => self.refused_view(id, refused, cx),
            None => div(),
        }
    }

    fn strip(&self, group: usize, window: &Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let held = &self.groups[group];
        let is_text = held
            .tabs
            .get(held.active)
            .is_some_and(|tab| tab.text_tab().is_some() || tab.huge_tab().is_some());
        let rows = config::settings(cx).tab_rows;
        let label = self.label_width(group, window, cx);
        // Behind the last tab: something is dropped there, or a new tab made.
        let free = div()
            .id(("strip-free", group))
            .debug_selector(move || format!("strip-free.{group}"))
            .flex_1()
            .h(u(TAB))
            .min_w(u(24.))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.click_count() == 2 {
                    this.new_at_the_end(group, window, cx);
                }
            }))
            .on_drop(cx.listener(move |this, dragged: &Dragged, window, cx| {
                this.dropped(dragged, group, usize::MAX, window, cx);
            }));
        div()
            .min_h(u(TAB))
            .w_full()
            .flex()
            .flex_none()
            .bg(hsla(p.deep))
            .border_b_1()
            .border_color(hsla(p.line))
            .child(
                div()
                    .on_children_prepainted({
                        let order: Vec<Option<u64>> = self.strip_order(group);
                        let widths = self.tab_widths.clone();
                        move |places, _, _| {
                            let mut widths = widths.borrow_mut();
                            for (id, place) in order.iter().zip(places) {
                                if let Some(id) = id {
                                    widths.insert(*id, place.size.width);
                                }
                            }
                        }
                    })
                    .id(("strip", group))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .map(|strip| {
                        if rows {
                            strip.flex_wrap()
                        } else {
                            strip.overflow_x_scroll().track_scroll(&held.scroll)
                        }
                    })
                    .children(self.strip_tabs(group, label, window, cx))
                    .child(free),
            )
            .when(group == self.group, |row| {
                row.child(
                    div()
                        .h(u(TAB))
                        .px(u(6.))
                        .flex()
                        .flex_none()
                        .items_center()
                        .children(self.preview_buttons(cx))
                        .when(is_text && self.repository().is_some(), |row| {
                            row.child(command_button(Cmd::DiffFile, "diff", cx))
                        }),
                )
            })
    }

    /// The tabs of a group, and the places of those closed just now, which
    /// shrink away. A tab opened just now grows into its place.
    fn strip_tabs(
        &self,
        group: usize,
        label: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let held = &self.groups[group];
        let p = palette(cx);
        let line = hsla(p.line);
        let gone_after = |after: Option<u64>| {
            held.gone
                .iter()
                .filter(move |gone| gone.after == after)
                .map(move |gone| {
                    let (width, number) = (gone.width, gone.number);
                    div()
                        .h(u(TAB))
                        .flex_none()
                        .border_r_1()
                        .border_color(line)
                        .with_animation(("gone", number as usize), grow(), move |place, done| {
                            place.w(width * (1. - done)).opacity(1. - done)
                        })
                        .into_any_element()
                })
        };
        let mut views: Vec<AnyElement> = gone_after(None).collect();
        for (index, tab) in held.tabs.iter().enumerate() {
            let view = self.tab_view(group, index, tab, label, cx);
            let widest = u(label + 110.).to_pixels(window.rem_size());
            let view = match self.tab_fresh.borrow().of(&tab.id) {
                Some(number) => view
                    .overflow_hidden()
                    .with_animation(("fresh-tab", number as usize), grow(), move |view, done| {
                        view.max_w(widest * done).opacity(done)
                    })
                    .into_any_element(),
                None => view.into_any_element(),
            };
            views.push(view);
            views.extend(gone_after(Some(tab.id)));
        }
        views
    }

    /// Which tab each child of a strip is, in the order of [`Self::strip_tabs`].
    fn strip_order(&self, group: usize) -> Vec<Option<u64>> {
        let held = &self.groups[group];
        let gone = |after: Option<u64>| {
            held.gone
                .iter()
                .filter(move |gone| gone.after == after)
                .map(|_| None)
        };
        let mut order: Vec<Option<u64>> = gone(None).collect();
        for tab in &held.tabs {
            order.push(Some(tab.id));
            order.extend(gone(Some(tab.id)));
        }
        order
    }

    /// How wide the name on a tab may be: less when there are many.
    fn label_width(&self, group: usize, window: &Window, cx: &App) -> f32 {
        const WIDEST: f32 = 240.;
        const LEAST: f32 = 70.;
        /// The icon, the letter, the cross and the space between them.
        const REST: f32 = 78.;
        let scale = config::settings(cx).scale;
        let whole = if self.main.size.width > px(0.) {
            self.main.size.width
        } else {
            window.viewport_size().width
        };
        let share = match (self.groups.len() > 1, self.stacked, group) {
            (true, false, 0) => self.ratio,
            (true, false, _) => 1. - self.ratio,
            _ => 1.,
        };
        let count = self.groups[group].tabs.len().max(1) as f32;
        (f32::from(whole) * share / scale / count - REST).clamp(LEAST, WIDEST)
    }

    fn tab_view(
        &self,
        group: usize,
        index: usize,
        tab: &Tab,
        label: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let held = &self.groups[group];
        let active = index == held.active;
        // Of two visible tabs only one gets the keys.
        let live = active && group == self.group;
        let title: SharedString = tab.title().into();
        let twins = self
            .tabs()
            .filter(|other| other.id != tab.id && other.title() == tab.title())
            .count();
        let folder = tab
            .path()
            .filter(|_| twins > 0)
            .and_then(Path::parent)
            .map(name_of);
        let tip = tab
            .path()
            .map_or_else(|| title.to_string(), |path| path.display().to_string());
        let (id, dirty) = (tab.id, tab.is_dirty());
        // "Untitled-1" beside the first line.
        let number = tab
            .text_tab()
            .filter(|text| text.path.is_none() && !text.first_line.is_empty())
            .map(|text| text.name.clone());
        let mark = tab
            .path()
            .filter(|_| !matches!(tab.content, Content::Refused(_)))
            .and_then(|path| self.mark_of(path));
        let name = format!("tab.{title}");
        let hovered = SharedString::from(format!("tab-{id}"));
        div()
            .id(("tab", id as usize))
            .debug_selector(move || name)
            .group(hovered.clone())
            .relative()
            .h(u(TAB))
            .pl(u(10.))
            .pr(u(6.))
            .flex()
            .flex_none()
            .items_center()
            .gap(u(7.))
            .border_r_1()
            .border_color(hsla(p.line))
            .when(active, |view| view.bg(hsla(p.bg)))
            .when(!active, |view| {
                view.text_color(hsla(p.muted))
                    .hover(move |style| style.bg(p.hover()))
            })
            .when(live, |view| {
                view.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(2.))
                        .bg(hsla(p.tab)),
                )
            })
            .tooltip(hint(tip))
            .cursor_pointer()
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.click_count() > 1 {
                    this.keep_tab(id, cx);
                } else if let Some((group, index)) = this.place(|tab| tab.id == id) {
                    this.activate(group, index, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| this.close_tabs(vec![id], window, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.tab_menu(id, event.position, window, cx);
                }),
            )
            .on_drag(
                Dragged {
                    id,
                    title: title.clone(),
                },
                |dragged, _, _, cx| {
                    cx.new(|_| Dragged {
                        id: dragged.id,
                        title: dragged.title.clone(),
                    })
                },
            )
            .drag_over::<Dragged>(move |style, _, _, _| style.bg(p.chosen()))
            .on_drop(cx.listener(move |this, dragged: &Dragged, window, cx| {
                this.dropped(dragged, group, index, window, cx);
            }))
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(p.chosen()))
            .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                cx.stop_propagation();
                this.insert_files(id, paths.paths(), window, cx);
            }))
            .child(tab.icon(cx))
            .child(
                div()
                    .max_w(u(label))
                    .truncate()
                    .when(tab.preview, Styled::italic)
                    .when_some(mark, |name, mark| name.text_color(change_colour(mark, cx)))
                    .child(title),
            )
            .children(mark.map(|mark| change_letter(mark, cx)))
            .children(folder.or(number).map(|folder| {
                div()
                    .text_size(u(11.))
                    .text_color(hsla(p.muted))
                    .child(folder)
            }))
            .child(
                // The dot of an unsaved file gives way to the close button
                // under the pointer.
                div()
                    .relative()
                    .size(u(18.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .when(dirty, |mark| {
                        mark.child(
                            div()
                                .size(u(6.))
                                .rounded_full()
                                .bg(hsla(p.accent))
                                .group_hover(hovered.clone(), |style| style.opacity(0.)),
                        )
                    })
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .when(!active || dirty, |close| {
                                close
                                    .opacity(0.)
                                    .group_hover(hovered, |style| style.opacity(1.))
                            })
                            .child(
                                icon_button(format!("close.{id}"), "close", "Close", cx)
                                    .size(u(18.))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.close_tabs(vec![id], window, cx);
                                    })),
                            ),
                    ),
            )
    }

    fn dropped(
        &mut self,
        dragged: &Dragged,
        group: usize,
        before: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((from, index)) = self.place(|tab| tab.id == dragged.id) else {
            return;
        };
        let before = before.min(self.groups[group].tabs.len());
        self.move_to(from, index, group, before, window, cx);
    }

    fn tab_menu(
        &mut self,
        id: u64,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((group, index)) = self.place(|tab| tab.id == id) else {
            return;
        };
        self.activate(group, index, window, cx);
        let count = self.groups[group].tabs.len();
        let act = |act: Act| Box::new(Do(act));
        let mut menu = NativeMenu::new()
            .menu("Close", Box::new(super::command::Run(Cmd::CloseTab)))
            .menu_with_disabled("Close others", count < 2, act(Act::CloseOthers(id)))
            .menu_with_disabled(
                "Close to the right",
                index + 1 == count,
                act(Act::CloseRight(id)),
            )
            .separator()
            .menu_with_disabled(
                "Move to the other side",
                count < 2 && self.groups.len() == 1,
                act(Act::MoveTab(id)),
            )
            .menu("Move to a new window", act(Act::TabToWindow(id)));
        let tab = &self.groups[group].tabs[index];
        if let Some(path) = tab.path().map(Path::to_path_buf) {
            if tab.preview {
                menu = menu.menu("Keep open", act(Act::KeepTab(id)));
            }
            menu = menu
                .separator()
                .menu("Copy path", Box::new(super::command::Run(Cmd::CopyPath)))
                .menu(
                    "Copy relative path",
                    Box::new(super::command::Run(Cmd::CopyRelativePath)),
                )
                .menu(reveal_label(), act(Act::Reveal(path.clone())));
            menu = preview::menu_items(menu, &path);
            if let Some(name) = self.name_in_repository(&path) {
                menu = menu
                    .separator()
                    .menu("Changes in this file", act(Act::ShowChange(name.clone())))
                    .menu("History of this file", act(Act::FileHistory(name.clone())))
                    .menu(BESIDE_BRANCH, act(Act::ChooseBranchForFile(name)));
            } else {
                menu = menu
                    .separator()
                    .menu("History of this file", act(Act::HistoryOf(path)));
            }
        }
        let tab = &self.groups[group].tabs[index];
        if matches!(tab.content, Content::Text(_)) {
            menu = Self::choosing_items(
                menu.separator(),
                tab.path(),
                Act::ChooseTab(id),
                Act::CompareTab(id),
                cx,
            )
            .menu(
                "Compare with the clipboard",
                act(Act::CompareWithClipboard(id)),
            );
        }
        menu.show(at, window, cx);
    }

    fn refused_view(&self, id: u64, refused: &Refused, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let buttons = div()
            .flex()
            .gap(u(8.))
            .when(refused.can_open, |row| {
                row.child(super::controls::button("Open as text", cx).on_click(
                    cx.listener(move |this, _, window, cx| this.open_anyway(id, window, cx)),
                ))
            })
            .child(super::controls::button(reveal_label(), cx).on_click({
                let path = refused.path.clone();
                move |_, _, cx| cx.reveal_path(&path)
            }));
        div().flex_1().flex().items_center().justify_center().child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(u(10.))
                .child(drawing("file", 24., hsla(p.muted)))
                .child(name_of(&refused.path))
                .child(div().text_color(hsla(p.muted)).child(refused.why.clone()))
                .child(buttons),
        )
    }
}

/// What the menus of a file call comparing it with its version in a branch.
pub(super) const BESIDE_BRANCH: &str = "Compare with a branch...";

/// What the system calls showing a file in its folder.
/// Where a file is shown: "Explorer" or "Finder".
pub(super) fn reveal_place() -> &'static str {
    if cfg!(windows) { "Explorer" } else { "Finder" }
}

pub(super) fn reveal_label() -> &'static str {
    if cfg!(windows) {
        "Show in Explorer"
    } else {
        "Show in Finder"
    }
}

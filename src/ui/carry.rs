//! A tab on its way to a window of its own (spec 2.1). Text goes along with
//! what is not saved; what git showed is asked for again over there.

use super::act::Act;
use super::command::Cmd;
use super::diff_sides::Source;
use super::huge_tab::{HugeTab, Packed};
use super::restore::{kept_tab, open_kept};
use super::tabs::Content;
use super::text_tab::{Contents, TextTab};
use super::versions::Subject;
use super::{Workbench, frame, receiving, show_window};
use crate::files::disk::{Stamp, WHOLE};
use crate::keeping::Unsaved;
use crate::session::{self, Found, Store};
use gpui_kit::*;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How often the new window looks whether git has answered.
const LOOK: Duration = Duration::from_millis(100);
/// After this it goes on without git.
const PATIENCE: usize = 100;

enum Cargo {
    /// A file that is read in parts, with its history.
    Huge(Box<Packed>),
    /// A file or an untitled text, with its text when that is not saved.
    Text(Box<session::Tab>, Option<Unsaved>),
    /// An old version of a file.
    Version {
        title: String,
        text: String,
        of: PathBuf,
    },
    Diff {
        name: String,
        old_name: Option<String>,
        source: Source,
    },
    Versions(Subject),
    Between(session::Branches),
    Run(Cmd),
    Act(Act),
}

impl Cargo {
    fn needs_git(&self) -> bool {
        !matches!(
            self,
            Cargo::Text(..) | Cargo::Huge(_) | Cargo::Version { .. }
        )
    }
}

impl Workbench {
    pub(super) fn tab_to_window(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let cargo = match self.cargo(id, cx) {
            Ok(cargo) => cargo,
            Err(why) => {
                self.notify(why, None, cx);
                return;
            }
        };
        let folder = self.project.as_ref().map(|project| project.folder.clone());
        let root = self.repository().map(|git| git.root.clone());
        // A launch that waits for the tab waits for it over there.
        let waiters = self.waiters.remove(&id).unwrap_or_default();
        let path = self
            .tab(id)
            .and_then(|tab| tab.path())
            .map(Path::to_path_buf);
        // Nothing is lost by closing it: the text goes along.
        self.close_now(&[id], window, cx);
        let place = self.frame.map(frame::beside);
        let sessions = crate::config::sessions_dir(&super::config::shared(cx).read(cx).data);
        let store = Store::new(&sessions)
            .inspect_err(|e| log::error!("the tabs of this window can't be kept: {e}"))
            .ok();
        show_window(store, place, cx, move |workbench, window, cx| {
            if let Some(folder) = folder {
                workbench.open_folder(folder, window, cx);
            }
            match path {
                Some(path) if !waiters.is_empty() => receiving::await_file(&path, waiters, cx),
                _ => workbench.next_done = waiters,
            }
            workbench.take_cargo(cargo, root, window, cx);
        });
    }

    fn cargo(&mut self, id: u64, cx: &mut App) -> Result<Cargo, &'static str> {
        let Some(tab) = self.tab_mut(id) else {
            return Err("The tab is closed already");
        };
        if let Some(huge) = tab.huge_tab_mut() {
            if let Some(why) = huge.is_held_up() {
                return Err(why);
            }
            return Ok(Cargo::Huge(Box::new(huge.pack(cx))));
        }
        // They are compared again over there.
        match &tab.content {
            Content::Between(between) => return Ok(Cargo::Between(between.branches.clone())),
            Content::Folders(folders) => {
                return Ok(Cargo::Act(Act::Compare(folders.sides.clone())));
            }
            Content::Picture(picture) if picture.version.is_some() => {
                return Err("Open this version from the history over there");
            }
            Content::Picture(picture) if tab.path().is_some() => {
                return Ok(Cargo::Act(Act::Open(picture.path.clone())));
            }
            Content::Picture(picture) => {
                return Ok(Cargo::Act(Act::Preview(picture.path.clone(), false)));
            }
            _ => {}
        }
        if let Some((kept, unsaved)) = kept_tab(tab, true, cx) {
            return Ok(Cargo::Text(Box::new(kept), unsaved));
        }
        Ok(match &tab.content {
            Content::Huge(_) | Content::Folders(_) | Content::Between(_) | Content::Picture(_) => {
                unreachable!("they are on their way already")
            }
            Content::Text(text) if text.waiting.is_some() => {
                return Err("git waits for this tab; answer it first");
            }
            Content::Text(text) => match &text.version_of {
                Some(of) => Cargo::Version {
                    title: text.name.clone(),
                    text: text.text(cx),
                    of: of.clone(),
                },
                None => Cargo::Run(Cmd::NewFile),
            },
            Content::Diff(diff) => {
                if matches!(diff.source, Source::Disk { .. }) {
                    return Err("It compares the disk with a tab of this window");
                }
                Cargo::Diff {
                    name: diff.name.clone(),
                    old_name: diff.old_name.clone(),
                    source: diff.source.clone(),
                }
            }
            Content::Merge(_) if tab.is_dirty() => return Err("Save the solved conflicts first"),
            Content::Merge(merge) => Cargo::Act(Act::Merge(merge.name.clone())),
            Content::Versions(versions) => match versions.outside() {
                Some(path) => Cargo::Act(Act::HistoryOf(path)),
                None => Cargo::Versions(versions.subject.clone()),
            },
            Content::History(_) => Cargo::Run(Cmd::History),
            Content::Reflog(_) => Cargo::Run(Cmd::Reflog),
            Content::Refused(refused) => Cargo::Act(Act::Open(refused.path.clone())),

            Content::Pair(pair) if pair.is_dirty() => return Err("Save both sides first"),
            Content::Pair(pair) => Cargo::Act(Act::CompareGiven(pair.given(cx))),
            Content::Preview(preview) => Cargo::Act(Act::Preview(preview.path.clone(), false)),
        })
    }

    fn take_cargo(
        &mut self,
        cargo: Cargo,
        root: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !cargo.needs_git() {
            self.unload(cargo, window, cx);
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            for _ in 0..PATIENCE {
                cx.background_executor().timer(LOOK).await;
                if this
                    .read_with(cx, |this, _| this.knows_project())
                    .unwrap_or(true)
                {
                    break;
                }
            }
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(root) = root {
                    this.aim_at(&root, cx);
                }
                this.unload(cargo, window, cx);
            });
        })
        .detach();
    }

    fn unload(&mut self, cargo: Cargo, window: &mut Window, cx: &mut Context<Self>) {
        match cargo {
            Cargo::Text(kept, _) if kept.preview => {
                self.show_preview(&kept.path.unwrap_or_default(), false, window, cx);
            }
            Cargo::Text(kept, unsaved) => {
                let found = unsaved.and_then(|unsaved| match unsaved {
                    Unsaved::Whole(text) => Some(Found::Whole(text.to_string())),
                    Unsaved::Parts(..) => None,
                });
                for content in open_kept(&kept, found, window, cx) {
                    let id = self.add(content, false, window, cx);
                    let is_untitled = self.tab(id).is_some_and(|tab| tab.path().is_none());
                    self.untitled += usize::from(is_untitled);
                    self.read_rest(id, cx);
                }
                self.read_bases(cx);
            }
            Cargo::Huge(packed) => {
                let huge = HugeTab::unpack(*packed, window, cx);
                let id = self.add(Content::Huge(Box::new(huge)), false, window, cx);
                self.read_rest(id, cx);
            }
            Cargo::Version { title, text, of } => {
                let contents = Contents {
                    text,
                    read_only: true,
                    named_like: Some(of),
                    ..Contents::untitled(title, Default::default())
                };
                let tab = TextTab::new(contents, window, cx);
                self.add(Content::Text(Box::new(tab)), false, window, cx);
            }
            Cargo::Diff {
                name,
                old_name,
                source,
            } => self.show_diff(&name, old_name, source, false, window, cx),
            Cargo::Versions(subject) => self.show_versions(subject, window, cx),
            Cargo::Between(branches) => self.compare_branches(branches, window, cx),
            Cargo::Run(cmd) => self.run(cmd, window, cx),
            Cargo::Act(act) => self.act(act, window, cx),
        }
    }

    /// Files dropped on a tab: their text goes to the caret (spec 3.8).
    pub(super) fn insert_files(
        &mut self,
        id: u64,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let charset = super::config::settings(cx).charset();
        // What is put into a text is held whole, like a paste: a file read in
        // parts (spec 3.2) is opened in a tab of its own instead.
        let large = paths
            .iter()
            .find(|path| Stamp::of(path).is_some_and(|stamp| stamp.size > WHOLE));
        if let Some(path) = large {
            let name = crate::files::name_of(path);
            self.notify(
                format!("{name} is too large to be put into a text; open it"),
                None,
                cx,
            );
            return;
        }
        let read = |path: &Path| match crate::files::disk::read(path, None, charset, false) {
            Ok(loaded) => Ok(loaded.decoded.text),
            Err(_) => Err(crate::files::name_of(path)),
        };
        let mut text = String::new();
        for path in paths {
            match read(path) {
                Ok(part) => text.push_str(&part),
                Err(name) => {
                    self.notify(format!("{name} can't be read as text"), None, cx);
                    return;
                }
            }
        }
        self.show_tab(id, window, cx);
        if let Some(huge) = self.huge() {
            let editor = huge.editor.clone();
            editor.update(cx, |editor, cx| editor.insert(&text, cx));
            return;
        }
        let Some(code) = self.code() else {
            self.notify("Text can't be put into this tab", None, cx);
            return;
        };
        let range = code.editor.read(cx).selected_range();
        let after = range.start + text.len();
        self.edit(range, &text, after..after, window, cx);
    }
}

//! Changes made by others (spec 3.7): files on the disk and commits made in a
//! terminal. A tool that writes code changes many files at once, so the events
//! are gathered before anything is read again.

use super::Workbench;
use super::huge_tab::Place;
use super::tabs::{Content, content_of};
use super::text_tab::{OnDisk, Trouble};
use crate::files::logged;
use crate::huge::{self, Opened};
use crate::settings::TreeOrder;
use crate::text::editorconfig;
use gpui_kit::component::input::Rope;
use gpui_kit::*;
use ignore::gitignore::Gitignore;
use notify::EventKind;
use notify::event::ModifyKind;
use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// How often the gathered events are looked through.
const LOOK: Duration = Duration::from_millis(250);

/// Files outside the folder have no watcher; they are asked this often.
const OUTSIDE: Duration = Duration::from_secs(2);

/// The list of files for the finder is made again no more often than this:
/// a build can write for minutes.
const LISTS: Duration = Duration::from_secs(5);

pub(super) struct Watch {
    _watcher: RecommendedWatcher,
    events: Receiver<Event>,
    /// The `.gitignore` of a folder, read when something happens in it.
    ignored: RefCell<HashMap<PathBuf, Gitignore>>,
    folder: PathBuf,
}

/// A file that was written, or that came or went.
struct Event {
    path: PathBuf,
    names: bool,
}

/// What the events of one look add up to.
#[derive(Debug, Default, PartialEq, Eq)]
struct Seen {
    files: bool,
    /// Some came, went or got another name.
    names: bool,
    /// A `package.json` was written.
    packages: bool,
    /// Folders of repositories in which something happened.
    repositories: BTreeSet<PathBuf>,
    /// git was started in a folder that had none, or deleted from one.
    others: bool,
}

impl Watch {
    fn new(folder: &Path) -> notify::Result<Watch> {
        let (send, events) = channel();
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                if let Ok(event) = event
                    && !event.kind.is_access()
                {
                    let names = event.kind.is_create()
                        || event.kind.is_remove()
                        || matches!(event.kind, EventKind::Modify(ModifyKind::Name(_)));
                    for path in event.paths {
                        // The window is gone when nobody receives.
                        let _ = send.send(Event { path, names });
                    }
                }
            })?;
        watcher.watch(folder, RecursiveMode::Recursive)?;
        Ok(Watch {
            _watcher: watcher,
            events,
            ignored: RefCell::default(),
            folder: folder.to_path_buf(),
        })
    }

    /// `roots` are the repositories known so far.
    fn look(&self, roots: &[PathBuf]) -> Seen {
        let mut seen = Seen::default();
        let mut known = HashSet::new();
        for event in self.events.try_iter() {
            if known.insert((event.path.clone(), event.names)) {
                self.judge(&event, roots, &mut seen);
            }
        }
        seen
    }

    fn judge(&self, Event { path, names }: &Event, roots: &[PathBuf], seen: &mut Seen) {
        let Ok(inside) = path.strip_prefix(&self.folder) else {
            return;
        };
        let mut parts = inside.components();
        let mut above = self.folder.clone();
        while let Some(part) = parts.next() {
            if part.as_os_str() != ".git" {
                above.push(part);
                continue;
            }
            let of_git = parts.as_path().to_string_lossy().into_owned();
            if !roots.contains(&above) {
                seen.others = true;
            } else if matters(&of_git) {
                seen.repositories.insert(above);
            }
            return;
        }
        let root = roots
            .iter()
            .filter(|root| path.starts_with(root))
            .max_by_key(|root| root.as_os_str().len());
        if self.is_ignored(root.unwrap_or(&self.folder), path) {
            return;
        }
        seen.files = true;
        seen.names |= names;
        seen.packages |= super::scripts::is_package(path);
        seen.repositories.extend(root.cloned());
    }

    /// Whether some `.gitignore` on the way from `root` down leaves `path` out.
    fn is_ignored(&self, root: &Path, path: &Path) -> bool {
        let mut ignored = self.ignored.borrow_mut();
        let Some(above) = path.parent() else {
            return false;
        };
        if path.file_name().is_some_and(|name| name == ".gitignore") {
            ignored.remove(above);
        }
        let mut folders: Vec<&Path> = above
            .ancestors()
            .take_while(|folder| folder.starts_with(root))
            .collect();
        folders.reverse();
        // From above: what is ignored there is not looked into, and a folder
        // of a build has thousands.
        folders.into_iter().any(|folder| {
            let rules = ignored
                .entry(folder.to_path_buf())
                .or_insert_with(|| Gitignore::new(folder.join(".gitignore")).0);
            path.strip_prefix(folder)
                .is_ok_and(|inside| rules.matched_path_or_any_parents(inside, false).is_ignore())
        })
    }
}

/// Why a folder is not watched, for the log. The error itself names the paths
/// of the user (spec 13).
fn unseen(folder: &Path, error: &notify::Error) -> String {
    let folder = logged(folder);
    format!("changes in {folder} go unseen: {:?}", error.kind)
}

/// Whether a file inside `.git` tells something new. Locks come and go with
/// every command; objects say nothing that the index and the refs don't say
/// too.
fn matters(name: &str) -> bool {
    let name = name.replace('\\', "/");
    !name.ends_with(".lock")
        && (name.starts_with("refs")
            || name.ends_with("HEAD")
            || matches!(&*name, "index" | "packed-refs" | "MERGE_MSG"))
}

impl Workbench {
    pub(super) fn watch_folder(&mut self, folder: &Path) {
        self.watch = Watch::new(folder)
            .inspect_err(|e| log::warn!("{}", unseen(folder, e)))
            .ok();
    }

    pub(super) fn keep_watching(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let mut asked = Instant::now();
            loop {
                cx.background_executor().timer(LOOK).await;
                let outside = asked.elapsed() > OUTSIDE;
                if outside {
                    asked = Instant::now();
                }
                let there = this.update_in(cx, |this, window, cx| this.tick(outside, window, cx));
                if there.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn tick(&mut self, outside: bool, window: &mut Window, cx: &mut Context<Self>) {
        let roots: Vec<PathBuf> = self
            .repositories()
            .iter()
            .map(|repository| repository.git.root.clone())
            .collect();
        let watch = self.watch.as_ref();
        let seen = watch.map(|watch| watch.look(&roots)).unwrap_or_default();
        if let Some(project) = &mut self.project {
            // A saved file moves up when the last change decides the order.
            let moves = seen.files && project.tree.order == TreeOrder::Modified;
            if seen.names || moves {
                project.tree.refresh();
            }
            project.unlisted |= seen.names;
        }
        self.list_again(cx);
        if seen.packages {
            self.read_packages(cx);
        }
        if seen.others {
            self.find_repositories(cx);
        }
        if !seen.repositories.is_empty() {
            self.look_at(seen.repositories.iter().cloned().collect(), cx);
        }
        if seen.files || outside {
            self.reread_files(cx);
            self.refresh_note_places(cx);
        }
        self.maybe_fetch(cx);
        if seen != Seen::default() {
            self.settle(window, cx);
        }
    }

    /// Make the list of files again when some came or went, but not all the
    /// time.
    fn list_again(&mut self, cx: &mut Context<Self>) {
        let Some(project) = &mut self.project else {
            return;
        };
        if project.unlisted && project.listed.elapsed() > LISTS {
            self.list_files(cx);
        }
    }

    /// Compare the open files with the disk. A file nobody edited here is read
    /// again; one with unsaved changes gets the choice.
    pub(crate) fn reread_files(&mut self, cx: &mut Context<Self>) {
        let mut reread = Vec::new();
        let mut changed = false;
        for tab in self.tabs_mut() {
            let id = tab.id;
            for (side, text) in tab.texts_mut().iter_mut().enumerate() {
                match text.look_at_disk() {
                    Some(OnDisk::Gone) => {
                        changed |= text.trouble != Some(Trouble::Deleted);
                        text.trouble = Some(Trouble::Deleted);
                    }
                    // It was away and is back as it was: a branch was switched
                    // forth and back.
                    Some(OnDisk::Same) if text.trouble == Some(Trouble::Deleted) => {
                        text.trouble = None;
                        changed = true;
                    }
                    Some(OnDisk::Another(now)) if text.dirty => {
                        changed |= text.trouble != Some(Trouble::ChangedOnDisk);
                        text.is_overtaken(now);
                    }
                    Some(OnDisk::Another(_)) => reread.push((id, side)),
                    Some(OnDisk::Same) | None => {}
                }
            }
        }
        for (id, side) in reread {
            self.reload_text(id, side, cx);
        }
        self.refresh_pictures(cx);
        let huge: Vec<u64> = self
            .tabs()
            .filter(|tab| tab.huge_tab().is_some())
            .map(|tab| tab.id)
            .collect();
        for id in huge {
            self.look_at_file(id, cx);
        }
        if changed {
            cx.notify();
        }
    }

    /// Take the file as it is on the disk; the caret stays on its line.
    pub(super) fn reload(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.huge_tab(id).is_some() {
            return self.read_again(id, None, cx);
        }
        if let Some(side) = self.tab(id).map(super::tabs::Tab::side) {
            self.reload_text(id, side, cx);
        }
    }

    /// The same for one text of a tab, which can be a side of a comparison.
    pub(super) fn reload_text(&mut self, id: u64, side: usize, cx: &mut Context<Self>) {
        let is_alone = matches!(self.tab(id).map(|tab| &tab.content), Some(Content::Text(_)));
        let window = self.window;
        let Some(text) = self.text_at_mut(id, side) else {
            return;
        };
        let Some(path) = text.path.clone() else {
            return;
        };
        let charset = text.format.charset;
        let loaded = match huge::open(&path, Some(charset), charset, true) {
            Ok(Opened::Whole(loaded)) => loaded,
            Ok(parts) if is_alone => return self.grow_huge(id, path, parts, cx),
            // Beside another text only whole ones are edited.
            Ok(parts) => {
                text.stamp = Some(parts.stamp());
                text.trouble = Some(Trouble::TooLarge);
                cx.notify();
                return;
            }
            Err(e) => {
                log::warn!("cannot read {} again: {e:?}", logged(&path));
                return;
            }
        };
        let editor = text.editor.clone();
        let before = (text.saved.to_string(), text.saved_format);
        text.saved = Rope::from(loaded.decoded.text.as_str());
        text.format.ending = loaded.decoded.format.ending;
        text.format.mixed = loaded.decoded.format.mixed;
        text.saved_format = text.format;
        text.stamp = Some(loaded.stamp);
        text.size = loaded.stamp.size;
        text.read_only = loaded.read_only;
        text.trouble = None;
        text.stale = true;
        super::editing::replace_text(&editor, &loaded.decoded.text, window, cx);
        self.keep_outside(&path, &before.0, before.1, cx);
        self.count_marks(cx);
        cx.notify();
    }
}

impl Workbench {
    /// A file has become too large for the editor it was in.
    fn grow_huge(&mut self, id: u64, path: PathBuf, parts: Opened, cx: &mut Context<Self>) {
        self.in_window(cx, move |this, window, cx| {
            let line = this
                .tab(id)
                .and_then(|tab| tab.text_tab())
                .map(|text| text.editor.read(cx).cursor_position().line);
            let rules = editorconfig::rules_for(&path);
            let content = content_of(path, parts, rules, window, cx);
            let Some(tab) = this.tab_mut(id) else {
                return;
            };
            tab.content = content;
            if let Some(huge) = tab.huge_tab_mut() {
                let place = Place {
                    line: u64::from(line.unwrap_or_default()),
                    ..Place::default()
                };
                huge.go_to(place, cx);
            }
            this.read_rest(id, cx);
            if this.active_tab().is_some_and(|tab| tab.id == id) {
                this.focus_active(window, cx);
            }
            cx.notify();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use crate::testing::Folder;
    use std::prelude::v1::test;

    #[test]
    fn events_are_judged_by_where_they_come_from() {
        let folder = Folder::new("watch");
        folder.write(".gitignore", "/target\n*.log\n");
        let watch = Watch::new(&folder.0).unwrap();
        let inner = folder.0.join("inner");
        let roots = [folder.0.clone(), inner.clone()];
        let judged = |name: &str, roots: &[PathBuf]| {
            let mut seen = Seen::default();
            let path = name
                .split('/')
                .fold(folder.0.clone(), |path, part| path.join(part));
            watch.judge(&Event { path, names: true }, roots, &mut seen);
            seen
        };
        let here = |name: &str| {
            let seen = judged(name, &roots);
            (seen.files, seen.repositories.into_iter().next())
        };
        assert_eq!(here("src/main.rs"), (true, Some(folder.0.clone())));
        assert_eq!(here("inner/src/main.rs"), (true, Some(inner.clone())));
        assert_eq!(here("target/debug/app.exe"), (false, None));
        assert_eq!(here("build.log"), (false, None));
        // A list further down counts as well, also without a repository.
        folder.write("web/.gitignore", "dist\n");
        assert_eq!(here("web/dist/app.js"), (false, None));
        assert!(!judged("web/dist/app.js", &[]).files);
        assert!(here("web/app.js").0);
        // Every repository has rules of its own.
        assert_eq!(here("inner/target/a"), (true, Some(inner.clone())));
        assert_eq!(here(".git/index"), (false, Some(folder.0.clone())));
        assert_eq!(here("inner/.git/refs/heads/main"), (false, Some(inner)));
        assert_eq!(here(".git/index.lock"), (false, None));
        assert_eq!(here(".git/objects/ab/cdef"), (false, None));
        assert!(judged("other/.git/HEAD", &roots).others);
        assert!(judged("src/main.rs", &[]).repositories.is_empty());
    }

    #[test]
    fn the_log_does_not_name_the_folder() {
        let folder = Path::new("/home/olena/diary");
        let error = notify::Error::path_not_found().add_path(folder.to_path_buf());
        let said = unseen(folder, &error);
        assert!(said.ends_with("go unseen: PathNotFound"), "{said}");
        assert!(!said.contains("olena"), "{said}");
    }

    #[test]
    fn a_written_file_is_noticed() {
        let folder = Folder::new("watch-write");
        let watch = Watch::new(&folder.0).unwrap();
        folder.write("a.txt", "a");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !watch.look(&[]).files {
            assert!(Instant::now() < deadline, "no event came");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

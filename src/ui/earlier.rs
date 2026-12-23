//! Earlier versions of files in the window (spec 8.10): when copies are taken,
//! and what can be done with one. They are listed in the history of a file.

use super::tabs::Content;
use super::versions::Subject;
use super::{Workbench, config};
use crate::earlier::{Earlier, Shelf};
use crate::text::encoding::{self, Format};
use gpui_kit::{App, AppContext as _, Context, Window};
use ignore::gitignore::Gitignore;
use jiff::Timestamp;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

/// A repository with more uncommitted files than this has something else in it
/// than work: a folder of packages, or what a build has written.
const TOO_MANY: usize = 1000;

/// The copies of all windows.
#[derive(Clone)]
pub(crate) struct Shelved(Arc<Mutex<Shelf>>);

impl Shelved {
    pub fn new(folder: PathBuf) -> Shelved {
        Shelved(Arc::new(Mutex::new(Shelf::new(folder))))
    }

    pub fn open(&self) -> MutexGuard<'_, Shelf> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// What a copy is called among the hashes of commits.
const COPY: &str = "copy ";

pub(super) fn id_of(copy: Earlier) -> String {
    format!("{COPY}{}", copy.number)
}

/// The number of a copy, when the id is not that of a commit.
pub(super) fn number_of(id: &str) -> Option<u64> {
    id.strip_prefix(COPY)?.parse().ok()
}

/// Whether a `.gitignore` between `root` and the file leaves it out: a folder
/// without a repository has its rules too.
fn is_left_out(root: &Path, path: &Path) -> bool {
    let folders = path.ancestors().skip(1);
    folders
        .take_while(|folder| folder.starts_with(root))
        .any(|folder| {
            let rules = Gitignore::new(folder.join(".gitignore")).0;
            path.strip_prefix(folder)
                .is_ok_and(|inside| rules.matched_path_or_any_parents(inside, false).is_ignore())
        })
}

/// Whether the file belongs to a repository no window shows. What that one
/// leaves out nobody has asked, so nothing of it is copied.
fn is_in_a_repository(path: &Path) -> bool {
    let mut folders = path.ancestors().skip(1);
    folders.any(|folder| folder.join(".git").exists())
}

pub(super) fn now() -> i64 {
    Timestamp::now().as_second()
}

impl Workbench {
    /// After git has told what is not committed: copies of the files that were
    /// written since. What `.gitignore` names is not among them.
    pub(super) fn keep_uncommitted(&mut self, root: &Path, cx: &mut Context<Self>) {
        let Some(status) = self
            .repository_at(root)
            .and_then(|repository| repository.status.as_ref())
            .filter(|_| config::settings(cx).keep_versions)
        else {
            return;
        };
        let entries = [
            &status.changed,
            &status.staged,
            &status.untracked,
            &status.conflicts,
        ];
        let mut names: Vec<&str> = entries
            .into_iter()
            .flatten()
            .map(|entry| entry.name.as_str())
            .collect();
        names.sort_unstable();
        names.dedup();
        if names.is_empty() || names.len() > TOO_MANY {
            return;
        }
        let paths: Vec<PathBuf> = names
            .into_iter()
            .map(|name| super::project::under(root, name))
            .collect();
        self.on_shelf(move |shelf| shelf.look(&paths, now()), cx);
    }

    /// A file in no repository was written, here or by another program: keep
    /// what it held until then, and what it holds now.
    pub(super) fn keep_outside(
        &mut self,
        path: &Path,
        before: &str,
        format: Format,
        cx: &mut Context<Self>,
    ) {
        if self.git_of(path).is_some() || !config::settings(cx).keep_versions {
            return;
        }
        let before = encoding::encode(before, format).unwrap_or_default();
        let path = path.to_path_buf();
        let folder = self.project.as_ref().map(|project| project.folder.clone());
        self.on_shelf(
            move |shelf| {
                let is_ignored = folder.is_some_and(|folder| is_left_out(&folder, &path));
                if is_ignored || is_in_a_repository(&path) {
                    return false;
                }
                let had = shelf.put(&path, &before, now());
                shelf.look(&[path], now()) || had
            },
            cx,
        );
    }

    /// Work on the copies off the main thread; `work` says whether there is a
    /// new one.
    fn on_shelf(
        &mut self,
        work: impl FnOnce(&mut Shelf) -> bool + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let shelf = config::shelf(cx);
        let working = cx.background_spawn(async move { work(&mut shelf.open()) });
        cx.spawn(async move |this, cx| {
            if working.await {
                let _ = this.update(cx, |this, cx| this.refresh_earlier(cx));
            }
        })
        .detach();
    }

    /// Bring the open histories up to the copies.
    fn refresh_earlier(&mut self, cx: &mut Context<Self>) {
        let shown: Vec<(u64, PathBuf)> = self
            .tabs()
            .filter_map(|tab| match &tab.content {
                Content::Versions(versions) => Some((tab.id, versions.file()?)),
                _ => None,
            })
            .collect();
        for (id, path) in shown {
            let shelf = config::shelf(cx);
            let reading = cx.background_spawn(async move { shelf.open().of(&path, now()) });
            cx.spawn(async move |this, cx| {
                let copies = reading.await;
                let _ = this.update(cx, |this, cx| this.take_earlier(id, copies, cx));
            })
            .detach();
        }
    }

    /// The history of a file by its place: with its commits when it is in a
    /// repository, and only with copies otherwise.
    pub(super) fn show_history_of(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.aim_at(path, cx);
        if let Some(name) = self.name_in_repository(path) {
            self.show_versions(Subject::File(name), window, cx);
            return;
        }
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return;
        };
        let subject = Subject::File(name.to_string_lossy().into_owned());
        self.show_versions_in(folder.to_path_buf(), subject, window, cx);
    }

    /// The copies go with files that get another name.
    pub(super) fn move_earlier(&self, moved: &[(PathBuf, PathBuf)], cx: &App) {
        let (shelf, moved) = (config::shelf(cx), moved.to_vec());
        cx.background_spawn(async move {
            for (old, new) in &moved {
                shelf.open().moved(old, new);
            }
        })
        .detach();
    }
}

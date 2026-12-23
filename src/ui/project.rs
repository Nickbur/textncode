//! The open folder and its repositories (spec 7 and 8): what is in them, what
//! git says about them, and running git beside the window.
//!
//! One repository is the current one: the commands of git and everything that
//! names a file the way git does are about it. A menu, a button or a tab of
//! another repository makes that one the current one first.

use super::changes::CommitForm;
use super::tabs::{Content, Tab};
use super::working::Busy;
use super::{Section, Workbench, config};
use crate::files::disk::Kept;
use crate::files::nesting::Nesting;
use crate::files::tree::{self, Tree};
use crate::git::diff;
use crate::git::refs::Refs;
use crate::git::status::{Change, Status};
use crate::git::{self, Git};
use crate::settings::Settings;
use crate::text::encoding;
use gpui_kit::*;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// The file finder stops counting here.
const MOST_FILES: usize = 200_000;

/// So many repositories are asked at the same time.
const AT_ONCE: usize = 8;

/// Commands that change a repository run one after the other, from all
/// windows: two commits at once would fight over the index.
pub(super) fn turn_of(root: &Path) -> Arc<Mutex<()>> {
    static TURNS: Mutex<Option<HashMap<PathBuf, Arc<Mutex<()>>>>> = Mutex::new(None);
    let mut turns = TURNS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let turns = turns.get_or_insert_default();
    turns.entry(root.to_path_buf()).or_default().clone()
}

/// A repository of the folder as git described it last.
pub(crate) struct Repository {
    pub git: Git,
    pub name: String,
    /// `None` until git has answered.
    pub status: Option<Status>,
    pub refs: Refs,
    /// By the name in the repository.
    pub marks: HashMap<String, Change>,
    pub form: CommitForm,
    pub reviewed: super::reviewing::Reviewed,
    /// Counts the looks at it, so a slow one doesn't replace a newer.
    pub looks: u64,
}

pub(crate) struct Project {
    pub folder: PathBuf,
    pub tree: Tree,
    /// Relative to the folder, for the file finder.
    pub files: Arc<Vec<String>>,
    /// What they define, read when somebody asks for it.
    pub symbols: super::symbols::Known,
    /// Those with npm scripts.
    pub packages: Vec<super::scripts::Package>,
    /// The list of files is out of date, and when it was made last.
    pub unlisted: bool,
    pub listed: Instant,
    pub repositories: Vec<Repository>,
    pub current: usize,
    /// The roots of those whose changes are shown.
    pub chosen: BTreeSet<PathBuf>,
    /// git has said which repositories there are.
    pub searched: bool,
    /// The text of discarded files, the last one at the end.
    pub discarded: Vec<Vec<(PathBuf, Kept)>>,
}

impl Project {
    fn new(folder: PathBuf, settings: &Settings) -> Project {
        Project {
            tree: Tree::new(
                folder.clone(),
                settings.show_ignored,
                nesting(settings),
                settings.tree_order,
            ),
            files: Arc::default(),
            symbols: super::symbols::Known::default(),
            packages: Vec::new(),
            unlisted: false,
            listed: Instant::now(),
            repositories: Vec::new(),
            current: 0,
            chosen: BTreeSet::new(),
            searched: false,
            discarded: Vec::new(),
            folder,
        }
    }

    /// The repository a path lies in, the innermost one.
    pub fn repository_of(&self, path: &Path) -> Option<usize> {
        self.repositories
            .iter()
            .enumerate()
            .filter(|(_, repository)| path.starts_with(&repository.git.root))
            .max_by_key(|(_, repository)| repository.git.root.as_os_str().len())
            .map(|(index, _)| index)
    }

    pub fn index_of(&self, root: &Path) -> Option<usize> {
        self.repositories
            .iter()
            .position(|repository| repository.git.root == root)
    }
}

/// Which files hide under which, in the tree and in the lists of git.
pub(super) fn nesting(settings: &Settings) -> Nesting {
    let rules = if settings.nest {
        settings.nesting.as_str()
    } else {
        ""
    };
    Nesting::new(rules, settings.nest_tests)
}

impl Workbench {
    pub(super) fn here(&self) -> Option<&Repository> {
        let project = self.project.as_ref()?;
        project.repositories.get(project.current)
    }

    pub(super) fn repositories(&self) -> &[Repository] {
        self.project
            .as_ref()
            .map_or(&[], |project| &project.repositories)
    }

    pub(crate) fn status(&self) -> Option<&Status> {
        self.here()?.status.as_ref()
    }

    pub(super) fn repository(&self) -> Option<&Git> {
        self.here().map(|repository| &repository.git)
    }

    /// Those whose changes are shown, when it isn't all of them.
    pub(super) fn chosen_repositories(&self) -> Vec<PathBuf> {
        let project = self.project.as_ref();
        project
            .filter(|project| project.chosen.len() != project.repositories.len())
            .map(|project| project.chosen.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub(super) fn refs(&self) -> Option<&Refs> {
        self.here().map(|repository| &repository.refs)
    }

    /// The root of the current repository, which a tab remembers.
    pub(super) fn root(&self) -> PathBuf {
        self.repository()
            .map(|git| git.root.clone())
            .unwrap_or_default()
    }

    /// The repository with this root, for a tab that belongs to one.
    pub(super) fn repository_at(&self, root: &Path) -> Option<&Repository> {
        self.repositories()
            .iter()
            .find(|repository| repository.git.root == root)
    }

    pub(super) fn repository_mut(&mut self, root: &Path) -> Option<&mut Repository> {
        let repositories = &mut self.project.as_mut()?.repositories;
        repositories
            .iter_mut()
            .find(|repository| repository.git.root == root)
    }

    /// Make a repository the current one.
    pub(super) fn aim(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(project) = &mut self.project
            && project.current != index
            && index < project.repositories.len()
        {
            project.current = index;
            self.take_prepared_message(cx);
            cx.notify();
        }
    }

    /// A repository was chosen from the list. An open graph turns to it.
    pub(super) fn turn_to(&mut self, index: usize, cx: &mut Context<Self>) {
        self.aim(index, cx);
        let graph = self.active_tab().and_then(|tab| match &tab.content {
            Content::History(_) => Some(tab.id),
            _ => None,
        });
        if let Some(id) = graph {
            let root = self.root();
            self.show_graph_of(id, root, cx);
        }
    }

    /// Make the repository of a path the current one.
    pub(super) fn aim_at(&mut self, path: &Path, cx: &mut Context<Self>) {
        let found = self
            .project
            .as_ref()
            .and_then(|project| project.repository_of(path));
        if let Some(index) = found {
            self.aim(index, cx);
        }
    }

    /// The current repository is the one of the active tab.
    pub(super) fn aim_at_tab(&mut self, cx: &mut Context<Self>) {
        let place = self.active_tab().and_then(|tab| match &tab.content {
            Content::Diff(diff) => Some(diff.root.clone()),
            Content::History(history) => Some(history.root.clone()),
            Content::Reflog(reflog) => Some(reflog.root.clone()),
            Content::Merge(merge) => Some(merge.root.clone()),
            Content::Versions(versions) => Some(versions.root.clone()),
            Content::Between(between) => Some(between.root.clone()),
            _ => tab.path().map(Path::to_path_buf),
        });
        if let Some(place) = place {
            self.aim_at(&place, cx);
        }
    }

    /// Do something about another repository, with the current one as before
    /// when it is done.
    fn with_repository(&mut self, root: &Path, work: impl FnOnce(&mut Self)) {
        let before = self.root();
        self.set_current(root);
        work(self);
        self.set_current(&before);
    }

    fn set_current(&mut self, root: &Path) {
        if let Some(project) = &mut self.project
            && let Some(index) = project.index_of(root)
        {
            project.current = index;
        }
    }

    /// The name of a file as git knows it, when it lies in a repository.
    pub(super) fn name_in_repository(&self, path: &Path) -> Option<String> {
        let project = self.project.as_ref()?;
        let repository = &project.repositories[project.repository_of(path)?];
        Some(crate::files::relative(&repository.git.root, path))
    }

    pub(super) fn path_in_repository(&self, name: &str) -> Option<PathBuf> {
        Some(under(&self.repository()?.root, name))
    }

    /// What git says about a file or a folder of the tree.
    pub(super) fn mark_of(&self, path: &Path) -> Option<Change> {
        let project = self.project.as_ref()?;
        let repository = &project.repositories[project.repository_of(path)?];
        if repository.git.root == path {
            let status = repository.status.as_ref()?;
            return (!status.is_clean()).then_some(Change::Modified);
        }
        let name = crate::files::relative(&repository.git.root, path);
        repository.marks.get(&name).copied()
    }

    /// What waits to be committed, in all repositories.
    pub(super) fn waiting(&self) -> usize {
        self.repositories()
            .iter()
            .filter_map(|repository| repository.status.as_ref())
            .map(Status::count)
            .sum()
    }

    /// Files and folders from the command line, the system's dialog or dropped
    /// on the window.
    pub(crate) fn open_paths(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for path in paths {
            if path.is_dir() {
                self.open_folder(path, window, cx);
            } else {
                self.open(&path, false, window, cx);
            }
        }
    }

    /// Show a folder. The tabs of the one before stay: their unsaved text must
    /// not depend on what the tree shows.
    pub(crate) fn open_folder(
        &mut self,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = folder
            .canonicalize()
            .map_or(folder, |path| crate::files::plain(&path));
        self.section = Section::Files;
        self.sidebar = true;
        let shown = self.project.as_ref().map(|project| &project.folder);
        if shown == Some(&folder) {
            // The program was started with a folder it had open: what is open
            // in its tree stays so.
            cx.notify();
            return;
        }
        let project = Project::new(folder.clone(), config::settings(cx));
        self.project = Some(project);
        self.search.clear();
        let data = &config::shared(cx).read(cx).data;
        self.search.recent = crate::remembered::of(data, &folder).searches;
        config::update(cx, |settings| settings.remember_folder(&folder));
        self.watch_folder(&folder);
        self.find_repositories(cx);
        self.list_files(cx);
        self.refresh_note_places(cx);
        cx.defer(Workbench::tell_shown_folders);
        self.settle(window, cx);
        cx.notify();
    }

    pub(super) fn close_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.project = None;
        self.watch = None;
        cx.defer(Workbench::tell_shown_folders);
        self.search.clear();
        for tab in self.tabs_mut() {
            if let Content::Text(text) = &mut tab.content {
                text.base = None;
                text.blame = None;
            }
        }
        self.settle(window, cx);
        cx.notify();
    }

    pub(super) fn list_files(&mut self, cx: &mut Context<Self>) {
        let Some(project) = &mut self.project else {
            return;
        };
        project.unlisted = false;
        project.listed = Instant::now();
        let folder = project.folder.clone();
        let listing = cx.background_spawn({
            let folder = folder.clone();
            async move { tree::files(&folder, MOST_FILES) }
        });
        cx.spawn(async move |this, cx| {
            let files = listing.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(project) = this.project.as_mut().filter(|p| p.folder == folder) {
                    project.files = Arc::new(files);
                    this.read_packages(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Find out which repositories the folder has.
    pub(super) fn find_repositories(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.project.as_ref().map(|project| project.folder.clone()) else {
            return;
        };
        if self.git_unfit.is_some() {
            return;
        }
        let above = config::settings(cx).parent_repository;
        let looking = cx.background_spawn({
            let folder = folder.clone();
            async move { Git::inside(&folder, above) }
        });
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let found = looking.await;
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    let open = this.project.as_ref().map(|project| &project.folder);
                    if open == Some(&folder) {
                        this.take_repositories(found, window, cx);
                    }
                });
            });
        })
        .detach();
    }

    fn take_repositories(&mut self, found: Vec<Git>, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.root();
        let data = config::shared(cx).read(cx).data.clone();
        let Some(project) = &mut self.project else {
            return;
        };
        let mut known = std::mem::take(&mut project.repositories);
        let first = !project.searched;
        project.searched = true;
        for git in found {
            let old = known.iter().position(|known| known.git == git);
            let repository = match old {
                Some(index) => known.swap_remove(index),
                None => {
                    let notes = crate::remembered::of(&data, &git.root);
                    if !first {
                        project.chosen.insert(git.root.clone());
                    }
                    Repository {
                        name: git.name(),
                        form: CommitForm::new(&git.root, notes.draft, window, cx),
                        reviewed: super::reviewing::Reviewed::of(notes.viewed),
                        git,
                        status: None,
                        refs: Refs::default(),
                        marks: HashMap::new(),
                        looks: 0,
                    }
                }
            };
            project.repositories.push(repository);
        }
        let there: BTreeSet<PathBuf> = project
            .repositories
            .iter()
            .map(|repository| repository.git.root.clone())
            .collect();
        project.chosen.retain(|root| there.contains(root));
        if project.chosen.is_empty() {
            project.chosen = there;
        }
        project.current = 0;
        self.review_order.take();
        self.set_current(&before);
        if first {
            self.aim_at_tab(cx);
        }
        self.look_all(cx);
        self.read_bases(cx);
        cx.notify();
    }

    /// Ask git how the current repository stands and show it.
    pub(crate) fn look(&mut self, cx: &mut Context<Self>) {
        let root = self.root();
        self.look_at(vec![root], cx);
    }

    pub(super) fn look_all(&mut self, cx: &mut Context<Self>) {
        let roots = self
            .repositories()
            .iter()
            .map(|repository| repository.git.root.clone())
            .collect();
        self.look_at(roots, cx);
    }

    /// Ask several repositories, a few at a time.
    pub(super) fn look_at(&mut self, roots: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(project) = &mut self.project else {
            return;
        };
        let asked: Vec<(Git, u64)> = project
            .repositories
            .iter_mut()
            .filter(|repository| roots.contains(&repository.git.root))
            .map(|repository| {
                repository.looks += 1;
                (repository.git.clone(), repository.looks)
            })
            .collect();
        let mut turns: Vec<Vec<(Git, u64)>> = vec![Vec::new(); AT_ONCE];
        for (index, one) in asked.into_iter().enumerate() {
            turns[index % AT_ONCE].push(one);
        }
        for (git, _) in turns.iter().flatten() {
            self.begin_busy(Busy::Reading, &git.root, cx);
        }
        for turn in turns.into_iter().filter(|turn| !turn.is_empty()) {
            cx.spawn(async move |this, cx| {
                for (git, number) in turn {
                    let root = git.root.clone();
                    let seen = cx
                        .background_spawn(async move {
                            let status = Status::read(&git);
                            (status, Refs::read(&git).unwrap_or_default())
                        })
                        .await;
                    let seen = this.update(cx, |this, cx| {
                        this.end_busy(Busy::Reading, &root, cx);
                        this.seen(&root, number, seen, cx);
                    });
                    if seen.is_err() {
                        return;
                    }
                }
            })
            .detach();
        }
    }

    fn seen(
        &mut self,
        root: &Path,
        number: u64,
        (status, refs): (git::Result<Status>, Refs),
        cx: &mut Context<Self>,
    ) {
        let Some(project) = &mut self.project else {
            return;
        };
        let Some(index) = project.index_of(root) else {
            return;
        };
        let repository = &mut project.repositories[index];
        if repository.looks != number {
            return;
        }
        let place = |status: &Option<Status>| {
            status
                .as_ref()
                .map(|status| (status.commit.clone(), status.branch.clone()))
        };
        let before = place(&repository.status);
        let refs_before = std::mem::replace(&mut repository.refs, refs);
        match status {
            Ok(status) => {
                repository.marks = status.marks();
                repository.status = Some(status);
            }
            Err(error) => {
                log::warn!("{}", error.logged());
                // The repository was deleted behind the window's back.
                if !repository.git.dir.exists() {
                    self.find_repositories(cx);
                    return;
                }
            }
        }
        let moved = before != place(&repository.status) || refs_before != repository.refs;
        let head = repository.status.as_ref().map(Status::head);
        repository.form.name_branch(head, self.window, cx);
        if self.root() == root {
            self.take_prepared_message(cx);
        }
        self.in_window(cx, Self::leave_messages);
        self.read_bases(cx);
        self.review_order.take();
        self.refresh_viewed(root, cx);
        self.keep_uncommitted(root, cx);
        self.refresh_changes(root, moved, cx);
        cx.notify();
    }

    /// Read the open files as the index has them, for the marks beside the
    /// text.
    pub(super) fn read_bases(&mut self, cx: &mut Context<Self>) {
        let wanted: Vec<(u64, Git, String, encoding::Format)> = self
            .tabs()
            .filter_map(|tab| {
                let text = tab.text_tab()?;
                let path = text.path.as_deref()?;
                let git = self.git_of(path)?.clone();
                let name = self.name_in_repository(path)?;
                Some((tab.id, git, name, text.format))
            })
            .collect();
        if wanted.is_empty() {
            return;
        }
        let reading = cx.background_spawn(async move {
            wanted
                .into_iter()
                .map(|(id, git, name, format)| {
                    let base = git.file_at("", &name).ok().map(|bytes| {
                        let decoded = encoding::decode_as(&bytes, format.charset, false);
                        Arc::new(decoded.text)
                    });
                    (id, base)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let bases = reading.await;
            let _ = this.update(cx, |this, cx| {
                for (id, base) in bases {
                    let Some(text) = this.tab_mut(id).and_then(|tab| tab.text_tab_mut()) else {
                        continue;
                    };
                    if text.base != base {
                        text.base = base;
                        text.stale = true;
                    }
                }
                this.count_marks(cx);
            });
        })
        .detach();
    }

    /// Count the marks of every file changed since the last time.
    pub(super) fn count_marks(&mut self, cx: &mut Context<Self>) {
        let wanted: Vec<_> = self
            .tabs()
            // The sides of a comparison are colored by it, not by git.
            .filter(|tab| !matches!(tab.content, Content::Pair(_)))
            .filter_map(|tab| {
                let text = tab.text_tab().filter(|text| text.stale)?;
                let rope = text.editor.read(cx).text().clone();
                Some((tab.id, text.base.clone(), rope))
            })
            .collect();
        for text in self.tabs_mut().filter_map(|tab| tab.text_tab_mut()) {
            text.stale = false;
        }
        if wanted.is_empty() {
            return;
        }
        let counting = cx.background_spawn(async move {
            wanted
                .into_iter()
                .map(|(id, base, rope)| {
                    let marks = base.map(|base| diff::marks(&base, &rope.to_string()));
                    (id, marks.unwrap_or_default())
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let counted = counting.await;
            let _ = this.update(cx, |this, cx| {
                for (id, marks) in counted {
                    if let Some(text) = this.tab(id).and_then(|tab| tab.text_tab()) {
                        text.show_marks(marks, cx);
                    }
                }
                this.matches_changed(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn refresh_marks(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.count_marks(cx);
        self.refresh_blame(cx);
    }

    /// The repository a file lies in.
    pub(super) fn git_of(&self, path: &Path) -> Option<&Git> {
        let project = self.project.as_ref()?;
        let index = project.repository_of(path)?;
        Some(&project.repositories[index].git)
    }

    /// Whether git has answered for the open folder, or there is nothing to
    /// wait for.
    pub(crate) fn knows_project(&self) -> bool {
        self.project.as_ref().is_none_or(|project| {
            let known = |repository: &Repository| repository.status.is_some();
            project.searched && project.repositories.iter().all(known)
        })
    }

    /// The tabs that belong to a repository.
    pub(super) fn belongs(&self, tab: &Tab, root: &Path) -> bool {
        match &tab.content {
            Content::Diff(diff) => diff.root == root,
            Content::History(history) => history.root == root,
            Content::Reflog(reflog) => reflog.root == root,
            Content::Merge(merge) => merge.root == root,
            Content::Versions(versions) => versions.root == root,
            Content::Between(between) => between.root == root,
            _ => false,
        }
    }

    /// Run git off the main thread, in its turn, then look again. `label` says
    /// what goes on when it takes a while.
    pub(super) fn change(
        &mut self,
        label: Option<&'static str>,
        work: impl FnOnce(&Git) -> git::Result<String> + Send + 'static,
        done: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.change_as(label, false, work, done, cx);
    }

    /// The same, and with `remote` the work talks to a server: the sync
    /// buttons of the repository turn meanwhile.
    pub(super) fn change_as(
        &mut self,
        label: Option<&'static str>,
        remote: bool,
        work: impl FnOnce(&Git) -> git::Result<String> + Send + 'static,
        done: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(git) = self.repository().cloned() else {
            return;
        };
        if self.is_git_waiting(&git.root, cx) {
            return;
        }
        if remote {
            self.begin_busy(Busy::Remote, &git.root, cx);
        }
        let several = self.repositories().len() > 1;
        let job = label.map(|label| {
            if several {
                self.begin_working(format!("{label} {}", git.name()), cx)
            } else {
                self.begin_working(label, cx)
            }
        });
        let watched = job.clone().unwrap_or_default();
        let root = git.root.clone();
        let working = cx.background_spawn(async move {
            let turn = turn_of(&git.root);
            let _turn = turn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let result = watched.run(|| work(&git));
            let clash = result.is_err() && git.has_conflicts();
            (result, clash)
        });
        cx.spawn(async move |this, cx| {
            let (result, clash) = working.await;
            let _ = this.update(cx, |this, cx| {
                if remote {
                    this.end_busy(Busy::Remote, &root, cx);
                }
                let stopped = job.is_some_and(|job| {
                    this.done_working(&job, cx);
                    job.is_stopped()
                });
                this.changed(&root, result, clash, stopped, cx, done);
            });
        })
        .detach();
    }

    /// git has ended: tell how, and look at what it did.
    pub(super) fn changed(
        &mut self,
        root: &Path,
        result: git::Result<String>,
        clash: bool,
        stopped: bool,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, &mut Context<Self>),
    ) {
        match result {
            Ok(_) => self.with_repository(root, |this| done(this, cx)),
            Err(_) if clash => {
                self.set_current(root);
                self.section = Section::Changes;
                self.sidebar = true;
                self.notify("Some files are in conflict", None, cx);
            }
            Err(error) if stopped => {
                self.notify(format!("Stopped: {}", error.command), None, cx);
            }
            Err(error) => {
                self.set_current(root);
                self.refused(error, cx);
            }
        }
        self.reread_files(cx);
        self.look_at(vec![root.to_path_buf()], cx);
        cx.notify();
    }
}

/// A path from a name with forward slashes.
pub(super) fn under(root: &Path, name: &str) -> PathBuf {
    name.split('/')
        .fold(root.to_path_buf(), |path, part| path.join(part))
}

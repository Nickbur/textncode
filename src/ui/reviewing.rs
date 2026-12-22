//! Going through changed files one after the other (spec 8.8): which of them
//! were viewed, which one comes next, and the marks that stay until a file
//! changes. The files are those of the Git section, of a comparison of
//! branches, or of a comparison of folders.

use super::command::Cmd;
use super::controls::{chip, drawing};
use super::diff_sides::Source;
use super::tabs::Content;
use super::theme::{hsla, palette, tabular_numbers};
use super::{Workbench, config};
use crate::files::compare::Item;
use crate::files::disk::Stamp;
use crate::files::folders::{self, Node};
use crate::files::name_of;
use crate::git::review::{Contents, Row, Viewed, ids_on_disk, viewed_rows};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// What a repository knows about its viewed files.
#[derive(Default)]
pub(crate) struct Reviewed {
    pub marks: Viewed,
    /// The rows of the Git section whose files are as they were viewed.
    rows: HashSet<Row>,
    /// What git calls the files on the disk, while these stay as they are.
    ids: HashMap<String, (Option<Stamp>, String)>,
}

impl Reviewed {
    pub fn of(marks: Viewed) -> Reviewed {
        Reviewed {
            marks,
            ..Reviewed::default()
        }
    }

    pub fn has(&self, staged: bool, name: &str) -> bool {
        self.rows.contains(&(staged, name.to_string()))
    }
}

/// A file one stands at while going through changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    /// Of the Git section.
    Change {
        root: PathBuf,
        staged: bool,
        name: String,
    },
    /// Of a comparison of branches, by the number of its tab.
    Between { tab: u64, name: String },
    /// Of a comparison of folders.
    Beside { tab: u64, path: String },
}

/// What tells the sides of a file in a comparison of folders apart from what
/// they were: their sizes and times, without reading them.
pub(super) fn contents_beside(item: &Item) -> Contents {
    let told = |side: usize| {
        let present = item.sides.get(side).and_then(Option::as_ref)?;
        let time = present.modified?.duration_since(UNIX_EPOCH).ok()?;
        Some(format!("{}.{}", present.size, time.as_nanos()))
    };
    let sides: Vec<String> = (0..item.sides.len())
        .map(|side| told(side).unwrap_or_default())
        .collect();
    Contents {
        old: sides.first().cloned().unwrap_or_default(),
        new: sides.get(1..).unwrap_or_default().join(" "),
    }
}

/// The file one stood at last, with the files around it as they were then. A
/// file whose last change was staged or reverted is not among them any more.
#[derive(Default)]
pub(crate) struct Stood(RefCell<Option<(Stop, Vec<Stop>)>>);

impl Stood {
    fn at(&self, here: &Stop, stops: impl FnOnce() -> Vec<Stop>) {
        let is_known = matches!(&*self.0.borrow(), Some((stop, _)) if stop == here);
        if !is_known {
            self.0.replace(Some((here.clone(), stops())));
        }
    }

    /// The nearest file in a direction that is still there.
    fn next(&self, gone: &Stop, forward: bool, stops: &[Stop]) -> Option<usize> {
        let stood = self.0.borrow();
        let (_, before) = stood.as_ref().filter(|(stop, _)| stop == gone)?;
        let at = before.iter().position(|stop| stop == gone)?;
        let place = |stop: &Stop| stops.iter().position(|known| known == stop);
        if forward {
            before[at + 1..].iter().find_map(place)
        } else {
            before[..at].iter().rev().find_map(place)
        }
    }
}

/// How far one is: "file 3 of 40".
pub(super) struct Progress {
    pub at: usize,
    pub count: usize,
    pub viewed: bool,
}

impl Workbench {
    // The marks

    /// Look again which files are as they were viewed. git is asked about the
    /// files on the disk only when they were marked once and have changed.
    pub(super) fn refresh_viewed(&mut self, root: &Path, cx: &mut Context<Self>) {
        let Some(repository) = self.repository_mut(root) else {
            return;
        };
        let Some(status) = &repository.status else {
            return;
        };
        let reviewed = &mut repository.reviewed;
        if reviewed.marks.is_empty() {
            reviewed.rows.clear();
            return;
        }
        let names: Vec<String> = status
            .changed
            .iter()
            .chain(&status.untracked)
            .filter(|entry| {
                let old = Contents::new(status.committed(&entry.name), "").old;
                reviewed.marks.knows(&entry.name, &old)
            })
            .map(|entry| entry.name.clone())
            .collect();
        let (git, known) = (repository.git.clone(), reviewed.ids.clone());
        let looks = repository.looks;
        let root = root.to_path_buf();
        let asking = cx.background_spawn(async move {
            let stamps: Vec<(String, Option<Stamp>)> = names
                .into_iter()
                .map(|name| {
                    let stamp = Stamp::of(&super::project::under(&git.root, &name));
                    (name, stamp)
                })
                .collect();
            let is_known = |name: &str, stamp: &Option<Stamp>| {
                known.get(name).filter(|known| known.0 == *stamp)
            };
            let asked: Vec<String> = stamps
                .iter()
                .filter(|(name, stamp)| is_known(name, stamp).is_none())
                .map(|(name, _)| name.clone())
                .collect();
            let mut found = ids_on_disk(&git, &asked);
            stamps
                .into_iter()
                .filter_map(|(name, stamp)| {
                    let id = match is_known(&name, &stamp) {
                        Some((_, id)) => id.clone(),
                        None => found.remove(&name)?,
                    };
                    Some((name, (stamp, id)))
                })
                .collect::<HashMap<_, _>>()
        });
        cx.spawn(async move |this, cx| {
            let ids = asking.await;
            let _ = this.update(cx, |this, cx| {
                let Some(repository) = this.repository_mut(&root) else {
                    return;
                };
                // It was looked at again meanwhile, and so will this be.
                if repository.looks != looks {
                    return;
                }
                let Some(status) = &repository.status else {
                    return;
                };
                let now = ids
                    .iter()
                    .map(|(name, (_, id))| (name.clone(), id.clone()))
                    .collect();
                let reviewed = &mut repository.reviewed;
                reviewed.rows = viewed_rows(status, &reviewed.marks, &now);
                reviewed.ids = ids;
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn is_viewed(&self, stop: &Stop) -> bool {
        match stop {
            Stop::Change { root, staged, name } => self
                .repository_at(root)
                .is_some_and(|repository| repository.reviewed.has(*staged, name)),
            Stop::Between { tab, name } => self
                .between(*tab)
                .is_some_and(|between| between.viewed.contains(name)),
            Stop::Beside { tab, path } => self
                .folders(*tab)
                .is_some_and(|folders| folders.is_viewed(path)),
        }
    }

    /// Mark files as viewed, or take the marks away.
    pub(super) fn view(&mut self, stops: Vec<Stop>, on: bool, cx: &mut Context<Self>) {
        let mut changes: BTreeMap<PathBuf, Vec<(bool, String)>> = BTreeMap::new();
        for stop in stops {
            match stop {
                Stop::Change { root, staged, name } => {
                    changes.entry(root).or_default().push((staged, name));
                }
                Stop::Between { tab, name } => self.view_between(tab, &name, on, cx),
                Stop::Beside { tab, path } => self.view_beside(tab, &path, on, cx),
            }
        }
        for (root, rows) in changes {
            if on {
                self.view_changes(root, rows, cx);
            } else {
                self.forget_changes(&root, &rows, cx);
            }
        }
        cx.notify();
    }

    fn view_changes(&mut self, root: PathBuf, rows: Vec<Row>, cx: &mut Context<Self>) {
        let unsaved: Vec<String> = rows
            .iter()
            .filter(|(staged, name)| {
                !staged && self.is_unsaved(&super::project::under(&root, name))
            })
            .map(|(_, name)| name_of(Path::new(name)))
            .collect();
        if let Some(name) = unsaved.first() {
            self.notify(
                format!("Save {name} first: a file is marked as it is on the disk"),
                None,
                cx,
            );
            return;
        }
        let Some(repository) = self.repository_mut(&root) else {
            return;
        };
        let git = repository.git.clone();
        // Seen at once; whether it is still the same text comes after.
        repository.reviewed.rows.extend(rows.iter().cloned());
        let on_disk: Vec<String> = rows
            .iter()
            .filter(|(staged, _)| !staged)
            .map(|(_, name)| name.clone())
            .collect();
        let asking = cx.background_spawn(async move { ids_on_disk(&git, &on_disk) });
        cx.spawn(async move |this, cx| {
            let ids = asking.await;
            let _ = this.update(cx, |this, cx| {
                let marks = this.contents_of(&root, &rows, &ids);
                if marks.len() < rows.len() {
                    this.notify(
                        "A folder with a repository of its own can't be marked",
                        None,
                        cx,
                    );
                }
                this.keep_marks(&root, cx, move |viewed| {
                    for (name, contents) in &marks {
                        viewed.mark(name, contents);
                    }
                });
            });
        })
        .detach();
    }

    /// Both sides of some rows, for those that can be told.
    fn contents_of(
        &self,
        root: &Path,
        rows: &[Row],
        ids: &HashMap<String, String>,
    ) -> Vec<(String, Contents)> {
        let status = self
            .repository_at(root)
            .and_then(|repository| repository.status.as_ref());
        let Some(status) = status else {
            return Vec::new();
        };
        rows.iter()
            .filter_map(|(staged, name)| {
                let new = if *staged {
                    status.staged_id(name)
                } else {
                    ids.get(name)?
                };
                Some((name.clone(), Contents::new(status.committed(name), new)))
            })
            .collect()
    }

    fn forget_changes(&mut self, root: &Path, rows: &[Row], cx: &mut Context<Self>) {
        let Some(repository) = self.repository_mut(root) else {
            return;
        };
        let Some(status) = &repository.status else {
            return;
        };
        let gone: Vec<(String, String)> = rows
            .iter()
            .map(|(_, name)| (name.clone(), Contents::new(status.committed(name), "").old))
            .collect();
        for (_, name) in rows {
            repository.reviewed.rows.retain(|row| row.1 != *name);
        }
        self.keep_marks(root, cx, move |viewed| {
            for (name, old) in &gone {
                viewed.forget(name, old);
            }
        });
    }

    fn view_between(&mut self, tab: u64, name: &str, on: bool, cx: &mut Context<Self>) {
        let Some(between) = self.between(tab) else {
            return;
        };
        let Some(file) = between.files.iter().find(|file| file.name == name) else {
            return;
        };
        let (root, name) = (between.root.clone(), name.to_string());
        let contents = file.contents.clone();
        self.keep_marks(&root, cx, move |viewed| {
            if on {
                viewed.mark(&name, &contents);
            } else {
                viewed.forget(&name, &contents.old);
            }
        });
    }

    fn view_beside(&mut self, tab: u64, path: &str, on: bool, cx: &mut Context<Self>) {
        let data = config::shared(cx).read(cx).data.clone();
        let Some(folders) = self.folders_mut(tab) else {
            return;
        };
        let Some(item) = folders.compared.find(path) else {
            return;
        };
        let contents = contents_beside(&folders.compared.items[item]);
        let change = |viewed: &mut Viewed| {
            if on {
                viewed.mark(path, &contents);
            } else {
                viewed.forget(path, &contents.old);
            }
        };
        folders.change_marks(change);
        let Some((first, others)) = beside(&folders.sides) else {
            return;
        };
        crate::remembered::change(&data, &first, |notes| {
            let viewed = notes.beside.entry(others.clone()).or_default();
            change(viewed);
            notes.beside.retain(|_, viewed| !viewed.is_empty());
        });
        cx.notify();
    }

    /// The notes about folders were deleted; the marks this window shows are
    /// written down again.
    pub(super) fn keep_viewed(&self, cx: &App) {
        let data = config::shared(cx).read(cx).data.clone();
        for repository in self.repositories() {
            let marks = &repository.reviewed.marks;
            crate::remembered::change(&data, &repository.git.root, |notes| {
                notes.viewed = marks.clone();
            });
        }
        for tab in self.tabs() {
            let Content::Folders(folders) = &tab.content else {
                continue;
            };
            let Some((first, others)) = beside(&folders.sides) else {
                continue;
            };
            if !folders.marks.is_empty() {
                crate::remembered::change(&data, &first, |notes| {
                    notes.beside.insert(others, folders.marks.clone());
                });
            }
        }
    }

    /// Change the marks of a repository here and in the notes about it.
    fn keep_marks(
        &mut self,
        root: &Path,
        cx: &mut Context<Self>,
        change: impl Fn(&mut Viewed) + Send + 'static,
    ) {
        let data = config::shared(cx).read(cx).data.clone();
        if let Some(repository) = self.repository_mut(root) {
            change(&mut repository.reviewed.marks);
        }
        self.refresh_viewed(root, cx);
        self.mark_between(root);
        let root = root.to_path_buf();
        cx.background_spawn(async move {
            crate::remembered::change(&data, &root, |notes| change(&mut notes.viewed));
        })
        .detach();
        cx.notify();
    }

    /// Whether a tab has text for this file that is not in it yet.
    pub(super) fn is_unsaved(&self, path: &Path) -> bool {
        let mut texts = self.tabs().flat_map(|tab| tab.texts());
        texts.any(|text| text.dirty && text.path.as_deref() == Some(path))
            || self
                .tabs()
                .any(|tab| tab.path() == Some(path) && tab.is_dirty())
    }

    // From file to file

    /// The file the active tab is about, when it is one of those one goes
    /// through.
    pub(super) fn stop(&self) -> Option<Stop> {
        let tab = self.active_tab()?;
        match &tab.content {
            Content::Diff(diff) => {
                let staged = match &diff.source {
                    Source::Working => false,
                    Source::Staged => true,
                    Source::Files { old, new } => {
                        return self.stop_beside(&[old.clone(), new.clone()]);
                    }
                    _ => return None,
                };
                Some(Stop::Change {
                    root: diff.root.clone(),
                    staged,
                    name: diff.name.clone(),
                })
            }
            Content::Between(between) => Some(Stop::Between {
                tab: tab.id,
                name: between.diff.as_ref()?.name.clone(),
            }),
            Content::Folders(folders) => {
                let path = folders.choice.current()?.to_string_lossy().into_owned();
                let item = folders.compared.find(&path)?;
                let is_file = !folders.compared.items[item].is_folder();
                is_file.then_some(Stop::Beside { tab: tab.id, path })
            }
            Content::Pair(pair) => self.stop_beside(&pair.paths()),
            _ => None,
        }
    }

    /// Two compared files, when the folders they lie in are compared as well.
    fn stop_beside(&self, paths: &[PathBuf]) -> Option<Stop> {
        self.tabs().find_map(|tab| match &tab.content {
            Content::Folders(folders) => Some(Stop::Beside {
                tab: tab.id,
                path: folders.path_of(paths)?,
            }),
            _ => None,
        })
    }

    /// The changes of the Git section from the top to the bottom, also those in
    /// closed folders.
    pub(super) fn changes_to_view(&self, cx: &App) -> &[Stop] {
        self.review_order.get_or_init(|| self.order_changes(cx))
    }

    fn order_changes(&self, cx: &App) -> Vec<Stop> {
        let Some(project) = &self.project else {
            return Vec::new();
        };
        let settings = config::settings(cx);
        let nesting = super::project::nesting(settings);
        let several = project.repositories.len() > 1;
        let mut stops = Vec::new();
        for repository in &project.repositories {
            let root = &repository.git.root;
            let Some(status) = &repository.status else {
                continue;
            };
            if several && !project.chosen.contains(root) {
                continue;
            }
            let lists = [
                (true, &status.staged),
                (false, &status.changed),
                (false, &status.untracked),
            ];
            for (staged, entries) in lists {
                let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
                let nodes = if settings.changes_tree {
                    folders::tree(&names, &nesting, |_| true)
                } else {
                    folders::list(&names, &nesting, |_| true)
                };
                stops.extend(nodes.into_iter().filter_map(|node| match node {
                    Node::File { index, .. } => Some(Stop::Change {
                        root: root.clone(),
                        staged,
                        name: entries[index].name.clone(),
                    }),
                    Node::Folder { .. } => None,
                }));
            }
        }
        stops
    }

    /// All files one goes through together with this one.
    fn stops(&self, here: &Stop, cx: &App) -> Vec<Stop> {
        match here {
            Stop::Change { .. } => self.changes_to_view(cx).to_vec(),
            Stop::Between { tab, .. } => {
                let names = self.between(*tab).map_or(&[][..], |tab| &tab.order);
                let stop = |name: &String| Stop::Between {
                    tab: *tab,
                    name: name.clone(),
                };
                names.iter().map(stop).collect()
            }
            Stop::Beside { tab, .. } => {
                let folders = self.folders(*tab);
                let paths = folders.map_or(&[][..], |folders| folders.files_that_differ());
                let stop = |path: &String| Stop::Beside {
                    tab: *tab,
                    path: path.clone(),
                };
                paths.iter().map(stop).collect()
            }
        }
    }

    /// Asked with every frame of a comparison, so no list is made for it.
    pub(super) fn progress(&self, cx: &App) -> Option<Progress> {
        let here = self.stop()?;
        let (at, count) = match &here {
            Stop::Change { .. } => {
                let stops = self.changes_to_view(cx);
                (stops.iter().position(|stop| *stop == here), stops.len())
            }
            Stop::Between { tab, name } => {
                let order = &self.between(*tab)?.order;
                (order.iter().position(|known| known == name), order.len())
            }
            Stop::Beside { tab, path } => {
                let order = self.folders(*tab)?.files_that_differ();
                (order.iter().position(|known| known == path), order.len())
            }
        };
        let at = at?;
        self.stood.at(&here, || self.stops(&here, cx));
        Some(Progress {
            at: at + 1,
            count,
            viewed: self.is_viewed(&here),
        })
    }

    /// From the last change of a file to the first one of the next file, or
    /// back. `false` when there is no other file.
    pub(super) fn go_past(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(here) = self.stop() else {
            return false;
        };
        let stops = self.stops(&here, cx);
        let count = stops.len();
        let at = stops.iter().position(|stop| *stop == here);
        let next = match (at, forward) {
            (Some(_), _) if count < 2 => return false,
            (Some(at), true) => (at + 1) % count,
            (Some(at), false) => (at + count - 1) % count,
            (None, _) if count == 0 => return false,
            (None, true) => self.stood.next(&here, true, &stops).unwrap_or(0),
            (None, false) => self.stood.next(&here, false, &stops).unwrap_or(count - 1),
        };
        let is_round = match at {
            Some(at) if forward => next < at,
            Some(at) => next > at,
            None => false,
        };
        if is_round {
            let viewed = stops.iter().filter(|stop| self.is_viewed(stop)).count();
            let place = if forward { "first" } else { "last" };
            self.notify(
                format!("At the {place} file again. {viewed} of {count} are viewed"),
                None,
                cx,
            );
        }
        self.go_to_stop(&stops[next], !forward, window, cx);
        true
    }

    /// Mark the file as viewed and go to the next one that is not. From
    /// anywhere else this is how one begins.
    pub(super) fn viewed_and_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.stop();
        let stops = match &here {
            Some(here) => self.stops(here, cx),
            None => self.changes_to_view(cx).to_vec(),
        };
        if stops.is_empty() {
            self.notify("There are no changes to view", None, cx);
            return;
        }
        let at = here
            .as_ref()
            .and_then(|here| stops.iter().position(|stop| stop == here));
        let next = (1..=stops.len())
            .map(|step| at.map_or(step - 1, |at| (at + step) % stops.len()))
            .find(|index| Some(*index) != at && !self.is_viewed(&stops[*index]));
        if let Some(at) = at {
            self.view(vec![stops[at].clone()], true, cx);
        }
        match next {
            Some(next) => self.go_to_stop(&stops[next], false, window, cx),
            None => {
                let count = stops.len();
                let said = if count == 1 {
                    "The changed file is viewed".to_string()
                } else {
                    format!("All {count} files are viewed")
                };
                self.notify(said, None, cx);
            }
        }
    }

    pub(super) fn turn_viewed(&mut self, cx: &mut Context<Self>) {
        match self.stop() {
            Some(here) => {
                let on = !self.is_viewed(&here);
                self.view(vec![here], on, cx);
            }
            None => self.notify("Open a changed file to mark it as viewed", None, cx),
        }
    }

    fn go_to_stop(
        &mut self,
        stop: &Stop,
        at_the_end: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match stop {
            Stop::Change { root, staged, name } => {
                let shape = self
                    .active_tab()
                    .and_then(|tab| tab.diff())
                    .map(|diff| diff.shape());
                self.aim_at(root, cx);
                self.show_change(name, *staged, true, window, cx);
                if let Some(id) = self.active_tab().map(|tab| tab.id) {
                    self.look_like(id, shape, at_the_end, cx);
                }
            }
            Stop::Between { tab, name } => {
                self.choose_between(*tab, name, cx);
                self.look_like(*tab, None, at_the_end, cx);
            }
            Stop::Beside { tab, path } => {
                self.open_beside(*tab, path, window, cx);
            }
        }
    }

    // Drawing

    /// "file 3 of 40" with the switch that marks it.
    pub(super) fn review_marks(&self, cx: &mut Context<Self>) -> Option<Div> {
        let progress = self.progress(cx)?;
        let p = palette(cx);
        let mut tip = Cmd::Viewed.hint_as("Until the file changes");
        if let Some(key) = Cmd::ViewedAndOn.key() {
            tip.push_str(&format!(". {key} marks it and goes on to the next one"));
        }
        let mark = chip("review.viewed", "viewed", tip, progress.viewed, cx)
            .on_click(cx.listener(|this, _, _, cx| this.turn_viewed(cx)));
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(super::theme::u(6.))
                .when(progress.count > 1, |row| {
                    row.child(
                        div()
                            .debug_selector(|| "review.at".into())
                            .font_features(tabular_numbers())
                            .text_color(hsla(p.muted))
                            .child(format!("file {} of {}", progress.at, progress.count)),
                    )
                })
                .child(mark),
        )
    }

    /// How many of the changes of the Git section are viewed, once one is.
    pub(super) fn viewed_count(&self, cx: &App) -> Option<(usize, usize)> {
        let is_begun = |repository: &super::project::Repository| {
            let rows = &repository.reviewed.rows;
            !rows.is_empty()
        };
        if !self.repositories().iter().any(is_begun) {
            return None;
        }
        let stops = self.changes_to_view(cx);
        let viewed = stops.iter().filter(|stop| self.is_viewed(stop)).count();
        (viewed > 0).then_some((viewed, stops.len()))
    }
}

/// What the menus call turning the mark round.
pub(super) fn view_label(viewed: bool) -> &'static str {
    if viewed {
        "Mark as not viewed"
    } else {
        "Mark as viewed"
    }
}

/// The mark on the row of a viewed file.
pub(super) fn viewed_mark(cx: &App) -> Svg {
    drawing("check", 12., hsla(palette(cx).muted))
}

/// Where the marks of a comparison of folders are kept: with the first one, by
/// the paths of the others.
pub(super) fn beside(sides: &[PathBuf]) -> Option<(PathBuf, String)> {
    let (first, others) = sides.split_first()?;
    let others: Vec<String> = others
        .iter()
        .map(|side| side.display().to_string())
        .collect();
    Some((first.clone(), others.join("|")))
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn a_file_that_is_gone_leaves_its_place() {
        let stop = |name: &str| Stop::Between {
            tab: 1,
            name: name.into(),
        };
        let stops = |names: &[&str]| names.iter().map(|name| stop(name)).collect::<Vec<_>>();
        let stood = Stood::default();
        assert_eq!(stood.next(&stop("c"), true, &stops(&["a"])), None);
        stood.at(&stop("c"), || stops(&["b", "a", "c", "e", "d"]));
        stood.at(&stop("c"), || unreachable!("it is known"));
        let left = stops(&["b", "a", "d"]);
        assert_eq!(stood.next(&stop("c"), true, &left), Some(2));
        assert_eq!(stood.next(&stop("c"), false, &left), Some(1));
        assert_eq!(stood.next(&stop("c"), true, &stops(&["a"])), None);
        assert_eq!(stood.next(&stop("a"), true, &left), None, "another file");
    }

    #[test]
    fn marks_of_folders_are_kept_by_all_of_their_sides() {
        let sides = ["left", "right", "base"].map(PathBuf::from);
        let (first, others) = super::beside(&sides).unwrap();
        assert_eq!((first, others.as_str()), ("left".into(), "right|base"));
        assert_eq!(super::beside(&[]), None);
    }
}

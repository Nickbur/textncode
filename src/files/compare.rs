//! Two or three folders compared row by row (spec 18.2 and 18.5): what each
//! side has under a name, and whether the files there are alike. Nothing here
//! knows a window; the reading runs beside it.

use super::disk::WHOLE;
use super::relative;
use super::search::globs;
use crate::text::encoding::{self, Charset};
use crate::text::sameness::Lenient;
use globset::GlobSet;
use ignore::WalkBuilder;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The sides by their place: a comparison of three has the base last.
pub const LEFT: usize = 0;
pub const RIGHT: usize = 1;
pub const BASE: usize = 2;

/// Past this size two files are only compared byte by byte.
const READ_WHOLE: u64 = 64 * 1024 * 1024;
/// File systems keep times as coarse as two seconds.
const SAME_TIME: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
}

/// What one side has under a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Present {
    pub kind: Kind,
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// `.gitignore` or the list of the settings leaves it out.
    pub left_out: bool,
    /// It couldn't be read: what a folder holds is not known, so nothing in it
    /// is copied or deleted for the other side.
    pub unreadable: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// Not decided yet.
    #[default]
    Pending,
    Same,
    Different,
    /// Only this side has it, of two.
    Only(usize),
    Unreadable(String),
    /// Of three: which sides changed the base, whether they did the same,
    /// and whether what they did merges without a conflict, which it always
    /// does when one side changed nothing.
    Changed {
        left: bool,
        right: bool,
        alike: bool,
        merges: bool,
    },
}

impl State {
    pub fn is_difference(&self) -> bool {
        !matches!(self, State::Pending | State::Same)
    }

    /// Both sides changed the same lines of the base in different ways.
    pub fn is_conflict(&self) -> bool {
        matches!(self, State::Changed { merges: false, .. })
    }
}

/// One name, on every side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// From the roots, with `/`; empty for the roots themselves.
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub sides: Vec<Option<Present>>,
    pub state: State,
}

impl Item {
    pub fn is_folder(&self) -> bool {
        self.sides
            .iter()
            .flatten()
            .any(|side| side.kind == Kind::Folder)
    }

    pub fn is_left_out(&self) -> bool {
        self.sides.iter().flatten().any(|side| side.left_out)
    }

    pub fn is_unreadable(&self) -> bool {
        self.sides.iter().flatten().any(|side| side.unreadable)
    }

    /// Files on some side whose state is not known yet.
    fn waits(&self) -> bool {
        self.state == State::Pending && !self.is_left_out() && !self.path.is_empty()
    }
}

/// A patch of two folders, with what it doesn't hold.
#[derive(Debug, Default)]
pub struct Patch {
    pub bytes: Vec<u8>,
    /// Files too large to be read whole.
    pub large: Vec<String>,
    /// Files that couldn't be read: such a patch is not written.
    pub unread: Vec<String>,
}

/// How files of the same name are told apart.
#[derive(Clone, Debug)]
pub struct Likeness {
    /// By size and time, without reading them.
    pub quick: bool,
    pub lenient: Lenient,
}

/// What is not compared.
#[derive(Clone, Debug, Default)]
pub struct Leaving {
    /// The list of the settings, as patterns of the search.
    pub list: String,
    /// Show it faded instead of leaving it out.
    pub show: bool,
}

/// A row of the view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub item: usize,
    pub depth: usize,
    pub opens: bool,
    pub open: bool,
    pub state: State,
    pub left_out: bool,
}

/// What the header counts: files, never folders.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub different: usize,
    pub only: [usize; 2],
    pub changed: [usize; 2],
    pub conflicts: usize,
    pub pending: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Compared {
    pub sides: Vec<PathBuf>,
    pub items: Vec<Item>,
    children: Vec<Vec<usize>>,
    index: HashMap<String, usize>,
}

impl Compared {
    /// Nothing read yet.
    pub fn empty(sides: &[PathBuf]) -> Compared {
        Compared {
            sides: sides.to_vec(),
            ..Compared::default()
        }
    }

    /// What every side has, read now; the files are not compared yet.
    pub fn list(sides: &[PathBuf], leaving: &Leaving) -> Compared {
        let list = globs(&leaving.list).ok().flatten();
        let mut found: HashMap<String, Vec<Option<Present>>> = HashMap::new();
        for (side, root) in sides.iter().enumerate() {
            for (path, present) in walk(root, list.as_ref(), leaving.show) {
                found.entry(path).or_insert_with(|| vec![None; sides.len()])[side] = Some(present);
            }
        }
        let roots: Vec<Option<Present>> = sides
            .iter()
            .map(|root| {
                root.is_dir().then(|| Present {
                    kind: Kind::Folder,
                    size: 0,
                    modified: None,
                    left_out: false,
                    unreadable: std::fs::read_dir(root).is_err(),
                })
            })
            .collect();
        let mut compared = Compared {
            sides: sides.to_vec(),
            items: vec![Item {
                path: String::new(),
                name: String::new(),
                depth: 0,
                state: unreadable_state(&roots),
                sides: roots,
            }],
            index: HashMap::from([(String::new(), 0)]),
            ..Compared::default()
        };
        let mut paths: Vec<String> = found.keys().cloned().collect();
        // A folder comes before what it holds.
        paths.sort_by_cached_key(|path| (path.split('/').count(), path.clone()));
        for path in paths {
            let sides = found.remove(&path).unwrap_or_default();
            compared.add(path, sides);
        }
        // What stands in a folder that a side couldn't read is not known.
        for item in 1..compared.items.len() {
            if compared.items[item].state == State::Pending && compared.in_unreadable(item) {
                compared.items[item].state = State::Unreadable("its folder can't be read".into());
            }
        }
        compared.children = vec![Vec::new(); compared.items.len()];
        for (index, item) in compared.items.iter().enumerate().skip(1) {
            let parent = item.path.rsplit_once('/').map_or("", |(parent, _)| parent);
            if let Some(parent) = compared.index.get(parent) {
                compared.children[*parent].push(index);
            }
        }
        let items = &compared.items;
        for children in &mut compared.children {
            children.sort_by_cached_key(|child| {
                let item = &items[*child];
                (!item.is_folder(), item.name.to_lowercase())
            });
        }
        compared
    }

    fn add(&mut self, path: String, sides: Vec<Option<Present>>) {
        let name = path.rsplit('/').next().unwrap_or_default().to_string();
        let depth = path.split('/').count();
        self.index.insert(path.clone(), self.items.len());
        let state = unreadable_state(&sides);
        self.items.push(Item {
            path,
            name,
            depth,
            sides,
            state,
        });
    }

    pub fn find(&self, path: &str) -> Option<usize> {
        self.index.get(path).copied()
    }

    /// Where a side keeps an item.
    pub fn path_of(&self, item: usize, side: usize) -> PathBuf {
        let path = &self.items[item].path;
        if path.is_empty() {
            return self.sides[side].clone();
        }
        path.split('/')
            .fold(self.sides[side].clone(), |path, part| path.join(part))
    }

    /// The items whose files are still to be read, in order.
    pub fn waiting(&self) -> Vec<usize> {
        (0..self.items.len())
            .filter(|item| self.items[*item].waits())
            .collect()
    }

    /// Decide what an item is, reading its files when that is needed.
    pub fn judge(&self, item: usize, likeness: &Likeness) -> State {
        let sides = &self.items[item].sides;
        let differs = |a: usize, b: usize| -> io::Result<bool> {
            match (&sides[a], &sides[b]) {
                (None, None) => Ok(false),
                (Some(x), Some(y)) if x.kind == y.kind && x.kind == Kind::Folder => Ok(false),
                (Some(x), Some(y)) if x.kind == y.kind => {
                    let paths = (self.path_of(item, a), self.path_of(item, b));
                    equal((&paths.0, x), (&paths.1, y), likeness).map(|same| !same)
                }
                _ => Ok(true),
            }
        };
        let judged = if sides.len() > BASE {
            (|| {
                let left = differs(LEFT, BASE)?;
                let right = differs(RIGHT, BASE)?;
                let alike = !differs(LEFT, RIGHT)?;
                let merges = !(left && right && !alike) || self.merges(item);
                Ok(if left || right {
                    State::Changed {
                        left,
                        right,
                        alike,
                        merges,
                    }
                } else {
                    State::Same
                })
            })()
        } else {
            match (&sides[LEFT], &sides[RIGHT]) {
                (Some(_), None) => Ok(State::Only(LEFT)),
                (None, Some(_)) => Ok(State::Only(RIGHT)),
                _ => differs(LEFT, RIGHT).map(|differs| {
                    if differs {
                        State::Different
                    } else {
                        State::Same
                    }
                }),
            }
        };
        judged.unwrap_or_else(|e| State::Unreadable(super::disk::reason(&e)))
    }

    /// What was decided before stays for every item that is as it was on
    /// every side.
    pub fn keep_known(&mut self, before: &Compared) {
        for item in &mut self.items {
            if let Some(old) = before.find(&item.path).map(|old| &before.items[old])
                && old.sides.len() == item.sides.len()
                && old
                    .sides
                    .iter()
                    .zip(&item.sides)
                    .all(|(a, b)| unchanged(a, b))
                && !(old.state.is_difference() && look_alike(&item.sides))
            {
                item.state = old.state.clone();
            }
        }
    }

    /// The state of every item, a folder's from what it holds: different when
    /// anything inside is.
    pub fn states(&self) -> Vec<State> {
        let mut states: Vec<Option<State>> = vec![None; self.items.len()];
        self.state_of(0, &mut states);
        states.into_iter().map(Option::unwrap_or_default).collect()
    }

    fn state_of(&self, item: usize, states: &mut Vec<Option<State>>) -> State {
        let own = &self.items[item];
        let is_whole = own
            .sides
            .iter()
            .all(|side| side.as_ref().is_some_and(|side| side.kind == Kind::Folder));
        let mut inside = Vec::new();
        for child in &self.children[item] {
            let state = self.state_of(*child, states);
            if !self.items[*child].is_left_out() {
                inside.push(state);
            }
        }
        let state = if own.is_folder() && is_whole && !own.is_unreadable() {
            gathered(&inside, own.sides.len() > BASE)
        } else {
            own.state.clone()
        };
        states[item] = Some(state.clone());
        state
    }

    /// The rows on the screen: the open folders show what they hold, and
    /// `shows` says which states are wanted.
    pub fn rows(
        &self,
        states: &[State],
        open: &HashSet<String>,
        shows: &dyn Fn(&State) -> bool,
    ) -> Vec<Row> {
        let mut rows = Vec::new();
        // Nothing is read yet, or the states are behind the items.
        if !self.children.is_empty() && states.len() == self.items.len() {
            self.add_rows(0, states, open, shows, &mut rows);
        }
        rows
    }

    fn add_rows(
        &self,
        item: usize,
        states: &[State],
        open: &HashSet<String>,
        shows: &dyn Fn(&State) -> bool,
        rows: &mut Vec<Row>,
    ) {
        for child in &self.children[item] {
            let own = &self.items[*child];
            let state = &states[*child];
            if !shows(state) {
                continue;
            }
            let opens = own.is_folder() && !self.children[*child].is_empty();
            let is_open = opens && open.contains(&own.path);
            rows.push(Row {
                item: *child,
                depth: own.depth - 1,
                opens,
                open: is_open,
                state: state.clone(),
                left_out: own.is_left_out(),
            });
            if is_open {
                self.add_rows(*child, states, open, shows, rows);
            }
        }
    }

    pub fn counts(&self, states: &[State]) -> Counts {
        let mut counts = Counts::default();
        let files =
            self.items.iter().zip(states).filter(|(item, _)| {
                !item.is_folder() && !item.is_left_out() && !item.path.is_empty()
            });
        for (_, state) in files {
            match state {
                State::Pending => counts.pending += 1,
                State::Different | State::Unreadable(_) => counts.different += 1,
                State::Only(side) => counts.only[(*side).min(1)] += 1,
                State::Changed { left, right, .. } => {
                    if state.is_conflict() {
                        counts.conflicts += 1;
                    } else {
                        counts.changed[0] += usize::from(*left);
                        counts.changed[1] += usize::from(*right);
                    }
                }
                State::Same => {}
            }
        }
        counts
    }

    /// Whether two sides differ at an item, as far as it was decided; not yet
    /// decided counts as different.
    pub fn differs(&self, item: usize, states: &[State], a: usize, b: usize) -> bool {
        let sides = &self.items[item].sides;
        if sides[a].as_ref().map(|side| side.kind) != sides[b].as_ref().map(|side| side.kind) {
            return true;
        }
        match &states[item] {
            State::Same => false,
            State::Changed {
                left, right, alike, ..
            } => match (a.min(b), a.max(b)) {
                (LEFT, RIGHT) => !alike,
                (LEFT, BASE) => *left,
                _ => *right,
            },
            _ => true,
        }
    }

    /// The items whose place on `to` copying from `from` fills: a folder that
    /// both sides have is gone through, one that `to` lacks is copied whole.
    pub fn copying(&self, items: &[usize], states: &[State], from: usize, to: usize) -> Vec<usize> {
        let mut plan = Vec::new();
        for item in items {
            self.copy_into(*item, states, from, to, &mut plan);
        }
        plan.sort_unstable();
        plan.dedup();
        // What a folder that is copied whole holds goes with it.
        let whole: HashSet<&str> = plan
            .iter()
            .map(|item| self.items[*item].path.as_str())
            .collect();
        plan.retain(|item| {
            let path = &self.items[*item].path;
            !path
                .match_indices('/')
                .any(|(at, _)| whole.contains(&path[..at]))
        });
        plan
    }

    fn copy_into(
        &self,
        item: usize,
        states: &[State],
        from: usize,
        to: usize,
        plan: &mut Vec<usize>,
    ) {
        let own = &self.items[item];
        if (own.is_left_out() && !own.path.is_empty()) || self.in_unreadable(item) {
            return;
        }
        match (&own.sides[from], &own.sides[to]) {
            (None, _) => {}
            (Some(a), Some(b)) if a.kind == Kind::Folder && b.kind == Kind::Folder => {
                for child in &self.children[item] {
                    self.copy_into(*child, states, from, to, plan);
                }
            }
            _ if self.differs(item, states, from, to) && !own.path.is_empty() => plan.push(item),
            _ => {}
        }
    }

    /// What makes `to` like `from` under these items: what to copy, and what
    /// `to` alone has, to delete.
    pub fn alike(
        &self,
        items: &[usize],
        states: &[State],
        from: usize,
        to: usize,
    ) -> (Vec<usize>, Vec<usize>) {
        let copy = self.copying(items, states, from, to);
        let mut delete = Vec::new();
        for item in items {
            self.extra(*item, from, to, &mut delete);
        }
        delete.sort_unstable();
        delete.dedup();
        (copy, delete)
    }

    fn extra(&self, item: usize, from: usize, to: usize, delete: &mut Vec<usize>) {
        let own = &self.items[item];
        if (own.is_left_out() && !own.path.is_empty()) || self.in_unreadable(item) {
            return;
        }
        match (&own.sides[from], &own.sides[to]) {
            (None, Some(_)) if !own.path.is_empty() => delete.push(item),
            (Some(a), Some(b)) if a.kind == Kind::Folder && b.kind == Kind::Folder => {
                for child in &self.children[item] {
                    self.extra(*child, from, to, delete);
                }
            }
            _ => {}
        }
    }

    /// The files that differ, in the order of the rows when every folder is
    /// open.
    pub fn differences(&self, states: &[State]) -> Vec<usize> {
        let mut found = Vec::new();
        self.add_differences(0, states, &mut found);
        found
    }

    fn add_differences(&self, item: usize, states: &[State], found: &mut Vec<usize>) {
        for child in &self.children[item] {
            let own = &self.items[*child];
            if !own.is_folder() && !own.is_left_out() && states[*child].is_difference() {
                found.push(*child);
            }
            self.add_differences(*child, states, found);
        }
    }

    /// Every file that differs, as one patch from the left to the right
    /// (spec 18.6), byte for byte as the files are. A file that is not text is
    /// only named; one above [`WHOLE`] is not read and is left out.
    pub fn patch(&self, states: &[State]) -> Patch {
        let mut patch = Patch::default();
        for item in self.differences(states) {
            let path = &self.items[item].path;
            let file = |side: usize| {
                let present = self.items[item].sides[side].as_ref();
                present.filter(|present| present.kind == Kind::File)
            };
            if [LEFT, RIGHT]
                .into_iter()
                .filter_map(file)
                .any(|present| present.size > WHOLE)
            {
                patch.large.push(path.clone());
                continue;
            }
            let read = |side: usize| {
                file(side)
                    .map(|_| std::fs::read(self.path_of(item, side)))
                    .transpose()
            };
            let (Ok(old), Ok(new)) = (read(LEFT), read(RIGHT)) else {
                patch.unread.push(path.clone());
                continue;
            };
            let is_text = |bytes: &Option<Vec<u8>>| {
                bytes
                    .as_ref()
                    .is_none_or(|bytes| !encoding::is_binary(bytes))
            };
            if is_text(&old) && is_text(&new) {
                let diff = crate::git::diff::patch_bytes(path, old.as_deref(), new.as_deref(), 3);
                patch.bytes.extend(diff);
            } else {
                let named = format!("Binary files a/{path} and b/{path} differ\n");
                patch.bytes.extend(named.as_bytes());
            }
        }
        patch
    }

    /// What happened to an item of three against the base, in a few words
    /// (spec 18.5).
    pub fn happened(&self, item: usize, state: &State) -> Option<&'static str> {
        let State::Changed { left, right, .. } = *state else {
            return None;
        };
        let sides = &self.items[item].sides;
        let gone = |side: usize| sides[side].is_none();
        Some(if state.is_conflict() {
            "conflict"
        } else if gone(BASE) {
            "added"
        } else if (left && gone(LEFT)) || (right && gone(RIGHT)) {
            "deleted"
        } else if left && right {
            "both changed"
        } else if left {
            "left changed"
        } else {
            "right changed"
        })
    }

    /// Whether the changes of both sides to the file of an item merge without
    /// a conflict: they touch different lines of the base.
    fn merges(&self, item: usize) -> bool {
        let text = |side: usize| -> Option<String> {
            let present = self.items[item].sides[side].as_ref()?;
            if present.kind != Kind::File || present.size > READ_WHOLE {
                return None;
            }
            let bytes = std::fs::read(self.path_of(item, side)).ok()?;
            (!encoding::is_binary(&bytes)).then(|| encoding::decode(&bytes, Charset::UTF8).text)
        };
        let (Some(base), Some(left), Some(right)) = (text(BASE), text(LEFT), text(RIGHT)) else {
            return false;
        };
        let names = crate::text::three::Names {
            left: "left",
            base: "base",
            right: "right",
        };
        crate::text::three::merged(&base, &left, &right, &names).1 == 0
    }

    /// Whether an item, or a folder above it, couldn't be read on some side:
    /// what is there is not known.
    fn in_unreadable(&self, item: usize) -> bool {
        self.items[item].is_unreadable()
            || self
                .above(item)
                .iter()
                .filter_map(|folder| self.find(folder))
                .any(|folder| self.items[folder].is_unreadable())
    }

    /// The folders above an item, the outermost first.
    pub fn above(&self, item: usize) -> Vec<String> {
        let path = &self.items[item].path;
        path.match_indices('/')
            .map(|(at, _)| path[..at].to_string())
            .collect()
    }
}

/// Whether two sides have a file of one size and one time. A copy takes the
/// time along, so copying one of them over the other leaves no trace but the
/// contents.
fn look_alike(sides: &[Option<Present>]) -> bool {
    let files = || {
        sides
            .iter()
            .flatten()
            .filter(|side| side.kind == Kind::File)
            .map(|side| (side.size, side.modified))
    };
    files()
        .enumerate()
        .any(|(at, file)| files().skip(at + 1).any(|other| other == file))
}

/// Whether a side has what it had. NTFS writes the time of a folder late, after
/// a file in it changed, so a folder is only its kind.
fn unchanged(before: &Option<Present>, now: &Option<Present>) -> bool {
    match (before, now) {
        (Some(before), Some(now)) if before.kind == Kind::Folder => {
            now.kind == Kind::Folder && before.left_out == now.left_out
        }
        (before, now) => before == now,
    }
}

/// The state of a folder that every side has, from what it holds.
fn gathered(inside: &[State], is_three: bool) -> State {
    if is_three {
        let changed = inside.iter().filter_map(|state| match state {
            State::Changed {
                left,
                right,
                alike,
                merges,
            } => Some((*left, *right, *alike, *merges)),
            _ => None,
        });
        // A folder is a conflict only when a file in it is one.
        let (left, right, alike, merges) = changed.fold((false, false, true, true), |all, one| {
            (
                all.0 || one.0,
                all.1 || one.1,
                all.2 && one.2,
                all.3 && one.3,
            )
        });
        if left || right {
            return State::Changed {
                left,
                right,
                alike,
                merges,
            };
        }
    } else if inside.iter().any(State::is_difference) {
        return State::Different;
    }
    if inside.contains(&State::Pending) {
        State::Pending
    } else {
        State::Same
    }
}

/// What a side holds, with what is left out faded when it is to be shown.
fn walk(root: &Path, list: Option<&GlobSet>, show: bool) -> Vec<(String, Present)> {
    let kept = walk_with(root, true, list);
    if !show {
        return kept;
    }
    let known: HashSet<String> = kept.into_iter().map(|(path, _)| path).collect();
    walk_with(root, false, None)
        .into_iter()
        .map(|(path, mut present)| {
            present.left_out = !known.contains(&path);
            (path, present)
        })
        .collect()
}

fn walk_with(root: &Path, rules: bool, list: Option<&GlobSet>) -> Vec<(String, Present)> {
    let is_in_repository = root.ancestors().any(|folder| folder.join(".git").exists());
    let list = list.cloned();
    let top = root.to_path_buf();
    let mut walker = WalkBuilder::new(root);
    walker
        .standard_filters(rules)
        .require_git(false)
        .parents(rules && is_in_repository)
        .hidden(false)
        .filter_entry(move |entry| {
            let is_listed = list
                .as_ref()
                .is_some_and(|list| list.is_match(relative(&top, entry.path())));
            entry.file_name() != ".git" && !is_listed
        });
    let (mut found, mut failed) = (Vec::new(), HashSet::new());
    for entry in walker.build() {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                if let Some(path) = e.io_error().and(failed_at(&e)) {
                    failed.insert(relative(root, path));
                }
                continue;
            }
        };
        let path = relative(root, entry.path());
        match entry.metadata() {
            _ if entry.depth() == 0 => {}
            Ok(meta) => found.push((
                path,
                Present {
                    kind: if meta.is_dir() {
                        Kind::Folder
                    } else {
                        Kind::File
                    },
                    size: if meta.is_dir() { 0 } else { meta.len() },
                    modified: meta.modified().ok(),
                    left_out: false,
                    unreadable: false,
                },
            )),
            Err(_) => {
                failed.insert(path);
            }
        }
    }
    for (path, present) in &mut found {
        present.unreadable = failed.remove(path.as_str());
    }
    // The root is the comparison's own; what was not listed at all is now.
    failed.remove("");
    found.extend(failed.into_iter().map(|path| {
        let is_dir = root
            .join(&path)
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_dir());
        let present = Present {
            kind: if is_dir { Kind::Folder } else { Kind::File },
            size: 0,
            modified: None,
            left_out: false,
            unreadable: true,
        };
        (path, present)
    }));
    found
}

/// Unreadable on some side, or not decided yet.
fn unreadable_state(sides: &[Option<Present>]) -> State {
    if sides.iter().flatten().any(|side| side.unreadable) {
        State::Unreadable("it can't be read".into())
    } else {
        State::Pending
    }
}

/// The place a walk couldn't read.
fn failed_at(error: &ignore::Error) -> Option<&Path> {
    match error {
        ignore::Error::WithPath { path, .. } => Some(path),
        ignore::Error::WithDepth { err, .. } | ignore::Error::WithLineNumber { err, .. } => {
            failed_at(err)
        }
        _ => None,
    }
}

/// Whether two files are alike for this comparison.
fn equal(
    (a, a_is): (&Path, &Present),
    (b, b_is): (&Path, &Present),
    likeness: &Likeness,
) -> io::Result<bool> {
    if likeness.quick {
        let close = match (a_is.modified, b_is.modified) {
            (Some(x), Some(y)) => x.max(y).duration_since(x.min(y)).unwrap_or_default() < SAME_TIME,
            (x, y) => x == y,
        };
        return Ok(a_is.size == b_is.size && close);
    }
    if a_is.size == b_is.size && same_bytes(a, b)? {
        return Ok(true);
    }
    let lenient = &likeness.lenient;
    if !lenient.is_lenient() || a_is.size.max(b_is.size) > READ_WHOLE {
        return Ok(false);
    }
    let (x, y) = (std::fs::read(a)?, std::fs::read(b)?);
    if encoding::is_binary(&x) || encoding::is_binary(&y) {
        return Ok(false);
    }
    let (x, y) = (
        encoding::decode(&x, Charset::UTF8),
        encoding::decode(&y, Charset::UTF8),
    );
    let same_coding = x.format.charset == y.format.charset && x.format.mark == y.format.mark;
    if !lenient.rules.endings && !same_coding {
        return Ok(false);
    }
    Ok(lenient.same(&x.text, &y.text))
}

/// Byte by byte, a piece at a time.
fn same_bytes(a: &Path, b: &Path) -> io::Result<bool> {
    const PIECE: usize = 64 * 1024;
    let (mut a, mut b) = (File::open(a)?, File::open(b)?);
    let (mut x, mut y) = (vec![0; PIECE], vec![0; PIECE]);
    loop {
        let read = read_full(&mut a, &mut x)?;
        if read != read_full(&mut b, &mut y)? || x[..read] != y[..read] {
            return Ok(false);
        }
        if read < PIECE {
            return Ok(true);
        }
    }
}

/// As much as fits, unless the file ends first.
fn read_full(file: &mut File, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..])? {
            0 => break,
            read => filled += read,
        }
    }
    Ok(filled)
}

#[cfg(test)]
impl Compared {
    pub fn children(&self, item: usize) -> &[usize] {
        &self.children[item]
    }

    /// Every item judged, one after the other, while `go_on` agrees; it hears
    /// how many of how many are done.
    pub fn judge_all(&mut self, likeness: &Likeness, go_on: &mut dyn FnMut(usize, usize) -> bool) {
        let waiting = self.waiting();
        let total = waiting.len();
        for (done, item) in waiting.into_iter().enumerate() {
            if !go_on(done, total) {
                return;
            }
            self.items[item].state = self.judge(item, likeness);
        }
    }

    /// The items inside a folder, all the way down, without it.
    pub fn below(&self, item: usize) -> Vec<usize> {
        let mut found = Vec::new();
        for child in &self.children[item] {
            found.push(*child);
            found.extend(self.below(*child));
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    use crate::text::sameness::Leniency;

    fn likeness(quick: bool, rules: Leniency) -> Likeness {
        Likeness {
            quick,
            lenient: Lenient::new(rules, &[]).unwrap(),
        }
    }

    /// The rows of everything, open, with their states.
    fn table(compared: &Compared, shows: &dyn Fn(&State) -> bool) -> Vec<String> {
        let states = compared.states();
        let open: HashSet<String> = compared
            .items
            .iter()
            .map(|item| item.path.clone())
            .collect();
        compared
            .rows(&states, &open, shows)
            .into_iter()
            .map(|row| {
                let item = &compared.items[row.item];
                let mark = if row.left_out { " (left out)" } else { "" };
                format!(
                    "{}{} {:?}{mark}",
                    "  ".repeat(row.depth),
                    item.name,
                    row.state
                )
            })
            .collect()
    }

    fn two(name: &str) -> (Folder, Vec<PathBuf>) {
        let folder = Folder::new(name);
        for (file, text) in [
            ("left/src/main.rs", "fn main() {}\n"),
            ("right/src/main.rs", "fn main() {}\n"),
            ("left/src/tide.rs", "let tide = 4;\n"),
            ("right/src/tide.rs", "let tide = 5;\n"),
            ("left/README.md", "harbor\r\n"),
            ("right/README.md", "harbor\n"),
            ("left/only-left.txt", "l"),
            ("right/docs/only-right.md", "r"),
            ("left/node_modules/x/index.js", "x"),
            ("right/build.log", "log"),
            ("right/.gitignore", "*.log\n"),
            ("left/.gitignore", "*.log\n"),
        ] {
            folder.write(file, text);
        }
        std::fs::create_dir_all(folder.0.join("left/.git")).unwrap();
        folder.write("left/.git/HEAD", "ref");
        let sides = vec![folder.0.join("left"), folder.0.join("right")];
        (folder, sides)
    }

    #[test]
    fn two_folders_are_compared_row_by_row() {
        let (_folder, sides) = two("compare-two");
        let leaving = Leaving {
            list: "node_modules".into(),
            show: false,
        };
        let mut compared = Compared::list(&sides, &leaving);
        let all = |_: &State| true;
        assert!(
            table(&compared, &all)
                .iter()
                .any(|row| row.contains("Pending"))
        );
        let mut heard = Vec::new();
        compared.judge_all(&likeness(false, Leniency::default()), &mut |done, of| {
            heard.push((done, of));
            true
        });
        assert_eq!(heard.len(), 8, "every file and folder, once");
        assert_eq!(
            table(&compared, &all),
            [
                "docs Only(1)",
                "  only-right.md Only(1)",
                "src Different",
                "  main.rs Same",
                "  tide.rs Different",
                ".gitignore Same",
                "only-left.txt Only(0)",
                "README.md Same"
            ]
        );
        let states = compared.states();
        let counts = compared.counts(&states);
        assert_eq!(
            counts,
            Counts {
                different: 1,
                only: [1, 1],
                ..Counts::default()
            }
        );
        // The same rows are hidden at first.
        let differences = table(&compared, &State::is_difference);
        assert!(!differences.iter().any(|row| row.contains("main.rs")));
        let src = compared.find("src").unwrap();
        assert_eq!(compared.below(src).len(), 2);
        assert_eq!(compared.path_of(src, RIGHT), sides[1].join("src"));
        assert_eq!(compared.path_of(0, LEFT), sides[0]);
        assert_eq!(compared.children(0).len(), 5);
    }

    #[test]
    fn what_is_left_out_can_be_shown_faded() {
        let (_folder, sides) = two("compare-left-out");
        let leaving = Leaving {
            list: "node_modules".into(),
            show: true,
        };
        let mut compared = Compared::list(&sides, &leaving);
        compared.judge_all(&likeness(false, Leniency::default()), &mut |_, _| true);
        let rows = table(&compared, &|_| true);
        let is_faded = |name: &str| {
            rows.iter()
                .any(|row| row.trim_start().starts_with(name) && row.ends_with("(left out)"))
        };
        assert!(is_faded("node_modules") && is_faded("index.js") && is_faded("build.log"));
        assert!(
            !rows.iter().any(|row| row.contains(".git ")),
            ".git is never shown"
        );
        let counts = compared.counts(&compared.states());
        assert_eq!(counts.only, [1, 1], "what is left out is not counted");
    }

    #[test]
    fn files_are_alike_by_bytes_by_rules_or_by_size_and_time() {
        let (_folder, sides) = two("compare-alike");
        let leaving = Leaving::default();
        let state = |quick: bool, rules: Leniency, name: &str| {
            let mut compared = Compared::list(&sides, &leaving);
            let item = compared.find(name).unwrap();
            compared.items[item].state = compared.judge(item, &likeness(quick, rules));
            compared.items[item].state.clone()
        };
        let strict = Leniency {
            endings: false,
            ..Leniency::default()
        };
        assert_eq!(state(false, strict.clone(), "README.md"), State::Different);
        assert_eq!(state(false, Leniency::default(), "README.md"), State::Same);
        assert_eq!(state(false, strict, "src/main.rs"), State::Same);
        // Written at the same moment and of one size: alike without reading.
        assert_eq!(state(true, Leniency::default(), "src/tide.rs"), State::Same);
        assert_eq!(
            state(true, Leniency::default(), "README.md"),
            State::Different
        );
        let mut compared = Compared::list(&sides, &leaving);
        let tide = compared.find("src/tide.rs").unwrap();
        std::fs::remove_file(compared.path_of(tide, LEFT)).unwrap();
        compared.items[tide].state = compared.judge(tide, &likeness(false, Leniency::default()));
        assert!(matches!(compared.items[tide].state, State::Unreadable(_)));
    }

    #[test]
    fn what_was_decided_stays_for_what_did_not_change() {
        let (_folder, sides) = two("compare-again");
        let leaving = Leaving::default();
        let mut before = Compared::list(&sides, &leaving);
        before.judge_all(&likeness(false, Leniency::default()), &mut |_, _| true);
        std::fs::write(sides[1].join("src/tide.rs"), "let tide = 4;\n").unwrap();
        let mut now = Compared::list(&sides, &leaving);
        now.keep_known(&before);
        assert_eq!(now.waiting(), [now.find("src/tide.rs").unwrap()]);
        let mut stopped = Compared::list(&sides, &leaving);
        stopped.judge_all(&likeness(false, Leniency::default()), &mut |done, _| {
            done < 2
        });
        // .gitignore and README.md came first; node_modules is not left out here.
        assert_eq!(stopped.counts(&stopped.states()).pending, 5);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_read_says_so_and_nothing_in_it_is_deleted() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = Folder::new("compare-unreadable");
        folder.write("left/sub/a.txt", "a");
        folder.write("right/sub/a.txt", "a");
        folder.write("right/sub/b.txt", "b");
        let locked = folder.0.join("left/sub");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Somebody who may read everything reads it anyway.
        if std::fs::read_dir(&locked).is_ok() {
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
            return;
        }
        let sides = [folder.0.join("left"), folder.0.join("right")];
        let mut compared = Compared::list(&sides, &Leaving::default());
        compared.judge_all(&likeness(false, Leniency::default()), &mut |_, _| true);
        let states = compared.states();
        let sub = compared.find("sub").unwrap();
        assert!(matches!(states[sub], State::Unreadable(_)));
        assert!(compared.items[sub].sides[LEFT].as_ref().unwrap().unreadable);
        let every: Vec<usize> = (0..compared.items.len()).collect();
        let (copy, delete) = compared.alike(&every, &states, LEFT, RIGHT);
        assert!(copy.is_empty() && delete.is_empty(), "{copy:?} {delete:?}");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn copying_goes_through_shared_folders_and_takes_the_rest_whole() {
        let (_folder, sides) = two("compare-plan");
        let mut compared = Compared::list(&sides, &Leaving::default());
        compared.judge_all(&likeness(false, Leniency::default()), &mut |_, _| true);
        let states = compared.states();
        let names = |items: Vec<usize>| -> Vec<String> {
            items
                .into_iter()
                .map(|item| compared.items[item].path.clone())
                .collect()
        };
        assert_eq!(
            names(compared.copying(&[0], &states, LEFT, RIGHT)),
            ["node_modules", "only-left.txt", "src/tide.rs"]
        );
        // build.log is left out by the .gitignore of the right.
        assert_eq!(
            names(compared.copying(&[0], &states, RIGHT, LEFT)),
            ["docs", "src/tide.rs"]
        );
        let (copy, delete) = compared.alike(&[0], &states, LEFT, RIGHT);
        assert_eq!(names(copy).len(), 3);
        assert_eq!(names(delete), ["docs"]);
        let src = compared.find("src").unwrap();
        let (copy, delete) = compared.alike(&[src], &states, RIGHT, LEFT);
        assert_eq!(
            (names(copy), delete.len()),
            (vec!["src/tide.rs".to_string()], 0)
        );
        assert_eq!(
            names(compared.differences(&states)),
            [
                "docs/only-right.md",
                "node_modules/x/index.js",
                "src/tide.rs",
                "only-left.txt"
            ]
        );
        let tide = compared.find("src/tide.rs").unwrap();
        assert_eq!(compared.above(tide), ["src"]);
        let text = |patch: Patch| String::from_utf8(patch.bytes).unwrap();
        let patch = text(compared.patch(&states));
        assert!(patch.contains("diff --git a/src/tide.rs b/src/tide.rs"));
        assert!(patch.contains("-let tide = 4;\n+let tide = 5;"));
        assert!(patch.contains("--- /dev/null\n+++ b/docs/only-right.md"));
        assert!(
            patch.contains("+++ /dev/null"),
            "only on the left is deleted"
        );
        std::fs::write(
            compared.path_of(tide, LEFT),
            b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01",
        )
        .unwrap();
        assert!(
            text(compared.patch(&states))
                .contains("Binary files a/src/tide.rs and b/src/tide.rs differ")
        );
        assert!(compared.differs(tide, &states, LEFT, RIGHT));
    }

    #[test]
    fn a_patch_keeps_the_bytes_of_the_files_and_git_applies_it() {
        let folder = Folder::new("compare-patch-bytes");
        // Windows-1251 with the line endings of Windows.
        let old: &[u8] = b"\xef\xe5\xf0\xe2\xe0\r\ntwo\r\nthree\r\n";
        let new: &[u8] = b"\xef\xe5\xf0\xe2\xe0\r\n2\r\nthree\r\n";
        for (side, bytes) in [("left", old), ("right", new)] {
            std::fs::create_dir_all(folder.0.join(side)).unwrap();
            std::fs::write(folder.0.join(side).join("a.txt"), bytes).unwrap();
        }
        let sides = [folder.0.join("left"), folder.0.join("right")];
        let mut compared = Compared::list(&sides, &Leaving::default());
        compared.judge_all(&likeness(false, Leniency::default()), &mut |_, _| true);
        let patch = compared.patch(&compared.states());
        assert!(patch.large.is_empty() && patch.unread.is_empty());
        let wanted: &[u8] = b" \xef\xe5\xf0\xe2\xe0\r\n-two\r\n+2\r\n";
        assert!(patch.bytes.windows(wanted.len()).any(|part| part == wanted));
        std::fs::write(folder.0.join("changes.patch"), &patch.bytes).unwrap();
        crate::testing::git(&sides[LEFT], &["apply", "../changes.patch"]);
        assert_eq!(std::fs::read(sides[LEFT].join("a.txt")).unwrap(), new);
    }

    #[test]
    fn a_patch_leaves_out_what_is_too_large_and_names_what_cannot_be_read() {
        let folder = Folder::new("compare-patch-out");
        folder.write("left/small.txt", "a\n");
        folder.write("right/small.txt", "b\n");
        folder.write("left/big.log", "");
        folder.write("right/big.log", "");
        // A file of 33 MB that takes no room on the disk.
        let big = std::fs::File::options()
            .write(true)
            .open(folder.0.join("right/big.log"))
            .unwrap();
        big.set_len(WHOLE + 1024 * 1024).unwrap();
        let sides = [folder.0.join("left"), folder.0.join("right")];
        let mut compared = Compared::list(&sides, &Leaving::default());
        compared.judge_all(&likeness(false, Leniency::default()), &mut |_, _| true);
        let states = compared.states();
        let patch = compared.patch(&states);
        assert_eq!(patch.large, ["big.log"]);
        assert!(String::from_utf8_lossy(&patch.bytes).contains("-a\n+b\n"));
        std::fs::remove_file(folder.0.join("left/small.txt")).unwrap();
        std::fs::create_dir(folder.0.join("left/small.txt")).unwrap();
        assert_eq!(compared.patch(&states).unread, ["small.txt"]);
    }

    #[test]
    fn a_copy_that_keeps_size_and_time_is_noticed() {
        let folder = Folder::new("compare-same-time");
        let left = folder.write("left/tide.rs", "let tide = 4;\n");
        let right = folder.write("right/tide.rs", "let tide = 5;\n");
        // As in two folders from one archive.
        let time = SystemTime::now() - Duration::from_secs(3600);
        let date = |path: &Path| {
            let file = File::options().write(true).open(path).unwrap();
            file.set_modified(time).unwrap();
        };
        date(&left);
        date(&right);
        let sides = [folder.0.join("left"), folder.0.join("right")];
        let by_bytes = likeness(false, Leniency::default());
        let mut before = Compared::list(&sides, &Leaving::default());
        before.judge_all(&by_bytes, &mut |_, _| true);
        let tide = before.find("tide.rs").unwrap();
        assert_eq!(before.items[tide].state, State::Different);
        // Copying takes the time along, so the right file looks untouched.
        std::fs::copy(&left, &right).unwrap();
        date(&right);
        let mut now = Compared::list(&sides, &Leaving::default());
        now.keep_known(&before);
        now.judge_all(&by_bytes, &mut |_, _| true);
        assert_eq!(now.items[tide].state, State::Same);
    }

    #[test]
    fn three_folders_are_told_against_the_base() {
        let folder = Folder::new("compare-three");
        for (file, text) in [
            ("base/same.rs", "a"),
            ("left/same.rs", "a"),
            ("right/same.rs", "a"),
            ("base/left.rs", "a"),
            ("left/left.rs", "b"),
            ("right/left.rs", "a"),
            ("base/both.rs", "a"),
            ("left/both.rs", "b"),
            ("right/both.rs", "c"),
            ("base/alike.rs", "a"),
            ("left/alike.rs", "b"),
            ("right/alike.rs", "b"),
            ("left/new/added.rs", "n"),
            ("base/gone.rs", "g"),
            ("left/gone.rs", "g"),
            ("base/theirs.rs", "a"),
            ("left/theirs.rs", "a"),
            ("right/theirs.rs", "t"),
            // Both changed, but other lines: it merges.
            ("base/apart.rs", "fee\nberth\npier\n"),
            ("left/apart.rs", "fee 12\nberth\npier\n"),
            ("right/apart.rs", "fee\nberth\npier 9\n"),
            ("base/deep/x.rs", "a"),
            ("left/deep/x.rs", "b"),
            ("right/deep/x.rs", "c"),
        ] {
            folder.write(file, text);
        }
        std::fs::create_dir_all(folder.0.join("right/new")).unwrap();
        std::fs::create_dir_all(folder.0.join("base/new")).unwrap();
        let sides: Vec<PathBuf> = ["left", "right", "base"]
            .map(|side| folder.0.join(side))
            .into();
        let mut compared = Compared::list(&sides, &Leaving::default());
        compared.judge_all(&likeness(false, Leniency::default()), &mut |_, _| true);
        let changed = |left, right, alike, merges| {
            let state = State::Changed {
                left,
                right,
                alike,
                merges,
            };
            format!("{state:?}")
        };
        assert_eq!(
            table(&compared, &|_| true),
            [
                format!("deep {}", changed(true, true, false, false)),
                format!("  x.rs {}", changed(true, true, false, false)),
                format!("new {}", changed(true, false, false, true)),
                format!("  added.rs {}", changed(true, false, false, true)),
                format!("alike.rs {}", changed(true, true, true, true)),
                format!("apart.rs {}", changed(true, true, false, true)),
                format!("both.rs {}", changed(true, true, false, false)),
                format!("gone.rs {}", changed(false, true, false, true)),
                format!("left.rs {}", changed(true, false, false, true)),
                "same.rs Same".to_string(),
                format!("theirs.rs {}", changed(false, true, false, true)),
            ]
        );
        let states = compared.states();
        let counts = compared.counts(&states);
        assert_eq!((counts.changed, counts.conflicts), ([4, 4], 2));
        let item = |name: &str| compared.find(name).unwrap();
        let said = |name: &str| compared.happened(item(name), &states[item(name)]);
        for (name, happened) in [
            ("new/added.rs", Some("added")),
            ("new", Some("left changed")),
            ("alike.rs", Some("both changed")),
            ("both.rs", Some("conflict")),
            ("apart.rs", Some("both changed")),
            ("deep", Some("conflict")),
            ("gone.rs", Some("deleted")),
            ("theirs.rs", Some("right changed")),
            ("same.rs", None),
        ] {
            assert_eq!(said(name), happened, "{name}");
        }
        assert!(!compared.differs(item("alike.rs"), &states, LEFT, RIGHT));
        assert!(compared.differs(item("both.rs"), &states, LEFT, RIGHT));
        assert!(compared.differs(item("left.rs"), &states, BASE, LEFT));
        assert!(!compared.differs(item("left.rs"), &states, RIGHT, BASE));
        assert!(!compared.differs(item("same.rs"), &states, LEFT, RIGHT));
    }
}

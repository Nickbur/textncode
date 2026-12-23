//! The two texts of a comparison (spec 8.3): where they are read from, and
//! what differs. Large files are compared in parts and never held in memory.

use super::diff_map::{DiffMap, Tone};
use super::picture_tab::Shown;
use crate::files::disk::{Stamp, WHOLE};
use crate::files::picture::{Kind, Picture};
use crate::git::diff::{self, Change, aligned};
use crate::git::{Git, GitError, overlooking};
use crate::huge::compare;
use crate::huge::document::Text;
use crate::huge::source::Original;
use crate::settings::Settings;
use crate::text::encoding::{self, Charset};
use crate::text::language::{self, Language};
use crate::text::sameness::Overlooked;
use gpui_kit::component::diff::DiffFile;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// Unchanged lines stay around a change; the rest folds.
pub(super) const CONTEXT: usize = 3;

/// More than any file has: the patch carries the whole text, so the folded
/// lines can be opened.
const ALL: usize = 10_000_000;

/// What is compared with what.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// The index with the file, as it is in the editor.
    Working,
    /// The last commit with the index.
    Staged,
    /// Two commits.
    Commits { from: String, to: String },
    /// The file on the disk with a text of a tab.
    Disk { tab: u64, side: usize },
    /// Two files, each with what is typed in its tab (spec CV62).
    Files { old: PathBuf, new: PathBuf },
    /// The file as another branch has it, with the file as it is here.
    Branch { rev: String },
}

/// A text of a comparison before it is looked at.
#[derive(Clone, Default)]
pub(super) enum Side {
    /// There is no such file.
    #[default]
    Nothing,
    Bytes(Vec<u8>),
    /// A large file. Two with the same name are the same text.
    Parts(String, Text),
    /// The commit a submodule stands at.
    Module(String),
}

impl Side {
    pub fn is_nothing(&self) -> bool {
        matches!(self, Side::Nothing)
    }

    /// The same once the whole of a large file was looked through.
    fn finished(self) -> Side {
        match self {
            Side::Parts(name, text) => text
                .finished()
                .map_or(Side::Nothing, |text| Side::Parts(name, text)),
            small => small,
        }
    }

    pub fn is_binary(&self) -> bool {
        match self {
            Side::Nothing | Side::Module(_) => false,
            Side::Bytes(bytes) => encoding::is_binary(bytes),
            Side::Parts(_, text) => {
                let start = text.read(0..text.floor(encoding::PROBE as u64));
                start.contains('\0')
            }
        }
    }

    /// The side as a picture; the reason when it is one nobody can show.
    fn picture(&self, kind: Kind) -> Result<Option<Shown>, &'static str> {
        match self {
            Side::Nothing | Side::Module(_) => Ok(None),
            Side::Bytes(bytes) => {
                let picture = Picture::read(kind, bytes.clone())?;
                Ok(Some(Shown::new(picture)))
            }
            Side::Parts(..) => Err("This picture is too large to show"),
        }
    }

    fn text(self) -> Option<String> {
        match self {
            Side::Nothing => None,
            Side::Bytes(bytes) => Some(match String::from_utf8(bytes) {
                Ok(text) => text,
                // Shown only; staging such a file goes by the whole file.
                Err(e) => encoding::decode(e.as_bytes(), Charset::UTF8).text,
            }),
            Side::Parts(_, text) => Some(text.read(0..text.len())),
            Side::Module(said) => Some(said),
        }
    }

    fn part(self) -> io::Result<Option<(String, Text)>> {
        Ok(match self {
            // No submodule stands beside a large file.
            Side::Nothing | Side::Module(_) => None,
            Side::Bytes(bytes) => {
                let text = unnamed(|path| std::fs::write(path, &bytes))?;
                Some((String::new(), text))
            }
            Side::Parts(name, text) => Some((name, text)),
        })
    }
}

/// Large texts that were read for a comparison. It is done again whenever
/// something in the project changes, and most of the time they did not.
#[derive(Clone, Default)]
pub(super) struct Known(Arc<Mutex<Vec<(String, Text)>>>);

impl Known {
    /// One for each side, and one that is on its way out.
    const KEPT: usize = 3;

    fn texts(&self) -> MutexGuard<'_, Vec<(String, Text)>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn get(&self, name: String, read: impl FnOnce() -> io::Result<Text>) -> Side {
        let known = self.texts().iter().find(|known| known.0 == name).cloned();
        if let Some((name, text)) = known {
            return Side::Parts(name, text);
        }
        match read() {
            Ok(text) => {
                let mut texts = self.texts();
                if texts.len() >= Known::KEPT {
                    texts.remove(0);
                }
                texts.push((name.clone(), text.clone()));
                Side::Parts(name, text)
            }
            Err(e) => {
                log::warn!("a large file can't be compared: {e}");
                Side::Nothing
            }
        }
    }

    /// A file of a commit, or of the index.
    fn in_git(&self, git: &Git, (rev, name): (&str, &str), found: Option<(String, u64)>) -> Side {
        match found {
            Some((id, size)) if size > WHOLE => self.large(git, id),
            _ => match git.file_at(rev, name) {
                Ok(bytes) => Side::Bytes(bytes),
                Err(_) => git.module_at(rev, name).map_or(Side::Nothing, Side::Module),
            },
        }
    }

    fn large(&self, git: &Git, id: String) -> Side {
        self.get(id.clone(), || {
            unnamed(|path| {
                let file = std::fs::File::create(path)?;
                git.write_object(&id, file)
                    .map_err(|error| io::Error::other(error.summary().to_string()))
            })
        })
    }

    fn on_disk(&self, path: &Path) -> Side {
        let Some(stamp) = Stamp::of(path) else {
            let module = path.is_dir().then(|| crate::git::module_on_disk(path));
            return module.flatten().map_or(Side::Nothing, Side::Module);
        };
        if stamp.size <= WHOLE {
            return std::fs::read(path).map_or(Side::Nothing, Side::Bytes);
        }
        let name = format!("{} {stamp:?}", path.display());
        self.get(name, || whole(path))
    }
}

/// A text in a file nobody sees: its name is gone as soon as it is open.
fn unnamed(write: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<Text> {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let number = COUNT.fetch_add(1, Ordering::Relaxed);
    let name = format!("textncode-{}-{number}.text", std::process::id());
    let path = std::env::temp_dir().join(name);
    let text = write(&path).and_then(|()| whole(&path));
    let _ = std::fs::remove_file(&path);
    text
}

/// Open a file and look through all of it.
fn whole(path: &Path) -> io::Result<Text> {
    let original = Original::open(path, None, Charset::UTF8)?;
    Text::new(Arc::new(original), Arc::default()).finished()
}

/// Both sides of a comparison.
#[derive(Default)]
pub(super) struct Sides {
    pub old: Side,
    pub new: Side,
}

impl Sides {
    /// `live` is the text of an open tab, which counts and not the file.
    pub fn read(
        git: Option<&Git>,
        source: &Source,
        (name, old_name): (&str, &str),
        path: Option<&Path>,
        live: Side,
        known: &Known,
    ) -> Sides {
        let live = live.finished();
        let on_disk = || path.map_or(Side::Nothing, |path| known.on_disk(path));
        let now = || {
            if live.is_nothing() {
                on_disk()
            } else {
                live.clone()
            }
        };
        let wanted = match source {
            Source::Working => vec![("", old_name)],
            Source::Staged => vec![("HEAD", old_name), ("", name)],
            Source::Commits { from, to } => vec![(from.as_str(), old_name), (to, name)],
            Source::Branch { rev } => vec![(rev.as_str(), old_name)],
            Source::Disk { .. } | Source::Files { .. } => Vec::new(),
        };
        // The size of a file that is small today says enough about its last
        // version; the others are asked for.
        let is_small = path
            .and_then(Stamp::of)
            .is_some_and(|stamp| stamp.size <= WHOLE);
        let mut found = match git {
            Some(git) if !wanted.is_empty() => {
                let sizes = if is_small && *source == Source::Working {
                    vec![None]
                } else {
                    let names: Vec<String> = wanted
                        .iter()
                        .map(|(rev, name)| format!("{rev}:{name}"))
                        .collect();
                    git.objects(&names)
                };
                let sides = wanted.into_iter().zip(sizes);
                sides
                    .map(|(wanted, size)| known.in_git(git, wanted, size))
                    .collect()
            }
            _ => Vec::new(),
        }
        .into_iter();
        let mut next = || found.next().unwrap_or_default();
        match source {
            Source::Working | Source::Branch { .. } => Sides {
                old: next(),
                new: now(),
            },
            Source::Disk { .. } => Sides {
                old: on_disk(),
                new: live,
            },
            _ => Sides {
                old: next(),
                new: next(),
            },
        }
    }

    /// Two files of the disk, each as its tab would save it.
    pub fn of_files(old: &Path, new: &Path, typed: (Side, Side), known: &Known) -> Sides {
        let side = |path: &Path, typed: Side| match typed.finished() {
            Side::Nothing => known.on_disk(path),
            typed => typed,
        };
        Sides {
            old: side(old, typed.0),
            new: side(new, typed.1),
        }
    }

    /// A version of a file against the file as it is, which may have another
    /// name today.
    pub fn against_now(
        git: Option<&Git>,
        (rev, name): (&str, &str),
        path: &Path,
        live: Side,
        known: &Known,
    ) -> Sides {
        let old = git.map_or(Side::Nothing, |git| {
            let found = git.objects(&[format!("{rev}:{name}")]).remove(0);
            known.in_git(git, (rev, name), found)
        });
        let new = match live.finished() {
            Side::Nothing => known.on_disk(path),
            live => live,
        };
        Sides { old, new }
    }

    /// What tells two large comparisons apart; `None` for small ones, which are
    /// done again each time.
    pub fn name(&self) -> Option<String> {
        let name = |side: &Side| match side {
            Side::Nothing => Some("nothing".to_string()),
            Side::Bytes(_) | Side::Module(_) => None,
            Side::Parts(name, _) => Some(name.clone()),
        };
        let (old, new) = (name(&self.old)?, name(&self.new)?);
        (old != new || old != "nothing").then(|| format!("{old} {new}"))
    }
}

/// How two texts are compared.
#[derive(Clone, Default)]
pub(super) struct Ways {
    /// The languages of files, from the settings.
    pub types: String,
    pub overlook: Overlooked,
}

impl Ways {
    pub fn of(settings: &Settings) -> Ways {
        Ways {
            types: settings.file_types.clone(),
            overlook: settings.overlook,
        }
    }
}

/// What a comparison left out, and what it shows in colors of its own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Hidden {
    pub overlook: Overlooked,
    /// The lines that differ in what was left out.
    pub lines: usize,
    /// For each change whether it only moved.
    pub moved: Vec<bool>,
}

impl Hidden {
    /// What the hidden lines differ in.
    pub fn said(&self) -> &'static str {
        match (self.overlook.spaces, self.overlook.blank) {
            (true, true) => "spaces and blank lines",
            (true, false) => "spaces",
            _ => "blank lines",
        }
    }
}

/// A side as its file has it, for taking single lines of it over.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Raw {
    /// There is no such file.
    #[default]
    Missing,
    /// The bytes are those of the text that is shown.
    Same,
    /// Another encoding, or bytes that mean nothing in it.
    Other(Arc<Vec<u8>>),
}

impl Raw {
    fn of(side: &Side) -> Raw {
        match side {
            Side::Nothing => Raw::Missing,
            Side::Bytes(bytes) if std::str::from_utf8(bytes).is_err() => {
                Raw::Other(Arc::new(bytes.clone()))
            }
            _ => Raw::Same,
        }
    }

    /// The bytes of a side that is shown as `text`; `None` without a file.
    pub fn bytes<'a>(&'a self, text: &'a str) -> Option<&'a [u8]> {
        match self {
            Raw::Missing => None,
            Raw::Same => Some(text.as_bytes()),
            Raw::Other(bytes) => Some(bytes),
        }
    }
}

/// What a comparison has found.
#[derive(Default)]
pub(super) struct Found {
    pub files: Vec<DiffFile>,
    pub changes: Vec<Change>,
    /// Set when something is left out.
    pub hidden: Option<Hidden>,
    /// Both texts, for staging parts of them; empty for large files.
    pub old: Arc<String>,
    pub new: Arc<String>,
    pub raw: [Raw; 2],
    /// How they stand beside each other; large files have none.
    pub map: Option<Arc<DiffMap>>,
    pub is_binary: bool,
    /// Both versions of a picture; an SVG has them besides its texts.
    pub pictures: Option<[Option<Shown>; 2]>,
    /// Why a picture can't be shown.
    pub wrong: Option<&'static str>,
    /// The texts were compared in parts.
    pub is_huge: bool,
    /// A submodule: there is one line, the commit it stands at.
    pub is_module: bool,
    /// Only the first changes are here.
    pub is_cut: bool,
}

impl Found {
    /// Why there is nothing to show.
    pub fn nothing(&self) -> Option<String> {
        if let Some(wrong) = self.wrong {
            return Some(wrong.into());
        }
        if self.is_binary && self.pictures.is_some() {
            return None;
        }
        if self.is_binary {
            return Some("Not a text file".into());
        }
        if !self.files.is_empty() {
            return None;
        }
        Some(match &self.hidden {
            Some(hidden) if hidden.lines > 0 => format!("Only {} differ", hidden.said()),
            _ => "No differences".into(),
        })
    }
}

/// Compare the sides. `told` hears how much of large ones is done, and how much
/// there is; it says whether to go on. `None` when it did not.
pub(super) fn compare(
    name: &str,
    sides: Sides,
    ways: &Ways,
    mut told: impl FnMut(u64, u64) -> bool,
) -> Option<Found> {
    let types = ways.types.as_str();
    let is_binary = sides.old.is_binary() || sides.new.is_binary();
    let both = |kind: Kind| Ok([sides.old.picture(kind)?, sides.new.picture(kind)?]);
    let pictures: Option<Result<[Option<Shown>; 2], &'static str>> = Kind::of(name)
        .filter(|kind| is_binary || *kind == Kind::Svg)
        .map(both);
    if is_binary {
        let (pictures, wrong) = match pictures {
            Some(Ok(pictures)) => (Some(pictures), None),
            Some(Err(wrong)) => (None, Some(wrong)),
            None => (None, None),
        };
        return Some(Found {
            is_binary: true,
            pictures,
            wrong,
            ..Found::default()
        });
    }
    let pictures = pictures.and_then(Result::ok);
    let is_module = [&sides.old, &sides.new]
        .iter()
        .any(|side| matches!(side, Side::Module(_)));
    let found = compare_texts(name, sides, ways, types, &mut told)?;
    Some(Found {
        pictures,
        is_module,
        ..found
    })
}

fn compare_texts(
    name: &str,
    sides: Sides,
    ways: &Ways,
    types: &str,
    told: &mut impl FnMut(u64, u64) -> bool,
) -> Option<Found> {
    let is_huge = |side: &Side| matches!(side, Side::Parts(..));
    if is_huge(&sides.old) || is_huge(&sides.new) {
        let found = compare_parts(name, sides, types, told);
        return found.unwrap_or_else(|e| {
            log::warn!("large files can't be compared: {e}");
            Some(Found::default())
        });
    }
    let raw = [Raw::of(&sides.old), Raw::of(&sides.new)];
    let (old, new) = (sides.old.text(), sides.new.text());
    let new = match (&old, new) {
        (Some(old), Some(new)) => Some(aligned(old, new)),
        (_, new) => new,
    };
    if !ways.overlook.is_nothing() {
        return Some(Found {
            raw,
            ..compare_leaving_out(name, old, new, ways)
        });
    }
    let changes = diff::changes(
        old.as_deref().unwrap_or_default(),
        new.as_deref().unwrap_or_default(),
    );
    let mut files = Vec::new();
    if !changes.is_empty() {
        let text = new.as_deref().or(old.as_deref()).unwrap_or_default();
        let language = language::of(Some(Path::new(name)), text, types);
        let patch = diff::patch(name, old.as_deref(), new.as_deref(), ALL);
        files = read_patch(&patch, language);
    }
    let (old, new) = (old.unwrap_or_default(), new.unwrap_or_default());
    let (old, new) = (Arc::new(old), Arc::new(new));
    let map = DiffMap::new(
        old.clone(),
        new.clone(),
        marked(&changes, |_| Tone::Changed),
    );
    Some(Found {
        files,
        changes,
        old,
        new,
        raw,
        map: Some(Arc::new(map)),
        ..Found::default()
    })
}

/// The changes for the map, each in its color.
fn marked(changes: &[Change], tone: impl Fn(usize) -> Tone) -> Vec<(Change, Tone)> {
    let changes = changes.iter().cloned().enumerate();
    changes
        .map(|(index, change)| (change, tone(index)))
        .collect()
}

fn compare_leaving_out(name: &str, old: Option<String>, new: Option<String>, ways: &Ways) -> Found {
    let found = overlooking::read(name, old.as_deref(), new.as_deref(), ways.overlook);
    let files = if found.changes.is_empty() {
        Vec::new()
    } else {
        let text = new.as_deref().or(old.as_deref()).unwrap_or_default();
        let language = language::of(Some(Path::new(name)), text, &ways.types);
        read_patch(&found.patch, language)
    };
    let (old, new) = (old.unwrap_or_default(), new.unwrap_or_default());
    let (old, new) = (Arc::new(old), Arc::new(new));
    let mut marks = marked(&found.changes, |index| {
        if found.moved[index] {
            Tone::Moved
        } else {
            Tone::Changed
        }
    });
    marks.extend(marked(&found.blanks, |_| Tone::Quiet));
    marks.sort_by_key(|(change, _)| (change.old.start, change.new.start));
    let map = DiffMap::new(old.clone(), new.clone(), marks);
    Found {
        files,
        changes: found.changes,
        hidden: Some(Hidden {
            overlook: ways.overlook,
            lines: found.hidden,
            moved: found.moved,
        }),
        old,
        new,
        map: Some(Arc::new(map)),
        ..Found::default()
    }
}

fn compare_parts(
    name: &str,
    sides: Sides,
    types: &str,
    told: &mut impl FnMut(u64, u64) -> bool,
) -> io::Result<Option<Found>> {
    let (old, new) = (sides.old.part()?, sides.new.part()?);
    let (old, new) = (old.map(|old| old.1), new.map(|new| new.1));
    let length = new.as_ref().map_or(0, Text::len);
    let found = compare::compare(name, old.as_ref(), new.as_ref(), CONTEXT, |done| {
        told(done, length)
    })?;
    let Some(found) = found else {
        return Ok(None);
    };
    let language = language::of(Some(Path::new(name)), "", types);
    Ok(Some(Found {
        files: if found.changes.is_empty() {
            Vec::new()
        } else {
            read_patch(&found.patch, language)
        },
        changes: found.changes,
        is_huge: true,
        is_cut: found.is_cut,
        ..Found::default()
    }))
}

/// A patch as the view takes it. The language goes by our own name, which our
/// own painter is asked with.
pub(super) fn read_patch(patch: &str, language: &Language) -> Vec<DiffFile> {
    DiffFile::parse(patch)
        .inspect_err(|e| log::error!("a patch has a wrong line: {e:?}"))
        .unwrap_or_default()
        .into_iter()
        .map(|file| file.with_language(language.name))
        .collect()
}

/// The text of a file in a commit, small or large.
pub(super) fn version(git: &Git, rev: &str, name: &str) -> Result<Side, GitError> {
    match git.objects(&[format!("{rev}:{name}")]).remove(0) {
        Some((id, size)) if size > WHOLE => Ok(Known::default().large(git, id)),
        _ => git.file_at(rev, name).map(Side::Bytes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, git};

    fn bytes(text: &str) -> Side {
        Side::Bytes(text.as_bytes().to_vec())
    }

    fn found(name: &str, old: Side, new: Side) -> Found {
        compare(name, Sides { old, new }, &Ways::default(), |_, _| true).unwrap()
    }

    #[test]
    fn the_view_reads_the_patch_whole() {
        let old: String = (0..50).map(|line| format!("line {line}\n")).collect();
        let new = old.replace("line 30\n", "line thirty\n");
        let Found { files, changes, .. } = found("src/a b.rs", bytes(&old), bytes(&new));
        assert_eq!(changes.len(), 1);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path().as_ref(), "src/a b.rs");
        assert_eq!((files[0].additions(), files[0].deletions()), (1, 1));
        assert_eq!(files[0].source_lines().count(), 51);
    }

    #[test]
    fn new_deleted_and_binary_files_are_told_apart() {
        let added = found("a.txt", Side::Nothing, bytes("a\n"));
        assert!(added.files[0].original_path().is_none());
        let deleted = found("a.txt", bytes("a\n"), Side::Nothing);
        assert!(deleted.files[0].modified_path().is_none());
        assert!(deleted.changes[0].new.is_empty());
        let binary = found("a", Side::Bytes(vec![0, 1, 2]), bytes("a"));
        assert_eq!(binary.nothing().unwrap(), "Not a text file");
        let same = found("a", bytes("a\n"), bytes("a\r\n"));
        assert_eq!(
            same.nothing().unwrap(),
            "No differences",
            "only the endings"
        );
    }

    #[test]
    fn large_files_are_compared_in_parts_and_only_when_they_changed() {
        let folder = Folder::repository("sides-large");
        let line = |number: usize| format!("{number} of a log that has grown for years\n");
        let count = WHOLE as usize / line(1_000_000).len() + 1000;
        let text: String = (1_000_000..1_000_000 + count).map(line).collect();
        let path = folder.write("big.log", &text);
        git(&folder.0, &["add", "."]);
        git(&folder.0, &["commit", "--quiet", "--message", "Log"]);
        folder.write("big.log", &text.replace("1000005 of", "five of"));
        let repository = Git::discover(&folder.0).unwrap();
        let known = Known::default();
        let read = |source: &Source, live: Side| {
            let names = ("big.log", "big.log");
            Sides::read(Some(&repository), source, names, Some(&path), live, &known)
        };
        let sides = read(&Source::Working, Side::Nothing);
        let name = sides.name().unwrap();
        let found = compare("big.log", sides, &Ways::default(), |_, _| true).unwrap();
        assert!(found.is_huge && !found.is_cut && found.new.is_empty());
        assert_eq!(found.changes.len(), 1);
        assert_eq!(found.changes[0].old, 5..6);
        assert_eq!(found.files[0].source_lines().count(), 8);
        let again = read(&Source::Working, Side::Nothing);
        assert_eq!(again.name(), Some(name), "nothing changed");
        let staged = compare(
            "big.log",
            read(&Source::Staged, Side::Nothing),
            &Ways::default(),
            |_, _| true,
        );
        assert_eq!(staged.unwrap().nothing().unwrap(), "No differences");
        let small = read(&Source::Working, bytes("one line\n"));
        assert_eq!(small.name(), None);
        let stopped = compare("big.log", small, &Ways::default(), |_, _| false);
        assert!(stopped.is_none());
        let now = Sides::against_now(
            Some(&repository),
            ("HEAD", "big.log"),
            &path,
            Side::Nothing,
            &known,
        );
        assert_eq!(
            compare("a", now, &Ways::default(), |_, _| true)
                .unwrap()
                .changes
                .len(),
            1
        );
    }
}

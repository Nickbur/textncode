//! Search in the whole project (spec 6.2) on the libraries of ripgrep. The
//! walk runs on threads of its own and fills a [`Search`] the window looks
//! into, so the first matches show while the rest is still read.

use super::disk::Stamp;
use super::relative;
use crate::huge::document::Text;
use crate::huge::search::each_match;
use crate::huge::source::Original;
use crate::text::encoding::Charset;
use crate::text::matcher::{self, Query};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{
    BinaryDetection, Searcher, SearcherBuilder, Sink, SinkContext, SinkFinish, SinkMatch,
};
use ignore::WalkState;
use regex::Regex;
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result as IoResult};
use std::ops::{ControlFlow, Range};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// A file with more matches than this shows the first ones and says so.
pub const PER_FILE: usize = 2_000;

/// A row of results is no longer than this; a minified file has one line of a
/// megabyte.
const SHOWN: usize = 240;

/// So many lines above a match and below it are kept with it.
pub const AROUND: usize = 2;

/// The library holds whole lines. A file with longer ones is read in parts.
const LINE: usize = 32 * 1024 * 1024;

/// The text of an open tab, searched in place of what is on the disk.
pub enum Open {
    Whole(String),
    Parts(Text),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// From 0.
    pub line: usize,
    /// The line, or the part of it around the matches.
    pub text: String,
    /// Where the matches are in `text`.
    pub at: Vec<Range<usize>>,
    /// Bytes from the start of the line to the first match.
    pub column: usize,
    /// How wide the indent is that `text` goes without.
    pub indent: usize,
}

/// A line without a match, close to one that has some.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Near {
    /// From 0.
    pub line: usize,
    /// The line without its indent, no more than is shown of it.
    pub text: String,
    pub indent: usize,
}

impl Near {
    fn new(line: usize, text: &str) -> Near {
        let text = text.trim_end();
        let bare = text.trim_start();
        Near {
            line,
            text: bare[..floor(bare, SHOWN.min(bare.len()))].to_string(),
            indent: width(&text[..text.len() - bare.len()]),
        }
    }
}

/// How wide an indent shows. A tab takes four places in the results.
fn width(indent: &str) -> usize {
    indent.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

/// A line of the results, by its number in `hits` or in `near`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Hit(usize),
    Near(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileHits {
    pub path: PathBuf,
    pub name: String,
    pub hits: Vec<Hit>,
    pub near: Vec<Near>,
    pub count: usize,
    /// The text came from an open tab with unsaved changes (spec CV28).
    pub unsaved: bool,
}

impl FileHits {
    /// The matches among some lines of the file with what is around them, in
    /// the order of the file.
    pub fn lines(&self, within: &Range<usize>) -> Vec<(usize, Place)> {
        let hits = self.hits.iter().enumerate();
        let near = self.near.iter().enumerate();
        let mut lines: Vec<(usize, Place)> = hits
            .map(|(index, hit)| (hit.line, Place::Hit(index)))
            .chain(near.map(|(index, near)| (near.line, Place::Near(index))))
            .filter(|(line, _)| within.contains(line))
            .collect();
        lines.sort_unstable_by_key(|(line, _)| *line);
        lines
    }
}

/// What was found in one file.
#[derive(Default)]
struct Rows {
    hits: Vec<Hit>,
    near: Vec<Near>,
    count: usize,
}

/// Takes the lines the library finds in one file.
struct Taking<'a> {
    compiled: &'a Regex,
    rows: Rows,
}

impl Sink for Taking<'_> {
    type Error = Error;

    fn matched(&mut self, _: &Searcher, found: &SinkMatch<'_>) -> IoResult<bool> {
        let line = String::from_utf8_lossy(found.bytes());
        let line = line.trim_end_matches(['\n', '\r']);
        let matches = matcher::find_all(self.compiled, line, 0..line.len(), PER_FILE);
        if !matches.is_empty() {
            self.rows.count += matches.len();
            let number = number(found.line_number());
            self.rows.hits.push(hit(number, line, &matches));
        }
        Ok(self.rows.count < PER_FILE)
    }

    fn context(&mut self, _: &Searcher, found: &SinkContext<'_>) -> IoResult<bool> {
        let line = String::from_utf8_lossy(found.bytes());
        let number = number(found.line_number());
        self.rows.near.push(Near::new(number, &line));
        Ok(true)
    }

    fn finish(&mut self, _: &Searcher, _: &SinkFinish) -> IoResult<()> {
        Ok(())
    }
}

/// The library counts lines from 1, and always does unless it is told not to.
fn number(from_one: Option<u64>) -> usize {
    from_one.map_or(0, |number| number as usize - 1)
}

/// What to look for and where.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    pub query: Query,
    /// Globs divided by commas, as typed.
    pub include: String,
    pub exclude: String,
    pub cap: usize,
}

#[derive(Default)]
pub struct Search {
    found: Mutex<Vec<FileHits>>,
    pub matches: AtomicUsize,
    pub files: AtomicUsize,
    pub done: AtomicBool,
    /// The cap was reached and the rest was not read.
    pub full: AtomicBool,
    stop: AtomicBool,
}

/// A file that ends when the search is stopped: one of many gigabytes would be
/// read for a long time after that.
struct Stoppable<'a> {
    file: File,
    stop: &'a AtomicBool,
}

impl Read for Stoppable<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> IoResult<usize> {
        if self.stop.load(Ordering::Relaxed) {
            return Err(Error::from(ErrorKind::Other));
        }
        self.file.read(buffer)
    }
}

impl Search {
    /// What was found since the last call.
    pub fn take(&self) -> Vec<FileHits> {
        std::mem::take(&mut *self.found.lock().expect("no thread panics with it"))
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    fn add(&self, file: FileHits, cap: usize) {
        let before = self.matches.fetch_add(file.count, Ordering::Relaxed);
        self.found
            .lock()
            .expect("no thread panics with it")
            .push(file);
        if before >= cap {
            self.full.store(true, Ordering::Relaxed);
            self.stop();
        }
    }
}

/// One folder of the project and all it holds, as a list of patterns takes it.
/// The project itself needs none.
pub fn within(root: &Path, folder: &Path) -> String {
    let name = relative(root, folder);
    if name.is_empty() || folder.strip_prefix(root).is_err() {
        return String::new();
    }
    // A comma would end the pattern.
    format!("./{}", globset::escape(&name).replace(',', "[,]"))
}

/// A list at its commas, but not at those in brackets: `*.{js,ts}`, `[,]`.
fn parts(list: &str) -> impl Iterator<Item = &str> {
    let mut braces = 0_usize;
    // How many characters of a class were read: the first one is never its end.
    let mut class = None;
    list.split(move |c| {
        match (class, c) {
            (Some(1..), ']') => class = None,
            (Some(read), _) => class = Some(read + 1),
            (None, '[') => class = Some(0),
            (None, '{') => braces += 1,
            (None, '}') => braces = braces.saturating_sub(1),
            (None, ',') => return braces == 0,
            (None, _) => {}
        }
        false
    })
    .map(str::trim)
    .filter(|part| !part.is_empty())
}

pub(crate) fn globs(list: &str) -> Result<Option<GlobSet>, String> {
    let mut set = GlobSetBuilder::new();
    let mut any = false;
    for glob in parts(list) {
        // "vendor" means the folder at any depth and all it holds, "./vendor"
        // only the one at the top of the project.
        let glob = glob.trim_end_matches('/');
        let patterns = if glob == "." {
            vec!["**".to_string()]
        } else if let Some(place) = glob.strip_prefix("./") {
            vec![place.to_string(), format!("{place}/**")]
        } else if glob.contains(['*', '?', '{', '[']) {
            vec![glob.to_string(), format!("**/{glob}")]
        } else {
            vec![
                format!("{glob}/**"),
                format!("**/{glob}/**"),
                format!("**/{glob}"),
            ]
        };
        for pattern in patterns {
            let glob = GlobBuilder::new(&pattern)
                .literal_separator(true)
                .build()
                .map_err(|_| format!("{glob} is not a pattern"))?;
            set.add(glob);
        }
        any = true;
    }
    let set = set.build().map_err(|e| e.to_string())?;
    Ok(any.then_some(set))
}

/// A request checked and ready to run.
pub struct Plan {
    matcher: RegexMatcher,
    include: Option<GlobSet>,
    exclude: Option<GlobSet>,
    request: Request,
}

impl Plan {
    /// The error is for the hint under the field.
    pub fn new(request: Request) -> Result<Plan, String> {
        // The editor's engine judges the pattern, so both fields accept the
        // same ones.
        request.query.compile()?;
        // `^` and `$` stand at every line, also before a `\r`, as in the
        // search of a file.
        let matcher = RegexMatcherBuilder::new()
            .case_insensitive(!request.query.is_case_sensitive())
            .multi_line(true)
            .crlf(true)
            .line_terminator(Some(b'\n'))
            .build(&request.query.pattern())
            .map_err(|_| "A match in the project can't span lines".to_string())?;
        Ok(Plan {
            matcher,
            include: globs(&request.include)?,
            exclude: globs(&request.exclude)?,
            request,
        })
    }

    fn wanted(&self, name: &str) -> bool {
        self.include.as_ref().is_none_or(|set| set.is_match(name))
            && !self.exclude.as_ref().is_some_and(|set| set.is_match(name))
    }

    /// Look through `root`; blocks until the end. `unsaved` holds the text of
    /// the open tabs, searched in place of what is on the disk.
    pub fn run(&self, root: &Path, unsaved: &HashMap<PathBuf, Open>, search: &Arc<Search>) {
        let walker = super::tree::walker(root).build_parallel();
        walker.run(|| {
            let mut searcher = SearcherBuilder::new()
                .binary_detection(BinaryDetection::quit(0))
                .heap_limit(Some(LINE))
                .before_context(AROUND)
                .after_context(AROUND)
                .build();
            Box::new(move |entry| {
                if search.stop.load(Ordering::Relaxed) {
                    return WalkState::Quit;
                }
                let Ok(entry) = entry else {
                    return WalkState::Continue;
                };
                let name = relative(root, entry.path());
                if entry.file_type().is_some_and(|kind| kind.is_file()) && self.wanted(&name) {
                    search.files.fetch_add(1, Ordering::Relaxed);
                    let open = unsaved.get(entry.path());
                    let found = self.file(&mut searcher, entry.path(), open, &search.stop);
                    if let Some(Rows { hits, near, count }) = found {
                        let file = FileHits {
                            path: entry.path().to_path_buf(),
                            name,
                            hits,
                            near,
                            count,
                            unsaved: open.is_some(),
                        };
                        search.add(file, self.request.cap);
                    }
                }
                WalkState::Continue
            })
        });
        search.done.store(true, Ordering::Release);
    }

    /// The rows of one file.
    fn file(
        &self,
        searcher: &mut Searcher,
        path: &Path,
        open: Option<&Open>,
        stop: &AtomicBool,
    ) -> Option<Rows> {
        let compiled = self.request.query.compile().ok()?;
        let mut taking = Taking {
            compiled: &compiled,
            rows: Rows::default(),
        };
        let sink = &mut taking;
        let searched = match open {
            Some(Open::Parts(text)) => return rows_of(text.clone(), &compiled, stop),
            Some(Open::Whole(text)) => searcher.search_slice(&self.matcher, text.as_bytes(), sink),
            None => File::open(path).and_then(|file| {
                searcher.search_reader(&self.matcher, Stoppable { file, stop }, sink)
            }),
        };
        if let Err(e) = searched {
            log::debug!("not searched: {e}");
            let is_long = Stamp::of(path).is_some_and(|stamp| stamp.size > LINE as u64);
            if is_long && !stop.load(Ordering::Relaxed) {
                let original = Original::open(path, None, Charset::UTF8).ok()?;
                let text = Text::new(Arc::new(original), Arc::default());
                return rows_of(text, &compiled, stop);
            }
        }
        Some(taking.rows).filter(|rows| rows.count > 0)
    }
}

/// The same for a text that is read in parts.
fn rows_of(text: Text, regex: &Regex, stop: &AtomicBool) -> Option<Rows> {
    let text = text.finished().ok()?;
    let mut rows: Vec<Hit> = Vec::new();
    let mut count = 0;
    // The line of the last match, and where the row of it begins.
    let (mut line, mut begins) = (0..0, 0);
    let searched = each_match(&text, regex, 0..text.len(), |hit, _| {
        if let Some(hit) = hit {
            count += 1;
            let range = hit.range;
            if rows.is_empty() || range.start >= line.end {
                line = text.line_at(range.start);
                let number = text.line_of(range.start) as usize;
                // Enough around the match for what is shown of a line.
                let around = SHOWN as u64 * 4;
                begins = text
                    .floor(range.start.saturating_sub(around))
                    .max(line.start);
                let end = text.floor(range.start + around).min(line.end);
                let part = text.read(begins..end);
                let first = (range.start - begins) as usize;
                let length = (range.end.min(end) - range.start) as usize;
                let at = first..first + length;
                let mut row = super::search::hit(number, &part, std::slice::from_ref(&at));
                if begins > line.start {
                    // The part has no beginning of the line: that is read apart.
                    let end = text.floor(line.start + SHOWN as u64).min(begins);
                    let head = text.read(line.start..end);
                    row.indent = width(&head[..head.len() - head.trim_start().len()]);
                }
                begins += part.find(&row.text).unwrap_or_default() as u64;
                row.column = (range.start - line.start) as usize;
                rows.push(row);
            } else if let Some(row) = rows.last_mut() {
                let start = (range.start - begins) as usize;
                if start < row.text.len() {
                    let end = ((range.end - begins) as usize).min(row.text.len());
                    row.at.push(start..end);
                }
            }
        }
        if count >= PER_FILE || stop.load(Ordering::Relaxed) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    });
    if let Err(e) = searched {
        log::debug!("not searched: {e}");
    }
    (count > 0).then(|| Rows {
        near: near_rows(&text, &rows),
        hits: rows,
        count,
    })
}

/// The lines around the matches of such a text, no more of each than is shown.
fn near_rows(text: &Text, hits: &[Hit]) -> Vec<Near> {
    let matched: Vec<usize> = hits.iter().map(|hit| hit.line).collect();
    // What stands after the last line ending is no line when it is empty.
    let ends = text.line(text.line_of(text.len())).is_empty();
    let last = (text.line_of(text.len()) as usize).saturating_sub(usize::from(ends));
    let mut near = BTreeMap::new();
    for line in &matched {
        for line in line.saturating_sub(AROUND)..=(line + AROUND).min(last) {
            if matched.binary_search(&line).is_err() {
                near.entry(line).or_insert_with(|| {
                    let range = text.line(line as u64);
                    let end = text.floor(range.start + SHOWN as u64 * 4).min(range.end);
                    Near::new(line, &text.read(range.start..end))
                });
            }
        }
    }
    near.into_values().collect()
}

/// A row of results: without the indent, and cut around the first match when
/// the line is long.
fn hit(line: usize, text: &str, found: &[Range<usize>]) -> Hit {
    let first = found[0].start;
    let indent = text.len() - text.trim_start().len();
    let mut from = indent.min(first);
    let indent = width(&text[..from]);
    if first - from > SHOWN / 2 {
        from = floor(text, first - 24);
    }
    let to = floor(text, (from + SHOWN).min(text.len()));
    Hit {
        line,
        indent,
        text: text[from..to].to_string(),
        at: found
            .iter()
            .filter(|hit| hit.start < to)
            .map(|hit| hit.start - from..hit.end.min(to) - from)
            .collect(),
        column: first,
    }
}

fn floor(text: &str, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    fn project(name: &str) -> Folder {
        let folder = Folder::repository(name);
        folder.write(
            "src/store.rs",
            "let journal = open();\n    journal.flush();\n",
        );
        folder.write("src/rope.rs", "// nothing here\n");
        folder.write("vendor/lib.rs", "journal journal\n");
        folder.write("build.log", "journal\n");
        folder.write(".gitignore", "*.log\n");
        folder.write("data.bin", "journal\0journal");
        folder
    }

    fn run(
        folder: &Folder,
        request: Request,
        unsaved: &[(&str, &str)],
    ) -> (Vec<FileHits>, Arc<Search>) {
        let search = Arc::new(Search::default());
        let unsaved = unsaved
            .iter()
            .map(|(name, text)| (folder.0.join(name), Open::Whole((*text).to_string())))
            .collect();
        Plan::new(request)
            .unwrap()
            .run(&folder.0, &unsaved, &search);
        let mut found = search.take();
        found.sort_by(|a, b| a.name.cmp(&b.name));
        (found, search)
    }

    fn request(text: &str) -> Request {
        Request {
            query: Query {
                text: text.into(),
                ..Query::default()
            },
            cap: 1000,
            ..Request::default()
        }
    }

    /// The same whether a file is read whole or in parts.
    #[test]
    fn matches_come_with_the_lines_around_them() {
        let text = "one\n\ttwo\nthree\n  journal\nfive\njournal\n\neight\nnine\nten\n";
        let folder = Folder::new("search-around");
        folder.write("a.txt", text);
        let whole = run(&folder, request("journal"), &[]).0.remove(0);
        let lines: Vec<(usize, usize, &str)> = whole
            .near
            .iter()
            .map(|near| (near.line, near.indent, near.text.as_str()))
            .collect();
        assert_eq!(
            lines,
            [
                (1, 4, "two"),
                (2, 0, "three"),
                (4, 0, "five"),
                (6, 0, ""),
                (7, 0, "eight")
            ]
        );
        assert_eq!(
            whole.lines(&(3..5)),
            [(3, Place::Hit(0)), (4, Place::Near(1 + 1))]
        );
        let original = Original::open(&folder.0.join("a.txt"), None, Charset::UTF8).unwrap();
        let parts = Text::new(Arc::new(original), Arc::default());
        let compiled = request("journal").query.compile().unwrap();
        let rows = rows_of(parts, &compiled, &AtomicBool::new(false)).unwrap();
        assert_eq!(rows.near, whole.near);
        assert_eq!(rows.hits, whole.hits);
        // At both ends of a text there are fewer.
        folder.write("a.txt", "journal\nlast\n");
        let short = run(&folder, request("journal"), &[]).0.remove(0);
        assert_eq!(short.near, [Near::new(1, "last\r\n")]);
    }

    #[test]
    fn matches_come_by_file_without_ignored_and_binary_ones() {
        let folder = project("search");
        let (found, search) = run(&folder, request("journal"), &[]);
        let names: Vec<&str> = found.iter().map(|file| file.name.as_str()).collect();
        assert_eq!(names, ["src/store.rs", "vendor/lib.rs"]);
        assert_eq!(found[0].count, 2);
        assert_eq!(
            found[0].hits[1],
            Hit {
                line: 1,
                text: "journal.flush();".into(),
                at: std::iter::once(0..7).collect(),
                column: 4,
                indent: 4,
            }
        );
        assert_eq!(found[1].hits[0].at, [0..7, 8..15]);
        assert!(search.done.load(Ordering::Relaxed) && !search.full.load(Ordering::Relaxed));
        assert_eq!(search.matches.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn patterns_narrow_the_files() {
        let folder = project("search-globs");
        let names = |include: &str, exclude: &str| {
            let request = Request {
                include: include.into(),
                exclude: exclude.into(),
                ..request("journal")
            };
            let (found, _) = run(&folder, request, &[]);
            found.into_iter().map(|file| file.name).collect::<Vec<_>>()
        };
        assert_eq!(names("src/**/*.rs", ""), ["src/store.rs"]);
        assert_eq!(names("", "vendor"), ["src/store.rs"]);
        assert_eq!(names("*.rs, *.ts", "src/"), ["vendor/lib.rs"]);
        assert_eq!(names("*.{rs,ts}", "src"), ["vendor/lib.rs"]);
        let wrong = Request {
            include: "a{b".into(),
            ..request("a")
        };
        assert!(Plan::new(wrong).is_err());
    }

    #[test]
    fn a_folder_is_searched_with_all_it_holds_and_nothing_else() {
        let folder = Folder::repository("search-within");
        for name in [
            "src/a.rs",
            "src/ui/deep/b.rs",
            "src/ui.rs",
            "web/src/ui/c.rs",
            "app/[id], {x}/d.rs",
            "app/i/e.rs",
        ] {
            folder.write(name, "journal\n");
        }
        let root = &folder.0;
        let names = |include: String| {
            let request = Request {
                include,
                ..request("journal")
            };
            let (found, _) = run(&folder, request, &[]);
            found.into_iter().map(|file| file.name).collect::<Vec<_>>()
        };
        assert_eq!(within(root, &root.join("src").join("ui")), "./src/ui");
        assert_eq!(
            names(within(root, &root.join("src"))),
            ["src/a.rs", "src/ui.rs", "src/ui/deep/b.rs"]
        );
        assert_eq!(names("./src/ui/".into()), ["src/ui/deep/b.rs"]);
        assert_eq!(names("./src/*.rs".into()), ["src/a.rs", "src/ui.rs"]);
        let strange = within(root, &root.join("app").join("[id], {x}"));
        assert_eq!(names(strange.clone()), ["app/[id], {x}/d.rs"]);
        assert_eq!(
            names(format!("{strange}, ./web")),
            ["app/[id], {x}/d.rs", "web/src/ui/c.rs"]
        );
        assert_eq!(within(root, root), "");
        assert_eq!(within(root, root.parent().unwrap()), "");
        assert_eq!(names("./".into()).len(), 6, "the whole project");
    }

    #[test]
    fn unsaved_text_is_searched_in_place_of_the_file() {
        let folder = project("search-unsaved");
        let unsaved = [("src/rope.rs", "journal"), ("src/store.rs", "empty")];
        let (found, _) = run(&folder, request("journal"), &unsaved);
        assert_eq!(found[0].name, "src/rope.rs");
        assert!(found[0].unsaved && !found[1].unsaved);
        assert_eq!(found.len(), 2);
    }

    #[test]
    fn texts_in_parts_give_the_same_rows() {
        let folder = Folder::new("search-parts");
        let wide = "\u{434}\u{43d}\u{438} ".repeat(3000);
        let text = format!(
            "first\n  a key and a key\n{wide}key{wide}\nno\nkey\n{}",
            "key\n".repeat(PER_FILE)
        );
        let path = folder.write("a.txt", &text);
        let original = Original::open(&path, None, Charset::UTF8).unwrap();
        let parts = Text::new(Arc::new(original), Arc::default());
        let plan = Plan::new(request("key")).unwrap();
        let (small, _) = run(&folder, request("key"), &[]);
        let search = Arc::new(Search::default());
        let open = HashMap::from([(path, Open::Parts(parts))]);
        plan.run(&folder.0, &open, &search);
        let found = search.take().remove(0);
        assert_eq!(found.count, PER_FILE);
        assert!(found.unsaved);
        assert_eq!(found.hits[..4], small[0].hits[..4]);
    }

    #[test]
    fn a_stopped_search_ends_inside_a_file() {
        let folder = project("search-stopped");
        let search = Arc::new(Search::default());
        search.stop();
        let plan = Plan::new(request("journal")).unwrap();
        plan.run(&folder.0, &HashMap::new(), &search);
        assert!(search.take().is_empty() && search.done.load(Ordering::Relaxed));
        let file = File::open(folder.0.join("src/store.rs")).unwrap();
        let stop = &search.stop;
        let mut text = String::new();
        assert!(Stoppable { file, stop }.read_to_string(&mut text).is_err());
    }

    #[test]
    fn the_cap_ends_the_search_and_says_so() {
        let folder = Folder::new("search-cap");
        for name in 0..60 {
            folder.write(&format!("{name}.txt"), &"a\n".repeat(50));
        }
        let capped = Request {
            cap: 100,
            ..request("a")
        };
        let (found, search) = run(&folder, capped, &[]);
        assert!(search.full.load(Ordering::Relaxed));
        assert!(found.len() < 60);
        let many = folder.write("many.txt", &"b\n".repeat(PER_FILE + 5));
        let (found, _) = run(&folder, request("b"), &[]);
        assert_eq!((found[0].path.clone(), found[0].count), (many, PER_FILE));
    }

    #[test]
    fn a_long_line_is_cut_around_its_match() {
        let text = format!("{}ключ{}", "é".repeat(5000), "x".repeat(5000));
        let start = text.find("ключ").unwrap();
        let cut = hit(0, &text, std::slice::from_ref(&(start..start + 8)));
        assert!(cut.text.len() <= SHOWN);
        assert_eq!(&cut.text[cut.at[0].clone()], "ключ");
        assert_eq!(cut.column, start);
    }

    #[test]
    fn a_pattern_over_lines_is_refused() {
        let over = Request {
            query: Query {
                regex: true,
                text: r"a\nb".into(),
                ..Query::default()
            },
            ..Request::default()
        };
        assert!(Plan::new(over).is_err_and(|why| why.contains("span lines")));
    }

    #[test]
    fn the_start_and_the_end_of_a_pattern_are_those_of_every_line() {
        let folder = Folder::new("search-anchors");
        folder.write("crlf.rs", "let a = 1;\r\nlet b = 2  \r\nlet c = 3;\r\n");
        folder.write("lf.rs", "fn a() {}  \n  1\n\t2;\n");
        let regex = |text: &str| Request {
            query: Query {
                regex: true,
                text: text.into(),
                ..Query::default()
            },
            ..request("")
        };
        let lines = |text: &str| -> Vec<(String, Vec<usize>)> {
            run(&folder, regex(text), &[])
                .0
                .into_iter()
                .map(|file| (file.name, file.hits.iter().map(|hit| hit.line).collect()))
                .collect()
        };
        assert_eq!(
            lines(";$"),
            [
                ("crlf.rs".to_string(), vec![0, 2]),
                ("lf.rs".into(), vec![2])
            ]
        );
        assert_eq!(
            lines(r"\s+$"),
            [("crlf.rs".to_string(), vec![1]), ("lf.rs".into(), vec![0])]
        );
        assert_eq!(lines(r"^\s*\d"), [("lf.rs".to_string(), vec![1, 2])]);
    }
}

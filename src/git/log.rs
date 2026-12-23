//! Commits (spec 8.6): the pages of the history, and what one commit did.

use super::review::Contents;
use super::status::Change;
use super::{EMPTY_TREE, END_OF_OPTIONS, Git, Result};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan as _};

/// How many commits are read at once.
pub const PAGE: usize = 500;

/// What is read at once takes seconds and memory, so it ends somewhere.
const MOST: usize = 100_000;

const FIELDS: &str = "--format=%H%x00%P%x00%an%x00%ae%x00%at%x00%D%x00%s";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RefKind {
    Head,
    Branch,
    Remote,
    Tag,
    Stash,
}

/// A name that points at a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ref {
    pub kind: RefKind,
    pub name: String,
    /// The branch HEAD stands on.
    pub current: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    /// Seconds since 1970.
    pub time: i64,
    pub refs: Vec<Ref>,
    pub subject: String,
}

impl Commit {
    pub fn short(&self) -> &str {
        &self.hash[..self.hash.len().min(7)]
    }

    /// "16 Dec 14:12", with the year when it is another one.
    pub fn date(&self) -> String {
        let zone = TimeZone::system();
        let now = Timestamp::now().to_zoned_datetime(zone.clone());
        day(self.time, now.year(), &zone)
    }
}

/// "16 Dec 14:12:07", for things that follow each other within a minute.
pub fn moment(seconds: i64) -> String {
    Timestamp::from_second(seconds).map_or_else(
        |_| String::new(),
        |time| {
            time.to_zoned_datetime(TimeZone::system())
                .strftime("%-d %b %H:%M:%S")
                .to_string()
        },
    )
}

fn day(seconds: i64, this_year: i16, zone: &TimeZone) -> String {
    let Ok(time) = Timestamp::from_second(seconds) else {
        return String::new();
    };
    let time = time.to_zoned_datetime(zone.clone());
    let format = if time.year() == this_year {
        "%-d %b %H:%M"
    } else {
        "%-d %b %Y"
    };
    time.strftime(format).to_string()
}

/// "Wednesday, 16 December 2026, 14:12" for the details of a commit.
pub fn full_date(seconds: i64) -> String {
    Timestamp::from_second(seconds).map_or_else(
        |_| String::new(),
        |time| {
            time.to_zoned_datetime(TimeZone::system())
                .strftime("%A, %-d %B %Y, %H:%M")
                .to_string()
        },
    )
}

/// "3 months ago".
pub fn age(seconds: i64) -> String {
    age_at(seconds, Timestamp::now().as_second())
}

fn age_at(seconds: i64, now: i64) -> String {
    const MINUTE: i64 = 60;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    let past = (now - seconds).max(0);
    let (count, unit) = match past {
        0..MINUTE => return "just now".into(),
        MINUTE..HOUR => (past / MINUTE, "minute"),
        HOUR..DAY => (past / HOUR, "hour"),
        _ => match past / DAY {
            days @ 0..14 => (days, "day"),
            days @ 14..60 => (days / 7, "week"),
            days @ 60..730 => (days / 30, "month"),
            days => (days / 365, "year"),
        },
    };
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{plural} ago")
}

/// Which commits to list (spec 8.6).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    /// A branch or any other name; all of them when `None`.
    pub rev: Option<String>,
    /// Words in the message or the author's name.
    pub text: String,
    /// The whole name of one author.
    pub author: Option<String>,
    pub time: Option<Period>,
    /// A file or a folder, or a pattern as git takes it.
    pub path: Option<String>,
}

impl Filter {
    /// With a filter the list has gaps, and lanes between commits that are not
    /// parent and child would lie. Days leave none: they cut off both ends.
    pub fn has_gaps(&self) -> bool {
        self.has_words() || self.author.is_some() || self.path.is_some()
    }

    /// The words are asked for twice, so a page is not in order by itself.
    pub fn has_words(&self) -> bool {
        !self.text.trim().is_empty()
    }
}

/// The days a commit was made on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Period {
    /// So many days up to today; 1 is today.
    Days(i32),
    ThisYear,
    /// Both days belong to it; without a second one it goes on until today.
    Between(Date, Option<Date>),
}

impl Period {
    pub fn label(self) -> String {
        match self {
            Period::Days(1) => "Today".into(),
            Period::Days(count) => format!("Last {count} days"),
            Period::ThisYear => "This year".into(),
            Period::Between(from, None) => format!("Since {from}"),
            Period::Between(from, Some(to)) if from == to => from.to_string(),
            Period::Between(from, Some(to)) => format!("{from} - {to}"),
        }
    }

    /// The arguments of git, in seconds: the words it knows for dates depend
    /// on the time of the day.
    fn arguments(self, today: Date, zone: &TimeZone) -> Vec<String> {
        let (from, to) = match self {
            Period::Days(count) => (today.saturating_sub((count - 1).days()), None),
            Period::ThisYear => (today.first_of_year(), None),
            Period::Between(from, to) => (from, to),
        };
        let begins = |day: Date| {
            day.to_zoned_datetime(zone.clone())
                .map(|day| day.timestamp().as_second())
        };
        let mut arguments = Vec::new();
        if let Ok(second) = begins(from) {
            arguments.push(format!("--since=@{second} +0000"));
        }
        if let Some(Ok(second)) = to.map(|to| begins(to.saturating_add(1.day()))) {
            arguments.push(format!("--until=@{} +0000", second - 1));
        }
        arguments
    }
}

/// "2026-12-18" or "18.12.2026" as a person types it.
pub fn typed_day(text: &str) -> Option<Date> {
    let text = text.trim();
    if let Ok(day) = text.parse() {
        return Some(day);
    }
    let mut parts = text.split(['.', '/']);
    let (day, month, year) = (parts.next()?, parts.next()?, parts.next()?);
    let is_whole = parts.next().is_none() && year.len() == 4;
    is_whole
        .then(|| Date::new(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?).ok())
        .flatten()
}

/// Somebody who made commits here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Author {
    pub name: String,
    pub commits: usize,
}

/// Everybody in the history, the most active first.
pub fn authors(git: &Git) -> Result<Vec<Author>> {
    let text = git.read(&[
        "log",
        "--format=%an",
        "--branches",
        "--tags",
        "--remotes",
        "HEAD",
    ])?;
    let mut counts = std::collections::HashMap::new();
    for name in text.lines() {
        *counts.entry(name).or_insert(0) += 1;
    }
    let mut authors: Vec<Author> = counts
        .into_iter()
        .map(|(name, commits)| Author {
            name: name.to_string(),
            commits,
        })
        .collect();
    authors.sort_by(|a, b| b.commits.cmp(&a.commits).then(a.name.cmp(&b.name)));
    Ok(authors)
}

/// Page number `page` of the history, the first one is 0.
pub fn read(git: &Git, filter: &Filter, page: usize) -> Result<Vec<Commit>> {
    read_part(git, filter, page * PAGE, PAGE)
}

/// The history at once, for a list to choose from.
pub fn read_whole(git: &Git, filter: &Filter) -> Result<Vec<Commit>> {
    read_part(git, filter, 0, MOST)
}

/// The commits of other branches that this one doesn't have, without merges:
/// git picks none of those by itself.
pub fn elsewhere(git: &Git) -> Result<Vec<Commit>> {
    let count = format!("--max-count={MOST}");
    let text = git.read(&[
        "log",
        "-z",
        "--date-order",
        "--decorate=full",
        "--no-merges",
        FIELDS,
        &count,
        "--branches",
        "--remotes",
        "--not",
        "HEAD",
        "--",
    ])?;
    Ok(parse(&text))
}

fn read_part(git: &Git, filter: &Filter, skip: usize, count: usize) -> Result<Vec<Commit>> {
    let skip = format!("--skip={skip}");
    let count = format!("--max-count={count}");
    let text = filter.text.trim();
    let (grep, by_name) = (format!("--grep={text}"), format!("--author={text}"));
    let zone = TimeZone::system();
    let today = Timestamp::now().to_zoned_datetime(zone.clone()).date();
    let time = filter.time.map(|time| time.arguments(today, &zone));
    // The name ends where the address begins.
    let author = filter
        .author
        .as_ref()
        .map(|name| format!("--author={name} <"));
    let mut args = vec![
        "log",
        "-z",
        "--date-order",
        "--decorate=full",
        FIELDS,
        "--regexp-ignore-case",
        "--fixed-strings",
        &skip,
        &count,
    ];
    args.extend(time.iter().flatten().map(String::as_str));
    args.extend(author.as_deref());
    let revs = match &filter.rev {
        Some(rev) => vec![END_OF_OPTIONS, rev],
        // The other entries of the stash are reachable from its first one only
        // through the reflog, so `--all` shows one line and not a tangle.
        None => vec!["--branches", "--tags", "--remotes", "HEAD"],
    };
    let asked = |extra: Option<&str>| {
        let mut args = args.clone();
        args.extend(extra);
        args.extend(&revs);
        // Without this a name that is both a branch and a file is refused.
        args.push("--");
        args.extend(filter.path.as_deref());
        git.read(&args).map(|text| parse(&text))
    };
    if text.is_empty() {
        return asked(None);
    }
    // git takes `--grep` and `--author` together as "both", so the two are
    // asked one after the other. With an author chosen the words can only be
    // in the message.
    let mut commits = asked(Some(&grep))?;
    if filter.author.is_none() {
        commits.extend(asked(Some(&by_name))?);
    }
    in_order(&mut commits);
    Ok(commits)
}

/// The newest first, every commit once.
pub fn in_order(commits: &mut Vec<Commit>) {
    let mut known = std::collections::HashSet::new();
    commits.retain(|commit| known.insert(commit.hash.clone()));
    commits.sort_by_key(|commit| std::cmp::Reverse(commit.time));
}

pub fn parse(text: &str) -> Vec<Commit> {
    let fields: Vec<&str> = text.trim_end_matches(['\0', '\n']).split('\0').collect();
    fields
        .as_chunks::<7>()
        .0
        .iter()
        .map(|row| Commit {
            hash: row[0].trim_start().to_string(),
            parents: row[1].split_whitespace().map(str::to_string).collect(),
            author: row[2].to_string(),
            email: row[3].to_string(),
            time: row[4].parse().unwrap_or_default(),
            refs: refs(row[5]),
            subject: row[6].to_string(),
        })
        .collect()
}

/// "HEAD -> refs/heads/main, tag: refs/tags/v0.3.0, refs/remotes/origin/main"
fn refs(text: &str) -> Vec<Ref> {
    let mut refs: Vec<Ref> = Vec::new();
    for part in text.split(", ").filter(|part| !part.is_empty()) {
        let (current, name) = match part.strip_prefix("HEAD -> ") {
            Some(name) => (true, name),
            None => (false, part.strip_prefix("tag: ").unwrap_or(part)),
        };
        let found = if name == "HEAD" {
            Some((RefKind::Head, name))
        } else if let Some(name) = name.strip_prefix("refs/heads/") {
            Some((RefKind::Branch, name))
        } else if let Some(name) = name.strip_prefix("refs/remotes/") {
            // "origin/HEAD" only repeats the remote's main branch.
            (!name.ends_with("/HEAD")).then_some((RefKind::Remote, name))
        } else if let Some(name) = name.strip_prefix("refs/tags/") {
            Some((RefKind::Tag, name))
        } else {
            (name == "refs/stash").then_some((RefKind::Stash, "stash"))
        };
        if let Some((kind, name)) = found {
            refs.push(Ref {
                kind,
                name: name.to_string(),
                current,
            });
        }
    }
    refs.sort_by_key(|r| (!r.current, r.kind));
    refs
}

/// A file a commit changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Touched {
    pub name: String,
    pub old_name: Option<String>,
    pub change: Change,
    /// Lines added and removed; `None` for a file that is not text.
    pub lines: Option<(usize, usize)>,
    pub contents: Contents,
}

/// The whole message of a commit.
pub fn message(git: &Git, hash: &str) -> Result<String> {
    git.read(&["show", "--no-patch", "--format=%B", hash])
        .map(|text| text.trim_end().to_string())
}

/// The commit a commit is compared with: its first parent.
pub fn base_of(commit: &Commit) -> &str {
    commit.parents.first().map_or(EMPTY_TREE, String::as_str)
}

/// What differs between two commits or trees.
pub fn touched(git: &Git, from: &str, to: &str) -> Result<Vec<Touched>> {
    let names = git.read(&["diff", "--raw", "--no-abbrev", "-z", "-M", from, to])?;
    let counts = git.read(&["diff", "--numstat", "-z", "-M", from, to])?;
    Ok(parse_touched(&names, &counts))
}

fn parse_touched(names: &str, counts: &str) -> Vec<Touched> {
    let mut lines = std::collections::HashMap::new();
    let mut fields = counts.split('\0');
    while let Some(field) = fields.next() {
        let mut parts = field.splitn(3, '\t');
        let (Some(added), Some(removed), Some(name)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        // A rename has an empty name here and both names after it.
        let name = if name.is_empty() {
            fields.next();
            fields.next().unwrap_or_default()
        } else {
            name
        };
        let counted = added.parse().ok().zip(removed.parse().ok());
        lines.insert(name.to_string(), counted);
    }
    let mut touched = Vec::new();
    let mut fields = names.split('\0');
    // ":100644 100644 old new M", then the name, or both names of a rename.
    while let (Some(record), Some(name)) = (fields.next(), fields.next()) {
        let mut parts = record.split(' ').skip(2);
        let mut next = || parts.next().unwrap_or_default();
        let (contents, state) = (Contents::new(next(), next()), next());
        let change = match state.chars().next() {
            Some('A') => Change::Added,
            Some('D') => Change::Deleted,
            Some('R' | 'C') => Change::Renamed,
            _ => Change::Modified,
        };
        let (old_name, name) = if change == Change::Renamed {
            let Some(new) = fields.next() else { break };
            (Some(name.to_string()), new)
        } else {
            (None, name)
        };
        touched.push(Touched {
            lines: lines.get(name).copied().flatten(),
            name: name.to_string(),
            old_name,
            change,
            contents,
        });
    }
    touched
}

/// Two branches, tags or commits beside each other (spec 8.9).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Between {
    /// The commits that are compared.
    pub from: String,
    pub to: String,
    pub files: Vec<Touched>,
    /// How many commits only the second one has.
    pub commits: usize,
}

/// Compare `from` with `to`. With `since` only what the second one did after
/// the two parted counts, as in a pull request.
pub fn between(git: &Git, from: &str, to: &str, since: bool) -> Result<Between> {
    let commit = |rev: &str| {
        let rev = format!("{rev}^{{commit}}");
        git.read(&["rev-parse", "--verify", "--end-of-options", &rev])
            .map(|hash| hash.trim_end().to_string())
    };
    let (first, second) = (commit(from)?, commit(to)?);
    let base = if since {
        // Two that never were one are compared as they are.
        git.read(&["merge-base", &first, &second])
            .map_or(first.clone(), |hash| hash.trim_end().to_string())
    } else {
        first.clone()
    };
    let only = git.read(&["rev-list", "--count", &format!("{first}..{second}")])?;
    Ok(Between {
        files: touched(git, &base, &second)?,
        commits: only.trim_end().parse().unwrap_or_default(),
        from: base,
        to: second,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, git};

    #[test]
    fn a_name_that_looks_like_an_option_is_only_a_name() {
        let folder = Folder::repository("log-option");
        folder.commit("First", &[("a.txt", "a")]);
        git(
            &folder.0,
            &["update-ref", "refs/tags/--output=planted", "HEAD"],
        );
        let repository = Git::discover(&folder.0).unwrap();
        let filter = Filter {
            rev: Some("--output=planted".into()),
            text: "first".into(),
            ..Filter::default()
        };
        assert_eq!(read(&repository, &filter, 0).unwrap().len(), 1);
        assert!(!folder.0.join("planted").exists());
    }

    #[test]
    fn the_age_is_told_in_words() {
        let day = 24 * 3600;
        for (past, told) in [
            (5, "just now"),
            (60, "1 minute ago"),
            (7300, "2 hours ago"),
            (day, "1 day ago"),
            (20 * day, "2 weeks ago"),
            (90 * day, "3 months ago"),
            (800 * day, "2 years ago"),
            (-50, "just now"),
        ] {
            assert_eq!(age_at(1_000_000_000 - past, 1_000_000_000), told);
        }
    }

    #[test]
    fn pages_names_and_parents_are_read() {
        let folder = Folder::repository("log");
        folder.commit("First", &[("a.txt", "a")]);
        git(&folder.0, &["tag", "v0.1.0"]);
        git(&folder.0, &["switch", "--quiet", "-c", "feature/lanes"]);
        folder.commit("Draw the lanes", &[("b.txt", "b")]);
        git(&folder.0, &["switch", "--quiet", "main"]);
        git(&folder.0, &["merge", "--quiet", "--no-ff", "feature/lanes"]);
        let repository = Git::discover(&folder.0).unwrap();
        let commits = read(&repository, &Filter::default(), 0).unwrap();
        let subjects: Vec<&str> = commits.iter().map(|c| c.subject.as_str()).collect();
        assert_eq!(
            subjects,
            ["Merge branch 'feature/lanes'", "Draw the lanes", "First"]
        );
        assert_eq!(commits[0].parents.len(), 2);
        assert_eq!(commits[0].refs[0].name, "main");
        assert!(commits[0].refs[0].current);
        assert_eq!(commits[2].refs[0].kind, RefKind::Tag);
        assert_eq!(commits[0].author, "Iryna Kovalenko");
        assert_eq!(commits[0].short().len(), 7);
        assert!(read(&repository, &Filter::default(), 1).unwrap().is_empty());
        assert_eq!(base_of(&commits[2]), EMPTY_TREE);
        assert!(
            read(
                &repository,
                &Filter {
                    rev: Some("gone".into()),
                    ..Filter::default()
                },
                0
            )
            .is_err()
        );
    }

    #[test]
    fn filters_find_words_authors_and_files() {
        let folder = Folder::repository("log-filter");
        folder.commit("Add the journal", &[("journal.rs", &"line\n".repeat(30))]);
        folder.commit("Fix a typo", &[("README.md", "text")]);
        git(&folder.0, &["mv", "journal.rs", "store.rs"]);
        folder.commit("Rename it", &[]);
        let repository = Git::discover(&folder.0).unwrap();
        let count = |filter: Filter| read(&repository, &filter, 0).unwrap().len();
        let text = |text: &str| Filter {
            text: text.into(),
            ..Filter::default()
        };
        assert_eq!(count(text("JOURNAL")), 1);
        assert_eq!(count(text("kovalenko")), 3);
        assert_eq!(count(text("nothing")), 0);
        assert!(text("a").has_gaps() && !Filter::default().has_gaps());
        let path = |path: &str| Filter {
            path: Some(path.into()),
            ..Filter::default()
        };
        assert_eq!(count(path("README.md")), 1);
        assert_eq!(count(path("*.rs")), 2);
        assert_eq!(count(path("gone.rs")), 0);
        assert!(path("x").has_gaps());
    }

    #[test]
    fn an_author_is_listed_and_filtered_by_the_whole_name() {
        let folder = Folder::repository("log-author");
        folder.commit("First", &[("a.txt", "a")]);
        folder.commit("Second", &[("a.txt", "b")]);
        git(&folder.0, &["config", "user.name", "Iryna"]);
        folder.commit("Third, with Kovalenko", &[("a.txt", "c")]);
        let repository = Git::discover(&folder.0).unwrap();
        let known = authors(&repository).unwrap();
        let names: Vec<(&str, usize)> = known.iter().map(|a| (&*a.name, a.commits)).collect();
        assert_eq!(names, [("Iryna Kovalenko", 2), ("Iryna", 1)]);
        let count = |author: &str, text: &str| {
            let filter = Filter {
                author: Some(author.into()),
                text: text.into(),
                ..Filter::default()
            };
            read(&repository, &filter, 0).unwrap().len()
        };
        assert_eq!(count("Iryna", ""), 1);
        assert_eq!(count("Iryna Kovalenko", ""), 2);
        assert_eq!(count("Iryna Kovalenko", "second"), 1);
        assert_eq!(count("Iryna Kovalenko", "kovalenko"), 0, "only in messages");
    }

    #[test]
    fn days_are_whole_ones_where_the_user_is() {
        let zone = TimeZone::fixed(jiff::tz::offset(2));
        let today = typed_day("18.12.2026").unwrap();
        assert_eq!(Some(today), typed_day(" 2026-12-18 "));
        assert_eq!(
            [typed_day("12.2026"), typed_day("40.1.2026"), typed_day("")],
            [None; 3]
        );
        assert_eq!(typed_day("1.2.26"), None, "which century is it");
        let midnight = 1_797_544_800;
        let args = |period: Period| period.arguments(today, &zone);
        assert_eq!(
            args(Period::Days(1)),
            [format!("--since=@{midnight} +0000")]
        );
        let week = midnight - 6 * 24 * 3600;
        assert_eq!(args(Period::Days(7)), [format!("--since=@{week} +0000")]);
        let only = Period::Between(today, Some(today));
        let end = midnight + 24 * 3600 - 1;
        assert_eq!(args(only)[1], format!("--until=@{end} +0000"));
        assert_eq!(only.label(), "2026-12-18");
        let first = typed_day("2026-12-01").unwrap();
        assert_eq!(Period::Between(first, None).label(), "Since 2026-12-01");
        assert_eq!(
            Period::Between(first, Some(today)).label(),
            "2026-12-01 - 2026-12-18"
        );
        assert_eq!(
            [Period::Days(1), Period::Days(30), Period::ThisYear].map(Period::label),
            ["Today", "Last 30 days", "This year"]
        );
        assert_eq!(args(Period::ThisYear).len(), 1);
    }

    #[test]
    fn a_period_cuts_off_what_is_older() {
        let folder = Folder::repository("log-period");
        folder.commit("First", &[("a.txt", "a")]);
        let repository = Git::discover(&folder.0).unwrap();
        let count = |time: Period| {
            let filter = Filter {
                time: Some(time),
                ..Filter::default()
            };
            read(&repository, &filter, 0).unwrap().len()
        };
        let long_ago = typed_day("2001-01-01").unwrap();
        assert_eq!(count(Period::Between(long_ago, Some(long_ago))), 0);
        assert_eq!(count(Period::Between(long_ago, None)), 1);
    }

    #[test]
    fn two_branches_are_compared_from_where_they_parted_or_whole() {
        let folder = Folder::repository("log-between");
        folder.commit("First", &[("a.txt", "a\n"), ("b.txt", "b\n")]);
        git(&folder.0, &["switch", "--quiet", "--create", "side"]);
        folder.commit("Side", &[("a.txt", "a\nmore\n")]);
        folder.commit("Side again", &[("new.txt", "n\n")]);
        git(&folder.0, &["switch", "--quiet", "main"]);
        folder.commit("Main", &[("b.txt", "b\nmain\n")]);
        let repository = Git::discover(&folder.0).unwrap();
        let names = |found: &Between| -> Vec<String> {
            let files = found.files.iter();
            files.map(|file| file.name.clone()).collect()
        };
        let added = between(&repository, "main", "side", true).unwrap();
        assert_eq!(names(&added), ["a.txt", "new.txt"]);
        assert_eq!((added.commits, added.files[0].lines), (2, Some((1, 0))));
        let ids = &added.files[1].contents;
        assert!(ids.old.is_empty() && !ids.new.is_empty());
        let whole = between(&repository, "main", "side", false).unwrap();
        assert_eq!(names(&whole), ["a.txt", "b.txt", "new.txt"]);
        assert_ne!(whole.from, added.from);
        assert!(between(&repository, "main", "nowhere", true).is_err());
        // Branches with nothing in common are compared whole.
        git(&folder.0, &["switch", "--quiet", "--orphan", "alone"]);
        folder.commit("Alone", &[("c.txt", "c\n")]);
        let alone = between(&repository, "main", "alone", true).unwrap();
        assert_eq!(names(&alone), ["a.txt", "b.txt", "c.txt"]);
    }

    #[test]
    fn a_commit_tells_what_it_touched() {
        let folder = Folder::repository("log-touched");
        let long = "line\n".repeat(30);
        folder.commit(
            "First\n\nWith a body.",
            &[("a b.txt", &long), ("gone.txt", "g\n")],
        );
        git(&folder.0, &["mv", "a b.txt", "moved.txt"]);
        std::fs::remove_file(folder.0.join("gone.txt")).unwrap();
        std::fs::write(folder.0.join("pixel.bin"), [0, 1, 2]).unwrap();
        folder.commit("Second", &[("new.txt", "1\n2\n")]);
        let repository = Git::discover(&folder.0).unwrap();
        let commits = read(&repository, &Filter::default(), 0).unwrap();
        let files = touched(&repository, base_of(&commits[0]), &commits[0].hash).unwrap();
        let of = |name: &str| files.iter().find(|file| file.name == name).unwrap();
        assert_eq!(of("moved.txt").old_name.as_deref(), Some("a b.txt"));
        assert_eq!(of("gone.txt").change, Change::Deleted);
        assert_eq!(of("new.txt").lines, Some((2, 0)));
        assert_eq!(of("pixel.bin").lines, None);
        let first = touched(&repository, base_of(&commits[1]), &commits[1].hash).unwrap();
        assert_eq!(first.len(), 2);
        assert_eq!(
            message(&repository, &commits[1].hash).unwrap(),
            "First\n\nWith a body."
        );
    }

    #[test]
    fn names_are_sorted_the_current_branch_first() {
        let found = refs(
            "tag: refs/tags/v1, refs/remotes/origin/HEAD, refs/remotes/origin/main, HEAD -> refs/heads/main, refs/stash, refs/notes/x",
        );
        let names: Vec<&str> = found.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["main", "origin/main", "v1", "stash"]);
        assert_eq!(refs("HEAD")[0].kind, RefKind::Head);
        assert!(refs("").is_empty());
    }

    #[test]
    fn dates_are_short_and_name_another_year() {
        let utc = TimeZone::UTC;
        assert_eq!(day(1_797_430_320, 2026, &utc), "16 Dec 14:12");
        assert_eq!(day(1_797_430_320, 2027, &utc), "16 Dec 2026");
        assert_eq!(day(i64::MAX, 2026, &utc), "");
        assert!(full_date(1_797_430_320).ends_with(char::is_numeric));
        assert_eq!(full_date(i64::MAX), "");
    }
}

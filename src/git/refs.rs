//! Branches, tags, the stash and the reflog (spec 8.4 and 8.5).

use super::{Git, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    pub name: String,
    /// Short, for lists.
    pub hash: String,
    pub current: bool,
    /// On a remote, as it was at the last fetch.
    pub remote: bool,
    pub upstream: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub name: String,
    /// Of the commit, also when the tag is an object of its own.
    pub hash: String,
    /// The first line of its message; a plain tag has none.
    pub text: String,
}

/// A point HEAD or the stash was at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Point {
    /// "stash@{0}", "HEAD@{3}".
    pub name: String,
    pub hash: String,
    pub text: String,
    pub time: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Refs {
    pub branches: Vec<Branch>,
    pub tags: Vec<Tag>,
    pub remotes: Vec<String>,
    pub stash: Vec<Point>,
}

impl Refs {
    pub fn read(git: &Git) -> Result<Refs> {
        let text = git.read(&[
            "for-each-ref",
            "--sort=-creatordate",
            "--format=%(refname)%00%(HEAD)%00%(upstream:short)%00\
             %(if)%(*objectname)%(then)%(*objectname:short)%(else)%(objectname:short)%(end)%00\
             %(if)%(*objectname)%(then)%(contents:subject)%(end)",
            "refs/heads",
            "refs/remotes",
            "refs/tags",
        ])?;
        let mut refs = parse(&text);
        refs.remotes = git
            .read(&["remote"])?
            .lines()
            .map(|line| line.trim().to_string())
            .collect();
        refs.stash = points(&git.read(&["stash", "list", POINTS])?);
        Ok(refs)
    }

    pub fn local(&self) -> impl Iterator<Item = &Branch> {
        self.branches.iter().filter(|branch| !branch.remote)
    }

    /// The local branch that stands for one of a server: the one that follows
    /// it, or else the one of the same name.
    pub fn here_as(&self, remote: &str) -> Option<&Branch> {
        let same = remote.split_once('/').map(|(_, name)| name);
        let follows = |branch: &&Branch| branch.upstream.as_deref() == Some(remote);
        let mut local = self.local();
        self.local()
            .find(follows)
            .or_else(|| local.find(|branch| Some(branch.name.as_str()) == same))
    }
}

const POINTS: &str = "--format=%gd%x00%H%x00%gs%x00%ct";

/// Where HEAD was lately, the way back after a reset.
pub fn reflog(git: &Git, count: usize) -> Result<Vec<Point>> {
    let count = format!("--max-count={count}");
    git.read(&["reflog", "show", &count, POINTS])
        .map(|text| points(&text))
}

fn points(text: &str) -> Vec<Point> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split('\0');
            Some(Point {
                name: fields.next()?.to_string(),
                hash: fields.next()?.to_string(),
                text: fields.next()?.to_string(),
                time: fields.next()?.parse().ok()?,
            })
        })
        .collect()
}

fn parse(text: &str) -> Refs {
    let mut refs = Refs::default();
    for line in text.lines() {
        let mut fields = line.split('\0');
        let name = fields.next().unwrap_or_default();
        let current = fields.next() == Some("*");
        let upstream = fields
            .next()
            .filter(|name| !name.is_empty())
            .map(str::to_string);
        let hash = fields.next().unwrap_or_default().to_string();
        if let Some(name) = name.strip_prefix("refs/tags/") {
            refs.tags.push(Tag {
                name: name.to_string(),
                hash,
                text: fields.next().unwrap_or_default().to_string(),
            });
            continue;
        }
        let (name, remote) = match name.strip_prefix("refs/heads/") {
            Some(name) => (name, false),
            None => match name.strip_prefix("refs/remotes/") {
                Some(name) if !name.ends_with("/HEAD") => (name, true),
                _ => continue,
            },
        };
        refs.branches.push(Branch {
            name: name.to_string(),
            hash,
            current,
            remote,
            upstream,
        });
    }
    refs
}

/// Why git would refuse a name for a branch or a tag, in words.
pub fn check_name(name: &str) -> std::result::Result<(), &'static str> {
    if name.is_empty() {
        return Err("Type a name");
    }
    if name.contains(char::is_whitespace) {
        return Err("A name has no spaces");
    }
    let wrong = name.contains(['~', '^', ':', '?', '*', '[', '\\'])
        || name.contains("..")
        || name.contains("@{")
        || name.contains("//")
        || name.starts_with(['-', '/', '.'])
        || name.ends_with(['/', '.'])
        || name.ends_with(".lock");
    if wrong {
        return Err("git doesn't allow this name");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, git};

    #[test]
    fn branches_tags_and_the_stash_are_listed() {
        let origin = Folder::repository("refs-origin");
        origin.commit("First", &[("a.txt", "a\n")]);
        let copy = Folder::new("refs-copy");
        git(
            &copy.0,
            &["clone", "--quiet", &origin.0.to_string_lossy(), "."],
        );
        git(&copy.0, &["config", "user.email", "tom@example.com"]);
        git(&copy.0, &["config", "user.name", "Tom Hale"]);
        git(&copy.0, &["branch", "--no-track", "feature/search"]);
        git(&copy.0, &["tag", "v0.2.0"]);
        copy.write("a.txt", "b\n");
        git(
            &copy.0,
            &["stash", "push", "--quiet", "-m", "half of the search"],
        );
        let repository = Git::discover(&copy.0).unwrap();
        let refs = Refs::read(&repository).unwrap();
        let main = refs.local().find(|branch| branch.name == "main").unwrap();
        assert!(main.current && main.upstream.as_deref() == Some("origin/main"));
        assert_eq!(refs.local().count(), 2);
        let here = |remote: &str| refs.here_as(remote).map(|branch| branch.name.as_str());
        assert_eq!(here("origin/main"), Some("main"), "it follows this one");
        assert_eq!(here("origin/feature/search"), Some("feature/search"));
        assert_eq!(here("origin/search"), None);
        assert!(
            refs.branches
                .iter()
                .any(|b| b.remote && b.name == "origin/main")
        );
        assert_eq!(refs.tags[0].name, "v0.2.0");
        assert_eq!(refs.tags[0].hash, main.hash);
        assert!(main.hash.len() >= 7);
        assert_eq!(refs.remotes, ["origin"]);
        assert_eq!(refs.stash[0].name, "stash@{0}");
        assert_eq!(refs.stash[0].text, "On main: half of the search");
    }

    #[test]
    fn a_tag_with_a_message_names_its_commit() {
        let folder = Folder::repository("refs-tags");
        folder.commit("First", &[("a.txt", "a")]);
        git(&folder.0, &["tag", "plain"]);
        let message = "The first one that is sold\n\nMore about it";
        git(
            &folder.0,
            &["tag", "--annotate", "v1.0.0", "--message", message],
        );
        let refs = Refs::read(&Git::discover(&folder.0).unwrap()).unwrap();
        let tag = |name: &str| refs.tags.iter().find(|tag| tag.name == name).unwrap();
        assert_eq!(tag("v1.0.0").text, "The first one that is sold");
        assert_eq!(tag("v1.0.0").hash, refs.branches[0].hash);
        assert_eq!(tag("plain").text, "");
    }

    #[test]
    fn the_reflog_leads_back() {
        let folder = Folder::repository("reflog");
        folder.commit("First", &[("a.txt", "a")]);
        folder.commit("Second", &[("a.txt", "b")]);
        git(&folder.0, &["reset", "--quiet", "--hard", "HEAD~1"]);
        let repository = Git::discover(&folder.0).unwrap();
        let points = reflog(&repository, 10).unwrap();
        assert_eq!(points.len(), 3);
        assert_eq!(points[0].name, "HEAD@{0}");
        assert_eq!(points[0].text, "reset: moving to HEAD~1");
        assert_eq!(points[0].hash, points[2].hash);
    }

    #[test]
    fn names_git_refuses_are_caught_before_it_is_asked() {
        for good in ["main", "feature/lanes", "fix-12", "v0.3.0"] {
            assert_eq!(check_name(good), Ok(()), "{good}");
        }
        for bad in [
            "", "a b", "a..b", "-x", "x/", "a~1", "a.lock", "a//b", ".a", "@{1}",
        ] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }
}

//! Who wrote each line and when (spec 8.5).

use super::{Git, Result};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Source {
    pub hash: String,
    pub author: String,
    /// Seconds since 1970.
    pub time: i64,
    pub summary: String,
}

impl Source {
    /// A line changed since the last commit has no commit yet.
    pub fn is_uncommitted(&self) -> bool {
        self.hash.bytes().all(|digit| digit == b'0')
    }
}

/// The commit behind each line of `text`, the text as it is in the editor.
pub fn read(git: &Git, name: &str, text: &str) -> Result<Vec<Arc<Source>>> {
    git.read_with(
        &["blame", "--porcelain", "--contents", "-", "--", name],
        text.as_bytes(),
    )
    .map(|text| parse(&text))
}

fn parse(text: &str) -> Vec<Arc<Source>> {
    // A commit is described only the first time it appears.
    let mut known: HashMap<String, Source> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut hash = String::new();
    for line in text.lines() {
        if line.starts_with('\t') {
            order.push(hash.clone());
            continue;
        }
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        if key.len() >= 40 && key.bytes().all(|digit| digit.is_ascii_hexdigit()) {
            hash = key.to_string();
            known.entry(hash.clone()).or_insert_with(|| Source {
                hash: hash.clone(),
                ..Source::default()
            });
            continue;
        }
        let Some(source) = known.get_mut(&hash) else {
            continue;
        };
        match key {
            "author" => source.author = value.to_string(),
            "author-time" => source.time = value.parse().unwrap_or_default(),
            "summary" => source.summary = value.to_string(),
            _ => {}
        }
    }
    let known: HashMap<String, Arc<Source>> = known
        .into_iter()
        .map(|(hash, source)| (hash, Arc::new(source)))
        .collect();
    order
        .iter()
        .filter_map(|hash| known.get(hash).cloned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn every_line_of_the_editor_has_its_source() {
        let folder = Folder::repository("blame");
        folder.commit("First lines", &[("a.txt", "one\ntwo\n")]);
        folder.commit("A third one", &[("a.txt", "one\ntwo\nthree\n")]);
        let repository = Git::discover(&folder.0).unwrap();
        let lines = read(&repository, "a.txt", "one\nnew\ntwo\nthree\n").unwrap();
        let summaries: Vec<&str> = lines.iter().map(|s| s.summary.as_str()).collect();
        assert_eq!(summaries[0], "First lines");
        assert!(lines[1].is_uncommitted());
        assert_eq!(summaries[3], "A third one");
        assert_eq!(lines[0].author, "Iryna Kovalenko");
        assert!(!lines[0].is_uncommitted() && lines[0].time > 0);
        assert!(Arc::ptr_eq(&lines[0], &lines[2]));
        assert!(read(&repository, "untracked.txt", "a").is_err());
    }
}

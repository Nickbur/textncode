//! Which files hide under which in the tree, such as `package-lock.json`
//! under `package.json` (spec 7.2). The rules are those of VS Code, written
//! in a line: "*.ts: $1.js, $1.d.ts; package.json: package-lock.json". A test
//! needs no rule: its name tells which file it is about, in any language.

use std::collections::HashMap;

/// The words that make a name one of a test: `app.test.ts`, `app_spec.rb`,
/// `app_unittest.cc`.
const MARKS: [&str; 6] = ["test", "tests", "spec", "specs", "unittest", "e2e"];

/// What holds no code is not a test, whatever it is called: `api-spec.md`,
/// `settings.test.json`.
const NOT_CODE: [&str; 18] = [
    "css", "html", "jpeg", "jpg", "json", "less", "md", "mdx", "pdf", "png", "sass", "scss", "svg",
    "toml", "txt", "xml", "yaml", "yml",
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Nesting {
    rules: Vec<Rule>,
    tests: bool,
}

/// The files of a list by their places in it, and which hide under which.
#[derive(Debug, Default)]
pub struct Nested {
    parents: HashMap<usize, usize>,
    children: HashMap<usize, Vec<usize>>,
}

impl Nested {
    pub fn parent(&self, index: usize) -> Option<usize> {
        self.parents.get(&index).copied()
    }

    /// What hides under a file, in the order of the list.
    pub fn children(&self, index: usize) -> &[usize] {
        self.children.get(&index).map_or(&[], Vec::as_slice)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Rule {
    parent: Pattern,
    children: Vec<String>,
}

/// A name with at most one star.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Pattern {
    before: String,
    /// `None` for a name without a star.
    after: Option<String>,
}

impl Pattern {
    fn new(text: &str) -> Pattern {
        match text.split_once('*') {
            Some((before, after)) => Pattern {
                before: before.to_string(),
                after: Some(after.to_string()),
            },
            None => Pattern {
                before: text.to_string(),
                after: None,
            },
        }
    }

    /// What the star stands for in `name`.
    fn star<'a>(&self, name: &'a str) -> Option<&'a str> {
        match &self.after {
            None => (name == self.before).then_some(""),
            Some(after) => {
                let rest = name.strip_prefix(self.before.as_str())?;
                rest.strip_suffix(after.as_str())
            }
        }
    }
}

impl Nesting {
    /// `tests` tells whether a test hides under the file it is about.
    pub fn new(rules: &str, tests: bool) -> Nesting {
        let rule = |rule: &str| {
            let (parent, children) = rule.split_once(':')?;
            Some(Rule {
                parent: Pattern::new(parent.trim()),
                children: children
                    .split(',')
                    .map(|child| child.trim().to_string())
                    .filter(|child| !child.is_empty())
                    .collect(),
            })
        };
        Nesting {
            rules: rules.split(';').filter_map(rule).collect(),
            tests,
        }
    }

    /// What hides under what among `names`. They may have folders in front,
    /// with slashes: only files of one folder hide under each other.
    pub fn nested<S: AsRef<str>>(&self, names: &[S]) -> Nested {
        let mut folders: HashMap<&str, (Vec<usize>, Vec<&str>)> = HashMap::new();
        for (index, name) in names.iter().enumerate() {
            let name = name.as_ref();
            let (folder, own) = name.rsplit_once('/').unwrap_or(("", name));
            let (places, files) = folders.entry(folder).or_default();
            places.push(index);
            files.push(own);
        }
        let mut nested = Nested::default();
        for (places, files) in folders.values() {
            for (child, parent) in self.parents(files) {
                let (child, parent) = (places[child], places[parent]);
                nested.parents.insert(child, parent);
                nested.children.entry(parent).or_default().push(child);
            }
        }
        for children in nested.children.values_mut() {
            children.sort_unstable();
        }
        nested
    }

    /// For every file that hides under another one, the place of that one in
    /// `names`. An empty name stands for something that takes no part.
    fn parents(&self, names: &[&str]) -> HashMap<usize, usize> {
        let mut parents: HashMap<usize, usize> = HashMap::new();
        let known = || {
            names
                .iter()
                .enumerate()
                .filter(|(_, name)| !name.is_empty())
        };
        let places: HashMap<&str, usize> = known().map(|(index, name)| (*name, index)).collect();
        for rule in &self.rules {
            for (parent, name) in known() {
                let Some(star) = rule.parent.star(name) else {
                    continue;
                };
                let mut hide = |index: usize| {
                    if index != parent {
                        parents.entry(index).or_insert(parent);
                    }
                };
                for child in &rule.children {
                    let child = Pattern::new(&child.replace("$1", star));
                    if child.after.is_none() {
                        let place = places.get(child.before.as_str()).copied();
                        place.into_iter().for_each(&mut hide);
                    } else {
                        known()
                            .filter(|(_, other)| child.star(other).is_some())
                            .for_each(|(index, _)| hide(index));
                    }
                }
            }
        }
        if self.tests {
            for (test, file) in tests(names) {
                parents.entry(test).or_insert(file);
            }
        }
        // A file under one that is hidden itself goes to the top one; two that
        // would hide each other both stay.
        let top = |index: usize| {
            let mut at = index;
            for _ in 0..names.len() {
                match parents.get(&at) {
                    Some(parent) => at = *parent,
                    None => return Some(at),
                }
            }
            None
        };
        parents
            .keys()
            .filter_map(|index| Some((*index, top(*index)?)))
            .collect()
    }
}

/// A name without its last ending, and the ending: "app.test" and "ts".
fn split(name: &str) -> (&str, &str) {
    name.rsplit_once('.').unwrap_or((name, ""))
}

/// The tests among `names`, each with the place of the file it is about.
fn tests(names: &[&str]) -> Vec<(usize, usize)> {
    let mut stems: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, name) in names.iter().enumerate() {
        let (stem, _) = split(name);
        if !stem.is_empty() {
            stems.entry(stem).or_default().push(index);
        }
    }
    let file_of = |test: &str| {
        let (stem, ending) = split(test);
        if NOT_CODE.contains(&ending) {
            return None;
        }
        let mut subject = subject(stem)?;
        loop {
            if let Some(files) = stems.get(subject) {
                let nearness = |at: &usize| (distance(ending, split(names[*at]).1), names[*at]);
                return files.iter().copied().min_by_key(nearness);
            }
            // "store.sync.test.ts" is one of several tests of "store.ts".
            subject = subject.rsplit_once('.')?.0;
        }
    };
    let found = names.iter().enumerate();
    found
        .filter_map(|(index, name)| Some((index, file_of(name)?)))
        .collect()
}

/// What a test is about, by its name without the ending.
fn subject(stem: &str) -> Option<&str> {
    let is_mark = |word: &str| MARKS.iter().any(|mark| word.eq_ignore_ascii_case(mark));
    stem.rsplit_once(['.', '_', '-'])
        .filter(|(_, word)| is_mark(word))
        .map(|(subject, _)| subject)
        .or_else(|| stem.strip_prefix("test_"))
        // AppTest, AppTests
        .or_else(|| stem.strip_suffix("Test"))
        .or_else(|| stem.strip_suffix("Tests"))
        .filter(|subject| !subject.is_empty())
}

/// How far the ending of a file is from that of its test. Most are the same,
/// but `app.test.ts` can be about `app.vue` and `app_test.exs` about `app.ex`.
fn distance(test: &str, file: &str) -> u8 {
    if test == file {
        0
    } else if NOT_CODE.contains(&file) {
        3
    } else if test.starts_with(file) || file.starts_with(test) {
        1
    } else {
        2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: &str = "*.ts: $1.js, $1.d.ts; *.js: $1.js.map, $1.min.js; \
        tsconfig.json: tsconfig.*.json; package.json: package-lock.json";

    fn told_by(nesting: &Nesting, names: &[&str]) -> Vec<String> {
        let nested = nesting.nested(names);
        let hidden = |(index, name): (usize, &&str)| {
            let parent = nested.parent(index)?;
            assert!(nested.children(parent).contains(&index));
            Some(format!("{name} < {}", names[parent]))
        };
        names.iter().enumerate().filter_map(hidden).collect()
    }

    fn told(rules: &str, names: &[&str]) -> Vec<String> {
        told_by(&Nesting::new(rules, false), names)
    }

    /// What the tests among `names` hide under.
    fn tested(names: &[&str]) -> Vec<String> {
        told_by(&Nesting::new(RULES, true), names)
    }

    #[test]
    fn files_hide_under_the_one_they_come_from() {
        let names = [
            "a.js",
            "a.js.map",
            "a.ts",
            "b.js",
            "package-lock.json",
            "package.json",
            "tsconfig.build.json",
            "tsconfig.json",
        ];
        assert_eq!(
            told(RULES, &names),
            [
                "a.js < a.ts",
                "a.js.map < a.ts",
                "package-lock.json < package.json",
                "tsconfig.build.json < tsconfig.json"
            ]
        );
    }

    #[test]
    fn nothing_hides_without_its_parent_or_a_rule() {
        assert!(told(RULES, &["package-lock.json", "a.d.ts"]).is_empty());
        assert!(told("", &["package-lock.json", "package.json"]).is_empty());
        assert!(told("no colon", &["a", "b"]).is_empty());
        assert!(told("a: b; b: a", &["a", "b"]).is_empty());
    }
    #[test]
    fn only_files_of_one_folder_hide_under_each_other() {
        let names = ["package.json", "web/package-lock.json", "web/package.json"];
        assert_eq!(
            told(RULES, &names),
            ["web/package-lock.json < web/package.json"]
        );
        assert!(tested(&["src/app.ts", "tests/app.test.ts"]).is_empty());
    }

    #[test]
    fn what_hides_under_a_file_keeps_its_order() {
        let names = ["b.js.map", "b.min.js", "b.ts", "b.js", "c.ts"];
        let nested = Nesting::new(RULES, false).nested(&names);
        assert_eq!(nested.children(2), [0, 1, 3]);
        assert!(nested.children(4).is_empty() && nested.parent(2).is_none());
    }

    #[test]
    fn a_test_hides_under_its_file_in_any_language() {
        for (test, file) in [
            ("dpop.test.ts", "dpop.ts"),
            ("app.component.spec.ts", "app.component.ts"),
            ("app.e2e-spec.ts", "app.ts"),
            ("unslop-check.test.mjs", "unslop-check.mjs"),
            ("server_test.go", "server.go"),
            ("test_client.py", "client.py"),
            ("client_test.py", "client.py"),
            ("window_tests.rs", "window.rs"),
            ("cart_spec.rb", "cart.rb"),
            ("buffer_unittest.cc", "buffer.cc"),
            ("CartTest.php", "Cart.php"),
            ("RingTests.swift", "Ring.swift"),
            ("URLTest.kt", "URL.kt"),
            ("Deploy.Tests.ps1", "Deploy.ps1"),
            ("parser_test.unheard-of", "parser.unheard-of"),
        ] {
            assert_eq!(tested(&[test, file]), [format!("{test} < {file}")]);
            assert!(told(RULES, &[test, file]).is_empty(), "{test}");
        }
    }

    #[test]
    fn a_test_takes_the_file_that_is_nearest() {
        let beside = |names: &[&str]| tested(names).join(", ");
        assert_eq!(
            beside(&["Tab.css", "Tab.jsx", "Tab.test.js", "Tab.vue"]),
            "Tab.test.js < Tab.jsx"
        );
        assert_eq!(
            beside(&["Tab.scss", "Tab.test.ts", "Tab.vue"]),
            "Tab.test.ts < Tab.vue"
        );
        assert_eq!(
            beside(&["ring.ex", "ring.md", "ring_test.exs"]),
            "ring_test.exs < ring.ex"
        );
        assert_eq!(
            beside(&["tokens.scss", "tokens.test.ts"]),
            "tokens.test.ts < tokens.scss"
        );
        assert_eq!(beside(&["run", "run_test"]), "run_test < run");
    }

    #[test]
    fn several_tests_of_a_file_hide_together() {
        assert_eq!(
            tested(&[
                "store.js",
                "store.sync.test.ts",
                "store.test.ts",
                "store.ts",
                "sync.store.test.ts"
            ]),
            [
                "store.js < store.ts",
                "store.sync.test.ts < store.ts",
                "store.test.ts < store.ts"
            ]
        );
        // What was made of a test goes along with it.
        assert_eq!(
            tested(&["a.test.js", "a.test.ts", "a.ts"]),
            ["a.test.js < a.ts", "a.test.ts < a.ts"]
        );
    }

    #[test]
    fn what_only_looks_like_a_test_stays() {
        for names in [
            ["latest.ts", "la.ts"],
            ["contest.php", "con.php"],
            ["api-spec.md", "api.md"],
            ["settings.test.json", "settings.json"],
            ["test-utils.ts", "utils.ts"],
            ["ClusterSpec.java", "Cluster.java"],
            [".env.test", ".env"],
            ["test.ts", "spec.ts"],
            [".tab.test.ts", ""],
            ["lonely.test.ts", "other.ts"],
        ] {
            assert!(tested(&names).is_empty(), "{names:?}");
        }
    }
}

//! Which files hide under which in the tree, such as `package-lock.json`
//! under `package.json` (spec 7.2). The rules are those of VS Code, written
//! in a line: "*.ts: $1.js, $1.d.ts; package.json: package-lock.json".

use std::collections::HashMap;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Nesting(Vec<Rule>);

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
    pub fn new(rules: &str) -> Nesting {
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
        Nesting(rules.split(';').filter_map(rule).collect())
    }

    /// For every file that hides under another one, the place of that one in
    /// `names`.
    pub fn parents(&self, names: &[String]) -> HashMap<usize, usize> {
        let mut parents: HashMap<usize, usize> = HashMap::new();
        for rule in &self.0 {
            for (parent, name) in names.iter().enumerate() {
                let Some(star) = rule.parent.star(name) else {
                    continue;
                };
                for child in &rule.children {
                    let child = Pattern::new(&child.replace("$1", star));
                    for (index, other) in names.iter().enumerate() {
                        if index != parent && child.star(other).is_some() {
                            parents.entry(index).or_insert(parent);
                        }
                    }
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: &str = "*.ts: $1.js, $1.d.ts; *.js: $1.js.map, $1.min.js; \
        tsconfig.json: tsconfig.*.json; package.json: package-lock.json";

    fn told(rules: &str, names: &[&str]) -> Vec<String> {
        let names: Vec<String> = names.iter().map(ToString::to_string).collect();
        let mut told: Vec<String> = Nesting::new(rules)
            .parents(&names)
            .into_iter()
            .map(|(child, parent)| format!("{} < {}", names[child], names[parent]))
            .collect();
        told.sort();
        told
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
}

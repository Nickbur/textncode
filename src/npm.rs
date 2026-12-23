//! The scripts of a `package.json` (spec 9.6): their names, what they run and
//! where they stand in the file.

use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Script {
    pub name: String,
    pub runs: String,
    /// The line of the script, from 0.
    pub line: usize,
    /// The bytes of its name between the quotes.
    pub at: Range<usize>,
}

/// The scripts in the order of the file. A file that is being typed is often
/// not valid JSON, so this reads as far as the text makes sense.
pub fn scripts(text: &str) -> Vec<Script> {
    let mut reader = Reader { text, at: 0 };
    let mut found = Vec::new();
    if !reader.take(b'{') {
        return found;
    }
    while let Some((key, _)) = reader.key() {
        if key == "scripts" && reader.peek() == Some(b'{') {
            reader.at += 1;
            while let Some((name, at)) = reader.key() {
                let Some((runs, _)) = reader.string() else {
                    break;
                };
                found.push(Script {
                    name,
                    runs,
                    line: text[..at.start].matches('\n').count(),
                    at,
                });
                reader.take(b',');
            }
            return found;
        }
        if !reader.skip_value() {
            break;
        }
        reader.take(b',');
    }
    found
}

/// The way npm is told to run a script; `None` for a name a command line
/// can't carry.
pub fn command(name: &str) -> Option<String> {
    // A terminal takes a control character for a key that was pressed, and
    // PowerShell takes typographic quotes for plain ones.
    // unslop-allow: these are the characters a name is refused for
    let breaks = |c: char| c.is_control() || "\"'%$`\\!\u{201c}\u{201d}\u{201e}".contains(c);
    // zsh expands `*`, and PowerShell reads a leading `@` as its own.
    let plain = |c: char| c.is_alphanumeric() || "-_.:/@+".contains(c);
    if name.is_empty() || name.contains(breaks) {
        None
    } else if name.chars().all(plain) && !name.starts_with('@') {
        Some(format!("npm run {name}"))
    } else {
        Some(format!("npm run \"{name}\""))
    }
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl Reader<'_> {
    fn bytes(&self) -> &[u8] {
        self.text.as_bytes()
    }

    /// The next byte that means something.
    fn peek(&mut self) -> Option<u8> {
        while self.bytes().get(self.at)?.is_ascii_whitespace() {
            self.at += 1;
        }
        Some(self.bytes()[self.at])
    }

    fn take(&mut self, wanted: u8) -> bool {
        let there = self.peek() == Some(wanted);
        self.at += usize::from(there);
        there
    }

    fn string(&mut self) -> Option<(String, Range<usize>)> {
        if !self.take(b'"') {
            return None;
        }
        let start = self.at;
        loop {
            match self.bytes().get(self.at)? {
                b'"' => break,
                b'\\' => self.at += 2,
                b'\n' => return None,
                _ => self.at += 1,
            }
        }
        let inside = start..self.at;
        self.at += 1;
        let value = serde_json::from_str(self.text.get(start - 1..self.at)?).ok()?;
        Some((value, inside))
    }

    fn key(&mut self) -> Option<(String, Range<usize>)> {
        let key = self.string()?;
        self.take(b':').then_some(key)
    }

    fn skip_value(&mut self) -> bool {
        let mut depth = 0usize;
        while let Some(byte) = self.peek() {
            match byte {
                b'"' => {
                    if self.string().is_none() {
                        return false;
                    }
                }
                b'{' | b'[' => {
                    depth += 1;
                    self.at += 1;
                }
                b'}' | b']' if depth > 0 => {
                    depth -= 1;
                    self.at += 1;
                }
                b'}' | b',' if depth == 0 => return true,
                _ => {
                    self.at += 1;
                    continue;
                }
            }
            if depth == 0 {
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACKAGE: &str = r#"{
    "name": "harbor",
    "files": ["dist", { "scripts": "no" }],
    "private": true,
    "scripts": {
        "serve": "vite --host",
        "build": "node -e \"1\" && vite build"
    },
    "dependencies": {}
}
"#;

    #[test]
    fn scripts_come_in_order_with_their_lines() {
        let found = scripts(PACKAGE);
        let told: Vec<_> = found
            .iter()
            .map(|script| (script.name.as_str(), script.runs.as_str(), script.line))
            .collect();
        assert_eq!(
            told,
            [
                ("serve", "vite --host", 5),
                ("build", "node -e \"1\" && vite build", 6)
            ]
        );
        assert_eq!(&PACKAGE[found[1].at.clone()], "build");
    }

    #[test]
    fn a_file_in_the_middle_of_typing_gives_what_makes_sense() {
        assert!(scripts("").is_empty());
        assert!(scripts("[]").is_empty());
        assert!(scripts(r#"{"name": "x"}"#).is_empty());
        assert!(scripts(r#"{"name": "x", "scripts"#).is_empty());
        assert!(scripts(r#"{"a": [1, "b"#).is_empty());
        assert!(scripts(r#"{"scripts": 4}"#).is_empty());
        let half = scripts("{\"scripts\": {\"a\": \"one\", \"b\": \"tw\n");
        assert_eq!(half.len(), 1);
        let broken = scripts(r#"{"scripts": {"a": "one", "b": 2, "c": "three"}}"#);
        assert_eq!(broken.len(), 1);
    }

    #[test]
    fn a_name_is_quoted_when_it_has_to_be() {
        assert_eq!(command("db:migrate").unwrap(), "npm run db:migrate");
        assert_eq!(command("my script").unwrap(), "npm run \"my script\"");
        assert_eq!(command("a\" & calc"), None);
        assert_eq!(command("%PATH%"), None);
        assert_eq!(command(""), None);
    }

    #[test]
    fn a_name_is_never_read_as_something_else() {
        assert_eq!(command("test:*").unwrap(), "npm run \"test:*\"");
        assert_eq!(command("@all").unwrap(), "npm run \"@all\"");
        assert_eq!(command("lint@ci").unwrap(), "npm run lint@ci");
        // unslop-allow: the quotes PowerShell would read as its own
        for name in ["a\u{3}rm x", "a\rb", "a\u{201d}; calc; \u{201c}"] {
            assert_eq!(command(name), None, "{name:?}");
        }
    }
}

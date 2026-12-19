//! The list of an interactive rebase (spec 9.3): what stands on its lines, and
//! whether git can work through it.

/// What can be done with a commit, with the words for a hint.
pub const COMMANDS: [(&str, &str); 6] = [
    ("pick", "Take the commit as it is"),
    ("reword", "Take it and write its message again"),
    ("edit", "Stop there, so that the commit can be changed"),
    (
        "squash",
        "Put it into the commit above, with both messages to edit",
    ),
    ("fixup", "Put it into the commit above and drop its message"),
    ("drop", "Leave the commit out"),
];

/// Lines that are about something else than a commit.
const OTHERS: [&str; 15] = [
    "exec",
    "x",
    "break",
    "b",
    "label",
    "l",
    "reset",
    "t",
    "merge",
    "m",
    "update-ref",
    "u",
    "noop",
    "cut",
    "pin",
];

/// "p", "pick" -> "pick"
fn command_of(word: &str) -> Option<&'static str> {
    COMMANDS
        .iter()
        .map(|(name, _)| *name)
        .find(|name| *name == word || word.len() == 1 && name.starts_with(word))
}

/// The command of a line and what follows it, if the line is about a commit.
fn parts(line: &str) -> Option<(&'static str, &str)> {
    let (word, rest) = line.trim_start().split_once(char::is_whitespace)?;
    let command = command_of(word)?;
    let rest = rest.trim_start();
    // "fixup -C" takes the message of the second commit.
    let flag = ["-C ", "-c "]
        .iter()
        .find_map(|flag| rest.strip_prefix(flag));
    Some((command, flag.unwrap_or(rest)))
}

/// The same line with another command; `None` when nothing would change.
pub fn with_command(line: &str, command: &str) -> Option<String> {
    let (_, rest) = parts(line)?;
    Some(format!("{command} {rest}")).filter(|new| new != line)
}

/// How many commits the list names.
pub fn count(text: &str) -> usize {
    text.lines().filter_map(parts).count()
}

/// Why git would stumble over the list. `begins` is one that was not started
/// yet: its first commit has nothing above it.
pub fn check(text: &str, begins: bool) -> Result<(), String> {
    let mut above = !begins;
    let mut any = false;
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        any = true;
        match parts(line) {
            Some(("squash" | "fixup", _)) if !above => {
                return Err("The first commit has none above it to go into".into());
            }
            Some(("drop", _)) => {}
            Some(_) => above = true,
            None => {
                let word = line.split_whitespace().next().unwrap_or_default();
                if !OTHERS.contains(&word) {
                    return Err(format!("Line {}: git has no command \"{word}\"", index + 1));
                }
            }
        }
    }
    any.then_some(())
        .ok_or_else(|| "The list is empty; to call the rebase off press Cancel".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "pick a1a1a1a The first one\np b2b2b2b Second\n\n# Rebase 1..3\nexec make\n";

    #[test]
    fn a_line_gets_another_command() {
        assert_eq!(
            with_command("pick a1 First", "squash").unwrap(),
            "squash a1 First"
        );
        assert_eq!(
            with_command("f -C a1 First", "reword").unwrap(),
            "reword a1 First"
        );
        assert_eq!(with_command("drop a1 First", "drop"), None);
        for other in ["# pick a1 First", "exec make", "", "break"] {
            assert_eq!(with_command(other, "drop"), None, "{other}");
        }
        assert_eq!(count(LIST), 2);
    }

    #[test]
    fn a_list_git_would_stumble_over_is_found() {
        assert_eq!(check(LIST, true), Ok(()));
        let first = LIST.replace("pick", "squash");
        assert!(check(&first, true).unwrap_err().contains("none above it"));
        assert_eq!(
            check(&first, false),
            Ok(()),
            "some commits are done already"
        );
        let dropped = "drop a1 First\nfixup b2 Second\n";
        assert!(check(dropped, true).is_err());
        let typo = LIST.replace("p b2", "pikc b2");
        assert_eq!(
            check(&typo, true).unwrap_err(),
            "Line 2: git has no command \"pikc\""
        );
        assert!(check("# only words\n", true).unwrap_err().contains("empty"));
    }
}

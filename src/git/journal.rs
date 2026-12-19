//! The commands git was given lately and how they ended, for "Show git
//! output" (spec 8.7).

use super::GitError;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

const MOST: usize = 500;

static LINES: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// Write a command down. Those that only read are told when they fail: every
/// look at the repositories is a handful of them.
pub(super) fn note(
    folder: &Path,
    command: &str,
    took: Duration,
    reads: bool,
    ended: Result<(), &GitError>,
) {
    if reads && ended.is_ok() {
        return;
    }
    let now = Timestamp::now().to_zoned_datetime(TimeZone::system());
    let time = now.strftime("%H:%M:%S");
    let mut entry = format!(
        "{time} {}> {command} ({} ms)",
        crate::files::name_of(folder),
        took.as_millis()
    );
    if let Err(error) = ended {
        let code = error
            .code
            .map_or("no exit code".into(), |code| format!("exit code {code}"));
        entry.push_str(&format!("\n{code}\n{}", error.said.trim_end()));
    }
    let mut lines = LINES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    lines.push_back(entry);
    if lines.len() > MOST {
        lines.pop_front();
    }
}

pub fn text() -> String {
    let lines = LINES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if lines.is_empty() {
        return "git has not changed anything since the app was started.\n".into();
    }
    lines.iter().map(|entry| format!("{entry}\n")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_and_failures_are_written_down() {
        let folder = Path::new("/work/harbor-journal");
        let took = Duration::from_millis(12);
        note(folder, "git status", took, true, Ok(()));
        note(folder, "git commit", took, false, Ok(()));
        let error = GitError {
            command: "git push".into(),
            code: Some(1),
            said: "error: rejected\n".into(),
        };
        note(folder, "git push", took, false, Err(&error));
        let own: String = text()
            .split_inclusive('\n')
            .skip_while(|line| !line.contains("harbor-journal"))
            .collect();
        assert!(own.contains("harbor-journal> git commit (12 ms)"));
        assert!(own.contains("git push (12 ms)\nexit code 1\nerror: rejected"));
        assert!(!own.contains("harbor-journal> git status"));
    }
}

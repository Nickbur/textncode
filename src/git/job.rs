//! A command that can be watched and stopped while it runs (spec 8.1 and 9.1).
//! The job belongs to the thread that works: whatever git runs there reports
//! to it, so the functions between the window and git know nothing about it.

use crate::files::logged;
use std::cell::RefCell;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// Commands that wait for a server, or for the hooks of a commit. The others
/// write files: stopped halfway, they would leave half of them changed.
const STOPPABLE: [&str; 5] = ["fetch", "pull", "push", "clone", "commit"];

/// Commands that tell how far they are.
const TELLING: [&str; 6] = ["fetch", "pull", "push", "clone", "switch", "checkout"];

/// What git counts while it talks to a server or writes files.
const STAGES: [&str; 8] = [
    "Enumerating objects",
    "Counting objects",
    "Compressing objects",
    "Receiving objects",
    "Unpacking objects",
    "Resolving deltas",
    "Writing objects",
    "Updating files",
];

#[derive(Debug, Default)]
pub struct Job {
    stopped: AtomicBool,
    can_stop: AtomicBool,
    is_over: AtomicBool,
    /// "receiving objects 43%".
    step: Mutex<Option<String>>,
    pub limit: Option<Duration>,
}

thread_local! {
    static CURRENT: RefCell<Option<Arc<Job>>> = const { RefCell::new(None) };
}

impl Job {
    /// Work nobody watches, which ends by itself when git doesn't.
    pub fn within(limit: Duration) -> Arc<Job> {
        Arc::new(Job {
            limit: Some(limit),
            ..Job::default()
        })
    }

    pub fn run<T>(self: &Arc<Self>, work: impl FnOnce() -> T) -> T {
        let before = CURRENT.replace(Some(self.clone()));
        let done = work();
        CURRENT.set(before);
        done
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Relaxed)
    }

    pub fn end(&self) {
        self.is_over.store(true, Ordering::Relaxed);
    }

    /// Whether the work has come to its end.
    pub fn is_over(&self) -> bool {
        self.is_over.load(Ordering::Relaxed)
    }

    /// Whether the command that runs now may be stopped.
    pub fn can_stop(&self) -> bool {
        self.can_stop.load(Ordering::Relaxed) && !self.is_stopped()
    }

    /// Whether the command is one that has to come to its end.
    pub(super) fn writes(&self) -> bool {
        !self.can_stop.load(Ordering::Relaxed)
    }

    pub fn step(&self) -> Option<String> {
        self.locked().clone()
    }

    /// Work that is no command of git tells how far it is. It can be stopped
    /// at any point.
    pub fn reach(&self, done: u64, of: u64) {
        let percent = (done as f64 / of.max(1) as f64 * 100.).min(99.) as u32;
        self.can_stop.store(true, Ordering::Relaxed);
        *self.locked() = Some(format!("{percent}%"));
    }

    fn locked(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        self.step
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The next command begins.
    pub(crate) fn begin(&self, args: &[&str]) {
        let stoppable = args.first().is_some_and(|name| STOPPABLE.contains(name));
        self.can_stop.store(stoppable, Ordering::Relaxed);
        *self.locked() = None;
    }

    /// Hear what git has written to its error channel so far.
    pub(crate) fn hear(&self, said: &str) {
        let last = said.split(['\r', '\n']).rev().take(3).find_map(step_of);
        let Some(step) = last else {
            return;
        };
        // From here on the files of the project are written.
        if step.starts_with("updating files") {
            self.can_stop.store(false, Ordering::Relaxed);
        }
        *self.locked() = Some(step);
    }
}

pub(super) fn current() -> Option<Arc<Job>> {
    CURRENT.with_borrow(Clone::clone)
}

/// Whether `--progress` belongs into the command.
pub(super) fn tells(args: &[&str]) -> bool {
    args.first().is_some_and(|name| TELLING.contains(name))
}

/// "receiving objects 43%" of "remote: Receiving objects:  43% (43/100)".
fn step_of(line: &str) -> Option<String> {
    let line = line.trim();
    let line = line.strip_prefix("remote: ").unwrap_or(line);
    let (stage, rest) = line.split_once(':')?;
    let (percent, _) = rest.trim_start().split_once('%')?;
    let known = STAGES.contains(&stage) && percent.bytes().all(|digit| digit.is_ascii_digit());
    known.then(|| format!("{} {percent}%", stage.to_lowercase()))
}

/// What git said without its counting, which nobody reads after the end.
pub(super) fn without_counting(said: &str) -> String {
    let counts = |line: &&str| {
        let line = line.strip_prefix("remote: ").unwrap_or(line).trim();
        STAGES.iter().any(|stage| {
            line.strip_prefix(stage)
                .is_some_and(|rest| rest.starts_with(':'))
        }) || line.starts_with("Delta compression using")
            || line.starts_with("Total ") && line.contains("(delta ")
    };
    let lines = said
        .lines()
        .map(|line| {
            line.trim_end_matches('\r')
                .rsplit('\r')
                .next()
                .unwrap_or(line)
        })
        .filter(|line| !counts(line));
    lines.collect::<Vec<_>>().join("\n")
}

/// So that git and everything it started can be ended together.
pub(super) fn in_a_group(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = command;
}

/// How long git may take to clean up after it was told to end.
const LAST_WORDS: Duration = Duration::from_secs(3);

/// End git with the programs it started: the one that talks to the server, a
/// hook.
pub(super) fn end(child: &mut Child) {
    let number = child.id().to_string();
    let mut command = if cfg!(windows) {
        let mut command = Command::new("taskkill");
        command.args(["/PID", &number, "/T", "/F"]);
        command
    } else {
        let mut command = Command::new("kill");
        command.args(["-TERM", "--", &format!("-{number}")]);
        command
    };
    super::without_window(&mut command);
    let ended = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let told = Instant::now();
    if ended.is_ok_and(|status| status.success()) {
        while told.elapsed() < LAST_WORDS {
            if !matches!(child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    // It may have ended by itself in between.
    let _ = child.kill();
}

/// Whether a command writes the index. The lock of another git must stay when
/// a fetch is stopped.
pub(super) fn locks_index(args: &[&str]) -> bool {
    args.first()
        .is_some_and(|name| ["commit", "pull"].contains(name))
}

/// Locks that git would have taken away itself if it had ended by itself.
/// Those from before `since` belong to another program.
pub(super) fn remove_locks(dir: &Path, since: SystemTime, with_index: bool) {
    let locks = |folder: &Path| -> Vec<std::path::PathBuf> {
        let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
        entries.map(|entry| entry.path()).collect()
    };
    let mut folders = vec![dir.join("refs")];
    let mut found = locks(dir);
    while let Some(folder) = folders.pop() {
        let (inner, files): (Vec<_>, Vec<_>) =
            locks(&folder).into_iter().partition(|path| path.is_dir());
        folders.extend(inner);
        found.extend(files);
    }
    for path in found {
        let is_lock = path.extension().is_some_and(|ending| ending == "lock")
            && (with_index || path.file_name().is_some_and(|name| name != "index.lock"));
        let made = || path.metadata().and_then(|meta| meta.modified());
        if is_lock
            && made().is_ok_and(|made| made >= since)
            && let Err(e) = std::fs::remove_file(&path)
        {
            log::warn!("cannot remove {}: {e}", logged(&path));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::Git;
    use crate::testing::Folder;

    #[test]
    fn the_last_count_is_the_step() {
        let job = Job::default();
        job.begin(&["pull"]);
        assert!(job.can_stop());
        job.hear("remote: Counting objects: 100% (5/5), done.\nReceiving objects:  43% (43/100)\r");
        assert_eq!(job.step().as_deref(), Some("receiving objects 43%"));
        job.hear("From https://example.com/harbor\n");
        assert_eq!(job.step().as_deref(), Some("receiving objects 43%"));
        job.hear("Updating files:  7% (70/1000)\r");
        assert_eq!(job.step().as_deref(), Some("updating files 7%"));
        assert!(!job.can_stop(), "half of the files would be old ones");
        job.begin(&["rebase", "main"]);
        assert_eq!((job.step(), job.can_stop()), (None, false));
    }

    #[test]
    fn counting_is_left_out_of_an_error() {
        // unslop-allow: the words are those of git
        let said = "Enumerating objects: 5, done.\nWriting objects:  50% (1/2)\rWriting objects: 100% (2/2), done.\nTotal 2 (delta 0), reused 0\nTo ../server\n ! [rejected] main -> main\nerror: failed to push\n";
        assert_eq!(
            without_counting(said),
            // unslop-allow: the words are those of git
            "To ../server\n ! [rejected] main -> main\nerror: failed to push"
        );
    }

    #[test]
    fn a_clone_tells_how_far_it_is() {
        let folder = Folder::repository("job-clone");
        folder.commit("First", &[("a.txt", "a"), ("b.txt", "b")]);
        let place = Folder::new("job-clone-to");
        let address = format!("file://{}", folder.0.display()).replace('\\', "/");
        let job = Arc::new(Job::default());
        job.run(|| Git::clone_into(&place.0, &address, "copy"))
            .unwrap();
        assert!(job.step().is_some_and(|step| step.ends_with("100%")));
        assert!(current().is_none());
    }

    /// A commit that waits for its hook for half a minute.
    fn slow(name: &str) -> (Folder, Git) {
        let folder = Folder::repository(name);
        folder.commit("First", &[("a.txt", "a")]);
        let hook = folder.write(".git/hooks/pre-commit", "#!/bin/sh\nsleep 30\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let _ = hook;
        let git = Git::discover(&folder.0).unwrap();
        (folder, git)
    }

    #[test]
    fn a_stopped_commit_ends_at_once_and_leaves_no_lock() {
        let (folder, git) = slow("job-stop");
        folder.write("a.txt", "b");
        let job = Arc::new(Job::default());
        let begun = Instant::now();
        let stopper = std::thread::spawn({
            let job = job.clone();
            move || {
                std::thread::sleep(Duration::from_millis(1500));
                assert!(job.can_stop());
                job.stop();
            }
        });
        let error = job
            .run(|| git.change(&["commit", "--all", "--message", "Second"]))
            .unwrap_err();
        stopper.join().unwrap();
        assert!(begun.elapsed() < Duration::from_secs(20));
        assert_eq!(error.said, "Stopped");
        assert!(!folder.0.join(".git/index.lock").exists());
        // What comes next in the same piece of work doesn't begin.
        assert!(job.run(|| git.change(&["push"])).is_err());
        assert_eq!(git.read(&["log", "--format=%s"]).unwrap(), "First\n");
    }

    #[test]
    fn other_work_tells_its_share_and_can_be_stopped() {
        let job = Job::default();
        assert!(!job.can_stop());
        job.reach(1, 3);
        assert_eq!(job.step().as_deref(), Some("33%"));
        assert!(job.can_stop());
        job.reach(5, 0);
        assert_eq!(job.step().as_deref(), Some("99%"));
        job.stop();
        assert!(job.is_stopped() && !job.can_stop());
    }

    #[test]
    fn a_command_with_a_limit_ends_by_itself() {
        let (folder, git) = slow("job-limit");
        folder.write("a.txt", "b");
        let error = Job::within(Duration::from_millis(800))
            .run(|| git.change(&["commit", "--all", "--message", "Second"]))
            .unwrap_err();
        assert!(error.said.contains("didn't finish"), "{}", error.said);
    }

    #[test]
    fn only_new_locks_are_removed() {
        let folder = Folder::new("job-locks");
        let old = folder.write("old.lock", "");
        std::thread::sleep(Duration::from_millis(50));
        let since = SystemTime::now();
        std::thread::sleep(Duration::from_millis(50));
        let index = folder.write("index.lock", "");
        let branch = folder.write("refs/heads/feature/lanes.lock", "");
        let kept = folder.write("refs/heads/main", "");
        remove_locks(&folder.0, since, false);
        assert!(index.exists() && !branch.exists());
        remove_locks(&folder.0, since, true);
        assert!(old.exists() && kept.exists());
        assert!(!index.exists());
        assert!(locks_index(&["commit"]) && !locks_index(&["fetch"]));
    }
}

//! git, through the user's own program (spec 8.1): the same configuration,
//! hooks, filters and credentials as on the command line. Only formats made
//! for machines are read.

pub mod blame;
pub mod diff;
pub mod editor;
pub mod graph;
pub mod job;
pub mod journal;
pub mod log;
pub mod overlooking;
pub mod refs;
pub mod review;
pub mod status;
pub mod todo;
pub mod versions;

use std::fmt;
use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant, SystemTime};

/// The tree of an empty repository, which the first commit is compared with.
pub const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// What follows it is a name, also when it begins with `-`: a tag of a cloned
/// repository can be called `--exec=...`.
pub const END_OF_OPTIONS: &str = "--end-of-options";

/// What a hook, or a git that started this program as its editor, leaves
/// behind. With these every command would go to that one repository.
const INHERITED: [&str; 7] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
];

/// A command that failed, whole: what was run, how it ended, what git said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitError {
    pub command: String,
    pub code: Option<i32>,
    pub said: String,
}

impl GitError {
    /// For the log: which command failed, without the names in it. git's own
    /// words often have some, too.
    pub fn logged(&self) -> String {
        let command: Vec<&str> = self.command.split_whitespace().take(2).collect();
        let code = self.code.map_or("a stop".into(), |code| code.to_string());
        format!("{} ended with {code}", command.join(" "))
    }

    /// The line that tells the most: git's own "error:" or "fatal:".
    pub fn summary(&self) -> &str {
        let lines = || self.said.lines().map(str::trim).filter(|l| !l.is_empty());
        lines()
            .find_map(|line| {
                line.strip_prefix("fatal: ")
                    .or_else(|| line.strip_prefix("error: "))
            })
            .or_else(|| lines().next())
            .unwrap_or("git gave no reason")
    }

    /// Whether the server didn't know who was asking. Every command asks git for
    /// English (`command`), and ssh knows no other language.
    pub fn needs_sign_in(&self) -> bool {
        const SAID: [&str; 6] = [
            "could not read Username",
            "could not read Password",
            "terminal prompts disabled",
            "Authentication failed",
            "Permission denied (publickey",
            "Host key verification failed",
        ];
        SAID.iter().any(|said| self.said.contains(said))
    }
}

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{}", self.command)?;
        match self.code {
            Some(code) => writeln!(f, "exit code {code}")?,
            None => writeln!(f, "did not finish")?,
        }
        write!(f, "{}", self.said.trim_end())
    }
}

pub type Result<T> = std::result::Result<T, GitError>;

/// A repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Git {
    pub root: PathBuf,
    /// Where it keeps its state: `.git`, or the folder of a worktree.
    pub dir: PathBuf,
}

/// The oldest version everything here works with: the youngest thing that is
/// asked of it is `stash push --staged`.
pub const OLDEST: (u32, u32) = (2, 35);

/// Why nothing can be done with the git of this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unfit {
    Missing,
    /// With its version.
    Old(String),
}

pub fn unfit() -> Option<Unfit> {
    judged(version())
}

fn judged(version: Option<String>) -> Option<Unfit> {
    let Some(version) = version else {
        return Some(Unfit::Missing);
    };
    let mut numbers = version.split('.').map_while(|part| part.parse().ok());
    // A build that calls itself something else is given a chance.
    let found: (u32, u32) = (numbers.next()?, numbers.next().unwrap_or(0));
    (found < OLDEST).then_some(Unfit::Old(version))
}

/// How git marks a submodule in its lists.
const MODULE: &str = "160000";

fn standing_at(commit: &str) -> String {
    format!("Subproject commit {commit}\n")
}

/// The same for a submodule as it is on the disk. Files changed in it make it
/// "dirty".
pub fn module_on_disk(folder: &Path) -> Option<String> {
    let git = Git::at(folder)?;
    let commit = git.read(&["rev-parse", "--verify", "HEAD"]).ok()?;
    let is_clean = git
        .read(&["status", "--porcelain", "-z"])
        .is_ok_and(|changed| changed.is_empty());
    let dirty = if is_clean { "" } else { "-dirty" };
    Some(standing_at(&format!("{}{dirty}", commit.trim())))
}

/// "2.54.0", or `None` when git is not installed.
pub fn version() -> Option<String> {
    let output = command(Path::new("."), &["--version"]).output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    text.split_whitespace().nth(2).map(str::to_string)
}

/// A command that only reads is given up after this long: a disk or a server
/// that doesn't answer would block everything behind it.
const READ_LIMIT: Duration = Duration::from_secs(120);

/// Names longer than this together go through a pipe: Windows takes 32 767
/// characters on a command line, the path of git among them.
const ON_THE_LINE: usize = 16_000;

/// How often a running command looks whether it was stopped.
const LOOK: Duration = Duration::from_millis(100);

fn command(folder: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    let (name, rest) = args.split_at(args.len().min(1));
    let watched = job::current().is_some() && job::tells(args);
    command
        .current_dir(folder)
        .args([
            "--no-pager",
            "-c",
            "core.quotepath=false",
            "-c",
            "color.ui=false",
        ])
        .args(name)
        .args(watched.then_some("--progress"))
        .args(rest)
        // A question nobody can answer would hang forever.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true")
        // Some of its words are looked for. The encoding stays the user's own,
        // also for the hooks.
        .env("LANGUAGE", "en")
        .stdin(Stdio::null());
    for name in INHERITED {
        command.env_remove(name);
    }
    without_window(&mut command);
    job::in_a_group(&mut command);
    command
}

/// A program of the console would flash up a black window on Windows.
fn without_window(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}

impl Git {
    /// The repository `folder` is in, if any.
    pub fn discover(folder: &Path) -> Option<Git> {
        let place = Git {
            root: folder.to_path_buf(),
            dir: folder.to_path_buf(),
        };
        let text = place
            .read(&["rev-parse", "--show-toplevel", "--absolute-git-dir"])
            .ok()?;
        let (root, dir) = text.trim_end().split_once('\n')?;
        // git writes "C:/work"; the rest of the app compares "C:\work".
        let native =
            |path: &str| PathBuf::from(path.trim_end().replace('/', std::path::MAIN_SEPARATOR_STR));
        Some(Git {
            root: native(root),
            dir: native(dir),
        })
    }

    /// The repositories of a folder: the one it is itself, and those directly
    /// inside it. With `above` a folder that has none shows the one it lies
    /// in.
    pub fn inside(folder: &Path, above: bool) -> Vec<Git> {
        let mut found: Vec<Git> = Git::at(folder).into_iter().collect();
        let mut inner: Vec<PathBuf> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.join(".git").exists())
            .collect();
        inner.sort_by_cached_key(|path| path.to_string_lossy().to_lowercase());
        found.extend(inner.iter().filter_map(|path| Git::at(path)));
        if found.is_empty() && above {
            found.extend(Git::discover(folder));
        }
        found
    }

    /// The repository whose root is `folder`.
    fn at(folder: &Path) -> Option<Git> {
        let dir = folder.join(".git");
        if dir.join("HEAD").is_file() {
            return Some(Git {
                root: folder.to_path_buf(),
                dir,
            });
        }
        // A worktree and a submodule have a file there that says where theirs
        // is; git knows how to read it.
        dir.is_file()
            .then(|| Git::discover(folder))
            .flatten()
            .filter(|git| git.root == folder)
    }

    /// What a person calls it: the name of its folder.
    pub fn name(&self) -> String {
        crate::files::name_of(&self.root)
    }

    /// Run a command that changes nothing. It takes no locks, so it never gets
    /// in the way of git in a terminal.
    pub fn read(&self, args: &[&str]) -> Result<String> {
        self.read_bytes(args)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    pub fn read_bytes(&self, args: &[&str]) -> Result<Vec<u8>> {
        let mut command = command(&self.root, args);
        command.env("GIT_OPTIONAL_LOCKS", "0");
        finish(command, args, None, true)
    }

    /// The same for a command on a path, which is taken as it is: `[id].vue`
    /// is no pattern.
    pub fn read_literal(&self, args: &[&str]) -> Result<String> {
        let mut command = command(&self.root, args);
        command
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_LITERAL_PATHSPECS", "1");
        finish(command, args, None, true).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    /// The same with something to read: `git blame --contents -`.
    pub fn read_with(&self, args: &[&str], input: &[u8]) -> Result<String> {
        let mut command = command(&self.root, args);
        command.env("GIT_OPTIONAL_LOCKS", "0");
        finish(command, args, Some(input), true)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Copy a repository into a new folder under `place`.
    pub fn clone_into(place: &Path, address: &str, name: &str) -> Result<String> {
        let args = ["clone", "--", address, name];
        let folder = place.join(name);
        let is_new = !folder.exists();
        let cloned = finish(command(place, &args), &args, None, false);
        // git takes its half of a repository away, unless it was stopped.
        if cloned.is_err()
            && is_new
            && folder.exists()
            && let Err(e) = std::fs::remove_dir_all(&folder)
        {
            ::log::warn!("cannot remove {}: {e}", crate::files::logged(&folder));
        }
        cloned.map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Run a command that changes the repository or the files.
    pub fn change(&self, args: &[&str]) -> Result<String> {
        self.change_with(args, None)
    }

    pub fn change_with(&self, args: &[&str], input: Option<&[u8]>) -> Result<String> {
        self.alter(command(&self.root, args), args, input)
    }

    /// Run a command on files. Their names are taken as they are: git would
    /// read `[id].vue` as a pattern and change `d.vue` as well.
    pub fn change_files(&self, args: &[&str], names: &[String]) -> Result<String> {
        let mut args = args.to_vec();
        let length: usize = names.iter().map(|name| name.len() + 3).sum();
        let input = (length > ON_THE_LINE).then(|| names.join("\0"));
        if input.is_some() {
            args.extend(["--pathspec-from-file=-", "--pathspec-file-nul"]);
        } else {
            args.push("--");
            args.extend(names.iter().map(String::as_str));
        }
        let mut command = command(&self.root, &args);
        command.env("GIT_LITERAL_PATHSPECS", "1");
        self.alter(command, &args, input.as_deref().map(str::as_bytes))
    }

    /// The same with an editor for git to call, see [`editor::Desk`].
    pub fn change_asking(
        &self,
        args: &[&str],
        environment: &[(&'static str, std::ffi::OsString)],
    ) -> Result<String> {
        let mut command = command(&self.root, args);
        editor::set(&mut command, environment);
        self.alter(command, args, None)
    }

    fn alter(&self, command: Command, args: &[&str], input: Option<&[u8]>) -> Result<String> {
        let begun = SystemTime::now();
        let changed = finish(command, args, input, false);
        if changed.as_ref().is_err_and(|error| error.code.is_none()) {
            self.remove_locks(begun, job::locks_index(args));
        }
        changed.map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    /// After a command that was ended from outside.
    fn remove_locks(&self, since: SystemTime, with_index: bool) {
        job::remove_locks(&self.dir, since, with_index);
        // A worktree shares the branches with the main repository.
        if let Ok(shared) = std::fs::read_to_string(self.dir.join("commondir")) {
            job::remove_locks(&self.dir.join(shared.trim()), since, false);
        }
    }

    /// A file as it is in a commit, or in the index with an empty `rev`.
    pub fn file_at(&self, rev: &str, name: &str) -> Result<Vec<u8>> {
        self.read_bytes(&["show", END_OF_OPTIONS, &format!("{rev}:{name}")])
    }

    /// The commit a submodule stands at in a revision, or in the index without
    /// one, in the words of git; `None` for everything that is no submodule.
    pub fn module_at(&self, rev: &str, name: &str) -> Option<String> {
        let listed = if rev.is_empty() {
            self.read_literal(&["ls-files", "--stage", "-z", "--", name])
        } else {
            self.read(&["ls-tree", "-z", END_OF_OPTIONS, rev, "--", name])
        };
        // "160000 <commit> 0" from the index, "160000 commit <commit>" from a
        // tree.
        let listed = listed.ok()?;
        let fields: Vec<&str> = listed.split('\t').next()?.split(' ').collect();
        let [MODULE, first, second] = fields[..] else {
            return None;
        };
        Some(standing_at(if first == "commit" { second } else { first }))
    }

    /// What git calls the contents of some files, such as "HEAD:a.txt", and how
    /// large they are. Nothing of them is read.
    pub fn objects(&self, names: &[String]) -> Vec<Option<(String, u64)>> {
        let asked: String = names.iter().map(|name| format!("{name}\n")).collect();
        let args = ["cat-file", "--batch-check=%(objectname) %(objectsize)"];
        let found = self.read_with(&args, asked.as_bytes()).unwrap_or_default();
        let mut lines = found.lines().map(|line| {
            let (id, size) = line.split_once(' ')?;
            Some((id.to_string(), size.parse().ok()?))
        });
        names.iter().map(|_| lines.next().flatten()).collect()
    }

    /// Write contents into a file, however large they are.
    pub fn write_object(&self, id: &str, file: std::fs::File) -> Result<()> {
        let args = ["cat-file", "blob", id];
        let ended = command(&self.root, &args).stdout(file).output();
        let failed = |code, said: String| GitError {
            command: shown(&args),
            code,
            said,
        };
        match ended {
            Ok(ended) if ended.status.success() => Ok(()),
            Ok(ended) => Err(failed(
                ended.status.code(),
                String::from_utf8_lossy(&ended.stderr).into_owned(),
            )),
            Err(e) => Err(failed(None, e.to_string())),
        }
    }

    /// The merge, rebase, cherry-pick or revert that waits for the user.
    pub fn operation(&self) -> Option<Operation> {
        let has = |name: &str| self.dir.join(name).exists();
        if has("rebase-merge") || has("rebase-apply") {
            Some(Operation::Rebase)
        } else if has("MERGE_HEAD") {
            Some(Operation::Merge)
        } else if has("CHERRY_PICK_HEAD") {
            Some(Operation::CherryPick)
        } else if has("REVERT_HEAD") {
            Some(Operation::Revert)
        } else {
            None
        }
    }

    /// A rebase names its conflicts on another channel than a merge, so the
    /// index is asked.
    pub fn has_conflicts(&self) -> bool {
        self.read(&["diff", "--name-only", "--diff-filter=U"])
            .is_ok_and(|names| !names.trim().is_empty())
    }

    /// Where a waiting rebase stands.
    pub fn step(&self) -> Option<Step> {
        let of = |folder: &str, at: &str, all: &str| {
            let number = |name: &str| -> Option<usize> {
                let text = std::fs::read_to_string(self.dir.join(folder).join(name)).ok()?;
                text.trim().parse().ok()
            };
            number(at).zip(number(all))
        };
        let with_list = of("rebase-merge", "msgnum", "end");
        let (at, all) = with_list.or_else(|| of("rebase-apply", "next", "last"))?;
        let done = std::fs::read_to_string(self.dir.join("rebase-merge/done")).unwrap_or_default();
        let last = done.lines().rfind(|line| !line.trim().is_empty());
        let command = last.and_then(|line| line.split_whitespace().next());
        Some(Step {
            at,
            of: all,
            has_list: with_list.is_some(),
            command: command.unwrap_or_default().to_string(),
        })
    }

    /// The message git prepared for the commit that ends a merge.
    pub fn prepared_message(&self) -> Option<String> {
        let text = std::fs::read_to_string(self.dir.join("MERGE_MSG")).ok()?;
        let lines: Vec<&str> = text.lines().filter(|line| !line.starts_with('#')).collect();
        Some(lines.join("\n").trim().to_string()).filter(|message| !message.is_empty())
    }
}

/// "3 of 7" of a rebase.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Step {
    pub at: usize,
    pub of: usize,
    /// The rest of its list can be edited.
    pub has_list: bool,
    /// What the last line it took says: "pick", "edit".
    pub command: String,
}

impl Step {
    /// It stopped because the list says so, and not because of a conflict.
    pub fn is_to_edit(&self) -> bool {
        matches!(self.command.as_str(), "edit" | "e" | "break" | "b")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

impl Operation {
    pub fn name(self) -> &'static str {
        match self {
            Operation::Merge => "merge",
            Operation::Rebase => "rebase",
            Operation::CherryPick => "cherry-pick",
            Operation::Revert => "revert",
        }
    }
}

/// Run it and write it down. `reads` is a command that changes nothing.
fn finish(command: Command, args: &[&str], input: Option<&[u8]>, reads: bool) -> Result<Vec<u8>> {
    let folder = command
        .get_current_dir()
        .unwrap_or(Path::new(""))
        .to_path_buf();
    let begun = Instant::now();
    let ended = output_of(command, args, input, reads);
    let told = ended.as_ref().map(drop);
    journal::note(&folder, &shown(args), begun.elapsed(), reads, told);
    ended
}

/// Read a pipe to its end beside the work, telling `heard` what came so far.
fn listen(
    mut pipe: impl Read + Send + 'static,
    heard: impl Fn(&[u8]) + Send + 'static,
) -> Receiver<Vec<u8>> {
    let (end, ended) = channel();
    std::thread::spawn(move || {
        let mut all = Vec::new();
        let mut part = vec![0; 64 * 1024];
        while let Ok(count @ 1..) = pipe.read(&mut part) {
            all.extend_from_slice(&part[..count]);
            heard(&all);
        }
        // Nobody waits any more for a command that was given up.
        let _ = end.send(all);
    });
    ended
}

/// Wait until git has closed the pipe. `Err` tells why it was ended before.
fn wait_for(
    pipe: &Receiver<Vec<u8>>,
    child: &mut Child,
    job: Option<&Arc<job::Job>>,
    until: Option<Instant>,
) -> std::result::Result<Vec<u8>, &'static str> {
    loop {
        match pipe.recv_timeout(LOOK) {
            Ok(all) => return Ok(all),
            Err(RecvTimeoutError::Disconnected) => return Ok(Vec::new()),
            Err(RecvTimeoutError::Timeout) => {}
        }
        let stopped = job.is_some_and(|job| job.is_stopped() && !job.writes());
        let late = until.is_some_and(|until| Instant::now() > until);
        if stopped || late {
            job::end(child);
            return Err(if stopped { STOPPED } else { LATE });
        }
    }
}

const STOPPED: &str = "Stopped";
const LATE: &str = "git didn't finish in time and was stopped";

fn output_of(
    mut command: Command,
    args: &[&str],
    input: Option<&[u8]>,
    reads: bool,
) -> Result<Vec<u8>> {
    let error = |code: Option<i32>, said: String| GitError {
        command: shown(args),
        code,
        said,
    };
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    let job = job::current();
    if let Some(job) = &job {
        job.begin(args);
        if job.is_stopped() && !reads {
            return Err(error(None, STOPPED.into()));
        }
    }
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| error(None, format!("git can't be started: {e}")))?;
    // Written beside the reading: every pipe has a limit, and git may answer
    // before it has read everything.
    if let (Some(input), Some(mut pipe)) = (input, child.stdin.take()) {
        let input = input.to_vec();
        std::thread::spawn(move || {
            // git closes the pipe early when it has seen enough.
            let _ = pipe.write_all(&input);
        });
    }
    let limit = job.as_ref().and_then(|job| job.limit);
    let until = limit
        .or(reads.then_some(READ_LIMIT))
        .map(|limit| Instant::now() + limit);
    let hearing = job.clone();
    let (Some(out), Some(err)) = (child.stdout.take(), child.stderr.take()) else {
        unreachable!("both pipes were asked for");
    };
    let out = listen(out, |_| {});
    let err = listen(err, move |said| {
        if let Some(job) = &hearing {
            job.hear(&String::from_utf8_lossy(
                &said[said.len().saturating_sub(400)..],
            ));
        }
    });
    let mut wait = |pipe: &Receiver<Vec<u8>>| wait_for(pipe, &mut child, job.as_ref(), until);
    let heard = wait(&out).and_then(|out| Ok((out, wait(&err)?)));
    let ended = child.wait().map_err(|e| error(None, e.to_string()))?;
    let (out, err) = heard.map_err(|why| error(None, why.into()))?;
    if ended.success() {
        return Ok(out);
    }
    let mut said = job::without_counting(&String::from_utf8_lossy(&err));
    if said.trim().is_empty() {
        // A failed merge names its conflicts on the standard output.
        said = String::from_utf8_lossy(&out).into_owned();
    }
    Err(error(ended.code(), said))
}

/// The command as one would type it.
fn shown(args: &[&str]) -> String {
    let mut out = String::from("git");
    for arg in args {
        out.push(' ');
        if arg.is_empty() || arg.contains([' ', '"', '\n']) {
            out.push_str(&format!("{arg:?}"));
        } else {
            out.push_str(arg);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_git_is_told_from_a_missing_one() {
        let of = |version: &str| judged(Some(version.to_string()));
        assert_eq!(judged(None), Some(Unfit::Missing));
        assert_eq!(of("2.34.1"), Some(Unfit::Old("2.34.1".into())));
        assert_eq!(of("1.9"), Some(Unfit::Old("1.9".into())));
        assert_eq!(of("2"), Some(Unfit::Old("2".into())));
        for fit in ["2.35.0", "2.54.0.windows.1", "3.0-rc1", "next"] {
            assert_eq!(of(fit), None, "{fit}");
        }
        assert_eq!(unfit(), None, "the tests need a git that fits");
    }

    #[test]
    fn what_another_git_left_behind_is_not_passed_on() {
        let command = command(Path::new("."), &["status"]);
        for left in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            let removed = |(name, value): (&std::ffi::OsStr, Option<&std::ffi::OsStr>)| {
                name == left && value.is_none()
            };
            assert!(command.get_envs().any(removed), "{left}");
        }
    }

    #[test]
    fn a_server_that_asks_who_it_is_is_known() {
        let error = |said: &str| GitError {
            command: "git push".into(),
            code: Some(128),
            said: said.into(),
        };
        let https =
            "fatal: could not read Username for 'https://github.com': terminal prompts disabled";
        assert!(error(https).needs_sign_in());
        assert!(error("git@github.com: Permission denied (publickey).").needs_sign_in());
        assert!(!error("fatal: refusing to merge unrelated histories").needs_sign_in());
    }
    use crate::testing::{Folder, git};

    #[test]
    fn a_repository_is_found_from_any_folder_in_it() {
        let folder = Folder::repository("discover");
        folder.commit("First", &[("src/a.rs", "a")]);
        let found = Git::discover(&folder.0.join("src")).unwrap();
        assert_eq!(found.root, folder.0);
        assert_eq!(found.dir, folder.0.join(".git"));
        assert_eq!(found.file_at("HEAD", "src/a.rs").unwrap(), b"a");
        let outside = Folder::new("no-repository");
        assert_eq!(Git::discover(&outside.0), None);
        assert!(version().is_some_and(|version| version.starts_with('2')));
    }

    #[test]
    fn a_folder_shows_the_repositories_directly_inside_it() {
        let folder = Folder::new("inside");
        for name in ["harbor", "Anchor", "deep/inner"] {
            std::fs::create_dir_all(folder.0.join(name)).unwrap();
            git(&folder.0.join(name), &["init", "--quiet"]);
        }
        folder.write("plain/a.txt", "a");
        let names = |folder: &Path, above: bool| -> Vec<String> {
            Git::inside(folder, above).iter().map(Git::name).collect()
        };
        assert_eq!(names(&folder.0, false), ["Anchor", "harbor"]);
        let harbor = folder.0.join("harbor");
        assert_eq!(names(&harbor, false), ["harbor"]);
        assert_eq!(Git::inside(&harbor, false)[0].dir, harbor.join(".git"));
        let below = folder.write("harbor/src/a.rs", "a");
        let below = below.parent().unwrap();
        assert!(names(below, false).is_empty());
        assert_eq!(names(below, true), ["harbor"]);
    }

    #[test]
    fn a_worktree_is_a_repository_of_its_own() {
        let folder = Folder::repository("worktree-main");
        folder.commit("First", &[("a.txt", "a")]);
        let place = Folder::new("worktree-place");
        let aside = place.0.join("aside");
        let path = aside.to_string_lossy().into_owned();
        git(
            &folder.0,
            &["worktree", "add", "--quiet", "-b", "aside", &path],
        );
        let found = Git::inside(&place.0, false);
        assert_eq!(found[0].root, aside);
        assert!(found[0].dir.starts_with(&folder.0));
    }

    #[test]
    fn a_repository_is_cloned_into_a_folder() {
        let folder = Folder::repository("clone-from");
        folder.commit("First", &[("a.txt", "a")]);
        let place = Folder::new("clone-to");
        let address = folder.0.to_string_lossy().into_owned();
        Git::clone_into(&place.0, &address, "copy").unwrap();
        assert_eq!(place.read("copy/a.txt"), "a");
        assert!(Git::clone_into(&place.0, "no/such/place", "x").is_err());
    }

    #[test]
    fn a_failure_keeps_the_command_the_code_and_the_words() {
        let folder = Folder::repository("failure");
        let repository = Git::discover(&folder.0).unwrap();
        let error = repository
            .change(&["commit", "-m", "two words"])
            .unwrap_err();
        assert_eq!(error.command, "git commit -m \"two words\"");
        assert_eq!(error.code, Some(1));
        assert!(error.to_string().contains("exit code 1"));
        let error = repository.read(&["show", "nowhere"]).unwrap_err();
        assert!(error.summary().starts_with("ambiguous argument"));
        let silent = GitError {
            command: "git".into(),
            code: None,
            said: " \n".into(),
        };
        assert_eq!(silent.summary(), "git gave no reason");
        assert!(silent.to_string().contains("did not finish"));
    }

    #[test]
    fn a_waiting_merge_is_known_with_its_message() {
        let folder = Folder::repository("operation");
        folder.commit("First", &[("a.txt", "one\n")]);
        git(&folder.0, &["switch", "--quiet", "-c", "side"]);
        folder.commit("Side", &[("a.txt", "side\n")]);
        git(&folder.0, &["switch", "--quiet", "main"]);
        folder.commit("Main", &[("a.txt", "main\n")]);
        let repository = Git::discover(&folder.0).unwrap();
        assert_eq!(repository.operation(), None);
        let error = repository.change(&["merge", "side"]).unwrap_err();
        assert!(error.said.contains("CONFLICT"));
        assert_eq!(repository.operation(), Some(Operation::Merge));
        assert_eq!(
            repository.prepared_message().as_deref(),
            Some("Merge branch 'side'")
        );
        repository.change(&["merge", "--abort"]).unwrap();
        for (args, operation) in [
            (["cherry-pick", "side"], Operation::CherryPick),
            (["rebase", "side"], Operation::Rebase),
        ] {
            assert!(repository.change(&args).is_err());
            assert_eq!(repository.operation(), Some(operation));
            repository.change(&[operation.name(), "--abort"]).unwrap();
        }
        assert_eq!(Operation::Revert.name(), "revert");
    }

    #[test]
    fn a_name_with_brackets_is_no_pattern() {
        let folder = Folder::repository("brackets");
        folder.commit("First", &[("pages/[id].vue", "a"), ("pages/d.vue", "a")]);
        folder.write("pages/[id].vue", "b");
        folder.write("pages/d.vue", "b");
        let repository = Git::discover(&folder.0).unwrap();
        repository
            .change_files(&["restore", "--worktree"], &["pages/[id].vue".into()])
            .unwrap();
        assert_eq!(folder.read("pages/[id].vue"), "a");
        assert_eq!(folder.read("pages/d.vue"), "b");
    }

    #[test]
    fn more_names_than_a_command_line_takes_go_through() {
        let folder = Folder::repository("many");
        let names: Vec<String> = (0..400)
            .map(|index| format!("pictures/{}-{index}.txt", "harbour".repeat(14)))
            .collect();
        for name in &names {
            folder.write(name, "a");
        }
        folder.write("pictures/other.txt", "a");
        let repository = Git::discover(&folder.0).unwrap();
        let staged = || {
            let listed = git(&folder.0, &["ls-files", "--cached"]);
            listed.lines().count()
        };
        repository.change_files(&["add"], &names).unwrap();
        assert_eq!(staged(), names.len());
        repository
            .change_files(&["rm", "--cached", "--quiet"], &names)
            .unwrap();
        assert_eq!(staged(), 0);
    }

    #[test]
    fn a_large_input_goes_through() {
        let folder = Folder::repository("input");
        let repository = Git::discover(&folder.0).unwrap();
        let text = "0123456789abcdef\n".repeat(20_000);
        let hash = repository
            .change_with(&["hash-object", "-w", "--stdin"], Some(text.as_bytes()))
            .unwrap();
        let back = repository
            .read_bytes(&["cat-file", "blob", hash.trim()])
            .unwrap();
        assert_eq!(back.len(), text.len());
    }
}

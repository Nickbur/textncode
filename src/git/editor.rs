//! The editor git calls for a rebase (spec 9.3). git starts this program once
//! more with the name of a file; that copy asks the running one to show the
//! file, waits for the answer and hands it to git as its exit code.

use crate::files::logged;
use std::ffi::OsString;
use std::hash::{BuildHasher as _, RandomState};
use std::io::{BufRead as _, BufReader, Read as _, Result, Write as _};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

/// The argument that makes a helper out of this program.
pub const FLAG: &str = "--git-editor";

const PORT: &str = "TEXTNCODE_EDITOR_PORT";
const KEY: &str = "TEXTNCODE_EDITOR_KEY";

const GO_ON: u8 = b'1';
const CANCEL: u8 = b'0';

/// In the helper: ask the running program about a file. `false` makes git
/// stop.
pub fn ask(file: &Path) -> bool {
    let told = |name: &str| std::env::var(name).unwrap_or_default();
    let answer = || -> Result<u8> {
        let port = told(PORT).parse().map_err(std::io::Error::other)?;
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
        writeln!(stream, "{}\n{}", told(KEY), file.display())?;
        let mut answer = [CANCEL];
        stream.read_exact(&mut answer)?;
        Ok(answer[0])
    };
    answer().is_ok_and(|answer| answer == GO_ON)
}

/// A file git waits for. Dropped without an answer it gives its `fallback`.
#[derive(Debug)]
pub struct Asked {
    pub file: PathBuf,
    /// Whether git goes on when nobody answered.
    pub fallback: bool,
    stream: Option<TcpStream>,
    refused: Arc<AtomicBool>,
}

impl Asked {
    pub fn answer(mut self, go_on: bool) {
        self.send(go_on);
    }

    fn send(&mut self, go_on: bool) {
        let Some(mut stream) = self.stream.take() else {
            return;
        };
        if !go_on {
            self.refused.store(true, Ordering::Relaxed);
        }
        if let Err(e) = stream.write_all(&[if go_on { GO_ON } else { CANCEL }]) {
            log::warn!("git doesn't wait for {} any more: {e}", logged(&self.file));
        }
    }
}

impl Drop for Asked {
    fn drop(&mut self) {
        self.send(self.fallback);
    }
}

/// Where the helpers of one rebase come to. Only this computer can reach it,
/// and a helper has to know the key.
pub struct Desk {
    port: u16,
    key: String,
    asked: Receiver<Asked>,
    closed: Arc<AtomicBool>,
    refused: Arc<AtomicBool>,
}

impl Desk {
    pub fn open() -> Result<Desk> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        // The standard library seeds this from the random numbers of the
        // system, which is all a key needs.
        let part = || RandomState::new().hash_one(port);
        let key = format!("{:016x}{:016x}", part(), part());
        let (send, asked) = channel();
        let closed = Arc::new(AtomicBool::new(false));
        let refused = Arc::new(AtomicBool::new(false));
        std::thread::spawn({
            let (key, closed, refused) = (key.clone(), closed.clone(), refused.clone());
            move || {
                for stream in listener.incoming().flatten() {
                    if closed.load(Ordering::Relaxed) {
                        return;
                    }
                    let Some(file) = heard(&stream, &key) else {
                        continue;
                    };
                    let asked = Asked {
                        file,
                        fallback: false,
                        stream: Some(stream),
                        refused: refused.clone(),
                    };
                    if send.send(asked).is_err() {
                        return;
                    }
                }
            }
        });
        Ok(Desk {
            port,
            key,
            asked,
            closed,
            refused,
        })
    }

    /// The next file git waits for.
    pub fn next(&self) -> Option<Asked> {
        self.asked.try_recv().ok()
    }

    /// Whether git was told to stop.
    pub fn was_refused(&self) -> bool {
        self.refused.load(Ordering::Relaxed)
    }

    /// What git has to know to call the helper.
    pub fn environment(&self) -> Result<Vec<(&'static str, OsString)>> {
        let editor = OsString::from(helper(&std::env::current_exe()?));
        Ok(vec![
            ("GIT_SEQUENCE_EDITOR", editor.clone()),
            ("GIT_EDITOR", editor),
            (PORT, self.port.to_string().into()),
            (KEY, self.key.clone().into()),
        ])
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Relaxed);
        // Wakes the thread, so that it sees it and lets go of the port.
        drop(TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)));
    }
}

/// The file a helper names, if it knows the key.
fn heard(stream: &TcpStream, key: &str) -> Option<PathBuf> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut lines = BufReader::new(stream).take(64 * 1024).lines();
    let known = lines.next()?.ok()? == key;
    let file = lines.next()?.ok()?;
    known.then(|| PathBuf::from(file.replace('/', std::path::MAIN_SEPARATOR_STR)))
}

/// The command line of the helper. git hands it to its shell.
fn helper(program: &Path) -> String {
    let program = program.to_string_lossy().replace('\\', "/");
    let quoted = format!("'{}'", program.replace('\'', r"'\''"));
    if cfg!(test) {
        format!("{quoted} git::editor::tests::the_helper --exact --nocapture")
    } else {
        format!("{quoted} {FLAG}")
    }
}

pub(super) fn set(command: &mut Command, environment: &[(&'static str, OsString)]) {
    for (name, value) in environment {
        command.env(name, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::{Git, Operation};
    use crate::testing::Folder;

    /// Under `cargo test` this program is the test runner, so the helper is a
    /// test that git starts by its name. Started with the others it has nobody
    /// to ask.
    #[test]
    fn the_helper() {
        let file = std::env::args_os().next_back().map(PathBuf::from);
        let go_on = ask(&file.unwrap_or_default());
        assert_eq!(go_on, std::env::var_os(PORT).is_some());
    }

    /// Run git beside `answer`, which gets every file it asks about.
    fn rebase(
        git: &Git,
        args: &[&str],
        mut answer: impl FnMut(&Asked) -> bool,
    ) -> crate::git::Result<String> {
        let desk = Desk::open().unwrap();
        let environment = desk.environment().unwrap();
        std::thread::scope(|scope| {
            let running = scope.spawn(move || git.change_asking(args, &environment));
            while !running.is_finished() {
                if let Some(asked) = desk.next() {
                    let go_on = answer(&asked);
                    asked.answer(go_on);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            running.join().unwrap()
        })
    }

    fn three(name: &str) -> (Folder, Git) {
        let folder = Folder::repository(name);
        for (message, name) in [("First", "a"), ("Second", "b"), ("Third", "c")] {
            folder.commit(message, &[(name, name)]);
        }
        let git = Git::discover(&folder.0).unwrap();
        (folder, git)
    }

    #[test]
    fn git_gets_the_list_and_the_message_from_here() {
        let (_folder, git) = three("editor-reword");
        let mut files = Vec::new();
        rebase(&git, &["rebase", "--interactive", "--root"], |asked| {
            files.push(crate::files::name_of(&asked.file));
            let text = std::fs::read_to_string(&asked.file).unwrap();
            let text = if files.len() == 1 {
                text.replacen("pick", "reword", 1)
            } else {
                text.replace("First", "The very first")
            };
            std::fs::write(&asked.file, text).unwrap();
            true
        })
        .unwrap();
        assert_eq!(files, ["git-rebase-todo", "COMMIT_EDITMSG"]);
        let subjects = git.read(&["log", "--format=%s"]).unwrap();
        assert_eq!(subjects, "Third\nSecond\nThe very first\n");
    }

    #[test]
    fn a_refused_list_leaves_everything_as_it_was() {
        let (_folder, git) = three("editor-refused");
        let error = rebase(&git, &["rebase", "--interactive", "HEAD~2"], |_| false).unwrap_err();
        assert!(error.said.contains("editor"), "{}", error.said);
        assert_eq!(git.operation(), None);
    }

    #[test]
    fn a_step_tells_where_a_rebase_stands() {
        let (_folder, git) = three("editor-step");
        assert_eq!(git.step(), None);
        rebase(&git, &["rebase", "--interactive", "HEAD~2"], |asked| {
            let text = std::fs::read_to_string(&asked.file).unwrap();
            std::fs::write(&asked.file, text.replacen("pick", "edit", 1)).unwrap();
            true
        })
        .unwrap();
        assert_eq!(git.operation(), Some(Operation::Rebase));
        let step = git.step().unwrap();
        assert_eq!((step.at, step.of, step.command.as_str()), (1, 2, "edit"));
        assert!(step.has_list);
        git.change(&["rebase", "--abort"]).unwrap();
    }

    #[test]
    fn a_stranger_is_not_heard() {
        let desk = Desk::open().unwrap();
        let mut stranger = TcpStream::connect((Ipv4Addr::LOCALHOST, desk.port)).unwrap();
        writeln!(stranger, "wrong\nC:/secret").unwrap();
        let mut nothing = Vec::new();
        // The desk hangs up instead of answering.
        let _ = stranger.read_to_end(&mut nothing);
        assert!(nothing.is_empty() && desk.next().is_none());
        assert!(!desk.was_refused());
    }

    #[test]
    fn a_quote_in_the_path_stays_in_the_path() {
        let line = helper(Path::new("/Users/o'neill/textncode"));
        assert!(line.starts_with(r"'/Users/o'\''neill/textncode' "));
    }
}

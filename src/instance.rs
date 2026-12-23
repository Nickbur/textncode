//! One copy of the program (spec 2.2): a second launch hands what it was asked
//! for to the running one and ends. It goes there as a file in the data
//! folder, which the running copy looks for. macOS sends an event instead.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use single_instance::SingleInstance;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const REQUEST: &str = ".open-request";

/// How long a request waits for a running copy that doesn't answer.
const PATIENCE: Duration = Duration::from_secs(10);

/// What a launch asks for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Wish {
    /// Show these files and folders; none only brings a window to the front.
    Open {
        paths: Vec<PathBuf>,
        /// `--new-window`
        apart: bool,
        /// As for a comparison: gone once the tabs of the files are closed.
        #[serde(default)]
        wait: Option<PathBuf>,
    },
    /// `--quit`: the installer and the uninstaller ask a running copy to quit
    /// before they replace or remove the program.
    Quit,
    /// `--register-file-types`, from the installer (src/associations.rs).
    RegisterTypes,
    /// `--remove-file-types`, from the uninstaller.
    RemoveTypes,
    /// Files or folders to compare (spec 18.6).
    Compare {
        paths: Vec<PathBuf>,
        how: Comparing,
        /// A file that is deleted once the comparison is closed: `--wait`
        /// waits for it.
        wait: Option<PathBuf>,
    },
}

impl Wish {
    /// The file a waiting launch watches, empty until the launch makes one.
    pub fn wait(&mut self) -> Option<&mut PathBuf> {
        match self {
            Wish::Open { wait, .. } | Wish::Compare { wait, .. } => wait.as_mut(),
            _ => None,
        }
    }
}

/// A launch that waits. It goes on when nothing holds this any more: the last
/// of its tabs is closed.
#[derive(Debug)]
pub struct Waiter(PathBuf);

impl Waiter {
    pub fn new(token: PathBuf) -> Rc<Waiter> {
        Rc::new(Waiter(token))
    }
}

impl Drop for Waiter {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// What a launch wants done with the files it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Comparing {
    /// `--diff`: two or three sides.
    Now,
    /// `--merge`: the left, the right, the base and the file of the result.
    Merge,
    /// From the menu of Explorer, which starts the program once for every
    /// file chosen there; what comes together is compared.
    Gather,
    /// `Choose for comparing` in Explorer.
    Choose,
    /// `Compare with the chosen` in Explorer.
    WithChosen,
}

/// Read the command line, without the program's name. Other words that begin
/// with "--" mean nothing here; after a lone "--" everything is a path.
pub fn wish_from_args(args: impl IntoIterator<Item = OsString>) -> Wish {
    let (mut paths, mut apart, mut only_paths) = (Vec::new(), false, false);
    let (mut how, mut wait) = (None, None);
    // A switch whose value comes next.
    let mut value_of = None;
    for arg in args {
        match value_of.take() {
            Some("--done") => {
                wait = Some(PathBuf::from(&arg));
                continue;
            }
            // The data folder of a debug build is not a path to open.
            Some(_) => continue,
            None => {}
        }
        match arg.to_str().filter(|_| !only_paths) {
            Some("--quit") => return Wish::Quit,
            Some("--register-file-types") => return Wish::RegisterTypes,
            Some("--remove-file-types") => return Wish::RemoveTypes,
            Some("--new-window") => apart = true,
            Some("--diff") => how = Some(Comparing::Now),
            Some("--merge") => how = Some(Comparing::Merge),
            Some("--compare") => how = Some(Comparing::Gather),
            Some("--choose") => how = Some(Comparing::Choose),
            Some("--compare-with-chosen") => how = Some(Comparing::WithChosen),
            // Filled in by the launch with a file of its own.
            Some("--wait") => wait = Some(PathBuf::new()),
            Some("--done") => value_of = Some("--done"),
            Some("--data") => value_of = Some("--data"),
            Some("--") => only_paths = true,
            Some(switch) if switch.starts_with("--") => {}
            _ => paths.push(complete(Path::new(&arg))),
        }
    }
    match how {
        Some(how) => Wish::Compare { paths, how, wait },
        None => {
            // A folder is never done with.
            let wait = wait.filter(|_| paths.iter().any(|path| !path.is_dir()));
            Wish::Open { paths, apart, wait }
        }
    }
}

/// Start the program once more, without the input and output of this launch.
/// Whoever reads what git prints would otherwise wait for the end of a program
/// that stays open.
pub fn start_apart(args: Vec<OsString>) -> Result<()> {
    #[cfg(windows)]
    keep_output_here();
    std::process::Command::new(std::env::current_exe()?)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot start the program")?;
    Ok(())
}

/// Windows hands every handle that can be inherited to a new process, also
/// those that are not its input and output.
#[cfg(windows)]
fn keep_output_here() {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    let own = [
        std::io::stdin().as_raw_handle(),
        std::io::stdout().as_raw_handle(),
        std::io::stderr().as_raw_handle(),
    ];
    for handle in own {
        // SAFETY: the handles belong to this process. A launch from Explorer
        // has none, and the call refuses those.
        unsafe {
            SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
        }
    }
}

/// The file a waiting launch watches, in the data folder.
pub fn token(data: &Path) -> Result<PathBuf> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let token = data.join(format!("{nanos:024}-{}.waits", std::process::id()));
    std::fs::write(&token, "").with_context(|| format!("cannot write {}", token.display()))?;
    Ok(token)
}

/// Wait until the tabs are closed, or the program that shows them ends; a
/// program that was just started has `starting` to show up.
pub fn wait_for(id: &str, token: &Path, starting: Duration) {
    // A probe that finds nobody holds the name for a moment: a copy starting
    // meanwhile hands its wish over and takes the name back when the probe
    // is gone (`claim`).
    let runs = || SingleInstance::new(id).is_ok_and(|probe| !probe.is_single());
    let deadline = Instant::now() + starting;
    while !runs() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(200));
    }
    while token.exists() && runs() {
        std::thread::sleep(Duration::from_millis(200));
    }
    let _ = std::fs::remove_file(token);
}

/// The whole path: the running copy has another working directory. The
/// Explorer menu gives a disk as `C:"`, with the quote it was called in.
fn complete(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    let path = match text.strip_suffix('"') {
        Some(disk) => PathBuf::from(format!("{disk}\\")),
        None => path.to_path_buf(),
    };
    let found = path
        .canonicalize()
        .map(|path| crate::files::plain(&path))
        .or_else(|_| std::path::absolute(&path));
    found.unwrap_or(path)
}

/// The files of a macOS open-documents event, which come as `file://`
/// addresses with percent escapes.
pub fn paths_from_urls(urls: &[String]) -> Vec<PathBuf> {
    urls.iter()
        .filter_map(|url| url.strip_prefix("file://"))
        .map(|path| PathBuf::from(unescape(path)))
        .collect()
}

fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = (bytes[at] == b'%')
            .then(|| text.get(at + 1..at + 3))
            .flatten()
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        out.push(hex.unwrap_or(bytes[at]));
        at += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Hand a wish to the running copy. Written under a temporary name and renamed,
/// so half a request is never read. Returns the file, which is gone once the
/// wish was heard.
pub fn send(data: &Path, wish: &Wish) -> Result<PathBuf> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let name = format!("{nanos:024}-{}{REQUEST}", std::process::id());
    let temp = data.join(format!("{name}.tmp"));
    std::fs::write(&temp, serde_json::to_string(wish)?)
        .with_context(|| format!("cannot write {}", temp.display()))?;
    let request = data.join(&name);
    std::fs::rename(&temp, &request)
        .with_context(|| format!("cannot hand anything over in {}", data.display()))?;
    Ok(request)
}

/// Windows lets only a program the user has just started come to the front.
/// This one passes that on to the copy that shows the window.
#[cfg(windows)]
fn pass_on_the_front() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
    // SAFETY: the call takes a number. Where it isn't allowed nothing changes.
    unsafe {
        AllowSetForegroundWindow(ASFW_ANY);
    }
}

/// Become the one copy that runs, or hand the wish to the one that does. Then
/// there is nothing to do here: `None`. A copy that is just about to end may
/// not hear the wish; this one takes its place.
pub fn claim(id: &str, data: &Path, wish: &Wish) -> Result<Option<SingleInstance>> {
    let guard = SingleInstance::new(id)?;
    if guard.is_single() {
        return Ok(Some(guard));
    }
    drop(guard);
    #[cfg(windows)]
    pass_on_the_front();
    let request = send(data, wish)?;
    let deadline = Instant::now() + PATIENCE;
    while request.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
        let guard = SingleInstance::new(id)?;
        if guard.is_single() {
            let _ = std::fs::remove_file(&request);
            return Ok(Some(guard));
        }
    }
    Ok(None)
}

/// The requests that wait in `data`, in the order they came; they are gone
/// afterwards.
pub fn take(data: &Path) -> Vec<Wish> {
    let mut requests: Vec<PathBuf> = std::fs::read_dir(data)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.to_string_lossy().ends_with(REQUEST))
        .collect();
    requests.sort();
    requests
        .into_iter()
        .filter_map(|path| {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let _ = std::fs::remove_file(&path);
            serde_json::from_str(&text)
                .inspect_err(|e| log::warn!("a request of another launch can't be read: {e}"))
                .ok()
        })
        .collect()
}

/// Wait until no copy holds the lock named `id`. Says whether that came before
/// the time was up.
pub fn wait_for_exit(id: &str, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        let free = SingleInstance::new(id).is_ok_and(|probe| probe.is_single());
        if free || Instant::now() >= deadline {
            return free;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    fn wish(args: &[&str]) -> Wish {
        wish_from_args(args.iter().map(OsString::from))
    }

    fn open(path: impl Into<PathBuf>) -> Wish {
        Wish::Open {
            paths: vec![path.into()],
            apart: false,
            wait: None,
        }
    }

    #[test]
    fn switches_are_told_apart_from_paths() {
        let folder = Folder::new("instance-args");
        let file = folder.write("a b.txt", "");
        let named = file.to_string_lossy();
        assert_eq!(wish(&["--scenario", &named, "--later"]), open(&file));
        for (arg, expected) in [
            ("--quit", Wish::Quit),
            ("--register-file-types", Wish::RegisterTypes),
            ("--remove-file-types", Wish::RemoveTypes),
        ] {
            assert_eq!(wish(&[arg]), expected);
        }
        let Wish::Open { paths, apart, .. } = wish(&["--new-window", ".", "--", "--quit"]) else {
            panic!("it opens something");
        };
        assert!(apart);
        assert_eq!(
            paths[0],
            crate::files::plain(&Path::new(".").canonicalize().unwrap())
        );
        // A file that isn't there yet is named in full, too.
        assert!(paths[1].is_absolute() && paths[1].ends_with("--quit"));
    }

    #[test]
    fn a_launch_waits_for_files_and_not_for_folders() {
        let folder = Folder::new("instance-wait");
        let file = folder.write("COMMIT_EDITMSG", "");
        let (named, place) = (file.to_string_lossy(), folder.0.to_string_lossy());
        let mut waits = wish(&["--wait", &named]);
        assert_eq!(waits.wait(), Some(&mut PathBuf::new()));
        *waits.wait().unwrap() = PathBuf::from("x.waits");
        assert_eq!(wish(&["--done", "x.waits", &named]), waits);
        assert_eq!(wish(&["--wait", &place]).wait(), None);
        assert_eq!(wish(&["--wait"]).wait(), None);
        assert_eq!(wish(&["--quit"]).wait(), None);
        // It goes on when the last tab is closed.
        let token = token(&folder.0).unwrap();
        let waiter = Waiter::new(token.clone());
        let second = waiter.clone();
        drop(waiter);
        assert!(token.exists());
        drop(second);
        assert!(!token.exists());
    }

    #[test]
    fn comparisons_are_told_by_their_switches() {
        let folder = Folder::new("instance-compare");
        let (a, b) = (folder.write("a.rs", ""), folder.write("b.rs", ""));
        let named = [
            a.to_string_lossy().into_owned(),
            b.to_string_lossy().into_owned(),
        ];
        let compare = |switches: &[&str]| -> Wish {
            let mut args: Vec<&str> = switches.to_vec();
            args.extend(named.iter().map(String::as_str));
            wish(&args)
        };
        let expected = |how, wait| Wish::Compare {
            paths: vec![a.clone(), b.clone()],
            how,
            wait,
        };
        assert_eq!(compare(&["--diff"]), expected(Comparing::Now, None));
        assert_eq!(
            compare(&["--diff", "--wait"]),
            expected(Comparing::Now, Some(PathBuf::new()))
        );
        assert_eq!(compare(&["--merge"]), expected(Comparing::Merge, None));
        assert_eq!(compare(&["--compare"]), expected(Comparing::Gather, None));
        assert_eq!(compare(&["--choose"]), expected(Comparing::Choose, None));
        assert_eq!(
            compare(&["--compare-with-chosen"]),
            expected(Comparing::WithChosen, None)
        );
        assert_eq!(
            compare(&["--diff", "--done", "x.waits"]),
            expected(Comparing::Now, Some(PathBuf::from("x.waits")))
        );
        assert_eq!(
            compare(&["--data", "elsewhere", "--diff"]),
            expected(Comparing::Now, None)
        );
        let token = token(&folder.0).unwrap();
        assert!(token.exists() && token.to_string_lossy().ends_with(".waits"));
        // Nobody holds this name, so nobody shows the comparison.
        wait_for(&guard(&folder, "nobody-runs"), &token, Duration::ZERO);
        assert!(!token.exists());
        // The program runs: the wait ends when the tab is closed.
        let id = &guard(&folder, "a-tab-closes");
        let _running = SingleInstance::new(id).unwrap();
        let token = super::token(&folder.0).unwrap();
        let closing = token.clone();
        let closes = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            std::fs::remove_file(closing).unwrap();
        });
        wait_for(id, &token, PATIENCE);
        closes.join().unwrap();
        assert!(!token.exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_whole_disk_comes_with_a_quote() {
        assert_eq!(wish(&["C:\""]), open(r"C:\"));
    }

    #[test]
    fn finder_addresses_become_paths() {
        let urls = [
            "file:///Users/olena/notes/%D0%9B%D1%96%D1%81%20100%25.md".to_string(),
            "https://example.com/a.md".to_string(),
            "file:///odd%zz".to_string(),
        ];
        assert_eq!(
            paths_from_urls(&urls),
            [
                PathBuf::from("/Users/olena/notes/\u{41b}\u{456}\u{441} 100%.md"),
                PathBuf::from("/odd%zz")
            ]
        );
    }

    #[test]
    fn requests_are_taken_once_and_in_their_order() {
        let folder = Folder::new("instance-requests");
        let data = &folder.0;
        assert_eq!(take(data), []);
        send(data, &open(data.join("first.txt"))).unwrap();
        send(data, &Wish::Quit).unwrap();
        std::fs::write(data.join("1-1.open-request"), "not json").unwrap();
        std::fs::write(data.join("1-2.open-request.tmp"), "[").unwrap();
        assert_eq!(take(data), [open(data.join("first.txt")), Wish::Quit]);
        assert_eq!(take(data), []);
        assert!(
            data.join("1-2.open-request.tmp").exists(),
            "it is half written"
        );
        assert_eq!(take(&data.join("gone")), []);
        assert!(send(&data.join("gone"), &Wish::Quit).is_err());
    }

    /// The name of a guard for one test.
    fn guard(folder: &Folder, name: &str) -> String {
        if cfg!(target_os = "macos") {
            folder.0.join(name).to_string_lossy().into_owned()
        } else {
            format!("textncode-test-{}-{name}", std::process::id())
        }
    }

    #[test]
    fn a_second_launch_hands_its_wish_over_or_takes_the_place() {
        let folder = Folder::new("instance-claim");
        let (id, data) = (guard(&folder, "claim"), folder.0.clone());
        let first = claim(&id, &data, &Wish::Quit).unwrap().expect("the first");
        let second = std::thread::spawn({
            let (id, data) = (id.clone(), data.clone());
            move || claim(&id, &data, &open("a.txt")).unwrap().is_none()
        });
        let heard = loop {
            let wishes = take(&data);
            if !wishes.is_empty() {
                break wishes;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(heard, [open("a.txt")]);
        assert!(second.join().unwrap(), "it has nothing to do");
        // The running copy ends without having looked.
        let third = std::thread::spawn({
            let (id, data) = (id.clone(), data.clone());
            move || claim(&id, &data, &open("b.txt")).unwrap().is_some()
        });
        std::thread::sleep(Duration::from_millis(200));
        drop(first);
        assert!(third.join().unwrap(), "it takes the place");
        assert_eq!(take(&data), []);
    }

    #[test]
    fn the_installer_waits_for_the_running_copy() {
        let folder = Folder::new("instance-lock");
        let id = guard(&folder, "lock");
        let running = SingleInstance::new(&id).unwrap();
        assert!(running.is_single());
        assert!(!wait_for_exit(&id, Duration::from_millis(150)));
        drop(running);
        assert!(wait_for_exit(&id, Duration::from_secs(5)));
    }
}

//! Helpers the tests share.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A folder of one test, deleted at the end.
pub struct Folder(pub PathBuf);

impl Folder {
    pub fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("textncode-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temp folder");
        // git answers with the long form of a short Windows path.
        Folder(crate::files::plain(
            &dir.canonicalize().expect("it was just made"),
        ))
    }

    pub fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().expect("inside the folder")).expect("a folder");
        std::fs::write(&path, text).expect("a test file");
        path
    }

    pub fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.0.join(name)).expect("a test file")
    }

    /// An empty repository here, away from the settings of the machine.
    pub fn repository(name: &str) -> Folder {
        let folder = Folder::new(name);
        make_repository(&folder.0);
        folder
    }

    /// Write files and commit them all.
    pub fn commit(&self, message: &str, files: &[(&str, &str)]) {
        for (name, text) in files {
            self.write(name, text);
        }
        git(&self.0, &["add", "--all"]);
        git(
            &self.0,
            &["commit", "--quiet", "--allow-empty", "-m", message],
        );
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A repository with an author of its own: the machine may know none.
pub fn make_repository(folder: &Path) {
    git(folder, &["init", "--quiet", "--initial-branch=main"]);
    for (key, value) in [
        ("user.name", "Iryna Kovalenko"),
        ("user.email", "iryna@example.com"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
    ] {
        git(folder, &["config", key, value]);
    }
}

/// git as a person would run it, for what a test prepares or checks.
pub fn git(folder: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(folder)
        .args(args)
        .output()
        .expect("git is installed");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .trim_end()
        .to_string()
}

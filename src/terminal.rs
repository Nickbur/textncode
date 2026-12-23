//! The terminals of the computer and how each of them is told to run a command
//! in a folder (spec 9.6). The app has none of its own.

use anyhow::{Context as _, Result, bail};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The choice in Settings for a program the user names.
pub const CUSTOM: &str = "Custom";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// The console host, which Windows hands over to the terminal the user
    /// made the default one.
    Console,
    WindowsTerminal,
    GitBash,
    PowerShell,
    AppleTerminal,
    ITerm,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Terminal {
    pub name: &'static str,
    kind: Kind,
    program: PathBuf,
}

/// A process to start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub program: PathBuf,
    pub arguments: Vec<String>,
    /// Handed to the program as they are: `cmd` has rules of its own for
    /// quotes.
    pub as_written: bool,
    pub new_console: bool,
}

/// What the settings say about the terminal.
#[derive(Clone, Copy, Debug)]
pub struct Choice<'a> {
    /// The name of a terminal, [`CUSTOM`], or nothing for the system's.
    pub name: &'a str,
    pub program: &'a str,
    pub arguments: &'a str,
}

/// The terminals that are installed.
pub fn found() -> Vec<Terminal> {
    candidates()
        .into_iter()
        .filter(|terminal| terminal.program.exists())
        .collect()
}

fn candidates() -> Vec<Terminal> {
    let terminal = |name, kind, program: PathBuf| Terminal {
        name,
        kind,
        program,
    };
    if cfg!(target_os = "macos") {
        let app = |name: &str| {
            let system = PathBuf::from("/System/Applications/Utilities").join(name);
            let own = PathBuf::from("/Applications").join(name);
            if own.exists() { own } else { system }
        };
        return vec![
            terminal("Terminal", Kind::AppleTerminal, app("Terminal.app")),
            terminal("iTerm", Kind::ITerm, app("iTerm.app")),
        ];
    }
    let folder =
        |variable: &str| std::env::var_os(variable).map_or_else(PathBuf::new, PathBuf::from);
    let programs = folder("ProgramFiles");
    let windows = folder("SystemRoot").join("System32");
    vec![
        terminal(
            "Windows Terminal",
            Kind::WindowsTerminal,
            folder("LOCALAPPDATA").join(r"Microsoft\WindowsApps\wt.exe"),
        ),
        terminal(
            "Git Bash",
            Kind::GitBash,
            programs.join(r"Git\git-bash.exe"),
        ),
        terminal(
            "PowerShell 7",
            Kind::PowerShell,
            programs.join(r"PowerShell\7\pwsh.exe"),
        ),
        terminal(
            "Windows PowerShell",
            Kind::PowerShell,
            windows.join(r"WindowsPowerShell\v1.0\powershell.exe"),
        ),
        terminal("Command Prompt", Kind::Console, windows.join("cmd.exe")),
    ]
}

fn system() -> Terminal {
    let wanted = if cfg!(target_os = "macos") {
        Kind::AppleTerminal
    } else {
        Kind::Console
    };
    candidates()
        .into_iter()
        .find(|terminal| terminal.kind == wanted)
        .expect("the system's own terminal is a candidate")
}

/// How the chosen terminal is started in `folder`, with `command` if there is
/// one.
pub fn launch(choice: Choice, folder: &Path, command: Option<&str>) -> Result<Launch> {
    // macOS lets a folder have them, and a terminal takes them for keys.
    if folder.to_string_lossy().contains(char::is_control) {
        bail!("The name of the folder has characters a command line can't carry");
    }
    if choice.name == CUSTOM {
        return custom(choice, folder, command);
    }
    let terminal = if choice.name.is_empty() {
        system()
    } else {
        found()
            .into_iter()
            .find(|terminal| terminal.name == choice.name)
            .with_context(|| format!("{} is not on this computer any more", choice.name))?
    };
    Ok(terminal.launch(folder, command))
}

impl Terminal {
    fn launch(&self, folder: &Path, command: Option<&str>) -> Launch {
        let place = folder.to_string_lossy().into_owned();
        let plain = |arguments: Vec<String>, new_console| Launch {
            program: self.program.clone(),
            arguments,
            as_written: false,
            new_console,
        };
        match self.kind {
            Kind::Console => Launch {
                as_written: true,
                ..plain(
                    command.map_or_else(Vec::new, |command| vec![format!("/k {command}")]),
                    true,
                )
            },
            Kind::WindowsTerminal => {
                // One window for everything the app starts.
                let mut arguments: Vec<String> = ["-w", "textncode", "new-tab", "-d"]
                    .map(String::from)
                    .to_vec();
                arguments.push(semicolons(&place));
                if let Some(command) = command {
                    arguments.extend(["--title".into(), semicolons(command)]);
                    arguments.extend(["cmd", "/k"].map(String::from));
                    arguments.extend(words(command).iter().map(|word| semicolons(&guarded(word))));
                }
                plain(arguments, false)
            }
            Kind::GitBash => {
                let mut arguments = vec![format!("--cd={place}")];
                if let Some(command) = command {
                    arguments.extend(["-c".into(), format!("{command}; exec bash -i")]);
                }
                plain(arguments, false)
            }
            Kind::PowerShell => {
                let mut arguments = vec!["-NoExit".to_string()];
                if let Some(command) = command {
                    arguments.extend(["-Command".into(), command.to_string()]);
                }
                plain(arguments, true)
            }
            Kind::AppleTerminal | Kind::ITerm => Launch {
                program: "/usr/bin/osascript".into(),
                ..plain(self.script(&place, command), false)
            },
        }
    }

    /// The arguments of `osascript`, which is how both apps of macOS are told
    /// to run something.
    fn script(&self, folder: &str, command: Option<&str>) -> Vec<String> {
        let mut line = format!("cd '{}'", folder.replace('\'', r"'\''"));
        if let Some(command) = command {
            line = format!("{line} && {command}");
        }
        let line = line.replace('\\', r"\\").replace('"', "\\\"");
        let told = if self.kind == Kind::ITerm {
            vec![
                "tell application \"iTerm\"".to_string(),
                "activate".into(),
                "set opened to (create window with default profile)".into(),
                format!("tell current session of opened to write text \"{line}\""),
                "end tell".into(),
            ]
        } else {
            vec![
                "tell application \"Terminal\"".to_string(),
                "activate".into(),
                format!("do script \"{line}\""),
                "end tell".into(),
            ]
        };
        told.into_iter()
            .flat_map(|line| ["-e".to_string(), line])
            .collect()
    }
}

/// Windows Terminal puts a command line together again and quotes only what has
/// a space, so `cmd` would read the signs of another word as its own.
fn guarded(word: &str) -> String {
    if !word.contains(' ') && word.contains(['&', '|', '<', '>', '^', '(', ')']) {
        format!("\"{word}\"")
    } else {
        word.to_string()
    }
}

/// A semicolon begins a new command for Windows Terminal.
fn semicolons(text: &str) -> String {
    text.replace(';', r"\;")
}

fn custom(choice: Choice, folder: &Path, command: Option<&str>) -> Result<Launch> {
    let program = choice.program.trim().trim_matches('"');
    if program.is_empty() {
        bail!("Settings name no program for the terminal");
    }
    let place = folder.to_string_lossy();
    let mut arguments: Vec<String> = Vec::new();
    for word in words(choice.arguments) {
        if command.is_none() && word.contains("{command}") {
            // Nothing to fill in: the argument goes, and its option with it.
            if arguments.last().is_some_and(|last| last.starts_with('-')) {
                arguments.pop();
            }
            continue;
        }
        let filled = word.replace("{folder}", &place);
        arguments.push(filled.replace("{command}", command.unwrap_or_default()));
    }
    Ok(Launch {
        program: program.into(),
        arguments,
        as_written: false,
        new_console: true,
    })
}

/// A command line in parts; quotes keep spaces together.
fn words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let (mut quoted, mut begun) = (false, false);
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                begun = true;
            }
            c if c.is_whitespace() && !quoted => {
                if begun {
                    words.push(std::mem::take(&mut word));
                }
                begun = false;
            }
            c => {
                word.push(c);
                begun = true;
            }
        }
    }
    if begun {
        words.push(word);
    }
    words
}

/// Start it and leave it alone.
pub fn start(launch: &Launch, folder: &Path) -> Result<()> {
    let mut command = Command::new(&launch.program);
    command
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NEW_CONSOLE: u32 = 0x10;
        if launch.new_console {
            command.creation_flags(CREATE_NEW_CONSOLE);
        }
        if launch.as_written {
            for argument in &launch.arguments {
                command.raw_arg(argument);
            }
        } else {
            command.args(&launch.arguments);
        }
    }
    #[cfg(not(windows))]
    command.args(&launch.arguments);
    command
        .spawn()
        .with_context(|| format!("cannot start {}", launch.program.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terminal(kind: Kind) -> Terminal {
        Terminal {
            name: "it",
            kind,
            program: "it.exe".into(),
        }
    }

    fn told(kind: Kind, command: Option<&str>) -> Vec<String> {
        terminal(kind)
            .launch(Path::new("C:/my; work"), command)
            .arguments
    }

    #[test]
    fn every_terminal_is_told_in_its_own_way() {
        let run = Some("npm run \"my build\"");
        assert_eq!(told(Kind::Console, run), ["/k npm run \"my build\""]);
        assert_eq!(
            told(Kind::WindowsTerminal, run),
            [
                "-w",
                "textncode",
                "new-tab",
                "-d",
                r"C:/my\; work",
                "--title",
                "npm run \"my build\"",
                "cmd",
                "/k",
                "npm",
                "run",
                "my build"
            ]
        );
        assert_eq!(
            told(Kind::GitBash, run),
            [
                "--cd=C:/my; work",
                "-c",
                "npm run \"my build\"; exec bash -i"
            ]
        );
        assert_eq!(
            told(Kind::PowerShell, run),
            ["-NoExit", "-Command", "npm run \"my build\""]
        );
    }

    #[test]
    fn a_name_with_signs_of_cmd_stays_one_word_in_windows_terminal() {
        let last = |command| told(Kind::WindowsTerminal, Some(command)).pop().unwrap();
        assert_eq!(last("npm run \"build&test\""), "\"build&test\"");
        assert_eq!(last("npm run \"lint>report\""), "\"lint>report\"");
        assert_eq!(last("npm run \"a & b\""), "a & b", "it gets quotes there");
        assert_eq!(last("npm run \"a;b\""), r"a\;b");
    }

    #[test]
    fn a_folder_with_a_key_in_its_name_starts_nothing() {
        let choice = Choice {
            name: "",
            program: "",
            arguments: "",
        };
        let error = launch(choice, Path::new("/x\u{3}rm -r y\r"), None).unwrap_err();
        assert!(error.to_string().contains("name of the folder"));
    }

    #[test]
    fn without_a_command_the_terminal_opens_in_the_folder() {
        assert!(told(Kind::Console, None).is_empty());
        assert_eq!(told(Kind::WindowsTerminal, None).len(), 5);
        assert_eq!(told(Kind::GitBash, None), ["--cd=C:/my; work"]);
        assert_eq!(told(Kind::PowerShell, None), ["-NoExit"]);
    }

    #[test]
    fn the_apps_of_macos_are_told_by_a_script() {
        let launch =
            terminal(Kind::AppleTerminal).launch(Path::new("/it's"), Some("npm run \"a b\""));
        assert_eq!(launch.program, Path::new("/usr/bin/osascript"));
        let line = launch
            .arguments
            .iter()
            .find(|line| line.starts_with("do script"));
        assert_eq!(
            line.unwrap(),
            r#"do script "cd '/it'\\''s' && npm run \"a b\"""#
        );
        let other = terminal(Kind::ITerm).launch(Path::new("/a"), None);
        assert!(
            other
                .arguments
                .iter()
                .any(|line| line.ends_with("write text \"cd '/a'\""))
        );
    }

    #[test]
    fn a_custom_program_gets_the_folder_and_the_command() {
        let choice = Choice {
            name: CUSTOM,
            program: "\"C:/tools/term.exe\"",
            arguments: "--dir \"{folder}\" -e \"{command}\"",
        };
        let launched = launch(choice, Path::new("C:/a b"), Some("npm run x")).unwrap();
        assert_eq!(launched.program, Path::new("C:/tools/term.exe"));
        assert_eq!(launched.arguments, ["--dir", "C:/a b", "-e", "npm run x"]);
        let bare = launch(choice, Path::new("C:/a"), None).unwrap();
        assert_eq!(bare.arguments, ["--dir", "C:/a"]);
        let nothing = Choice {
            program: " ",
            ..choice
        };
        assert!(launch(nothing, Path::new("C:/a"), None).is_err());
    }

    #[test]
    fn a_terminal_that_is_gone_is_told_and_the_system_has_one() {
        let choice = |name| Choice {
            name,
            program: "",
            arguments: "",
        };
        let error = launch(choice("Klingon"), Path::new("."), None).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("Klingon is not on this computer")
        );
        assert!(launch(choice(""), Path::new("."), None).is_ok());
        assert!(!found().is_empty());
        let known = found()[0].name;
        assert!(launch(choice(known), Path::new("."), None).is_ok());
    }

    #[test]
    fn a_program_that_is_not_there_is_an_error() {
        let launch = Launch {
            program: "no-such-terminal".into(),
            arguments: Vec::new(),
            as_written: false,
            new_console: false,
        };
        let error = start(&launch, Path::new(".")).unwrap_err();
        assert!(error.to_string().contains("cannot start no-such-terminal"));
    }
}

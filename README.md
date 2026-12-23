<p align="center">
  <img src="assets/icon.png" width="88" height="88" alt="text\ncode">
</p>

<h1 align="center">text\ncode</h1>

<p align="center">
  A text and code editor for Windows and macOS with git review built in.<br>
  It keeps unsaved text through a crash and shows the changes of every repository in a folder.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS-29353B?style=flat-square" alt="Windows and macOS">
  <img src="https://img.shields.io/badge/license-MIT%20%7C%20Apache--2.0-00BCD4?style=flat-square" alt="MIT or Apache-2.0">
</p>

<p align="center">
  <img src="docs/screenshots/editor.jpg" width="900" alt="The editor with a Rust file, and the changes of five repositories in the sidebar">
</p>

Open a folder, and the sidebar shows its files. One section further are the changes of every git repository in it, each
with its branch, a message field and a commit button. A new text needs neither a name nor a folder: type, close the window,
and it is there the next time. text\ncode is free and open source, and it has no account.

## What it does

### Files and text

- Brings unsaved text, the caret and the scroll position back after quitting, a crash or `End task`. Nothing is written to
  your files until you save.
- Opens any number of windows, each with its own folder, tabs and git. After a restart all of them are back.
- Edits with several cursors and blocks of columns, has commands for lines and comments, folding, a minimap and linked HTML
  tags, and colors 53 languages and file types. A color in the code shows what it looks like.
- Keeps the encoding, the line endings and the indentation of a file, and follows `.editorconfig`.
- Searches a file and the whole project: words, case, regular expressions, folders to look in or to leave out, unsaved text
  included, with the lines around a match when you want them. Replacing in many files lists them first and can be undone.
- Goes from a name to its definition with `Ctrl` and a click, lists its uses, and goes back with `Alt+Left`. Offers the
  words of the open files while you type.
- Never writes over what another program changed: it asks first which text stays.
- Changes nothing but the text when it saves: the rights of a file, its owner, the day it was created and its tags stay.
- Compares two folders or files, edits both sides, merges three, and takes the clipboard as a side.
- Shows pictures, and what an SVG looks like while you edit it.
- Shows Markdown as it reads, in a tab or beside the text, with the pictures and the HTML that READMEs use. The two scroll
  together.
- Starts npm scripts from `package.json`, the sidebar or the palette, in the terminal you choose in Settings.

### git

<p align="center">
  <img src="docs/screenshots/changes.jpg" width="900" alt="The changes of a file side by side, with buttons that stage or revert one of them">
</p>

- Lists every repository of the folder with its branch and how far it is from the server. The last commit can be taken
  back, with its files staged and its message in the field. A push or a fetch tells how far it is and can be stopped.
- Compares side by side. One change or only the selected lines are staged, unstaged or reverted, and the comparison follows
  what you type, saved or not. Changes of spaces and blank lines can be left out.
- Leads through the changed files with one key and remembers which of them you viewed, until they change again.
- Compares two branches as a pull request does, before there is one.
- Takes notes on lines, in a comparison or in the editor. They move with the line and stay out of the project and of git.
- Keeps copies of what nobody has committed yet, two weeks long, in the history of the file.
- Opens the list of an interactive rebase as a tab with buttons for pick, reword, edit, squash, fixup and drop, and so the
  messages git asks for.
- Shows the history of a file, a folder or a few lines with the comparison beside it, and the author behind the current
  line.

<p align="center">
  <img src="docs/screenshots/git-graph.jpg" width="900" alt="Git Graph: the commits of all branches with their authors and dates">
</p>

Git Graph draws all branches. Any two commits can be compared, and a commit is picked, reverted, tagged, branched from or
reset to from its menu. Branch, author, days and path narrow the graph.

<p align="center">
  <img src="docs/screenshots/conflict.jpg" width="900" alt="A conflict in the light theme: both sides above, the result below">
</p>

A conflict opens with both sides above and the result below. git itself does the work, the one you have installed: your
configuration, hooks and credentials apply.

## Large files

Up to 32 MB files open with everything on. "Simplify large files" in Settings leaves out the colors above 4 MB.

Larger files are read in parts: the text stays on the disk, and only what is on the screen is read. On my computer a log of
2 GB is there in 0.4 s, a typed letter takes less than a millisecond, and text\ncode needs no more memory than with an empty
window. Editing with several cursors, undo, regular expressions, replacing, every encoding, saving and the comparison with
git work as in other files. Colors, folding, the minimap and blame don't.

- Saving writes a new file beside the old one and puts it in its place at the end. For that moment the disk needs room
  for both.
- A log that another program writes to grows in its tab.
- Unsaved changes outlive a crash here, too. They are kept as changes and not as a copy, so they need their file: when
  another program has overwritten it in the meantime, you get what you typed in a tab of its own.

## From the command line

```bash
textncode .                   # this folder, in its window
textncode notes.md src        # a file and a folder
textncode --new-window .      # always a new window
textncode                     # one more empty window
textncode --diff old new      # two files or two folders side by side
textncode --wait notes.md     # returns when the tab is closed
```

A button in Settings makes text\ncode the editor git opens from a terminal, and another one its difftool and mergetool.

On Windows the installer makes the name known to your terminal. One that was open during the installation has to be opened
again.

## What it doesn't do

There are no plugins, no language servers, no debugger and no terminal of its own: it knows names and not types. Linux is
not supported.

## Your data

- text\ncode has no account, no telemetry and no crash reports. It goes online through git, when you fetch, pull or push
  and for an automatic fetch every three minutes; for the pictures of a Markdown preview that lie on the web; and once a day
  to ask GitHub for a newer version. Settings turns the automatic fetch and the daily question off.
- An update installs only when you press the button, and only after the download was checked against the signing key of
  text\ncode.
- The settings, the unsaved text and the copies of files that aren't committed are in your user data folder:
  `%APPDATA%\burakov\textncode\data` on Windows, `~/Library/Application Support/net.burakov.textncode` on macOS. About in
  Settings opens it. Files that `.gitignore` names are never copied from a repository, and Settings turns the copies off.
- `textncode.log` in the same folder says what went wrong. It has no names of your files in it and is rotated at 1 MB.

## Install

Each release on the [Releases page](https://github.com/Nickbur/textncode/releases) has:

- `textncode-win-x64.exe`, an installer for Windows 10 and 11 that puts text\ncode into
  `%LOCALAPPDATA%\Programs\textncode` for your account, without administrator rights. Explorer gets "Open in text\ncode"
  for files and folders, and text files list it in "Open with"; your default programs stay as they are. The uninstaller
  takes all of it away, and your settings and unsaved text only if you tick that.
- `textncode-win-x64-portable.zip`, the same files without an installer. It registers nothing.
- `textncode-mac-arm64.dmg` for Apple Silicon and `textncode-mac-x64.dmg` for Intel Macs, signed and notarized.
- `SHA256SUMS.txt` with the checksum of every file.

Package managers get each release too:

```bash
winget install burakov.textncode
scoop bucket add burakov https://github.com/Nickbur/scoop-bucket && scoop install textncode
brew install --cask nickbur/tap/textncode
```

Until the first release is published, build text\ncode yourself: the commands are under [Development](#development).

Windows may show "Windows protected your PC" for an installer that isn't signed: click "More info", then "Run anyway". The
checksum tells you that the file is the one published here.

Everything about repositories needs git 2.35 or newer on your computer. The rest works without it.

## Development

text\ncode is a native Rust application: [GPUI Kit](https://crates.io/crates/gpui-kit) 0.13 for the interface, the
libraries of ripgrep for the search and [syntect](https://crates.io/crates/syntect) for the colors. It needs Rust 1.100 or
newer and a C compiler; [BUILD.md](BUILD.md) has the toolchain, the tests and the packaging.

```bash
git clone https://github.com/Nickbur/textncode.git
cd textncode
cargo run --release
```

Issues and pull requests are welcome; [CONTRIBUTING.md](CONTRIBUTING.md) says how, and [SECURITY.md](SECURITY.md) how to
report a security issue. Before you send a change, run `npm install` once and then `npm run build`: it checks the
formatting, the wording, Clippy's warnings, the licenses of the dependencies and the coverage of the tests, and builds a
release binary. A debug build (`cargo run`) is a separate app, textncode-dev, with its own data folder, so it never
touches an installed text\ncode.

## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by
[SignPath Foundation](https://signpath.org).

- Committers and reviewers: [Mykola Burakov](https://github.com/Nickbur)
- Approvers: [Mykola Burakov](https://github.com/Nickbur)

SignPath signs the Windows program `textncode.exe` and its installer `textncode-win-x64.exe`, built from the source code
of this repository by [`release.yml`](.github/workflows/release.yml) on GitHub's servers. I approve each signing request
by hand. A release signed this way says so on its release page.

Privacy: text\ncode has no telemetry. What it sends over the network, and when, is listed under [Your data](#your-data).

## License

text\ncode is dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

Every package carries three notice files, and About links to them:

- [`THIRD-PARTY-NOTICES`](THIRD-PARTY-NOTICES): the Rust crates compiled into text\ncode;
- [`grammars.LICENSE`](assets/grammars.LICENSE): the grammars that color the languages;
- [`file-icons.LICENSE`](assets/file-icons.LICENSE): the file icons, from
  [Material Icon Theme](https://github.com/material-extensions/vscode-material-icon-theme).

<p align="center">
  <sub>Made by <a href="https://burakov.net">burakov</a> / <a href="https://docs.burakov.net/textncode">User guide</a> / <a href="https://github.com/Nickbur/textncode/issues">Issues</a></sub>
</p>

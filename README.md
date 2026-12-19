<p align="center">
  <img src="assets/icon.png" width="88" height="88" alt="text\ncode">
</p>

<h1 align="center">text\ncode</h1>

<p align="center">
  A text and code editor for Windows and macOS with git review built in.<br>
  Tabs and unsaved text are still there after a crash, and what changed in all the repositories of a folder is read side
  by side next to the files.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS-29353B?style=flat-square" alt="Windows and macOS">
  <img src="https://img.shields.io/badge/license-MIT%20%7C%20Apache--2.0-00BCD4?style=flat-square" alt="MIT or Apache-2.0">
</p>

<p align="center">
  <img src="docs/screenshots/editor.jpg" width="900" alt="The editor with a Rust file, and the changes of five repositories in the sidebar">
</p>

## What it does

- **Tabs that stay.** Unsaved text, the caret and the scroll position come back after quitting, a crash or
  `End task`. Nothing is written to your files until you save.
- **A window for every folder.** Any number of them is open at once, each with its own tabs and git. After a restart all of
  them are back.
- **Editing** with several cursors and blocks of columns, commands for lines and comments, folding, a minimap, linked HTML
  tags, and colors for 50 languages. A color in the code shows what it looks like. The encoding, the line endings and the
  indentation of a file are kept, and `.editorconfig` is followed.
- **Search** in a file and in the whole project: words, case, regular expressions, folders to look in or to leave out.
  Unsaved text is searched too. Replacing in many files lists them first and can be undone. `Ctrl+T` finds a function or a
  class anywhere in the project.
- **git for every repository of the folder.** A list shows their branches and how far they are from the server; each one
  has its changes, a message and a commit button. The last commit can be taken back, with its files staged and its
  message in the field. A push or a fetch tells how far it is and can be stopped.
- **Changes side by side.** One change or only the selected lines are staged, unstaged or reverted. The comparison
  follows what you type, saved or not.
- **Git Graph** of all branches. Any two commits can be compared, and a commit is picked, reverted, tagged, branched from
  or reset to from its menu. The graph is narrowed by branch, author, days and path.
- **Interactive rebase.** The list of commits opens as a tab with buttons for pick, reword, edit, squash, fixup and drop,
  and so do the messages git asks for.
- **History** of a file, a folder or a few lines, with the comparison beside it. The author of the current line stands
  behind it.
- **Conflicts** open in an editor with both sides above and the result below.
- **Markdown** as it reads, in a tab or beside the text, with the pictures and the HTML that READMEs use. The two scroll
  together.
- **npm scripts** start from `package.json`, from the sidebar or from the palette, in the terminal you choose in
  Settings.

<p align="center">
  <img src="docs/screenshots/changes.jpg" width="900" alt="The changes of a file side by side, with buttons that stage or revert one of them">
</p>

<p align="center">
  <img src="docs/screenshots/git-graph.jpg" width="900" alt="Git Graph: the commits of all branches with their authors and dates">
</p>

<p align="center">
  <img src="docs/screenshots/conflict.jpg" width="900" alt="A conflict in the light theme: both sides above, the result below">
</p>

git itself does the work, the one you have installed: your configuration, hooks and credentials apply.

## What it isn't

There are no plugins, no completion, no debugger and no terminal of its own. Linux is not supported.

## Large files

Up to 32 MB they open with everything on. "Simplify large files" in Settings leaves out the colors above 4 MB.

Larger files are read in parts: the text stays on the disk, and only what is on the screen is read. On the developer's
computer a log of 2 GB is there in 0.4 s, a typed letter takes less than a millisecond, and the program needs no more
memory than with an empty window. Editing with several cursors, undo, regular expressions, replacing, every encoding,
saving and the comparison with git work as in other files. Colors, folding, the minimap and blame don't.

- Saving writes a new file beside the old one and puts it in its place at the end. For that moment the disk needs room
  for both.
- A log that another program writes to grows in its tab.
- Unsaved changes outlive a crash here, too. They are kept as changes and not as a copy, so they need their file: when
  another program has overwritten it in the meantime, you get what you typed in a tab of its own.

## Install

Each release on the [Releases page](https://github.com/Nickbur/textncode/releases) has:

- `textncode-win-x64.exe`, the installer. It needs no administrator rights and puts the program into
  `%LOCALAPPDATA%\Programs\textncode`. Explorer gets "Open in text\ncode" for files and folders, and text files list it in
  "Open with"; your default programs stay as they are. The uninstaller takes all of it away, and your settings and unsaved
  text only if you tick that;
- `textncode-win-x64-portable.zip`, the program without an installer. It registers nothing;
- `textncode-mac-arm64.dmg` for Apple Silicon and `textncode-mac-x64.dmg` for Intel Macs, signed and notarized;
- `SHA256SUMS.txt` with the checksum of every file.

Package managers get each release too:

```bash
winget install burakov.textncode
scoop bucket add burakov https://github.com/Nickbur/scoop-bucket && scoop install textncode
brew install --cask nickbur/tap/textncode
```

Windows may show "Windows protected your PC" when you run the installer of a release that isn't signed: click "More info",
then "Run anyway". The checksum tells you that the file is the one published here.

git has to be installed for everything about repositories. Without it the rest works.

To build it yourself, follow [BUILD.md](BUILD.md).

## From the command line

```bash
textncode .                   # this folder, in its window
textncode notes.md src        # a file and a folder
textncode --new-window .      # always a new window
textncode                     # one more empty window
```

A terminal that was open during the installation doesn't know the name yet; open a new one.

## Your data

There is no account and no telemetry. The program goes online in three cases:

- through git, when you fetch, pull or push, and every three minutes for an automatic fetch, which Settings turns off;
- once a day to ask GitHub for a newer version, which Settings turns off as well. Only the version number is sent. A new
  version is installed when you press the button, and only if it is signed with the key of this project;
- for the pictures of a Markdown preview that lie on the web.

The settings and the copies of unsaved text are in your user data folder: `%APPDATA%\burakov\textncode` on
Windows, `~/Library/Application Support/net.burakov.textncode` on macOS. `textncode.log` beside them says what went wrong;
it has no names of your files in it.

## Development

A native Rust application on [GPUI Kit](https://crates.io/crates/gpui-kit) 0.13, with the libraries of ripgrep for the
search and [syntect](https://crates.io/crates/syntect) for the colors. [BUILD.md](BUILD.md) has the commands.

## License

MIT or Apache-2.0, at your option. The file icons are those of
[Material Icon Theme](https://github.com/material-extensions/vscode-material-icon-theme), MIT.

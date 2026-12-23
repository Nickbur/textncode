# Building text\ncode

Rust 1.100 or newer, a C compiler for the grammars and the regular expressions (Visual Studio Build Tools on Windows,
Xcode on macOS), and git 2.35 or newer on the `PATH` (tested with 2.54). The first build compiles about 500 crates.

## Run

```bash
cargo run
cargo run -- path/to/folder file.txt
```

Debug builds are a separate app, textncode-dev, with a data folder of its own: `%APPDATA%\burakov\textncode-dev` on
Windows, `~/Library/Application Support/net.burakov.textncode-dev` on macOS. They never touch the tabs of an installed
copy. `RUST_LOG=info` shows the log in the terminal.

`cargo run -- --data path/to/folder` keeps the settings and tabs of one run somewhere else, also in debug builds only.

## Debug scenarios

A debug build can open the window in a state that is hard to reach by hand:

```bash
cargo run -- --scenario conflict
cargo run -- --scenario history --theme light --scale 1.5
```

A wrong name lists them all. Each scenario makes a small project in the system's temp folder, with a git history of
three authors and a remote beside it, so every command can be tried: staging, merging, pulling, pushing, resetting.

| Scenarios | What they show |
| --- | --- |
| `editor`, `clean`, `split`, `cursors`, `columns`, `comment`, `vue`, `colors`, `long-name`, `open-files` | the editor and the tree |
| `huge`, `huge-find`, `huge-replace`, `huge-diff`, `huge-line` | files that are read in parts |
| `markdown`, `markdown-aside`, `svg` | the previews of Markdown and SVG |
| `picture`, `picture-diff` | pictures, and two versions of one |
| `words` | words of the open files while typing |
| `review`, `compare-branches`, `compare-copy` | going through changes, two branches, a text without a file |
| `notes`, `note-field`, `note-card` | notes on lines, and an agent that waits for them |
| `scripts`, `run-script` | npm scripts |
| `welcome`, `welcome-folder` | a window without tabs |
| `find`, `replace`, `search`, `search-lines`, `search-empty`, `searches` | searching |
| `finder`, `palette`, `symbols`, `project-symbols` | the palette |
| `changes`, `several`, `branches`, `switch-blocked`, `pick`, `pushing`, `new-tag` | git, with one repository and with five |
| `no-git`, `old-git`, `git-error`, `sign-in` | what git refuses |
| `diff`, `blame`, `author`, `history`, `history-filter`, `commit`, `file-history`, `kept-copies`, `line-history`, `reflog` | changes and history |
| `conflict`, `abort`, `rebase`, `rebase-stopped` | a merge that stopped, an interactive rebase |
| `changed-on-disk`, `deleted`, `binary`, `unsaved` | trouble with a file |
| `settings`, `about` | the Settings window |

## Commands

`package.json` is a list of commands for the editor's npm panel. They need Node.js 24.16 or newer and one
`npm install`, which also turns on the Git hooks.

```bash
npm run serve            # cargo run
npm run fix              # Prettier, cargo fmt, cargo clippy --fix
npm run build            # every check below, then the release binary
npm run license-check    # regenerate THIRD-PARTY-NOTICES
```

`npm run build` stops at the first failure:

1. Prettier, and `scripts/unslop-check.mjs`, the copy check
2. `cargo fmt --check`, `cargo clippy` with warnings as errors
3. `cargo deny check licenses bans sources`: permissive licences only, plus MPL-2.0 for crates used unmodified
4. Vitest for the scripts, at 80% coverage for each file
5. `cargo llvm-cov` for the Rust code: 80% of all lines and regions, 90% for text, files, git, the huge files and
   the notes (`scripts/coverage-check.mjs`)
6. `cargo build --release`

It needs three cargo tools, installed once:

```bash
cargo install cargo-deny --locked
cargo install cargo-about --locked --features cli
cargo install cargo-llvm-cov --locked
```

## Tests

`cargo test` runs everything. Not with `--release`: the window tests find buttons by their names, which GPUI records in
debug builds only. Those tests (`src/ui/window_tests.rs` and the folder beside it) open the real window off screen, press
its keys and buttons where they are drawn, and look at the files and the repository afterwards. They need git, and take
about five minutes: most of that is git making the repositories.

One test is left out of that. It writes a file of 1 GB into the temp folder, opens it, types into it, compares the times
with what the editor promises, and deletes the file. Run it before a release and after a change in `src/huge`:

```bash
cargo test one_gigabyte -- --ignored --nocapture
```

## Packages and releases

`cargo build --release` is enough to use text\ncode yourself. What people download is made with
[cargo-packager](https://github.com/crabnebula-dev/cargo-packager) 0.11.8, set up in `[package.metadata.packager]` of
`Cargo.toml`. It only wraps the program that is already built, so it never replaces one that was signed:

```bash
cargo install cargo-packager --version 0.11.8 --locked
cargo build --release
cargo packager --release --formats nsis                                           # Windows
cargo packager --release --target aarch64-apple-darwin --formats app,dmg          # macOS
```

The packages land in `target/packages`.

- **Windows:** an installer for the user, made from `packaging/windows/installer.nsi` (the template of cargo-packager with
  a few changes, each marked `textncode:`). It installs into `%LOCALAPPDATA%\Programs\textncode` without administrator
  rights. `textncode --quit` asks a running copy to quit before its files are replaced; a silent or passive install
  stops with exit code 1 when that copy has something that nothing keeps. Then
  `textncode --register-file-types` tells Windows about the file types, the Explorer menu and the folder for `Path`
  (`src/associations.rs`). The uninstaller takes all of it away and asks about your data. An old version that an update
  replaces leaves it as it is. The C++ runtime is inside the program (`.cargo/config.toml`), so nothing else has to be
  installed. A new version of cargo-packager means comparing its template with this one.
- **macOS:** `textncode.app` and a `.dmg`, signed with a Developer ID certificate and notarized. It needs
  `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_API_KEY`, `APPLE_API_ISSUER` and `APPLE_API_KEY_PATH`.
  cargo-packager notarizes the app and only signs the `.dmg`; the release workflow notarizes that as well.
  `packaging/macos/Info.plist` and `entitlements.plist` let the signed program ask Terminal or iTerm to run an npm
  script: macOS asks the user once.

Debug builds have names of their own everywhere, so trying `cargo run -- --register-file-types` never touches an
installed copy. `cargo run -- --remove-file-types` takes it away again.

### A release

1. Set the version in `Cargo.toml` and `package.json`, commit, and push a tag `vX.Y.Z` with the same number.
2. `release.yml` builds the Windows installer, a portable ZIP, a disk image for Apple Silicon and one for Intel, and signs
   the updates. `scripts/release.mjs` adds `latest.json`, which the program asks for, and `SHA256SUMS.txt`. All of it
   goes into a draft of a GitHub release.
3. Publishing the draft starts `packages.yml`, which puts the version into Scoop, Homebrew and winget.

An update is installed only when it was signed with the key whose public half is in `src/update.rs`. Windows signing goes
through [SignPath](https://signpath.org); without its token the Windows installer is released unsigned. The secrets are
in the `release` environment of the repository. `ci.yml` runs `npm run build` on Windows and macOS for every push and
pull request.

## File icons

`assets/file-icons.json` holds the icons of [Material Icon Theme](https://www.npmjs.com/package/material-icon-theme).
To take a newer version, unpack its npm package and run:

```bash
node scripts/pack-file-icons.mjs path/to/package
```

`gpui-fast` is held at 0.1.22 in `Cargo.lock`: GPUI Kit 0.13 asks for a feature that later versions don't have.
`cargo update` breaks the build until the kit is updated.

//! Everything the app can be told to do. The menus, the palette, the buttons
//! and the keys all send a [`Cmd`] or an [`Act`], so a command has one name,
//! one key and one implementation.

use super::act::Act;
use super::moves::Paragraph;
use super::tree_keys::TreeStep;
use super::word_menu::WordStep;
use crate::text::columns::Way;
use crate::text::lines::LineCommand;
use gpui_kit::{
    Action, App, KeyBinding, KeyBindingContextPredicate, Keystroke, NoAction, OperatingSystem,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// Run a command.
#[derive(Clone, Copy, Debug, PartialEq, Action)]
#[action(namespace = textncode, no_json)]
pub struct Run(pub Cmd);

/// The same for what needs to be told about something: a file, a commit.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = textncode, no_json)]
pub struct Do(pub Act);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cmd {
    // Files
    NewFile,
    OpenFile,
    OpenFolder,
    NewWindow,
    OpenFolderAside,
    TabToWindow,
    Save,
    SaveAs,
    SaveAll,
    CloseTab,
    ReopenTab,
    CloseFolder,
    Settings,
    CheckUpdates,
    About,
    Quit,
    // Editing
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    PasteIndented,
    SelectAll,
    SelectLine,
    SelectBlock,
    ExpandToBracket,
    AddNext,
    SkipNext,
    AddAll,
    SplitSelection,
    SplitTag,
    Line(LineCommand),
    // Finding
    Find,
    Replace,
    FindNext,
    FindPrevious,
    FindAll,
    ReplaceOne,
    ReplaceAll,
    FindInProject,
    ReplaceInProject,
    GoToFile,
    GoToLine,
    GoToSymbol,
    GoToProjectSymbol,
    GoToDefinition,
    FindUses,
    Back,
    Forward,
    OfferWords,
    Palette,
    // View
    ToggleSidebar,
    ToggleStatusBar,
    ShowFiles,
    ShowSearch,
    ShowChanges,
    ShowScripts,
    ShowCompare,
    ShowNotes,
    AddNote,
    HandOverNotes,
    CompareClipboard,
    /// In a comparison: the picked rows or the change of the caret to the
    /// other side.
    CopyRight,
    CopyLeft,
    RunScript,
    Preview,
    PreviewAside,
    Split,
    SplitDown,
    MoveToOther,
    NextTab,
    PreviousTab,
    Wrap,
    Minimap,
    Whitespace,
    FoldAll,
    Fold,
    Unfold,
    Columns(Way),
    Paragraph(Paragraph),
    /// The keys of the tree.
    Tree(TreeStep),
    DeleteFiles,
    DeleteFilesForGood,
    RenameInTree,
    CopyStyled,
    UnfoldAll,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Blame,
    RevealInTree,
    CopyPath,
    CopyRelativePath,
    // git
    History,
    FileHistory,
    LineHistory,
    Reflog,
    DiffFile,
    NextChange,
    PreviousChange,
    ViewedAndOn,
    Viewed,
    CompareBranches,
    CompareFileWithBranch,
    StageAll,
    UnstageAll,
    Commit,
    Fetch,
    Pull,
    Push,
    NewBranch,
    SwitchBranch,
    MergeBranch,
    MergeCommit,
    RebaseBranch,
    RebaseList,
    CherryPick,
    NewBranchFrom,
    DeleteBranch,
    Repositories,
    Sync,
    UndoCommit,
    Clone,
    GitOutput,
    Stash,
    StashPop,
    ContinueOperation,
    SkipOperation,
    EditRebase,
    AbortOperation,
    // Lists and dialogs
    Up,
    Down,
    NextKind,
    PreviousKind,
    Accept,
    Cancel,
    /// In the words that are offered below the caret.
    Word(WordStep),
}

/// Where a key works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Where {
    /// Anywhere in the window, text fields included.
    Window,
    /// In the text of a file.
    Code,
    /// In the text of a file, and in the tree for its files.
    CodeOrTree,
    /// In the tree.
    Tree,
    /// In the lists that go from row to row as the tree does: the tree, the
    /// rows of a comparison of folders, the repositories and the changes of
    /// the Git section, and the commits of Git Graph.
    Rows,
    /// In the text of a file, and in the lists where rows are chosen.
    CodeOrRows,
    /// In a comparison of files or folders.
    Compare,
    /// In a Markdown file and in its preview.
    Markdown,
    /// In the palette.
    List,
    /// In the query of the project search.
    Searches,
    /// In a text while words are offered.
    Words,
}

impl Where {
    /// A field binds its keys one level deeper than the window, and the deeper
    /// one wins, so a key for the whole window is bound on both levels.
    fn contexts(self) -> &'static [&'static str] {
        match self {
            Where::Window => &["Workbench", "Workbench > Input"],
            Where::Code => &["Code > Input"],
            Where::CodeOrTree => &["Code > Input", "Tree"],
            Where::Tree => &["Tree"],
            Where::Rows => &["Tree", "Folders", "Repositories", "Changes", "Graph"],
            Where::CodeOrRows => &["Code > Input", "Tree", "Folders", "Repositories", "Changes"],
            Where::Compare => &["Compare", "Compare > Input"],
            Where::Markdown => &["Markdown > Code > Input", "Preview"],
            Where::List => &["List > Input"],
            Where::Searches => &["Searches > Input"],
            Where::Words => &["Words > Input"],
        }
    }
}

use LineCommand as L;
use Where::{
    Code, CodeOrRows, CodeOrTree, Compare, List, Markdown, Rows, Searches, Tree, Window, Words,
};

/// Ctrl with an arrow goes by paragraphs on Windows; on macOS these keys mean
/// other things everywhere.
const PARAGRAPHS: [&str; 4] = if cfg!(windows) {
    ["ctrl-up", "ctrl-down", "ctrl-shift-up", "ctrl-shift-down"]
} else {
    [""; 4]
};

/// Deleting files: macOS has no Delete key of its own, and Finder takes
/// these.
const DELETING: [&str; 2] = if cfg!(target_os = "macos") {
    ["mod-backspace", "mod-alt-backspace"]
} else {
    ["delete", "shift-delete"]
};

/// Carrying across in a comparison, as WinMerge does; on macOS Option with an
/// arrow goes by words.
const CARRYING: [&str; 2] = if cfg!(target_os = "macos") {
    ["ctrl-alt-right", "ctrl-alt-left"]
} else {
    ["alt-right", "alt-left"]
};

/// Through the places of the caret, as in VS Code. On macOS Option with an
/// arrow goes by words.
const WALKING: [&str; 2] = if cfg!(target_os = "macos") {
    ["ctrl--", "ctrl-shift--"]
} else {
    ["alt-left", "alt-right"]
};

/// In a file and in the project. Cmd+H hides the program on macOS, so replacing
/// has the keys there that it has in VS Code.
const REPLACING: [&str; 2] = if cfg!(target_os = "macos") {
    ["mod-alt-f", "mod-alt-shift-f"]
} else {
    ["mod-h", "mod-alt-f"]
};

/// Every command with a name, in the order of the Keyboard page; "mod" is Ctrl
/// on Windows and Cmd on macOS.
#[rustfmt::skip]
const COMMANDS: &[(Cmd, &str, &str, Where)] = &[
    (Cmd::Palette, "Command palette", "mod-shift-p", Window),
    (Cmd::GoToFile, "Go to file", "mod-p", Window),
    (Cmd::GoToLine, "Go to line", "mod-g", Window),
    (Cmd::GoToSymbol, "Go to symbol in file", "mod-r", Window),
    (Cmd::GoToProjectSymbol, "Go to symbol in project", "mod-t", Window),
    (Cmd::GoToDefinition, "Go to definition", "f12", Window),
    (Cmd::FindUses, "Find uses", "shift-f12", Window),
    (Cmd::Back, "Go back", WALKING[0], Window),
    (Cmd::Forward, "Go forward", WALKING[1], Window),
    (Cmd::OfferWords, "Offer words of the open files", "ctrl-space", Code),
    (Cmd::NewFile, "New file", "mod-n", Window),
    (Cmd::OpenFile, "Open file...", "mod-o", Window),
    (Cmd::OpenFolder, "Open folder...", "mod-k mod-o", Window),
    (Cmd::CloseFolder, "Close folder", "mod-k f", Window),
    (Cmd::NewWindow, "New window", "mod-shift-n", Window),
    (Cmd::OpenFolderAside, "Open folder in a new window...", "", Window),
    (Cmd::TabToWindow, "Move the tab to a new window", "", Window),
    (Cmd::Save, "Save", "mod-s", Window),
    (Cmd::SaveAs, "Save as...", "mod-shift-s", Window),
    (Cmd::SaveAll, "Save all", "mod-alt-s", Window),
    (Cmd::CloseTab, "Close tab", "mod-w", Window),
    (Cmd::ReopenTab, "Reopen closed tab", "mod-shift-t", Window),
    (Cmd::Settings, "Settings", "mod-,", Window),
    (Cmd::CheckUpdates, "Check for updates", "", Window),
    (Cmd::About, "About", "", Window),
    (Cmd::Quit, "Quit", "mod-q", Window),

    (Cmd::Undo, "Undo", "mod-z", CodeOrTree),
    (Cmd::Redo, "Redo", "mod-shift-z", Code),
    (Cmd::Cut, "Cut", "mod-x", CodeOrTree),
    (Cmd::Copy, "Copy", "mod-c", CodeOrTree),
    (Cmd::Paste, "Paste", "mod-v", CodeOrTree),
    (Cmd::PasteIndented, "Paste and indent", "mod-shift-v", Code),
    (Cmd::SelectAll, "Select all", "mod-a", CodeOrRows),
    (Cmd::SelectLine, "Select line", "mod-l", Code),
    (Cmd::SelectBlock, "Select block", "mod-shift-a", Code),
    (Cmd::ExpandToBracket, "Go to matching bracket", "mod-shift-m", Code),
    (Cmd::AddNext, "Select next occurrence", "mod-d", Code),
    (Cmd::SkipNext, "Skip this one and select the next", "mod-k mod-d", Code),
    (Cmd::AddAll, "Select every occurrence", "mod-shift-l", Code),
    (Cmd::SplitSelection, "A cursor on every selected line", "alt-shift-i", Code),
    (Cmd::Line(L::MoveUp), "Move line up", "alt-up", Code),
    (Cmd::Line(L::MoveDown), "Move line down", "alt-down", Code),
    (Cmd::Line(L::Duplicate), "Duplicate line", "mod-shift-d", Code),
    (Cmd::Line(L::Delete), "Delete line", "mod-shift-k", Code),
    (Cmd::Line(L::Join), "Join lines", "mod-j", Code),
    (Cmd::Line(L::InsertBelow), "Insert line below", "mod-enter", Code),
    (Cmd::Line(L::InsertAbove), "Insert line above", "mod-shift-enter", Code),
    (Cmd::Line(L::Comment), "Toggle comment", "mod-/", Code),
    (Cmd::Line(L::BlockComment), "Toggle block comment", "mod-shift-/", Code),
    (Cmd::Line(L::Sort), "Sort lines", "", Code),
    (Cmd::Line(L::SortCase), "Sort lines, case matters", "", Code),
    (Cmd::Line(L::Unique), "Remove repeated lines", "", Code),
    (Cmd::Line(L::Upper), "Upper case", "mod-k mod-u", Code),
    (Cmd::Line(L::Lower), "Lower case", "mod-k mod-l", Code),
    (Cmd::Line(L::Title), "Title case", "", Code),
    (Cmd::Line(L::TrimTrailing), "Trim trailing spaces", "", Code),
    (Cmd::Line(L::ToSpaces), "Convert indentation to spaces", "", Code),
    (Cmd::Line(L::ToTabs), "Convert indentation to tabs", "", Code),
    (Cmd::SplitTag, "Put the attributes of a tag on their own lines", "", Code),

    (Cmd::Find, "Find", "mod-f", Window),
    (Cmd::Replace, "Replace", REPLACING[0], Window),
    (Cmd::FindNext, "Next match", "f3", Window),
    (Cmd::FindPrevious, "Previous match", "shift-f3", Window),
    (Cmd::FindAll, "Select all matches", "alt-enter", Window),
    (Cmd::ReplaceOne, "Replace this match", "", Window),
    (Cmd::ReplaceAll, "Replace all matches", "mod-alt-enter", Window),
    (Cmd::FindInProject, "Find in project", "mod-shift-f", Window),
    (Cmd::ReplaceInProject, "Replace in project", REPLACING[1], Window),

    (Cmd::ToggleSidebar, "Toggle sidebar", "mod-b", Window),
    (Cmd::ToggleStatusBar, "Toggle status bar", "", Window),
    (Cmd::ShowFiles, "Show files", "mod-1", Window),
    (Cmd::ShowSearch, "Show search", "mod-2", Window),
    (Cmd::ShowChanges, "Show git", "mod-3", Window),
    (Cmd::ShowScripts, "Show npm scripts", "mod-4", Window),
    (Cmd::ShowCompare, "Show compare", "mod-5", Window),
    (Cmd::ShowNotes, "Show notes", "mod-6", Window),
    (Cmd::AddNote, "Add a note...", "mod-alt-n", Window),
    (Cmd::HandOverNotes, "Hand over the notes", "", Window),
    (Cmd::CompareClipboard, "Compare with the clipboard", "", Window),
    (Cmd::CopyRight, "Copy to the right", CARRYING[0], Compare),
    (Cmd::CopyLeft, "Copy to the left", CARRYING[1], Compare),
    (Cmd::RunScript, "Run an npm script...", "", Window),
    (Cmd::Preview, "Preview", "mod-shift-v", Markdown),
    (Cmd::PreviewAside, "Preview beside the text", "mod-k v", Markdown),
    (Cmd::Split, "Split right", r"mod-\", Window),
    (Cmd::SplitDown, "Split down", r"mod-k mod-\", Window),
    (Cmd::MoveToOther, "Move tab to the other side", "mod-k right", Window),
    (Cmd::NextTab, "Next tab", "ctrl-tab", Window),
    (Cmd::PreviousTab, "Previous tab", "ctrl-shift-tab", Window),
    (Cmd::Wrap, "Toggle word wrap", "alt-z", Window),
    (Cmd::Minimap, "Toggle minimap", "", Window),
    (Cmd::Whitespace, "Toggle whitespace", "", Window),
    (Cmd::Fold, "Fold here", "mod-shift-[", Window),
    (Cmd::Unfold, "Unfold here", "mod-shift-]", Window),
    (Cmd::Columns(Way::Up), "Select columns up", "mod-alt-shift-up", Code),
    (Cmd::Columns(Way::Down), "Select columns down", "mod-alt-shift-down", Code),
    (Cmd::Columns(Way::Left), "Select columns to the left", "mod-alt-shift-left", Code),
    (Cmd::Columns(Way::Right), "Select columns to the right", "mod-alt-shift-right", Code),
    (Cmd::Paragraph(Paragraph::Up), "To the paragraph above", PARAGRAPHS[0], Code),
    (Cmd::Paragraph(Paragraph::Down), "To the paragraph below", PARAGRAPHS[1], Code),
    (Cmd::Paragraph(Paragraph::SelectUp), "Select to the paragraph above", PARAGRAPHS[2], Code),
    (Cmd::Paragraph(Paragraph::SelectDown), "Select to the paragraph below", PARAGRAPHS[3], Code),
    (Cmd::CopyStyled, "Copy with colors", "", Window),
    (Cmd::FoldAll, "Fold all", "mod-k mod-0", Window),
    (Cmd::UnfoldAll, "Unfold all", "mod-k mod-j", Window),
    (Cmd::ZoomIn, "Larger text", "mod-=", Window),
    (Cmd::ZoomOut, "Smaller text", "mod--", Window),
    (Cmd::ZoomReset, "Standard text size", "mod-0", Window),
    (Cmd::RevealInTree, "Show the file in the tree", "", Window),
    (Cmd::CopyPath, "Copy path", "mod-k p", Window),
    (Cmd::DeleteFiles, "Delete the chosen files", DELETING[0], Tree),
    (Cmd::DeleteFilesForGood, "Delete the chosen files for good", DELETING[1], Tree),
    (Cmd::RenameInTree, "Rename in the tree", "f2", Tree),
    (Cmd::CopyRelativePath, "Copy relative path", "mod-k mod-shift-c", Window),

    (Cmd::History, "Git Graph", "mod-shift-h", Window),
    (Cmd::FileHistory, "History of this file", "alt-shift-h", Window),
    (Cmd::LineHistory, "History of this line", "alt-h", Window),
    (Cmd::Reflog, "Where HEAD was (reflog)", "", Window),
    (Cmd::DiffFile, "Changes in this file", "mod-k d", Window),
    (Cmd::NextChange, "Next change", "alt-f5", Window),
    (Cmd::PreviousChange, "Previous change", "alt-shift-f5", Window),
    (Cmd::ViewedAndOn, "Mark as viewed and go to the next file", "f8", Window),
    (Cmd::Viewed, "Mark as viewed, or not", "shift-f8", Window),
    (Cmd::CompareBranches, "Compare this branch with...", "", Window),
    (Cmd::CompareFileWithBranch, "Compare this file with a branch...", "", Window),
    (Cmd::Blame, "Toggle blame", "mod-alt-b", Window),
    (Cmd::StageAll, "Stage all", "", Window),
    (Cmd::UnstageAll, "Unstage all", "", Window),
    (Cmd::Repositories, "Choose a repository...", "", Window),
    (Cmd::Commit, "Commit", "", Window),
    (Cmd::UndoCommit, "Undo last commit", "", Window),
    (Cmd::Sync, "Sync: pull and push", "", Window),
    (Cmd::Fetch, "Fetch", "", Window),
    (Cmd::Pull, "Pull", "", Window),
    (Cmd::Push, "Push", "", Window),
    (Cmd::SwitchBranch, "Switch branch...", "", Window),
    (Cmd::NewBranch, "New branch...", "", Window),
    (Cmd::NewBranchFrom, "New branch from...", "", Window),
    (Cmd::DeleteBranch, "Delete a branch...", "", Window),
    (Cmd::MergeBranch, "Merge a branch into this one...", "", Window),
    (Cmd::MergeCommit, "Merge with a merge commit...", "", Window),
    (Cmd::RebaseBranch, "Rebase this branch onto...", "", Window),
    (Cmd::RebaseList, "Interactive rebase...", "", Window),
    (Cmd::CherryPick, "Cherry-pick a commit...", "", Window),
    (Cmd::Stash, "Stash changes...", "", Window),
    (Cmd::StashPop, "Pop the last stash", "", Window),
    (Cmd::ContinueOperation, "Continue the merge or rebase", "", Window),
    (Cmd::SkipOperation, "Leave out the commit of the rebase", "", Window),
    (Cmd::EditRebase, "Edit the rest of the rebase...", "", Window),
    (Cmd::AbortOperation, "Abort the merge or rebase", "", Window),
    (Cmd::Clone, "Clone a repository...", "", Window),
    (Cmd::GitOutput, "Show git output", "", Window),
];

/// Keys that steer lists and dialogs; they are nobody's to change.
#[rustfmt::skip]
const FIXED: &[(Cmd, &str, Where)] = &[
    (Cmd::Cancel, "escape", Window),
    (Cmd::Up, "up", List),
    (Cmd::Down, "down", List),
    (Cmd::NextKind, "tab", List),
    (Cmd::PreviousKind, "shift-tab", List),
    (Cmd::Up, "up", Searches),
    (Cmd::Down, "down", Searches),
    (Cmd::Accept, "enter", List),
    (Cmd::Tree(TreeStep::Up), "up", Rows),
    (Cmd::Tree(TreeStep::Down), "down", Rows),
    (Cmd::Tree(TreeStep::ChooseUp), "shift-up", Rows),
    (Cmd::Tree(TreeStep::ChooseDown), "shift-down", Rows),
    (Cmd::Tree(TreeStep::Close), "left", Rows),
    (Cmd::Tree(TreeStep::Open), "right", Rows),
    (Cmd::Tree(TreeStep::First), "home", Rows),
    (Cmd::Tree(TreeStep::Last), "end", Rows),
    (Cmd::Tree(TreeStep::Enter), "enter", Rows),
    (Cmd::Redo, "mod-y", Code),
    (Cmd::Word(WordStep::Up), "up", Words),
    (Cmd::Word(WordStep::Down), "down", Words),
    (Cmd::Word(WordStep::Take), "tab", Words),
    (Cmd::Word(WordStep::Close), "escape", Words),
];

impl Cmd {
    fn row(self) -> Option<&'static (Cmd, &'static str, &'static str, Where)> {
        COMMANDS.iter().find(|(cmd, ..)| *cmd == self)
    }

    pub fn label(self) -> &'static str {
        self.row().map_or("", |(_, label, ..)| label)
    }

    /// The name in the settings file.
    pub fn name(self) -> String {
        format!("{self:?}")
    }

    /// The key it has now, as people read it: "Ctrl+Shift+P".
    pub fn key(self) -> Option<String> {
        self.keys().map(|keys| pretty(&keys))
    }

    /// The same as the settings keep it.
    pub fn keys(self) -> Option<String> {
        let own = OWN.with_borrow(|own| own.get(&self.name()).cloned());
        own.or_else(|| self.row().map(|(_, _, keys, _)| (*keys).to_string()))
            .filter(|keys| !keys.is_empty())
    }

    /// What a button says on hover.
    pub fn hint(self) -> String {
        self.hint_as(self.label().trim_end_matches("..."))
    }

    /// Other words with the key of this command.
    pub fn hint_as(self, said: &str) -> String {
        match self.key() {
            Some(key) => format!("{said} ({key})"),
            None => said.to_string(),
        }
    }
}

/// Every command with a name, for the palette and the Keyboard page.
pub fn all() -> impl Iterator<Item = Cmd> {
    COMMANDS.iter().map(|(cmd, ..)| *cmd)
}

thread_local! {
    /// The user's own keys, as the settings have them. Only the thread of the
    /// windows asks for them.
    static OWN: RefCell<BTreeMap<String, String>> = const { RefCell::new(BTreeMap::new()) };
}

/// The system whose keyboard the keys are written for.
pub const HOST: OperatingSystem = if cfg!(target_os = "macos") {
    OperatingSystem::Mac
} else {
    OperatingSystem::Windows
};

const MODIFIER: &str = if cfg!(target_os = "macos") {
    "cmd"
} else {
    "ctrl"
};

/// "mod-k mod-o" as this system writes it.
fn native(keys: &str) -> String {
    keys.split(' ')
        .map(|stroke| match stroke.strip_prefix("mod-") {
            Some(rest) => format!("{MODIFIER}-{rest}"),
            None => stroke.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Keys written in either way, compared.
fn same(a: &str, b: &str) -> bool {
    let strokes = |keys: &str| {
        native(keys)
            .split(' ')
            .map(|stroke| {
                Keystroke::parse_with_os(stroke, HOST)
                    .ok()
                    .map(|keys| (keys.modifiers, keys.key))
            })
            .collect::<Vec<_>>()
    };
    strokes(a) == strokes(b)
}

/// The same key for both, as elsewhere: it means another thing in Markdown
/// files, and in a comparison.
const SHARED: [[Cmd; 2]; 3] = [
    [Cmd::PasteIndented, Cmd::Preview],
    [Cmd::Back, Cmd::CopyLeft],
    [Cmd::Forward, Cmd::CopyRight],
];

fn may_share(a: Cmd, b: Cmd) -> bool {
    SHARED
        .iter()
        .any(|pair| pair.contains(&a) && pair.contains(&b))
}

/// Every command with its key, for a file.
pub fn table() -> BTreeMap<String, String> {
    all()
        .map(|cmd| (cmd.name(), cmd.keys().unwrap_or_default()))
        .collect()
}

/// The keys of such a file as the settings keep them: only those that are not
/// the standard ones. With them the names nobody knows here, and the commands
/// whose keys can't be read.
pub fn from_table(table: BTreeMap<String, String>) -> (BTreeMap<String, String>, Vec<String>) {
    let mut own = BTreeMap::new();
    let mut strange = Vec::new();
    for (name, keys) in table {
        let Some((_, _, standard, _)) = COMMANDS.iter().find(|(cmd, ..)| cmd.name() == name) else {
            strange.push(name);
            continue;
        };
        let is_key = |stroke: &str| Keystroke::parse_with_os(stroke, HOST).is_ok();
        if !keys.is_empty() && !native(&keys).split(' ').all(is_key) {
            strange.push(name);
        } else if keys.is_empty() != standard.is_empty() || !same(&keys, standard) {
            own.insert(name, keys);
        }
    }
    (own, strange)
}

/// The command other than `except` that has these keys.
pub fn taken_by(keys: &str, except: Cmd) -> Option<Cmd> {
    all()
        .filter(|cmd| *cmd != except && !may_share(*cmd, except))
        .find(|cmd| cmd.keys().is_some_and(|own| same(&own, keys)))
}

fn bound(cx: &App, action: impl Fn(Cmd) -> Box<dyn Action>) -> Vec<KeyBinding> {
    let named = COMMANDS
        .iter()
        .filter_map(|(cmd, _, _, place)| Some((*cmd, cmd.keys()?, *place)));
    let fixed = FIXED
        .iter()
        .map(|(cmd, keys, place)| (*cmd, (*keys).to_string(), *place));
    let mut bindings = Vec::new();
    for (cmd, keys, place) in named.chain(fixed) {
        for context in place.contexts() {
            let context = KeyBindingContextPredicate::parse(context).expect("a constant");
            let binding = KeyBinding::load(
                &native(&keys),
                action(cmd),
                Some(Rc::new(context)),
                false,
                None,
                cx,
            );
            // The settings file can be edited by hand.
            match binding {
                Ok(binding) => bindings.push(binding),
                Err(e) => log::warn!("{keys} is no key: {e}"),
            }
        }
    }
    bindings
}

/// Put the user's own keys in place of those bound before.
pub fn rebind(own: BTreeMap<String, String>, cx: &mut App) {
    // A later binding wins, so one that does nothing lets the old key go.
    let nothing = bound(cx, |_| Box::new(NoAction {}));
    OWN.set(own);
    let bindings = bound(cx, |cmd| Box::new(Run(cmd)));
    cx.bind_keys(nothing);
    cx.bind_keys(bindings);
}

/// "ctrl-k ctrl-o" as keyboards are labelled: "Ctrl+K Ctrl+O".
pub fn pretty(keys: &str) -> String {
    native(keys)
        .split(' ')
        .map(stroke)
        .collect::<Vec<_>>()
        .join(" ")
}

fn stroke(keys: &str) -> String {
    // "ctrl--" ends in the key "-" itself.
    let (modifiers, key) = match keys.strip_suffix("--") {
        Some(modifiers) => (modifiers, "-"),
        None => keys
            .rsplit_once('-')
            .filter(|_| keys != "-")
            .unwrap_or(("", keys)),
    };
    let key = match key {
        "pageup" => "Page Up".to_string(),
        "pagedown" => "Page Down".to_string(),
        other => {
            let mut letters = other.chars();
            letters
                .next()
                .map(|first| first.to_uppercase().chain(letters).collect())
                .unwrap_or_default()
        }
    };
    modifiers
        .split('-')
        .filter(|modifier| !modifier.is_empty())
        .map(|modifier| match modifier {
            "cmd" => "Cmd",
            "shift" => "Shift",
            "alt" if cfg!(target_os = "macos") => "Option",
            "alt" => "Alt",
            "win" => "Win",
            _ => "Ctrl",
        })
        .chain([key.as_str()])
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOD: &str = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };

    #[test]
    fn keys_read_the_way_keyboards_are_labelled() {
        assert_eq!(Cmd::Palette.key(), Some(format!("{MOD}+Shift+P")));
        assert_eq!(Cmd::OpenFolder.key(), Some(format!("{MOD}+K {MOD}+O")));
        assert_eq!(Cmd::ZoomOut.key(), Some(format!("{MOD}+-")));
        assert_eq!(pretty("-"), "-");
        assert_eq!(pretty("shift-pagedown"), "Shift+Page Down");
        assert_eq!(Cmd::Push.key(), None);
        assert_eq!(Cmd::OpenFile.hint(), format!("Open file ({MOD}+O)"));
        assert_eq!(Cmd::ZoomIn.hint_as("Larger"), format!("Larger ({MOD}+=)"));
        assert_eq!(Cmd::Push.hint_as("Send"), "Send");
    }

    #[test]
    fn no_key_means_two_things() {
        for (cmd, _, keys, _) in COMMANDS.iter().filter(|(_, _, keys, _)| !keys.is_empty()) {
            assert_eq!(taken_by(keys, *cmd), None, "{keys}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_keys_of_macos_stay_its_own() {
        // Hide, hide the others, minimize, the next program, the next window.
        for keys in ["cmd-h", "cmd-alt-h", "cmd-m", "cmd-tab", "cmd-`"] {
            assert_eq!(taken_by(keys, Cmd::Cancel), None, "{keys}");
        }
    }

    #[test]
    fn every_command_has_one_name() {
        let mut labels: Vec<&str> = COMMANDS.iter().map(|(_, label, ..)| *label).collect();
        let count = labels.len();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), count);
        assert!(labels.iter().all(|label| !label.is_empty()));
        assert_eq!(all().count(), count);
        assert_eq!(Cmd::Up.label(), "");
    }

    #[test]
    fn own_keys_replace_the_standard_ones() {
        OWN.set(BTreeMap::from([
            (Cmd::Push.name(), "ctrl-alt-p".to_string()),
            (Cmd::Save.name(), String::new()),
        ]));
        assert_eq!(
            Cmd::Push.key().as_deref().map(|k| k.ends_with("+P")),
            Some(true)
        );
        assert_eq!(Cmd::Save.key(), None);
        assert_eq!(taken_by("ctrl-alt-p", Cmd::Pull), Some(Cmd::Push));
        OWN.take();
        assert!(Cmd::Save.key().is_some());
    }
}

//! An interactive rebase (spec 9.3): git runs beside the window and asks for
//! its list and for messages; each of them opens as a tab with the buttons
//! that answer git.

use super::act::Act;
use super::command::Cmd;
use super::controls::{button, hint, inactive, main_button, text_button};
use super::palette::{Choice, Item, Offer};
use super::project::turn_of;
use super::tabs::Content;
use super::text_tab::{Contents, TextTab};
use super::theme::{hsla, palette, u};
use super::{Section, Workbench, config};
use crate::files::{disk, logged};
use crate::git::editor::{Asked, Desk};
use crate::git::log::{self, Filter};
use crate::git::{self, Git, Step, todo};
use crate::text::editorconfig::Rules;
use crate::text::lines::{self, LineCommand};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{TryRecvError, channel};
use std::time::Duration;

const LOOK: Duration = Duration::from_millis(50);

/// What git calls the file with the list.
const LIST: &str = "git-rebase-todo";

/// Commands after which a person wants to see the message. After the others
/// git only asks because a conflict was in the way, and the old one is right.
const ASK_FOR: [&str; 6] = ["reword", "r", "squash", "s", "fixup", "f"];

/// A file git waits for, shown in a tab.
pub(crate) struct Waiting {
    asked: Asked,
    root: PathBuf,
    /// The list, or else a message.
    is_list: bool,
    /// The rebase has not begun.
    begins: bool,
}

/// What a run of git is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Begin,
    GoOn,
    List,
}

struct Ended {
    result: git::Result<String>,
    clash: bool,
    step: Option<Step>,
}

/// A commit in a list of the palette, with what is done with it.
fn commit_item(commit: log::Commit, note: String, act: fn(String) -> Act) -> Item {
    Item::new(commit.subject, Choice::Do(act(commit.hash)))
        .icon("commit")
        .note(note)
}

impl Workbench {
    /// Choose the commit to begin with.
    pub(super) fn choose_rebase(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.offer_later(Offer::RebaseFrom, window, cx, |git| {
            let filter = Filter {
                rev: Some("HEAD".into()),
                ..Filter::default()
            };
            let commits = log::read_whole(git, &filter).unwrap_or_default();
            let item = |commit: log::Commit| {
                let note = format!("{}, {}", commit.short(), log::age(commit.time));
                commit_item(commit, note, Act::RebaseFrom)
            };
            commits.into_iter().map(item).collect()
        });
    }

    /// Choose a commit of another branch, to make it here as well.
    pub(super) fn choose_cherry_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.offer_later(Offer::CherryPick, window, cx, |git| {
            let commits = log::elsewhere(git).unwrap_or_default();
            let item = |commit: log::Commit| {
                let age = log::age(commit.time);
                let note = format!("{}, {}, {age}", commit.short(), commit.author);
                commit_item(commit, note, Act::CherryPick)
            };
            commits.into_iter().map(item).collect()
        });
    }

    /// Rearrange the commits of the branch from this one on.
    pub(super) fn rebase_from(&mut self, hash: String, cx: &mut Context<Self>) {
        self.run_asking(Way::Begin, cx, move |git| {
            git.read(&["merge-base", "--is-ancestor", &hash, "HEAD"])
                .ok()?;
            let parent = format!("{hash}^");
            let has_parent = git
                .read(&["rev-parse", "--verify", "--quiet", &parent])
                .is_ok();
            // The first commit of all stands on nothing.
            let onto = if has_parent { parent } else { "--root".into() };
            Some(vec!["rebase".into(), "--interactive".into(), onto])
        });
    }

    /// The same for what the branch has and `onto` hasn't.
    pub(super) fn rebase_asking(&mut self, onto: String, cx: &mut Context<Self>) {
        self.run_asking(Way::Begin, cx, move |_| {
            let args = ["rebase", "--interactive", git::END_OF_OPTIONS];
            let mut args: Vec<String> = args.map(String::from).to_vec();
            args.push(onto);
            Some(args)
        });
    }

    /// `how` is "--continue" or "--skip".
    pub(super) fn go_on_rebasing(&mut self, how: &'static str, cx: &mut Context<Self>) {
        self.run_asking(Way::GoOn, cx, move |_| {
            Some(vec!["rebase".into(), how.into()])
        });
    }

    pub(super) fn edit_rebase(&mut self, cx: &mut Context<Self>) {
        self.run_asking(Way::List, cx, |_| {
            Some(vec!["rebase".into(), "--edit-todo".into()])
        });
    }

    /// Run git with this window as its editor. It may wait for hours, so it
    /// gets a thread of its own.
    fn run_asking(
        &mut self,
        way: Way,
        cx: &mut Context<Self>,
        args: impl FnOnce(&Git) -> Option<Vec<String>> + Send + 'static,
    ) {
        let Some(git) = self.repository().cloned() else {
            return;
        };
        if self.is_git_waiting(&git.root, cx) {
            return;
        }
        let desk = Desk::open().and_then(|desk| Ok((desk.environment()?, desk)));
        let (environment, desk) = match desk {
            Ok(desk) => desk,
            Err(e) => {
                self.notify(format!("Couldn't start the rebase: {e}"), None, cx);
                return;
            }
        };
        let job = self.begin_working("Rebasing", cx);
        let root = git.root.clone();
        let (send, ended) = channel();
        std::thread::spawn({
            let job = job.clone();
            move || {
                let turn = turn_of(&git.root);
                let _turn = turn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                let Some(args) = args(&git) else {
                    return;
                };
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                let result = job.run(|| git.change_asking(&args, &environment));
                let clash = result.is_err() && git.has_conflicts();
                let step = git.step();
                // The window may be closed by now.
                let _ = send.send(Ended {
                    result,
                    clash,
                    step,
                });
            }
        });
        let begins = way == Way::Begin;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK).await;
                let goes_on = this.update(cx, |this, cx| {
                    while let Some(asked) = desk.next() {
                        this.take_asked(&root, asked, begins, cx);
                    }
                    let ended = match ended.try_recv() {
                        Err(TryRecvError::Empty) => return true,
                        Ok(ended) => Some(ended),
                        Err(TryRecvError::Disconnected) => None,
                    };
                    this.done_working(&job, cx);
                    match ended {
                        Some(ended) => {
                            this.rebase_ended(&root, way, ended, desk.was_refused(), cx);
                        }
                        None => this.notify("That commit is not on this branch", None, cx),
                    }
                    false
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    fn rebase_ended(
        &mut self,
        root: &Path,
        way: Way,
        ended: Ended,
        refused: bool,
        cx: &mut Context<Self>,
    ) {
        let said = match (way, &ended.step) {
            (Way::List, _) => "The list is changed".to_string(),
            (_, None) => "Rebased".into(),
            (_, Some(step)) => format!(
                "Stopped at commit {} of {}, so that it can be changed",
                step.at, step.of
            ),
        };
        if refused && !ended.clash {
            let said = match way {
                Way::List => "The list stays as it was",
                Way::Begin => "The rebase was not started",
                Way::GoOn => "The rebase stopped: its message couldn't be shown",
            };
            self.notify(said, None, cx);
            self.reread_files(cx);
            self.look_at(vec![root.to_path_buf()], cx);
            return;
        }
        if ended.result.is_ok() && ended.step.is_some() && way != Way::List {
            self.section = Section::Changes;
            self.sidebar = true;
        }
        self.changed(root, ended.result, ended.clash, false, cx, |this, cx| {
            this.notify(said, None, cx);
        });
    }

    /// The tab git waits for before it goes on in a repository.
    pub(super) fn waiting_tab(&self, root: &Path) -> Option<u64> {
        let waits = |tab: &&super::tabs::Tab| {
            let waiting = tab.text_tab().and_then(|text| text.waiting.as_ref());
            waiting.is_some_and(|waiting| waiting.root == root)
        };
        self.tabs().find(waits).map(|tab| tab.id)
    }

    /// Whether git waits for a tab of this repository; the tab comes to the
    /// front then. Every other command would wait for it, too.
    pub(super) fn is_git_waiting(&mut self, root: &Path, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.waiting_tab(root) else {
            return false;
        };
        self.notify("The rebase waits for this tab first", None, cx);
        self.in_window(cx, move |this, window, cx| this.show_tab(id, window, cx));
        true
    }

    /// git wants a file to be edited: the list, or a message.
    fn take_asked(&mut self, root: &Path, mut asked: Asked, begins: bool, cx: &mut Context<Self>) {
        let Some(git) = self
            .repository_at(root)
            .map(|repository| repository.git.clone())
        else {
            return;
        };
        let is_inside = || {
            let file = asked.file.canonicalize().ok()?;
            Some(file.starts_with(git.dir.canonicalize().ok()?))
        };
        if is_inside() != Some(true) {
            ::log::warn!("git asks for {}", logged(&asked.file));
            return;
        }
        let is_list = crate::files::name_of(&asked.file) == LIST;
        let step = git.step();
        if !is_list {
            let command = step.as_ref().map_or("", |step| step.command.as_str());
            if !ASK_FOR.contains(&command) {
                asked.answer(true);
                return;
            }
            // Closing the tab keeps the message as it is.
            asked.fallback = true;
        }
        let charset = config::settings(cx).charset();
        let loaded = match disk::read(&asked.file, None, charset, false) {
            Ok(loaded) => loaded,
            Err(e) => {
                ::log::warn!("cannot open {}: {e:?}", logged(&asked.file));
                return;
            }
        };
        let name = match step {
            _ if is_list => "Rebase".into(),
            Some(step) => format!("Message {} of {}", step.at, step.of),
            None => "Message".into(),
        };
        let root = root.to_path_buf();
        self.look_at(vec![root.clone()], cx);
        self.in_window(cx, move |this, window, cx| {
            let contents = Contents {
                name,
                ..Contents::of_file(asked.file.clone(), loaded, Rules::default())
            };
            let mut text = TextTab::new(contents, window, cx);
            text.waiting = Some(Waiting {
                asked,
                root,
                is_list,
                begins,
            });
            this.add(Content::Text(Box::new(text)), false, window, cx);
        });
    }

    /// Why the text of a waiting tab can't go to git yet.
    pub(super) fn obstacle_for_git(&self, id: u64, cx: &App) -> Option<String> {
        let text = self.tab(id)?.text_tab()?;
        let waiting = text.waiting.as_ref()?;
        let now = text.text(cx);
        if waiting.is_list {
            return todo::check(&now, waiting.begins).err();
        }
        let is_empty = now
            .lines()
            .all(|line| line.trim().is_empty() || line.starts_with('#'));
        is_empty.then(|| "The message is empty".into())
    }

    /// The tab was saved, or is given up with `go_on` as the answer.
    pub(super) fn answer_git(
        &mut self,
        id: u64,
        go_on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.tab_mut(id).and_then(|tab| tab.text_tab_mut());
        let Some(waiting) = text.and_then(|text| text.waiting.take()) else {
            return;
        };
        waiting.asked.answer(go_on);
        self.close_now(&[id], window, cx);
    }

    /// Put another command before the commits of the chosen lines.
    fn set_rebase_command(
        &mut self,
        command: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(code) = self.code() else {
            return;
        };
        let text = code.text(cx);
        let editor = code.editor.read(cx);
        let selection = editor.selected_range();
        let chosen: Vec<_> = editor
            .selections()
            .iter()
            .map(|(range, _)| lines::touched(&text, range))
            .collect();
        let (Some(start), Some(end)) = (
            chosen.iter().map(|range| range.start).min(),
            chosen.iter().map(|range| range.end).max(),
        ) else {
            return;
        };
        let mut at = start;
        let mut new = Vec::new();
        for line in text[start..end].split('\n') {
            let is_chosen = chosen
                .iter()
                .any(|range| range.start <= at && at <= range.end);
            let changed = is_chosen
                .then(|| todo::with_command(line, command))
                .flatten();
            at += line.len() + 1;
            new.push(changed.unwrap_or_else(|| line.to_string()));
        }
        let new = new.join("\n");
        if new == text[start..end] {
            return;
        }
        // A single line keeps its caret at the beginning, where the command is.
        let after = if text[selection].contains('\n') {
            start..start + new.len()
        } else {
            start..start
        };
        self.edit(start..end, &new, after, window, cx);
    }

    /// The bar above a file git waits for.
    pub(super) fn waiting_view(
        &self,
        id: u64,
        tab: &TextTab,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let waiting = tab.waiting.as_ref()?;
        let p = palette(cx);
        let wrong = self.obstacle_for_git(id, cx);
        let (go_on, stop) = match (waiting.is_list, waiting.begins) {
            (true, true) => ("Start the rebase", "Cancel"),
            (true, false) => ("Use this list", "Cancel"),
            (false, _) => ("Use this message", "Keep the old one"),
        };
        let said = if waiting.is_list {
            self.list_words(&tab.text(cx))
        } else {
            "The message of the commit. Lines with # at the beginning are left out.".into()
        };
        let is_list = waiting.is_list;
        let main = main_button(go_on, false, cx)
            .when(wrong.is_some(), |button| inactive(button, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.save_tab(id, window, cx);
            }));
        let other = button(stop, cx).on_click(cx.listener(move |this, _, window, cx| {
            this.answer_git(id, !is_list, window, cx);
        }));
        let commands = todo::COMMANDS.iter().map(|(name, tip)| {
            text_button(*name, cx)
                .tooltip(hint(*tip))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_rebase_command(name, window, cx);
                }))
        });
        Some(
            div()
                .map(super::keep_focus)
                .debug_selector(|| "git.waiting".into())
                .px(u(12.))
                .py(u(8.))
                .flex()
                .flex_col()
                .flex_none()
                .gap(u(8.))
                .bg(hsla(p.panel))
                .border_b_1()
                .border_color(hsla(p.line))
                .child(match wrong {
                    Some(wrong) => div().text_color(hsla(p.remove)).child(wrong),
                    None => div().child(said),
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(u(8.))
                        .child(main)
                        .child(other)
                        .when(is_list, |row| {
                            row.child(
                                div()
                                    .pl(u(8.))
                                    .text_color(hsla(p.muted))
                                    .child("This line:"),
                            )
                            .children(commands)
                        }),
                ),
        )
    }

    fn list_words(&self, text: &str) -> String {
        let count = todo::count(text);
        let commits = if count == 1 { "commit" } else { "commits" };
        let keys = |command: LineCommand| Cmd::Line(command).key();
        let moving = match (keys(LineCommand::MoveUp), keys(LineCommand::MoveDown)) {
            (Some(up), Some(down)) => format!(" {up} and {down} move a line."),
            _ => String::new(),
        };
        let sent = self
            .status()
            .filter(|status| status.upstream.is_some())
            .map_or(0, |status| count.saturating_sub(status.ahead));
        let sent = match sent {
            0 => String::new(),
            1 => " One of them is on the server already, so the next push has to be a force push."
                .into(),
            sent => format!(
                " {sent} of them are on the server already, so the next push has to be a force push."
            ),
        };
        format!("{count} {commits}, the oldest on top.{moving}{sent}")
    }
}

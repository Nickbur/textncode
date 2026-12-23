//! Questions over the window: before something is lost, a name for something
//! new, and what git said when a command failed.

use super::Workbench;
use super::act::Act;
use super::controls::{button, field, hint, inactive, main_button, text_button, tick};
use super::files::{Saving, judge_name};
use super::history_filter::{Narrow, days_of};
use super::motion::{From, appear};
use super::theme::{POPOVER, hsla, mono, palette, u};
use crate::git::{self, GitError};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::PathBuf;

/// A question about an [`Act`] that loses something.
#[derive(Clone, Debug)]
pub(crate) struct Question {
    pub title: String,
    pub text: String,
    /// The files or commits it touches.
    pub items: Vec<String>,
    pub accept: &'static str,
    /// A word to type before the button works.
    pub typed: Option<String>,
    pub danger: bool,
    /// A box to tick, such as "Even if its commits are nowhere else".
    pub tick: Option<(&'static str, bool)>,
    /// A second way, with a button of its own.
    pub other: Option<(&'static str, Act)>,
    pub then: Act,
}

/// What a typed name is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    New {
        folder: PathBuf,
        is_folder: bool,
    },
    Rename(PathBuf),
    Branch {
        from: Option<String>,
    },
    RenameBranch(String),
    Tag {
        at: String,
    },
    Stash {
        staged: bool,
    },
    /// The address of a repository to copy.
    Clone,
    /// "origin https://..."
    Remote,
    /// The first and the last day the graph shows.
    Days,
}

pub(crate) struct Naming {
    pub title: &'static str,
    pub accept: &'static str,
    pub input: Entity<InputState>,
    /// A second field for words that may be left out.
    pub note: Option<Entity<InputState>>,
    pub purpose: Purpose,
    _typed: Vec<Subscription>,
}

impl Naming {
    pub fn new(
        title: &'static str,
        accept: &'static str,
        value: &str,
        purpose: Purpose,
        window: &mut Window,
        cx: &mut Context<Workbench>,
    ) -> Naming {
        let value = value.to_string();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
        let typed = vec![listen(&input, window, cx)];
        Naming {
            title,
            accept,
            input,
            note: None,
            purpose,
            _typed: typed,
        }
    }

    pub fn with_note(
        mut self,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Workbench>,
    ) -> Naming {
        let note = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        self._typed.push(listen(&note, window, cx));
        self.note = Some(note);
        self
    }

    /// The words of the second field.
    fn noted(&self, cx: &App) -> String {
        let note = self.note.as_ref();
        note.map_or_else(String::new, |note| note.read(cx).value().trim().to_string())
    }
}

/// Enter in a field of a dialog answers it.
fn listen(
    input: &Entity<InputState>,
    window: &mut Window,
    cx: &mut Context<Workbench>,
) -> Subscription {
    cx.subscribe_in(input, window, |this, _, event, window, cx| match event {
        InputEvent::PressEnter { .. } => this.accept(window, cx),
        _ => cx.notify(),
    })
}

/// What goes with the tabs that are closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Leave {
    Nothing,
    /// The window, for good.
    Window,
    /// All windows; the next start brings them back.
    Program,
}

pub(crate) enum Dialog {
    Ask(Box<Question>),
    Name(Box<Naming>),
    /// Tabs with unsaved changes are about to close.
    Unsaved {
        dirty: Vec<u64>,
        close: Vec<u64>,
        leave: Leave,
    },
    ReplaceInFiles {
        files: Vec<String>,
        count: usize,
        with: String,
    },
    Failure(GitError),
}

impl Workbench {
    pub(super) fn show_dialog(&mut self, dialog: Dialog, cx: &mut Context<Self>) {
        self.dialog = Some(dialog);
        self.in_window(cx, Self::focus_dialog);
        cx.notify();
    }

    fn focus_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tree.keys_before = self.tree_has_keys(window);
        match &self.dialog {
            Some(Dialog::Name(naming)) => naming.input.update(cx, |input, cx| {
                input.focus(window, cx);
                // The ending of a file name is seldom what one changes.
                let name = input.value();
                let end = name.rfind('.').filter(|at| *at > 0).unwrap_or(name.len());
                input.set_selected_range(0..end, cx);
            }),
            Some(Dialog::Ask(question)) if question.typed.is_some() => {
                let input = self.typed_word.clone();
                input.update(cx, |input, cx| {
                    input.set_value("", window, cx);
                    input.focus(window, cx);
                });
            }
            Some(_) => window.focus(&self.dialog_focus, cx),
            None => {}
        }
    }

    /// The keys go back where they were before the question: to the tree, or
    /// to the open file.
    fn focus_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.tree.keys_before) {
            self.give_keys_to_tree(window, cx);
        } else {
            self.focus_active(window, cx);
        }
    }

    pub(super) fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        self.focus_back(window, cx);
        cx.notify();
    }

    /// Whether the word that has to be typed was typed.
    fn is_typed(&self, question: &Question, cx: &App) -> bool {
        question
            .typed
            .as_ref()
            .is_none_or(|word| self.typed_word.read(cx).value().trim() == word)
    }

    /// The filled button, also Enter.
    pub(super) fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.dialog.take() {
            None => {}
            Some(Dialog::Ask(question)) if !self.is_typed(&question, cx) => {
                self.dialog = Some(Dialog::Ask(question));
            }
            Some(Dialog::Ask(question)) => {
                self.focus_back(window, cx);
                let then = match (question.then, question.tick) {
                    (Act::DeleteBranch(name), Some((_, true))) => Act::ForceDeleteBranch(name),
                    (then, _) => then,
                };
                self.act_now(then, window, cx);
            }
            Some(Dialog::Name(naming)) => {
                let name = naming.input.read(cx).value().trim().to_string();
                let note = naming.noted(cx);
                if judge(&naming.purpose, &name, &note).is_err() {
                    self.dialog = Some(Dialog::Name(naming));
                } else {
                    self.focus_back(window, cx);
                    self.named(naming.purpose, name, &note, window, cx);
                }
            }
            Some(Dialog::Unsaved {
                dirty,
                close,
                leave,
            }) => {
                self.focus_back(window, cx);
                self.closing = Some((close, leave));
                for id in dirty {
                    if self.save_any(id, window, cx) == Saving::Failed {
                        self.closing = None;
                        self.show_tab(id, window, cx);
                        break;
                    }
                }
                self.close_what_is_saved(window, cx);
            }
            Some(Dialog::ReplaceInFiles { .. }) => {
                self.focus_back(window, cx);
                self.replace_in_files(window, cx);
            }
            Some(Dialog::Failure(_)) => self.focus_back(window, cx),
        }
        cx.notify();
    }

    /// Go on with closing once the last of the tabs is saved. A large file is
    /// written in the background.
    pub(super) fn close_what_is_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((close, leave)) = self.closing.take() else {
            return;
        };
        let waits = close
            .iter()
            .any(|id| self.tab(*id).is_some_and(super::tabs::Tab::is_dirty));
        if waits {
            self.closing = Some((close, leave));
        } else {
            self.close_and_leave(&close, leave, window, cx);
        }
    }

    fn close_and_leave(
        &mut self,
        close: &[u64],
        leave: Leave,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if leave == Leave::Program {
            // What was saved stays open for the next start.
            let lost = self.would_lose(cx);
            let gone: Vec<u64> = close
                .iter()
                .copied()
                .filter(|id| lost.contains(id))
                .collect();
            self.close_now(&gone, window, cx);
            cx.defer(|cx| {
                super::receiving::quit(cx);
            });
            return;
        }
        self.close_now(close, window, cx);
        if leave == Leave::Window {
            if let Some(keeper) = self.keeper.take() {
                keeper.forget();
            }
            window.remove_window();
        }
    }

    /// Save whatever a tab holds, both sides of a comparison included.
    pub(super) fn save_any(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Saving {
        let Some(tab) = self.tab(id) else {
            return Saving::Done;
        };
        if matches!(tab.content, super::tabs::Content::Pair(_)) {
            self.save_pair(id, window, cx);
            let left = self.tab(id).is_some_and(super::tabs::Tab::is_dirty);
            return if left { Saving::Failed } else { Saving::Done };
        }
        if !matches!(tab.content, super::tabs::Content::Merge(_)) {
            return self.save_tab(id, window, cx);
        }
        if self.save_merge(id, cx) {
            Saving::Done
        } else {
            Saving::Failed
        }
    }

    fn named(
        &mut self,
        purpose: Purpose,
        name: String,
        note: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match purpose {
            Purpose::New { folder, is_folder } => {
                if let Ok(path) = judge_name(&folder, &name, None) {
                    self.create(path, is_folder, window, cx);
                }
            }
            Purpose::Rename(old) => {
                let folder = old.parent().map(PathBuf::from).unwrap_or_default();
                if let Ok(new) = judge_name(&folder, &name, Some(&old)) {
                    self.rename_to(&old, &new, cx);
                }
            }
            Purpose::Branch { from } => self.make_branch(name, from, cx),
            Purpose::RenameBranch(old) => self.rename_branch(old, name, cx),
            Purpose::Tag { at } => self.make_tag(&name, note, &at, cx),
            Purpose::Stash { staged } => self.stash(name, staged, cx),
            Purpose::Clone => self.clone_repository(name, window, cx),
            Purpose::Remote => self.add_remote(&name, cx),
            Purpose::Days => {
                if let Ok(days) = days_of(&name, note) {
                    self.narrow_history(Narrow::Time(Some(days)), cx);
                }
            }
        }
    }

    pub(super) fn dialog_view(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Deferred> {
        let dialog = self.dialog.as_ref()?;
        let p = palette(cx);
        let mut quiet = false;
        let (mut extra, mut help) = (None, None);
        let (title, body, accept): (String, Div, Stateful<Div>) = match dialog {
            Dialog::Ask(question) => {
                let ready = self.is_typed(question, cx);
                let accept = main_button(question.accept, question.danger, cx)
                    .when(!ready, |button| inactive(button, cx));
                extra = question.other.clone().map(|(label, act)| {
                    button(label, cx).on_click(cx.listener(move |this, _, window, cx| {
                        this.dialog = None;
                        this.focus_active(window, cx);
                        this.act_now(act.clone(), window, cx);
                        cx.notify();
                    }))
                });
                (
                    question.title.clone(),
                    self.question_body(question, window, cx),
                    accept,
                )
            }
            Dialog::Name(naming) => {
                let name = naming.input.read(cx).value();
                let verdict = judge(&naming.purpose, name.trim(), &naming.noted(cx));
                let wrong = verdict.is_err() && !name.trim().is_empty();
                let accept = main_button(naming.accept, false, cx)
                    .when(verdict.is_err(), |button| inactive(button, cx));
                let body = div()
                    .flex()
                    .flex_col()
                    .gap(u(8.))
                    .children(
                        where_to(&naming.purpose)
                            .map(|place| div().text_color(hsla(p.muted)).truncate().child(place)),
                    )
                    .child(field(&naming.input, wrong, window, cx))
                    .children(
                        naming
                            .note
                            .as_ref()
                            .map(|note| field(note, false, window, cx)),
                    )
                    .child(
                        // Kept free, so the dialog doesn't jump.
                        div()
                            .h(u(16.))
                            .text_color(hsla(p.remove))
                            .children(verdict.err().filter(|_| wrong)),
                    );
                (naming.title.into(), body, accept)
            }
            Dialog::Unsaved {
                dirty,
                close,
                leave,
            } => {
                let leave = *leave;
                let names: Vec<String> = dirty
                    .iter()
                    .filter_map(|id| Some(self.tab(*id)?.title()))
                    .collect();
                let close = close.clone();
                extra = Some(button("Don't save", cx).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.dialog = None;
                        this.close_and_leave(&close, leave, window, cx);
                    },
                )));
                let body = div().flex().flex_col().gap(u(10.)).map(|body| {
                    if let [name] = names.as_slice() {
                        body.child(format!("{name} has changes that are not saved."))
                    } else {
                        body.child("These files have changes that are not saved.")
                            .child(item_list(&names, cx))
                    }
                });
                (
                    "Unsaved changes".into(),
                    body,
                    main_button("Save", false, cx),
                )
            }
            Dialog::ReplaceInFiles { files, count, with } => {
                let (body, accept) = self.replace_sheet(files, *count, with, cx);
                ("Replace in files".into(), body, accept)
            }
            Dialog::Failure(error) => {
                quiet = true;
                help = error.needs_sign_in().then(|| {
                    text_button("Set up credentials", cx)
                        .tooltip(hint("How git signs in to a server, in the guide"))
                        .on_click(|_, _, cx| cx.open_url(crate::config::SIGN_IN_GUIDE))
                });
                let text = error.to_string();
                extra = Some(button("Copy", cx).on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                }));
                (
                    "git refused".into(),
                    failure_body(error, cx),
                    main_button("Close", false, cx),
                )
            }
        };
        let buttons = div()
            .px(u(16.))
            .pb(u(14.))
            .flex()
            .flex_none()
            .justify_end()
            .gap(u(8.))
            .items_center()
            .children(help)
            .children(extra)
            .when(!quiet, |row| {
                row.child(
                    button("Cancel", cx)
                        .on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx))),
                )
            })
            .child(accept.on_click(cx.listener(|this, _, window, cx| this.accept(window, cx))));
        let panel = div()
            .map(super::keep_focus)
            .debug_selector(|| "dialog".into())
            .w(u(460.))
            .max_w_full()
            .max_h_full()
            .flex()
            .flex_col()
            .rounded(POPOVER)
            .border_1()
            .border_color(hsla(p.input))
            .bg(hsla(p.panel))
            .shadow_lg()
            .child(
                div()
                    .px(u(16.))
                    .pt(u(14.))
                    .pb(u(8.))
                    .flex_none()
                    .text_size(u(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(div().px(u(16.)).pb(u(16.)).min_h_0().child(body))
            .child(buttons);
        Some(deferred(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .p(u(20.))
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(p.bg).opacity(0.6))
                .track_focus(&self.dialog_focus)
                // Enter answers the dialog also when no field is in it.
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "enter" && this.dialog_focus.is_focused(window) {
                        this.accept(window, cx);
                    }
                }))
                .child(appear(panel, "dialog-appear", From::Here)),
        ))
    }

    fn question_body(&self, question: &Question, window: &Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        div()
            .flex()
            .flex_col()
            .gap(u(10.))
            .child(question.text.clone())
            .when(!question.items.is_empty(), |body| {
                body.child(item_list(&question.items, cx))
            })
            .when_some(question.typed.clone(), |body, word| {
                body.child(
                    div()
                        .text_color(hsla(p.muted))
                        .child(format!("Type {word} to go on.")),
                )
                .child(field(&self.typed_word, false, window, cx))
            })
            .when_some(question.tick, |body, (label, on)| {
                body.child(
                    div()
                        .id("dialog.tick")
                        .debug_selector(|| "dialog.tick".into())
                        .flex()
                        .items_center()
                        .gap(u(8.))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| this.tick_dialog(cx)))
                        .child(tick(on, cx))
                        .child(label),
                )
            })
    }

    fn tick_dialog(&mut self, cx: &mut Context<Self>) {
        if let Some(Dialog::Ask(question)) = &mut self.dialog
            && let Some((_, on)) = &mut question.tick
        {
            *on = !*on;
            cx.notify();
        }
    }
}

/// The files or commits a question is about; a long list scrolls.
pub(super) fn item_list(items: &[String], cx: &App) -> Div {
    let p = palette(cx);
    let row = |item: &String| {
        let named = item.clone();
        div()
            .debug_selector(move || format!("item.{named}"))
            .py(u(2.))
            .child(item.clone())
    };
    div()
        .rounded(super::theme::CONTROL)
        .border_1()
        .border_color(hsla(p.line))
        .bg(hsla(p.bg))
        .child(
            div()
                .id("items")
                // Here and not around it: this is what scrolls.
                .max_h(u(180.))
                .px(u(10.))
                .py(u(6.))
                .font_family(mono(cx))
                .text_size(u(11.))
                .children(items.iter().map(row))
                .overflow_y_scrollbar(),
        )
}

fn failure_body(error: &GitError, cx: &App) -> Div {
    let p = palette(cx);
    let code = match error.code {
        Some(code) => format!("{}, exit code {code}", error.command),
        None => error.command.clone(),
    };
    div()
        .flex()
        .flex_col()
        .gap(u(10.))
        .child(error.summary().to_string())
        .child(item_list(
            &error.said.lines().map(str::to_string).collect::<Vec<_>>(),
            cx,
        ))
        .child(
            div()
                .text_color(hsla(p.muted))
                .text_size(u(11.))
                .font_family(mono(cx))
                .child(code),
        )
}

/// The folder a new file goes to, the commit a branch starts from.
fn where_to(purpose: &Purpose) -> Option<String> {
    match purpose {
        Purpose::New { folder, .. } => Some(format!("in {}", folder.display())),
        Purpose::Branch { from: Some(from) } => Some(format!("from {}", super::act::short(from))),
        Purpose::Tag { at } => Some(format!("at {}", super::act::short(at))),
        Purpose::Stash { .. } => Some("What the changes are, optional".into()),
        Purpose::Clone => Some("Address of the repository, https or ssh".into()),
        Purpose::Remote => {
            Some("Name and address, such as: origin https://github.com/you/app".into())
        }
        _ => None,
    }
}

/// Why a name can't be taken.
fn judge(purpose: &Purpose, name: &str, note: &str) -> Result<(), String> {
    match purpose {
        Purpose::New { folder, .. } => judge_name(folder, name, None).map(drop),
        Purpose::Rename(old) => {
            let folder = old.parent().map(PathBuf::from).unwrap_or_default();
            judge_name(&folder, name, Some(old)).map(drop)
        }
        Purpose::Branch { .. } | Purpose::RenameBranch(_) | Purpose::Tag { .. } => {
            git::refs::check_name(name).map_err(str::to_string)
        }
        Purpose::Stash { .. } => Ok(()),
        Purpose::Days => days_of(name, note).map(drop),
        Purpose::Clone => match super::branches::cloned_name(name) {
            Some(_) => Ok(()),
            None => Err("Type the address of a repository".into()),
        },
        Purpose::Remote => match name.split_whitespace().collect::<Vec<_>>().as_slice() {
            [name, _] => git::refs::check_name(name).map_err(str::to_string),
            _ => Err("Type a name and an address".into()),
        },
    }
}

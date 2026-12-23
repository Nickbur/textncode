//! Who changed the line of the caret last (spec 8.5): pale words behind the
//! line, and a card with the whole message under the pointer.

use super::act::{Act, short};
use super::command::{Cmd, Do, Run};
use super::controls::button;
use super::motion::{From, appear};
use super::text_tab::TextTab;
use super::theme::{POPOVER, hsla, mono, palette, u};
use super::{Workbench, config};
use crate::git::blame::Source;
use crate::git::{Git, log};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::sync::Arc;

/// A longer message goes on in Git Graph.
const LINES: usize = 14;

impl Workbench {
    /// The commit behind the line of the caret, when it is to be shown.
    fn source_of_line(&self, tab: &TextTab, cx: &App) -> Option<Arc<Source>> {
        if !config::settings(cx).line_author || tab.show_blame {
            return None;
        }
        let editor = tab.editor.read(cx);
        // With several carets or a selection the words would be in the way.
        let alone = editor.selections().len() < 2 && editor.selected_range().is_empty();
        let line = editor.cursor_position().line as usize;
        let source = tab.blame.as_ref()?.get(line)?;
        alone.then(|| source.clone())
    }

    pub(super) fn line_author(&self, tab: &TextTab, cx: &App) -> Option<SharedString> {
        let source = self.source_of_line(tab, cx)?;
        Some(told(&source).into())
    }

    /// An invisible place over the words, where the pointer brings up the card.
    pub(super) fn author_place(&self, tab: &TextTab, cx: &App) -> Option<Stateful<Div>> {
        let source = self.source_of_line(tab, cx)?;
        if source.is_uncommitted() {
            return None;
        }
        let place = tab.layer.author_place()?;
        let path = tab.path.as_deref()?;
        let (git, name) = (self.git_of(path)?.clone(), self.name_in_repository(path)?);
        Some(
            div()
                .id("line-author")
                .debug_selector(|| "line-author".into())
                .absolute()
                .left(place.left())
                .top(place.top())
                .w(place.size.width)
                .h(place.size.height)
                .hoverable_tooltip(move |_, cx| {
                    let (git, name, source) = (git.clone(), name.clone(), source.clone());
                    cx.new(|cx| Card::new(&git, name, source, cx)).into()
                }),
        )
    }
}

/// "Nick Burakov, 3 months ago, feat: the sales landing"
fn told(source: &Source) -> String {
    if source.is_uncommitted() {
        return "Not committed yet".into();
    }
    format!(
        "{}, {}, {}",
        source.author,
        log::age(source.time),
        source.summary
    )
}

struct Card {
    source: Arc<Source>,
    /// The file in the repository.
    name: String,
    message: String,
}

impl Card {
    fn new(git: &Git, name: String, source: Arc<Source>, cx: &mut Context<Card>) -> Card {
        let (git, hash) = (git.clone(), source.hash.clone());
        let reading = cx.background_spawn(async move { log::message(&git, &hash).ok() });
        cx.spawn(async move |this, cx| {
            if let Some(message) = reading.await {
                let _ = this.update(cx, |this: &mut Card, cx| {
                    this.message = message;
                    cx.notify();
                });
            }
        })
        .detach();
        Card {
            message: source.summary.clone(),
            name,
            source,
        }
    }
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let hash = self.source.hash.clone();
        let act = |act: Act| {
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                window.dispatch_action(Box::new(Do(act.clone())), cx);
            }
        };
        let (subject, body) = self.message.split_once('\n').unwrap_or((&self.message, ""));
        let body = body.trim();
        let shown: Vec<&str> = body.lines().take(LINES).collect();
        let change = Act::ShowCommitted(hash.clone(), self.name.clone());
        let card = div().p(u(6.)).child(
            div()
                .debug_selector(|| "author-card".into())
                .max_w(u(460.))
                .p(u(14.))
                .flex()
                .flex_col()
                .gap(u(8.))
                .rounded(POPOVER)
                .border_1()
                .border_color(hsla(p.input))
                .bg(hsla(p.panel))
                .shadow_lg()
                .font_family(".SystemUIFont")
                .text_size(u(12.))
                .text_color(hsla(p.text))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(subject.to_string()),
                )
                .when(!shown.is_empty(), |card| card.child(shown.join("\n")))
                .child(div().text_color(hsla(p.muted)).child(format!(
                    "{}, {}",
                    self.source.author,
                    log::full_date(self.source.time)
                )))
                .child(
                    div()
                        .font_family(mono(cx))
                        .text_size(u(11.))
                        .text_color(hsla(p.muted))
                        .child(short(&hash).to_string()),
                )
                .child(
                    div()
                        .flex()
                        .gap(u(6.))
                        .child(button("Changes", cx).on_click(act(change)))
                        .child(button("Line history", cx).on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(Run(Cmd::LineHistory)), cx);
                        }))
                        .child(
                            button("Git Graph", cx).on_click(act(Act::ShowInGraph(hash.clone()))),
                        )
                        .child(button("Copy hash", cx).on_click(act(Act::Copy(hash)))),
                ),
        );
        appear(card, "author-appear", From::Above)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn a_line_tells_its_author_or_that_it_is_new() {
        let source = Source {
            hash: "a".repeat(40),
            author: "Tom Hale".into(),
            time: 0,
            summary: "Count the night".into(),
        };
        let said = told(&source);
        assert!(said.starts_with("Tom Hale, ") && said.ends_with(" ago, Count the night"));
        let new = Source {
            hash: "0".repeat(40),
            ..source
        };
        assert_eq!(told(&new), "Not committed yet");
    }
}

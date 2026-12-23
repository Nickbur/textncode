//! The line at the bottom (spec 2.4): the branch, what goes on, and how the
//! open file is written. Its words are buttons where there is a choice.

use super::change_rows::distance;
use super::command::{Cmd, Do, Run};
use super::commit::sync_hint;
use super::controls::{drawing, hint};
use super::files::{ending_label, ending_name};
use super::huge_tab::HugeTab;
use super::motion::turning;
use super::palette::Offer;
use super::tabs::Content;
use super::text_tab::TextTab;
use super::theme::{hsla, palette, tabular_numbers, u};
use super::working::Busy;
use super::{Workbench, act::Act, config};
use crate::files::{grouped, human_size};
use crate::huge::document::Selection;
use crate::text::encoding::{Format, LineEnding};
use gpui_kit::component::input::RopeExt as _;
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// What the bar says about the open text.
struct Said {
    /// What is off in a large file, with the reason for a tooltip.
    large: Option<(&'static str, &'static str)>,
    size: u64,
    /// How much of the file was looked through so far.
    reading: Option<f32>,
    read_only: bool,
    /// Where the file lies, when a link led to it.
    link: Option<String>,
    chosen: Option<String>,
    /// The line and the column of the caret, from 0.
    position: (usize, usize),
    indent: String,
    format: Format,
    language: &'static str,
}

impl Said {
    fn of_text(text: &TextTab, cx: &App) -> Said {
        let editor = text.editor.read(cx);
        let position = editor.cursor_position();
        let selections = editor.selections();
        let selected = selections
            .iter()
            .map(|(range, _)| editor.text().slice(range.clone()).chars().count())
            .sum();
        let lines = selections
            .iter()
            .map(|(range, _)| {
                let first = editor.text().offset_to_point(range.start).row;
                editor.text().offset_to_point(range.end).row - first + 1
            })
            .sum();
        Said {
            large: text.tier.missing().map(|missing| {
                (
                    missing,
                    "Switch \"Simplify large files\" off to have colors",
                )
            }),
            size: text.size,
            reading: None,
            read_only: text.read_only,
            link: text.link.as_ref().map(|link| link.display().to_string()),
            chosen: chosen(selections.len(), selected, lines),
            position: (position.line as usize, position.character as usize),
            indent: indent(text.spaces, text.width),
            format: text.format,
            language: text.language.name,
        }
    }

    fn of_huge(huge: &HugeTab, cx: &App) -> Said {
        let editor = huge.editor.read(cx);
        let text = editor.text();
        let (mut selected, mut lines) = (0, 0);
        for range in editor.selections.iter().map(Selection::range) {
            let size = text.size_before(range.end) - text.size_before(range.start);
            selected += size.chars as usize;
            lines += size.lines as usize + 1;
        }
        let (line, column) = editor.position();
        Said {
            large: Some(("large file: read in parts", PARTS)),
            size: huge.stamp.size,
            reading: huge.reading(cx),
            read_only: huge.read_only,
            link: huge.link.as_ref().map(|link| link.display().to_string()),
            chosen: chosen(editor.selections.len(), selected, lines),
            position: (line as usize, column as usize),
            indent: indent(editor.habits.spaces, editor.habits.width),
            format: huge.format,
            language: huge.language.name,
        }
    }
}

/// What is different in a file that is read in parts.
const PARTS: &str = "The text stays on the disk, so a file of any size opens at once. Colors, folding, the minimap and blame are off, and saving changes neither spaces at line ends nor tabs";

fn chosen(cursors: usize, selected: usize, lines: usize) -> Option<String> {
    match (cursors, selected) {
        (1, 0) => None,
        (1, count) if lines > 1 => Some(format!(
            "{} selected in {} lines",
            grouped(count),
            grouped(lines)
        )),
        (1, count) => Some(format!("{} selected", grouped(count))),
        (cursors, 0) => Some(format!("{} cursors", grouped(cursors))),
        (cursors, count) => Some(format!(
            "{} cursors, {} selected",
            grouped(cursors),
            grouped(count)
        )),
    }
}

fn indent(spaces: bool, width: usize) -> String {
    let name = if spaces { "Spaces" } else { "Tabs" };
    format!("{name}: {width}")
}

impl Workbench {
    /// Put away it comes back while something runs that can be stopped there,
    /// and while a merge, a rebase or an agent waits.
    pub(super) fn shows_status_bar(&self, cx: &App) -> bool {
        let waits = self
            .status()
            .is_some_and(|status| status.operation.is_some());
        !self.status_hidden || self.working.is_some() || waits || self.waiting_agents(cx).is_some()
    }

    pub(super) fn toggle_status_bar(&mut self, cx: &mut Context<Self>) {
        self.status_hidden = !self.status_hidden;
        if self.status_hidden {
            let said =
                "The status bar is hidden. Toggle status bar in the View menu brings it back";
            self.notify(said, None, cx);
        }
        self.keep_session(cx);
        cx.notify();
    }

    pub(super) fn status_bar(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let bar = div()
            .h(u(26.))
            .w_full()
            .px(u(6.))
            .flex()
            .flex_none()
            .items_center()
            .bg(hsla(p.deep))
            .border_t_1()
            .border_color(hsla(p.line))
            .text_size(u(11.))
            .text_color(hsla(p.muted))
            .font_features(tabular_numbers());
        let bar = bar
            .children(self.unsaved(cx))
            .children(self.branch_part(cx))
            .children(self.working_part(cx))
            .children(self.notes_part(cx))
            .child(div().flex_1());
        match self.active_tab().map(|tab| &tab.content) {
            Some(Content::Text(text)) => self.text_parts(bar, Said::of_text(text, cx), cx),
            Some(Content::Huge(huge)) => self.text_parts(bar, Said::of_huge(huge, cx), cx),
            _ => match self.active_tab().and_then(|tab| tab.diff()) {
                Some(diff) if !diff.shows_pictures() => {
                    let changes = diff.changes.len();
                    let word = if changes == 1 { "change" } else { "changes" };
                    bar.child(part(format!("{changes} {word}")))
                }
                _ => bar,
            },
        }
    }

    fn unsaved(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let count = self.tabs().filter(|tab| tab.is_dirty()).count();
        if count == 0 {
            return None;
        }
        let p = palette(cx);
        Some(
            pressed("status.unsaved", format!("{count} unsaved"), "Save all", cx)
                .text_color(hsla(p.accent))
                .on_click(|_, window, cx| window.dispatch_action(Box::new(Run(Cmd::SaveAll)), cx)),
        )
    }

    /// The current repository, its branch, the way to the remote and the
    /// graph, as in VS Code.
    fn branch_part(&self, cx: &mut Context<Self>) -> Option<Div> {
        let here = self.here()?;
        let status = here.status.as_ref()?;
        let p = palette(cx);
        let ink = hsla(p.muted);
        let dispatch = |cmd: Cmd| {
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                window.dispatch_action(Box::new(Run(cmd)), cx);
            }
        };
        let star = if status.is_clean() { "" } else { "*" };
        let several = self.repositories().len() > 1;
        let repository = several.then(|| {
            pressed(
                "status.repository",
                here.name.clone(),
                "Choose a repository",
                cx,
            )
            .flex_row_reverse()
            .child(drawing("repository", 13., ink))
            .on_click(dispatch(Cmd::Repositories))
        });
        let branch = pressed(
            "status.branch",
            format!("{}{star}", status.head()),
            "Switch branch",
            cx,
        )
        .flex_row_reverse()
        .child(drawing("branch", 12., ink))
        .on_click(dispatch(Cmd::SwitchBranch));
        let published = status.upstream.is_some();
        let sync = (!here.refs.remotes.is_empty()).then(|| {
            let icon = if published { "sync" } else { "cloud" };
            let far = div().children(distance(status.behind, status.ahead, ink));
            let turns = self.turns(Busy::Remote, &here.git.root);
            pressed("status.sync", far, sync_hint(status), cx)
                .flex_row_reverse()
                .child(turning(drawing(icon, 13., ink), "status-sync-turn", turns))
                .on_click(dispatch(Cmd::Sync))
        });
        let graph = pressed(
            "status.graph",
            "Git Graph",
            "The history of all branches",
            cx,
        )
        .on_click(dispatch(Cmd::History));
        let operation = status.operation.map(|operation| {
            let name = operation.name();
            let said = match &status.step {
                _ if self.waiting_tab(&here.git.root).is_some() => {
                    format!("{name} waits for its tab")
                }
                Some(step) => format!("{name} {} of {}", step.at, step.of),
                None => format!("{name} in progress"),
            };
            pressed("status.operation", said, "Go on or call it off", cx)
                .text_color(hsla(p.remove))
                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                    this.show_changes(cx);
                    this.operation_menu(event.position(), window, cx);
                }))
        });
        let row = div().flex().items_center();
        Some(
            row.children(repository)
                .child(branch)
                .children(sync)
                .child(graph)
                .children(operation),
        )
    }

    fn text_parts(&self, bar: Div, said: Said, cx: &mut Context<Self>) -> Div {
        let offered = |offer: Offer| {
            cx.listener(
                move |this: &mut Self, _: &ClickEvent, window: &mut Window, cx| {
                    this.offer(offer, window, cx);
                },
            )
        };
        let format = said.format;
        bar.children(said.reading.map(|share| {
            part(format!("Reading {}%", (share * 100.) as u32))
                .debug_selector(|| "status.reading".into())
        }))
        .children(said.large.map(|(words, why)| {
            part(words)
                .id("status.tier")
                .debug_selector(|| "status.tier".into())
                .tooltip(hint(why))
        }))
        .when(said.large.is_some(), |bar| {
            bar.child(part(human_size(said.size)))
        })
        .when(said.read_only, |bar| bar.child(part("read-only")))
        .children(said.link.map(|target| {
            part("link")
                .id("status.link")
                .debug_selector(|| "status.link".into())
                .tooltip(hint(format!("The file lies in {target}")))
        }))
        .children(
            said.chosen
                .map(|chosen| part(chosen).debug_selector(|| "status.chosen".into())),
        )
        .child(
            pressed(
                "status.position",
                format!(
                    "Ln {}, Col {}",
                    grouped(said.position.0 + 1),
                    grouped(said.position.1 + 1)
                ),
                "Go to line",
                cx,
            )
            .on_click(offered(Offer::Lines)),
        )
        .child({
            let wraps = config::settings(cx).word_wrap;
            let said = if wraps { "Wrap" } else { "No wrap" };
            pressed("status.wrap", said, "Wrap long lines", cx)
                .on_click(|_, window, cx| window.dispatch_action(Box::new(Run(Cmd::Wrap)), cx))
        })
        .child(
            pressed("status.indent", said.indent, "Indentation", cx)
                .on_click(offered(Offer::Indents)),
        )
        .child(
            pressed(
                "status.encoding",
                format.charset.name().to_string() + if format.mark { " BOM" } else { "" },
                "Encoding",
                cx,
            )
            .on_click(cx.listener(|this, _, window, cx| this.pick_encoding(window, cx))),
        )
        .child(
            pressed("status.ending", ending_name(format), "Line endings", cx).on_click(
                cx.listener(move |_, event: &ClickEvent, window, cx| {
                    let mut menu = NativeMenu::new();
                    for ending in LineEnding::ALL {
                        let on = format.ending == ending && !format.mixed;
                        menu = menu.menu_with_check(
                            ending_label(ending),
                            on,
                            Box::new(Do(Act::Ending(ending))),
                        );
                    }
                    menu.show(event.position(), window, cx);
                }),
            ),
        )
        .child(
            pressed("status.language", said.language, "Language", cx)
                .on_click(offered(Offer::Languages)),
        )
    }
}

fn part(text: impl Into<SharedString>) -> Div {
    div().px(u(8.)).flex_none().child(text.into())
}

fn pressed(
    id: &'static str,
    content: impl IntoElement,
    tip: impl Into<SharedString> + 'static,
    cx: &App,
) -> Stateful<Div> {
    let p = palette(cx);
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .h(u(20.))
        .px(u(8.))
        .flex()
        .flex_none()
        .items_center()
        .gap(u(4.))
        .rounded(super::theme::CONTROL)
        .cursor_pointer()
        .hover(move |style| style.bg(p.hover()).text_color(hsla(p.text)))
        .tooltip(hint(tip))
        .child(content)
}

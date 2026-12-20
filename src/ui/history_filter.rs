//! What the graph leaves out (spec 8.6): an author, days, a path. The filters
//! are chosen from one menu and stand beside it until they are taken off.

use super::Workbench;
use super::act::Act;
use super::command::Do;
use super::controls::{drawing, hint};
use super::dialogs::{Dialog, Naming, Purpose};
use super::history::HistoryTab;
use super::palette::{Choice, Item, Offer};
use super::tabs::Content;
use super::theme::{CONTROL, hsla, palette, u};
use crate::git::log::{self, Author, Filter, Period};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::*;

/// One part of the filter, as the menu and the palette set it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Narrow {
    Branch(Option<String>),
    Author(Option<String>),
    Time(Option<Period>),
    Path(Option<String>),
    Nothing,
}

impl Narrow {
    fn apply(self, filter: &mut Filter) {
        match self {
            Narrow::Branch(rev) => filter.rev = rev,
            Narrow::Author(author) => filter.author = author,
            Narrow::Time(time) => filter.time = time,
            Narrow::Path(path) => filter.path = path,
            Narrow::Nothing => {
                *filter = Filter {
                    rev: filter.rev.take(),
                    text: std::mem::take(&mut filter.text),
                    ..Filter::default()
                };
            }
        }
    }
}

/// A button of the bar that opens a menu.
pub(super) fn chooser(
    id: &'static str,
    label: String,
    tip: &'static str,
    cx: &App,
) -> Stateful<Div> {
    let p = palette(cx);
    chip(id, cx)
        .hover(move |style| style.bg(p.hover()))
        .tooltip(hint(tip))
        .child(div().min_w_0().truncate().child(label))
        .child(drawing("chevron-down", 12., hsla(p.muted)))
}

fn chip(id: &'static str, cx: &App) -> Stateful<Div> {
    let p = palette(cx);
    div()
        .id(id)
        .debug_selector(move || id.into())
        .px(u(8.))
        .h(u(24.))
        .max_w(u(200.))
        .flex()
        .items_center()
        .gap(u(4.))
        .rounded(CONTROL)
        .border_1()
        .border_color(hsla(p.line))
        .cursor_pointer()
}

impl Workbench {
    pub(super) fn narrow_history(&mut self, narrow: Narrow, cx: &mut Context<Self>) {
        if let Some((id, history)) = self.active_history() {
            narrow.apply(&mut history.filter);
            self.read_history(id, true, cx);
        }
    }

    /// The menu of filters, and those that are on.
    pub(super) fn filters_bar(
        &self,
        history: &HistoryTab,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = palette(cx);
        let filter = &history.filter;
        let on = [
            filter
                .author
                .clone()
                .map(|name| ("history.author", name, Narrow::Author(None))),
            filter
                .time
                .map(|time| ("history.time", time.label(), Narrow::Time(None))),
            filter
                .path
                .clone()
                .map(|path| ("history.path", path, Narrow::Path(None))),
        ];
        let menu = chooser("history.filter", "Filter".into(), "Author, days, path", cx)
            .flex_none()
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                this.filter_menu(event.position(), window, cx);
            }));
        let chips = on.into_iter().flatten().map(|(id, label, off)| {
            chip(id, cx)
                .flex_none()
                .bg(p.chosen())
                .hover(move |style| style.bg(p.hover()))
                .tooltip(hint(format!("Take off: {label}")))
                .on_click(cx.listener(move |this, _, _, cx| this.narrow_history(off.clone(), cx)))
                .child(div().min_w_0().truncate().child(label))
                .child(drawing("close", 11., hsla(p.muted)))
                .into_any_element()
        });
        std::iter::once(menu.into_any_element())
            .chain(chips)
            .collect()
    }

    fn filter_menu(&self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let act = |narrow: Narrow| Box::new(Do(Act::Narrow(narrow)));
        let time = |time: Option<Period>| act(Narrow::Time(time));
        let days = NativeMenu::new()
            .menu("Any day", time(None))
            .menu("Today", time(Some(Period::Days(1))))
            .menu("Last 7 days", time(Some(Period::Days(7))))
            .menu("Last 30 days", time(Some(Period::Days(30))))
            .menu("This year", time(Some(Period::ThisYear)))
            .separator()
            .menu("Between two days...", Box::new(Do(Act::ChooseDays)));
        let Some(Content::History(history)) = self.active_tab().map(|tab| &tab.content) else {
            return;
        };
        let filter = &history.filter;
        let is_on = filter.author.is_some() || filter.time.is_some() || filter.path.is_some();
        let menu = NativeMenu::new()
            .menu("Author...", Box::new(Do(Act::ChooseAuthor)))
            .submenu("Days", days)
            .menu("File or folder...", Box::new(Do(Act::ChoosePath)));
        let menu = if is_on {
            menu.separator()
                .menu("Show everything", act(Narrow::Nothing))
        } else {
            menu
        };
        menu.show(at, window, cx);
    }

    /// Everybody who made commits; the list fills when git has counted them.
    pub(super) fn choose_author(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.offer_later(Offer::Authors, window, cx, |git| {
            let item = |author: Author| {
                let commits = if author.commits == 1 {
                    "commit"
                } else {
                    "commits"
                };
                let count = crate::files::grouped(author.commits);
                let narrow = Narrow::Author(Some(author.name.clone()));
                Item::new(author.name, Choice::Do(Act::Narrow(narrow)))
                    .icon("person")
                    .note(format!("{count} {commits}"))
            };
            let authors = log::authors(git).unwrap_or_default();
            authors.into_iter().map(item).collect()
        });
    }

    /// The files of the repository and their folders. What is typed counts
    /// too: a deleted file is in no list, and git knows patterns.
    pub(super) fn path_items(&self, query: &str) -> Vec<Item> {
        let Some(project) = &self.project else {
            return Vec::new();
        };
        let root = self.root();
        let inside = crate::files::relative(&project.folder, &root);
        let prefix = if root == project.folder {
            String::new()
        } else {
            format!("{inside}/")
        };
        let mut names: Vec<&str> = Vec::new();
        for name in project
            .files
            .iter()
            .filter_map(|name| name.strip_prefix(&prefix))
        {
            names.extend(name.match_indices('/').map(|(at, _)| &name[..=at]));
            names.push(name);
        }
        names.sort_unstable();
        names.dedup();
        let item = |name: &str| {
            let narrow = Narrow::Path(Some(name.trim_end_matches('/').to_string()));
            Item::new(name, Choice::Do(Act::Narrow(narrow))).icon(if name.ends_with('/') {
                "folder"
            } else {
                "file"
            })
        };
        let mut items = super::palette::ranked(query, names.into_iter().map(item).collect());
        let typed = query.trim();
        if !typed.is_empty() && !items.iter().any(|item| item.text == typed) {
            let narrow = Narrow::Path(Some(typed.to_string()));
            items.push(
                Item::new(typed, Choice::Do(Act::Narrow(narrow)))
                    .icon("search")
                    .note("as typed; * stands for anything"),
            );
        }
        items
    }

    pub(super) fn name_days(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let naming = Naming::new(
            "Commits between two days",
            "Show",
            "",
            Purpose::Days,
            window,
            cx,
        )
        .with_note("Last day, empty for today", window, cx);
        let first = naming.input.clone();
        first.update(cx, |input, cx| {
            input.set_placeholder("First day, such as 2026-12-01", window, cx);
        });
        self.show_dialog(Dialog::Name(Box::new(naming)), cx);
    }
}

/// The two days of the dialog.
pub(super) fn days_of(first: &str, last: &str) -> Result<Period, String> {
    let day =
        |text: &str| log::typed_day(text).ok_or_else(|| format!("{} is not a day", text.trim()));
    let from = day(first)?;
    let to = if last.trim().is_empty() {
        None
    } else {
        Some(day(last)?)
    };
    match to {
        Some(to) if to < from => Err("The last day is before the first one".into()),
        to => Ok(Period::Between(from, to)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn two_days_are_read_from_the_dialog() {
        assert_eq!(
            days_of("2026-12-01", "").unwrap().label(),
            "Since 2026-12-01"
        );
        let both = days_of("1.12.2026", "2026-12-05").unwrap();
        assert_eq!(both.label(), "2026-12-01 - 2026-12-05");
        assert_eq!(days_of("soon", "").unwrap_err(), "soon is not a day");
        assert!(days_of("2026-12-05", "2026-12-01").is_err());
    }

    #[test]
    fn everything_comes_back_but_the_branch_and_the_words() {
        let mut filter = Filter {
            rev: Some("main".into()),
            text: "berth".into(),
            ..Filter::default()
        };
        let kept = filter.clone();
        Narrow::Author(Some("Iryna".into())).apply(&mut filter);
        Narrow::Time(Some(Period::Days(7))).apply(&mut filter);
        Narrow::Path(Some("src".into())).apply(&mut filter);
        assert!(filter != kept);
        Narrow::Nothing.apply(&mut filter);
        assert_eq!(filter, kept);
    }
}

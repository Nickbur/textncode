//! The open tabs as a list below the tree (spec 2.3), folded until somebody
//! wants it.

use super::controls::{drawing, icon_button};
use super::tabs::Tab;
use super::theme::{hsla, palette, u};
use super::{Workbench, config};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Rows shown before the list scrolls.
const SHOWN: usize = 9;

const ROW: f32 = 24.;

impl Workbench {
    pub(super) fn open_files(&self, cx: &mut Context<Self>) -> Option<Div> {
        let settings = config::settings(cx);
        let count = self.tabs().count();
        if !settings.open_files || count == 0 {
            return None;
        }
        let folded = settings.open_files_folded;
        let p = palette(cx);
        let unsaved = self.tabs().filter(|tab| tab.is_dirty()).count();
        let head = div()
            .id("open-files")
            .debug_selector(|| "open-files".into())
            .h(u(28.))
            .pl(u(8.))
            .pr(u(12.))
            .flex()
            .flex_none()
            .items_center()
            .gap(u(4.))
            .hover(move |style| style.bg(p.hover()))
            .cursor_pointer()
            .on_click(cx.listener(|_, _, _, cx| {
                config::update(cx, |settings| {
                    settings.open_files_folded = !settings.open_files_folded;
                });
            }))
            .child(drawing(
                if folded {
                    "chevron-right"
                } else {
                    "chevron-down"
                },
                14.,
                hsla(p.muted),
            ))
            .child(div().font_weight(FontWeight::MEDIUM).child("Open files"))
            .child(div().text_color(hsla(p.muted)).child(count.to_string()))
            .child(div().flex_1())
            .when(unsaved > 0, |head| {
                head.child(
                    div()
                        .text_color(hsla(p.accent))
                        .child(format!("{unsaved} unsaved")),
                )
            });
        let several = self.groups.len() > 1;
        let rows = (!folded).then(|| {
            let mut rows = Vec::new();
            for (index, group) in self.groups.iter().enumerate() {
                if several {
                    let side = match (self.stacked, index) {
                        (false, 0) => "Left",
                        (false, _) => "Right",
                        (true, 0) => "Above",
                        (true, _) => "Below",
                    };
                    rows.push(
                        div()
                            .h(u(ROW))
                            .flex_none()
                            .pl(u(26.))
                            .text_size(u(11.))
                            .text_color(hsla(p.muted))
                            .child(side)
                            .into_any_element(),
                    );
                }
                for (place, tab) in group.tabs.iter().enumerate() {
                    let shown = place == group.active && index == self.group;
                    rows.push(self.open_file(tab, shown, cx).into_any_element());
                }
            }
            div()
                .id("open-files-list")
                // Half a row more says that the list goes on.
                .max_h(u(ROW * (SHOWN as f32 + 0.5)))
                .flex()
                .flex_col()
                .children(rows)
                .overflow_y_scrollbar()
        });
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .border_t_1()
                .border_color(hsla(p.line))
                .child(head)
                .children(rows),
        )
    }

    fn open_file(&self, tab: &Tab, shown: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let id = tab.id;
        let dirty = tab.is_dirty();
        let title = tab.title();
        let selector = format!("open.{title}");
        let hovered = SharedString::from(format!("open-{id}"));
        div()
            .id(("open", id as usize))
            .debug_selector(move || selector)
            .group(hovered.clone())
            .h(u(ROW))
            .flex_none()
            .pl(u(26.))
            .pr(u(8.))
            .flex()
            .items_center()
            .gap(u(6.))
            .when(shown, |row| row.bg(p.chosen()))
            .when(!shown, |row| row.hover(move |style| style.bg(p.hover())))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| this.show_tab(id, window, cx)))
            .child(tab.icon(cx))
            .child(div().flex_1().min_w_0().truncate().child(title))
            .when(dirty, |row| {
                row.child(
                    div()
                        .size(u(7.))
                        .flex_none()
                        .rounded_full()
                        .bg(hsla(p.accent)),
                )
            })
            .child(
                div()
                    .invisible()
                    .group_hover(hovered, Styled::visible)
                    .child(
                        icon_button(format!("close.{id}"), "close", "Close", cx)
                            .size(u(18.))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_tabs(vec![id], window, cx);
                            })),
                    ),
            )
    }
}

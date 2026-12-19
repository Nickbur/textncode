//! The app's own title bar (spec 2.1): the menu, the title, the window
//! buttons. Windows treats the bar as its caption, so dragging, snapping and
//! the double click work as everywhere; macOS keeps its three buttons.

use super::Workbench;
use super::controls::{drawing, icon_button};
use super::menus;
use super::theme::{hsla, palette, u};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub(super) const HEIGHT: f32 = 34.;

/// The bar of any of the app's windows. `lead` stands before the title.
pub(super) fn bar(title: String, lead: Option<AnyElement>, window: &Window, cx: &App) -> Div {
    let p = palette(cx);
    let mac = cfg!(target_os = "macos");
    let inactive = !window.is_window_active();
    div()
        .h(u(HEIGHT))
        .w_full()
        .flex()
        .flex_none()
        .items_center()
        .bg(hsla(p.title))
        .border_b_1()
        .border_color(hsla(p.line))
        .when(mac && !window.is_fullscreen(), |bar| bar.pl(u(76.)))
        .when(!mac, |bar| bar.pl(u(6.)))
        .children(lead)
        .child(
            div()
                .id("title")
                .flex_1()
                .h_full()
                .min_w_0()
                .px(u(8.))
                .flex()
                .items_center()
                .window_control_area(WindowControlArea::Drag)
                .text_color(hsla(p.muted).opacity(if inactive { 0.6 } else { 1. }))
                .on_click(|event, window, _| {
                    if event.click_count() == 2 {
                        window.titlebar_double_click();
                    }
                })
                .when(mac, |drag| {
                    drag.on_mouse_down(MouseButton::Left, |_, window, _| {
                        window.start_window_move();
                    })
                })
                .child(div().truncate().child(title)),
        )
        .when(!mac, |bar| bar.child(window_buttons(window, cx)))
}

fn window_buttons(window: &Window, cx: &App) -> Div {
    let p = palette(cx);
    let button = |id: &'static str, name: &'static str, area: WindowControlArea, close: bool| {
        let over = if close { hsla(p.remove) } else { p.hover() };
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .w(u(44.))
            .h_full()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .window_control_area(area)
            .hover(move |style| style.bg(over))
            .child(drawing(name, 14., hsla(p.text)))
    };
    let size = if window.is_maximized() {
        "window-restore"
    } else {
        "window-maximize"
    };
    div()
        .h_full()
        .flex()
        .flex_none()
        // The system presses them: it knows these places by their kind.
        .child(button(
            "window.minimize",
            "window-minimize",
            WindowControlArea::Min,
            false,
        ))
        .child(button(
            "window.maximize",
            size,
            WindowControlArea::Max,
            false,
        ))
        .child(button(
            "window.close",
            "close",
            WindowControlArea::Close,
            true,
        ))
}

impl Workbench {
    pub(super) fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        // macOS has its menu bar at the top of the screen.
        let menu = (!cfg!(target_os = "macos")).then(|| {
            icon_button("menu", "menu", "Menu", cx)
                .on_click(|event, window, cx| {
                    menus::window_menu().show(event.position(), window, cx);
                })
                .into_any_element()
        });
        bar(self.window_title(cx), menu, window, cx)
    }
}

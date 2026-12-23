//! The small parts every view is made of: buttons, fields, switches, rows.

use super::command::{Cmd, Run};
use super::theme::{CONTROL, hsla, palette, u};
use crate::assets::icon;
use crate::files::icons;
use crate::git::status::Change;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarHandle, ScrollbarMode};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// An own icon in the colour of the text around it, or in `colour`.
pub fn drawing(name: &str, size: f32, colour: Hsla) -> Svg {
    svg()
        .path(icon(name))
        .size(u(size))
        .flex_none()
        .text_color(colour)
}

/// A bar that stays in sight, for a list that opens over the window: one that
/// comes with the pointer lets a long list look like a short one.
pub fn steady_scrollbar(id: &'static str, scroll: &(impl ScrollbarHandle + Clone)) -> Div {
    div().absolute().inset_0().child(
        Scrollbar::vertical(scroll)
            .id(id)
            .mode(ScrollbarMode::Always)
            .viewport_from_layout(),
    )
}

/// The icon of a file by its name, in its own colours.
pub fn file_icon(name: &str, cx: &App) -> Img {
    coloured(icons::of_file(name, super::theme::is_light(cx)))
}

pub fn folder_icon(name: &str, open: bool, cx: &App) -> Img {
    coloured(icons::of_folder(name, open, super::theme::is_light(cx)))
}

/// What follows the pointer while something is dragged.
pub fn dragged_label(label: SharedString, cx: &App) -> Div {
    let p = palette(cx);
    div()
        .px(u(12.))
        .py(u(6.))
        .rounded(CONTROL)
        .border_1()
        .border_color(hsla(p.input))
        .bg(hsla(p.panel))
        .text_color(hsla(p.text))
        .text_size(u(12.))
        .child(label)
}

fn coloured(icon: &str) -> Img {
    // The extension tells GPUI what it is.
    img(SharedString::from(format!("files/{icon}.svg")))
        .size(u(16.))
        .flex_none()
}

pub fn hint<T: Into<SharedString>>(text: T) -> impl Fn(&mut Window, &mut App) -> AnyView + use<T> {
    let text = text.into();
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

/// A square button with an icon. `id` is also the name the tests press it by.
pub fn icon_button(
    id: impl Into<SharedString>,
    name: &'static str,
    tip: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let icon = drawing(name, 16., hsla(palette(cx).muted));
    icon_button_with(id, icon, tip, cx)
}

/// The same with an icon of its own, such as one that turns.
pub fn icon_button_with(
    id: impl Into<SharedString>,
    icon: impl IntoElement,
    tip: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let p = palette(cx);
    let id: SharedString = id.into();
    let tip: SharedString = tip.into();
    div()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .size(u(24.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(CONTROL)
        .cursor_pointer()
        .hover(move |style| style.bg(p.hover()))
        .active(move |style| style.bg(p.chosen()))
        .tooltip(hint(tip))
        .child(icon)
}

/// The frame of the row that the keys of a list are about.
pub fn row_frame(cx: &App) -> Div {
    div()
        .absolute()
        .inset_0()
        .border_1()
        .border_color(hsla(palette(cx).accent).opacity(0.7))
}

/// The same for a command.
pub fn command_button(cmd: Cmd, name: &'static str, cx: &App) -> Stateful<Div> {
    icon_button(cmd.name(), name, cmd.hint(), cx)
        .on_click(move |_, window, cx| window.dispatch_action(Box::new(Run(cmd)), cx))
}

fn button_frame(label: SharedString) -> Stateful<Div> {
    let id = label.clone();
    div()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .h(u(26.))
        .px(u(10.))
        .flex()
        .flex_none()
        .items_center()
        .rounded(CONTROL)
        .border_1()
        .cursor_pointer()
        .child(label)
}

/// An outlined button with words.
pub fn button(label: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    let p = palette(cx);
    button_frame(label.into())
        .border_color(hsla(p.input))
        .hover(move |style| style.bg(p.hover()))
        .active(move |style| style.bg(p.chosen()))
}

/// The one filled button of a form.
pub fn main_button(label: impl Into<SharedString>, danger: bool, cx: &App) -> Stateful<Div> {
    let p = palette(cx);
    let (fill, ink) = if danger {
        (p.remove, p.bg)
    } else {
        (p.button, p.button_fg)
    };
    let fill = hsla(fill);
    button_frame(label.into())
        .border_color(fill)
        .bg(fill)
        .text_color(hsla(ink))
        .hover(|style| style.opacity(0.9))
        .active(|style| style.opacity(0.8))
}

/// The filled button of a form that can't be sent yet. Fading the fill would
/// take the label with it.
pub fn inactive(button: Stateful<Div>, cx: &App) -> Stateful<Div> {
    let p = palette(cx);
    button
        .border_color(hsla(p.line))
        .bg(gpui_kit::transparent_black())
        .text_color(hsla(p.muted))
        .cursor_default()
}

/// Words that act like a link: "Expand", "Undo".
pub fn text_button(label: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    let label: SharedString = label.into();
    link(label.clone(), label, cx)
}

/// The same where a label stands more than once in the window.
pub fn link(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let p = palette(cx);
    let id: SharedString = id.into();
    let label: SharedString = label.into();
    div()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .px(u(6.))
        .py(u(2.))
        .flex_none()
        .rounded(CONTROL)
        .text_color(hsla(p.accent))
        .cursor_pointer()
        .hover(move |style| style.bg(p.hover()))
        .child(label)
}

/// A choice that is on or off: "Aa", ".*".
pub fn chip(
    id: impl Into<SharedString>,
    label: &'static str,
    tip: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let p = palette(cx);
    let (id, tip): (SharedString, SharedString) = (id.into(), tip.into());
    div()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .h(u(20.))
        .px(u(6.))
        .flex()
        .flex_none()
        .items_center()
        .rounded(CONTROL)
        .border_1()
        .border_color(if on { hsla(p.accent) } else { hsla(p.line) })
        .text_color(if on { hsla(p.accent) } else { hsla(p.muted) })
        .text_size(u(11.))
        .font_family(super::theme::mono(cx))
        .cursor_pointer()
        .hover(move |style| style.bg(p.hover()))
        .tooltip(hint(tip))
        .child(label)
}

/// A field in the frame of the passport. The frame shows the focus.
pub fn field(input: &Entity<InputState>, wrong: bool, window: &Window, cx: &App) -> Stateful<Div> {
    let p = palette(cx);
    let focused = input.read(cx).focus_handle(cx).is_focused(window);
    let edge = if wrong {
        p.remove
    } else if focused {
        p.accent
    } else {
        p.input
    };
    div()
        .id(("field", input.entity_id()))
        .h(u(28.))
        .w_full()
        .flex()
        .items_center()
        .gap(u(4.))
        .pr(u(4.))
        .rounded(CONTROL)
        .border_1()
        .border_color(hsla(edge))
        .bg(hsla(p.bg))
        .child(
            Input::new(input)
                .appearance(false)
                .bordered(false)
                .small()
                .text_size(u(12.)),
        )
}

/// A switch. `on_click` gets what it turns to.
pub fn switch(
    id: &'static str,
    on: bool,
    cx: &App,
    on_click: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let p = palette(cx);
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .w(u(28.))
        .h(u(16.))
        .p(u(2.))
        .flex()
        .flex_none()
        .rounded_full()
        .bg(if on {
            hsla(p.accent)
        } else {
            hsla(p.input).opacity(0.6)
        })
        .when(on, |track| track.justify_end())
        .cursor_pointer()
        .on_click(move |_, window, cx| on_click(!on, window, cx))
        .child(div().size(u(12.)).rounded_full().bg(hsla(p.bg)))
}

/// A box to tick, for the staged files.
pub fn tick(on: bool, cx: &App) -> Div {
    let p = palette(cx);
    div()
        .size(u(13.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .border_1()
        .border_color(hsla(if on { p.accent } else { p.input }))
        .when(on, |tick| {
            tick.bg(hsla(p.accent))
                .child(drawing("check", 11., hsla(p.bg)))
        })
}

/// A key as it stands on the keyboard.
pub fn key_caps(keys: &str, cx: &App) -> Div {
    let p = palette(cx);
    div()
        .flex()
        .items_center()
        .gap(u(4.))
        .children(keys.split(' ').flat_map(|stroke| {
            // "Ctrl++" ends in the key "+" itself.
            let (modifiers, key) = match stroke.strip_suffix("++") {
                Some(modifiers) => (modifiers, "+"),
                None => stroke.rsplit_once('+').unwrap_or(("", stroke)),
            };
            modifiers
                .split('+')
                .filter(|part| !part.is_empty())
                .chain([key])
                .map(|part| {
                    div()
                        .px(u(5.))
                        .py(u(1.))
                        .rounded(px(3.))
                        .border_1()
                        .border_color(hsla(p.line))
                        .text_size(u(10.))
                        .font_family(super::theme::mono(cx))
                        .child(part.to_string())
                })
                .collect::<Vec<_>>()
        }))
}

/// The letter of a change in its colour.
pub fn change_colour(change: Change, cx: &App) -> Hsla {
    let p = palette(cx);
    hsla(match change {
        Change::Added | Change::Untracked => p.add,
        Change::Deleted | Change::Conflict => p.remove,
        Change::Modified | Change::Renamed => p.change,
    })
}

pub fn change_letter(change: Change, cx: &App) -> Div {
    let colour = change_colour(change, cx);
    div()
        .flex_none()
        .w(u(12.))
        .text_center()
        .text_size(u(11.))
        .font_family(super::theme::mono(cx))
        .text_color(colour)
        .child(change.letter())
}

/// Text with some of its bytes lit up: what a search found.
pub fn lit(text: &str, at: &[std::ops::Range<usize>], style: HighlightStyle) -> StyledText {
    StyledText::new(text.to_string()).with_highlights(
        at.iter()
            .map(|range| (range.clone(), style))
            .collect::<Vec<_>>(),
    )
}

/// How a match looks in lists.
pub fn match_style(cx: &App) -> HighlightStyle {
    HighlightStyle {
        background_color: Some(hsla(palette(cx).select)),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..HighlightStyle::default()
    }
}

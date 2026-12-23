//! The frame around the content: the rail, the sidebar and the lines that are
//! dragged (spec 2.1).

use super::command::{Cmd, Run};
use super::controls::{drawing, hint};
use super::motion::{APPEAR, grow};
use super::theme::{CONTROL, hsla, palette, u};
use super::title::{Parts, title};
use super::{Drag, MAX_SIDEBAR, MIN_SIDEBAR, Section, Workbench, config};
use crate::files::name_of;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// The number on an item of the rail.
fn badge(count: usize, cx: &App) -> Option<Div> {
    let p = palette(cx);
    (count > 0).then(|| {
        div()
            .absolute()
            .top(u(3.))
            .left(u(24.))
            .px(u(4.))
            .whitespace_nowrap()
            .rounded_full()
            .border_1()
            .border_color(hsla(p.deep))
            .bg(hsla(p.badge))
            .text_color(hsla(p.badge_fg))
            .text_size(u(9.))
            .child(if count > 999 {
                "999+".to_string()
            } else {
                count.to_string()
            })
    })
}

impl Workbench {
    pub(super) fn rail(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let waiting = self.waiting();
        let shown = |section: Section| self.sidebar && self.section == section;
        let notes = self.open_notes(cx);
        let has_notes = notes > 0 || self.waiting_agents(cx).is_some() || shown(Section::Notes);
        div()
            .w(u(60.))
            .h_full()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .gap(u(4.))
            .py(u(10.))
            .bg(hsla(p.deep))
            .border_r_1()
            .border_color(hsla(p.line))
            .child(self.rail_item(
                Cmd::ShowSearch,
                "search",
                "Search",
                shown(Section::Search),
                cx,
            ))
            .child(self.rail_item(Cmd::ShowFiles, "files", "Files", shown(Section::Files), cx))
            .child(
                self.rail_item(
                    Cmd::ShowChanges,
                    "branch",
                    "Git",
                    shown(Section::Changes),
                    cx,
                )
                .children(badge(waiting, cx)),
            )
            .child(self.rail_item(
                Cmd::ShowCompare,
                "diff",
                "Compare",
                shown(Section::Compare),
                cx,
            ))
            .when(!self.packages().is_empty(), |rail| {
                rail.child(self.rail_item(
                    Cmd::ShowScripts,
                    "scripts",
                    "npm",
                    shown(Section::Scripts),
                    cx,
                ))
            })
            .when(has_notes, |rail| {
                let item =
                    self.rail_item(Cmd::ShowNotes, "note", "Notes", shown(Section::Notes), cx);
                rail.child(item.children(badge(notes, cx)))
            })
            .child(div().flex_1())
            .child(self.rail_item(Cmd::Settings, "settings", "Settings", false, cx))
    }

    fn rail_item(
        &self,
        cmd: Cmd,
        icon: &'static str,
        label: &'static str,
        active: bool,
        cx: &App,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let colour = hsla(if active { p.accent } else { p.muted });
        // Not the bare label: a button of the same name elsewhere in the window
        // would share its state of being pressed.
        div()
            .id(SharedString::from(format!("rail.{label}")))
            .debug_selector(move || format!("rail.{label}"))
            .relative()
            .w(u(44.))
            .h(u(46.))
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(u(4.))
            .rounded(CONTROL)
            .text_color(colour)
            .cursor_pointer()
            .when(active, |item| item.bg(p.chosen()))
            .when(!active, |item| item.hover(move |style| style.bg(p.hover())))
            .tooltip(hint(cmd.hint()))
            .on_click(move |_, window, cx| window.dispatch_action(Box::new(Run(cmd)), cx))
            .child(drawing(icon, 17., colour))
            .child(div().text_size(u(10.)).child(label))
    }

    /// Show a section; its own button hides the sidebar again.
    pub(super) fn show_section(
        &mut self,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sidebar && self.section == section {
            self.sidebar = false;
            self.focus_active(window, cx);
        } else {
            self.section = section;
            self.sidebar = true;
            match section {
                Section::Files => {}
                Section::Search => self.search.focus(window, cx),
                Section::Changes => self.focus_message(window, cx),
                Section::Compare => self.focus_compare(window, cx),
                Section::Notes => self.refresh_note_places(cx),
                Section::Scripts => {
                    let filter = self.scripts.filter.clone();
                    filter.update(cx, |input, cx| input.focus(window, cx));
                }
            }
        }
        self.settle(window, cx);
        cx.notify();
    }

    /// Whether the sidebar was shown or hidden just now: it grows to its width
    /// or shrinks away over a short time. A window that opens has it in place.
    pub(super) fn turn_sidebar(&mut self, cx: &mut Context<Self>) -> Option<(bool, u64)> {
        let before = self.sidebar_drawn.replace(self.sidebar);
        if before.is_some_and(|before| before != self.sidebar) && !cx.reduce_motion() {
            let number = self.next_motion();
            self.sidebar_turn = Some((self.sidebar, number));
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(APPEAR).await;
                let _ = this.update(cx, |this, cx| {
                    if this
                        .sidebar_turn
                        .is_some_and(|(_, turned)| turned == number)
                    {
                        this.sidebar_turn = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        self.sidebar_turn
    }

    /// The sidebar, growing or shrinking while it is shown or hidden.
    pub(super) fn moving_sidebar(
        &mut self,
        turn: Option<(bool, u64)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = self.sidebar_view(window, cx);
        let Some((shown, number)) = turn else {
            return view.into_any_element();
        };
        let width = u(self.sidebar_width).to_pixels(window.rem_size());
        div()
            .debug_selector(|| "sidebar-place".into())
            .h_full()
            .flex_none()
            .overflow_hidden()
            .child(view)
            .with_animation(("sidebar", number as usize), grow(), move |place, done| {
                let part = if shown { done } else { 1. - done };
                place.w(width * part)
            })
            .into_any_element()
    }

    pub(super) fn sidebar_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let width = self.sidebar_width;
        let body = match self.section {
            Section::Files => self.files_sidebar(window, cx),
            Section::Search => self.search_sidebar(window, cx),
            Section::Changes => self.changes_sidebar(window, cx),
            Section::Compare => self.compare_sidebar(window, cx),
            Section::Scripts => self.scripts_sidebar(window, cx),
            Section::Notes => self.notes_sidebar(cx),
        };
        div()
            .id("sidebar")
            .debug_selector(|| "sidebar".into())
            .w(u(width))
            .h_full()
            .flex()
            .flex_col()
            .flex_none()
            .bg(hsla(p.panel))
            .child(body)
    }

    /// The head of a section: its name and its buttons.
    pub(super) fn sidebar_head(&self, title: SharedString, cx: &App) -> Div {
        let p = palette(cx);
        div()
            .h(u(34.))
            .pl(u(14.))
            .pr(u(6.))
            .flex()
            .flex_none()
            .items_center()
            .gap(u(2.))
            .border_b_1()
            .border_color(hsla(p.line))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(title),
            )
    }

    pub(super) fn sidebar_edge(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        div()
            .w(px(1.))
            .h_full()
            .flex_none()
            .bg(hsla(p.line))
            .child(self.grip("sidebar-grip", false, Drag::Sidebar, cx))
    }

    /// A line of one pixel is too thin to take hold of: the place that is
    /// dragged is wider than what is seen.
    pub(super) fn grip(
        &self,
        id: &'static str,
        horizontal: bool,
        drag: Drag,
        cx: &mut Context<Self>,
    ) -> Deferred {
        let p = palette(cx);
        let held = self.drag == Some(drag);
        let grip = div()
            .id(id)
            .debug_selector(move || id.to_string())
            .occlude()
            .hover(move |style| style.bg(hsla(p.accent).opacity(0.5)))
            .when(held, |grip| grip.bg(hsla(p.accent).opacity(0.5)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.drag = Some(drag);
                    cx.notify();
                }),
            );
        deferred(div().relative().size_full().child(if horizontal {
            grip.absolute()
                .left_0()
                .right_0()
                .top(px(-2.))
                .h(px(5.))
                .cursor_row_resize()
        } else {
            grip.absolute()
                .top_0()
                .bottom_0()
                .left(px(-2.))
                .w(px(5.))
                .cursor_col_resize()
        }))
    }

    pub(super) fn drag_moved(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.drag_ended(cx);
            return;
        }
        let at = event.position;
        match drag {
            Drag::Sidebar => {
                let scale = window.rem_size() / px(16.);
                let width = at.x / px(1.) / scale - 60.;
                self.sidebar_width = width.clamp(MIN_SIDEBAR, MAX_SIDEBAR);
            }
            Drag::Split => {
                let along = if self.stacked {
                    (at.y - self.main.top()) / self.main.size.height
                } else {
                    (at.x - self.main.left()) / self.main.size.width
                };
                self.ratio = along.clamp(0.2, 0.8);
            }
            Drag::Details(id) => self.drag_details(id, at, cx),
            Drag::About(id) => self.drag_about(id, at, cx),
            Drag::Versions => self.drag_versions(at, config::settings(cx).scale),
            Drag::Minimap => self.drag_minimap(at, false, cx),
            Drag::DiffMap(id) => self.drag_diff_map(id, at, window, cx),
        }
        cx.notify();
    }

    pub(super) fn drag_ended(&mut self, cx: &mut Context<Self>) {
        match self.drag.take() {
            None => return,
            Some(Drag::Sidebar) => {
                // This window keeps it, and a new one begins with it.
                let width = self.sidebar_width;
                config::update(cx, |settings| settings.sidebar_width = width);
                self.keep_session(cx);
            }
            Some(Drag::Details(_) | Drag::About(_)) => {
                if let Some(panel) = self.held_panel.take() {
                    config::update(cx, |settings| settings.commit_panel = panel);
                }
            }
            Some(_) => {}
        }
        cx.notify();
    }

    /// The title of the window: "store.rs - text\ncode".
    pub(super) fn name_window(&mut self, window: &mut Window, cx: &App) {
        window.set_window_title(&self.window_title(cx));
    }

    pub(super) fn window_title(&self, cx: &App) -> String {
        let folder = self.project.as_ref().map(|project| &project.folder);
        let tab = self.active_tab();
        let path = tab.and_then(super::tabs::Tab::path);
        let inside = path.map(|path| match folder {
            Some(folder) => crate::files::relative(folder, path),
            None => path.display().to_string(),
        });
        let parts = Parts {
            folder: folder.map(|folder| name_of(folder)).unwrap_or_default(),
            short: tab.map(super::tabs::Tab::title).unwrap_or_default(),
            medium: inside.unwrap_or_default(),
            long: path
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
        };
        title(&config::settings(cx).window_title, &parts)
    }
}

//! What a window without tabs shows (spec 2.6): what was open lately, and the
//! keys that start everything.

use super::command::{Cmd, Run};
use super::controls::{button, hint, key_caps};
use super::theme::{CONTROL, hsla, mono, palette, u};
use super::{Workbench, config};
use crate::config::PRODUCT_NAME;
use crate::files::name_of;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::{Path, PathBuf};

/// The list is for going on where one stopped; the palette finds the rest.
const SHOWN: usize = 6;

impl Workbench {
    pub(super) fn welcome(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let settings = config::settings(cx);
        let open_folder = self.project.as_ref().map(|project| project.folder.clone());
        let folders: Vec<PathBuf> = settings
            .recent_folders
            .iter()
            .filter(|folder| Some(*folder) != open_folder.as_ref())
            .take(SHOWN)
            .cloned()
            .collect();
        let files: Vec<PathBuf> = settings.recent_files.iter().take(SHOWN).cloned().collect();
        let run = |cmd: Cmd| {
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                window.dispatch_action(Box::new(Run(cmd)), cx);
            }
        };
        let hints: Vec<Div> = [
            Cmd::GoToFile,
            Cmd::Palette,
            Cmd::FindInProject,
            Cmd::History,
        ]
        .into_iter()
        .filter_map(|cmd| {
            Some(
                div()
                    .h(u(24.))
                    .flex()
                    .items_center()
                    .gap(u(12.))
                    .child(
                        div()
                            .w(u(130.))
                            .text_color(hsla(p.muted))
                            .child(cmd.label()),
                    )
                    .child(key_caps(&cmd.key()?, cx)),
            )
        })
        .collect();
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .debug_selector(|| "welcome".into())
            .child(
                div()
                    .w(u(560.))
                    .max_w_full()
                    .p(u(20.))
                    .flex()
                    .flex_col()
                    .gap(u(22.))
                    .child(
                        div()
                            .text_size(u(22.))
                            .font_family(mono(cx))
                            .child(PRODUCT_NAME),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(u(8.))
                            .child(button("Open folder...", cx).on_click(run(Cmd::OpenFolder)))
                            .child(button("Open file...", cx).on_click(run(Cmd::OpenFile)))
                            .child(button("New file", cx).on_click(run(Cmd::NewFile))),
                    )
                    .when(!folders.is_empty() || !files.is_empty(), |column| {
                        column.child(
                            div()
                                .flex()
                                .gap(u(20.))
                                .child(self.recent("Folders", folders, true, cx))
                                .child(self.recent("Files", files, false, cx)),
                        )
                    })
                    .child(div().flex().flex_col().children(hints)),
            )
    }

    fn recent(
        &self,
        title: &'static str,
        paths: Vec<PathBuf>,
        folders: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let empty = paths.is_empty();
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(div().h(u(24.)).text_color(hsla(p.muted)).child(title))
            .children(paths.into_iter().map(|path| {
                let name = name_of(&path);
                let selector = format!("recent.{name}");
                let parent = path
                    .parent()
                    .map(|parent| parent.display().to_string())
                    .unwrap_or_default();
                div()
                    .id(SharedString::from(path.display().to_string()))
                    .debug_selector(move || selector)
                    .h(u(26.))
                    .ml(u(-8.))
                    .px(u(8.))
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .rounded(CONTROL)
                    .hover(move |style| style.bg(p.hover()))
                    .tooltip(hint(path.display().to_string()))
                    .child(div().flex_none().max_w(u(150.)).truncate().child(name))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(u(11.))
                            .text_color(hsla(p.muted))
                            .child(parent),
                    )
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_recent(&path, folders, window, cx);
                    }))
            }))
            .when(empty, |column| {
                column.child(div().text_color(hsla(p.muted)).child("None yet"))
            })
    }

    /// A folder that is gone leaves the list instead of opening empty.
    fn open_recent(
        &mut self,
        path: &Path,
        folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if path.exists() {
            self.open_paths(vec![path.to_path_buf()], window, cx);
            return;
        }
        let gone = path.to_path_buf();
        config::update(cx, |settings| {
            let list = if folder {
                &mut settings.recent_folders
            } else {
                &mut settings.recent_files
            };
            list.retain(|known| *known != gone);
        });
        self.notify(format!("{} is not there any more", name_of(path)), None, cx);
    }
}

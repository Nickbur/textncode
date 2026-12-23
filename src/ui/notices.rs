//! Short messages at the bottom right, with a way to undo what they tell.

use super::Workbench;
use super::controls::{icon_button, text_button};
use super::motion::{From, appear};
use super::theme::{POPOVER, hsla, palette, u};
use gpui_kit::*;
use std::time::Duration;

/// Long enough to read a line and reach for the button.
const STAYS: Duration = Duration::from_secs(8);
const MOST: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Offered {
    UndoReplace,
    UndoDiscard,
    /// The notes this notice closed, by its own number.
    ReopenNotes(u64),
    ShowUnsaved,
    /// The page of Settings with the terminal.
    Terminal,
    /// On to the newer version.
    Update,
}

impl Offered {
    fn label(self) -> &'static str {
        match self {
            Offered::UndoReplace | Offered::UndoDiscard | Offered::ReopenNotes(_) => "Undo",
            Offered::ShowUnsaved => "Show",
            Offered::Terminal => "Settings",
            Offered::Update => super::updates::next_step(),
        }
    }
}

pub(crate) struct Notice {
    id: u64,
    pub text: SharedString,
    pub offer: Option<Offered>,
}

impl Workbench {
    pub(super) fn notify(
        &mut self,
        text: impl Into<SharedString>,
        offer: Option<Offered>,
        cx: &mut Context<Self>,
    ) {
        self.notice_ids += 1;
        let id = self.notice_ids;
        self.notices.push(Notice {
            id,
            text: text.into(),
            offer,
        });
        if self.notices.len() > MOST {
            self.notices.remove(0);
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(STAYS).await;
            let _ = this.update(cx, |this, cx| this.dismiss(id, cx));
        })
        .detach();
        cx.notify();
    }

    fn dismiss(&mut self, id: u64, cx: &mut Context<Self>) {
        self.notices.retain(|notice| notice.id != id);
        cx.notify();
    }

    fn take_offer(&mut self, offer: Offered, window: &mut Window, cx: &mut Context<Self>) {
        match offer {
            Offered::Terminal => {
                super::settings_window::open(super::settings_window::Page::Npm, cx);
            }
            Offered::Update => cx.defer(super::updates::go_on),
            Offered::UndoReplace => self.undo_replace(cx),
            Offered::UndoDiscard => self.undo_discard(cx),
            Offered::ReopenNotes(closing) => self.undo_closing(closing, cx),
            Offered::ShowUnsaved => {
                let dirty = self.tabs().find(|tab| tab.is_dirty()).map(|tab| tab.id);
                if let Some(id) = dirty {
                    self.show_tab(id, window, cx);
                }
            }
        }
    }

    pub(super) fn notices_view(&self, cx: &mut Context<Self>) -> Deferred {
        let p = palette(cx);
        let rows = self.notices.iter().map(|notice| {
            let id = notice.id;
            let row = div()
                .debug_selector(|| "notice".into())
                .occlude()
                .max_w(u(460.))
                .pl(u(14.))
                .pr(u(6.))
                .py(u(8.))
                .flex()
                .items_center()
                .gap(u(8.))
                .rounded(POPOVER)
                .border_1()
                .border_color(hsla(p.line))
                .bg(hsla(p.panel))
                .shadow_md()
                .child(div().flex_1().min_w_0().child(notice.text.clone()))
                .children(notice.offer.map(|offer| {
                    text_button(offer.label(), cx).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.dismiss(id, cx);
                            this.take_offer(offer, window, cx);
                        },
                    ))
                }))
                .child(
                    icon_button(format!("notice.{id}"), "close", "Dismiss", cx)
                        .on_click(cx.listener(move |this, _, _, cx| this.dismiss(id, cx))),
                );
            appear(row, ("notice", id), From::Below)
        });
        deferred(
            div()
                .absolute()
                .right(u(18.))
                .bottom(u(40.))
                .flex()
                .flex_col()
                .items_end()
                .gap(u(8.))
                .children(rows),
        )
    }
}

//! Code for the clipboard with its colours, as mail programs and documents
//! take it (spec 4.5).

use super::theme::{self, hsla, mono, palette};
use super::{Workbench, config, paint};
use gpui_kit::*;

impl Workbench {
    /// Copy what is selected, or the line of the caret, as text and as HTML.
    pub(super) fn copy_styled(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.text() else {
            return;
        };
        let editor = tab.editor.read(cx);
        let rope = editor.text();
        let text = rope.to_string();
        let mut chosen: Vec<_> = editor.selections().into_iter().map(|(at, _)| at).collect();
        if chosen.iter().all(|range| range.is_empty()) {
            chosen = vec![crate::text::lines::touched(&text, &chosen[0])];
        }
        let painted = tab.sheet.borrow();
        let mut plain = String::new();
        let mut styled = String::new();
        for range in &chosen {
            if !plain.is_empty() {
                plain.push('\n');
                styled.push('\n');
            }
            plain.push_str(&text[range.clone()]);
            for (part, style) in paint::runs(&painted, rope, range) {
                styled.push_str(&span(&text[part], &style));
            }
        }
        drop(painted);
        let p = palette(cx);
        let html = format!(
            "<pre style=\"background-color:{};color:{};font-family:'{}',monospace;font-size:{}px\">{styled}</pre>",
            hex(hsla(p.bg)),
            hex(hsla(p.text)),
            mono(cx),
            config::settings(cx).font_size,
        );
        let said = match put(&html, &plain) {
            Ok(()) => "Copied with its colors".to_string(),
            Err(e) => {
                cx.write_to_clipboard(ClipboardItem::new_string(plain));
                log::warn!("the clipboard takes no HTML: {e}");
                "Copied as plain text: the clipboard takes no colors".into()
            }
        };
        self.notify(said, None, cx);
    }
}

fn hex(colour: Hsla) -> String {
    let colour = colour.to_rgb();
    let part = |share: f32| (share * 255.).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        part(colour.r),
        part(colour.g),
        part(colour.b)
    )
}

/// A part of the code with its colour; plain text stays without a span.
fn span(text: &str, style: &HighlightStyle) -> String {
    let text = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let mut css = String::new();
    if let Some(colour) = style
        .color
        .filter(|colour| Some(*colour) != theme::style_of(Default::default()).color)
    {
        css.push_str(&format!("color:{};", hex(colour)));
    }
    if let Some(colour) = style.background_color {
        css.push_str(&format!("background-color:{};", hex(colour)));
    }
    if style
        .font_weight
        .is_some_and(|weight| weight >= FontWeight::SEMIBOLD)
    {
        css.push_str("font-weight:bold;");
    }
    if style.font_style == Some(FontStyle::Italic) {
        css.push_str("font-style:italic;");
    }
    if css.is_empty() {
        text
    } else {
        format!("<span style=\"{css}\">{text}</span>")
    }
}

#[cfg(not(test))]
fn put(html: &str, plain: &str) -> Result<(), arboard::Error> {
    arboard::Clipboard::new()?.set_html(html, Some(plain))
}

#[cfg(test)]
thread_local! {
    /// What a test copied: the clipboard of the computer is not its to use.
    pub(super) static COPIED: std::cell::RefCell<(String, String)> = const {
        std::cell::RefCell::new((String::new(), String::new()))
    };
}

#[cfg(test)]
fn put(html: &str, plain: &str) -> Result<(), arboard::Error> {
    COPIED.replace((html.to_string(), plain.to_string()));
    Ok(())
}

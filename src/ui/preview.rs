//! A Markdown file as it reads (spec 5.3), in a tab of its own or beside its
//! text. It follows the typing, and the two scroll together.

use super::act::Act;
use super::command::{Cmd, Do};
use super::controls::command_button;
use super::paint::paint_code;
use super::picture_tab::{is_svg, is_svg_file};
use super::pictures;
use super::tabs::{Content, Target};
use super::theme::{self, CONTROL, hsla, is_light, mono, palette, u};
use super::{Workbench, config};
use crate::files::disk::{self, Stamp};
use crate::files::name_of;
use crate::text::encoding::{self, Charset, Format};
use crate::text::language::{self, Language};
use crate::text::{line_at, markdown};
use gpui_kit::base::text::{CaretAffinity, CodeBlock, TextView, TextViewState, TextViewStyle};
use gpui_kit::component::input::{EditorState, RopeExt as _};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::text::FrontmatterPlugin;
use gpui_kit::*;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

type CodePainter = Arc<dyn Fn(&CodeBlock) -> Vec<(Range<usize>, HighlightStyle)> + Send + Sync>;

/// For the dark colours and for the light ones. A block of code is painted
/// again only when it gets another painter.
static PAINTERS: LazyLock<[CodePainter; 2]> = LazyLock::new(|| {
    [(); 2].map(|()| {
        let painter: CodePainter =
            Arc::new(|block| paint_block(&block.lang().unwrap_or_default(), &block.code()));
        painter
    })
});

pub(crate) struct PreviewTab {
    pub path: PathBuf,
    pub state: Entity<TextViewState>,
    pub focus: FocusHandle,
    /// Lets the pictures go with the tab.
    pictures: Entity<RetainAllImageCache>,
    /// The text with the endings of its lines as the editor has them.
    pub text: String,
    /// The same as the view gets it; the lines have the same numbers.
    pub shown: String,
    /// The file as it was read, when no tab of it is open.
    stamp: Option<Stamp>,
    /// Where the text and the preview stood in the last frame.
    place: Option<Place>,
    /// How often the place of a line was guessed.
    tries: u8,
}

/// The first line on the screen of the text, and how far the preview is
/// scrolled.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    row: usize,
    offset: Pixels,
}

pub(super) fn is_markdown(language: &Language) -> bool {
    language.name == "Markdown"
}

fn is_markdown_file(path: &Path) -> bool {
    is_markdown(language::of(Some(path), "", ""))
}

/// Whether there is something else to see than the text.
pub(super) fn is_shown(language: &Language) -> bool {
    is_markdown(language) || is_svg(language)
}

impl Workbench {
    /// Whether the open tab is a Markdown file, an SVG, or a preview of one.
    pub(super) fn has_preview(&self) -> bool {
        self.active_tab().is_some_and(|tab| match &tab.content {
            Content::Text(text) => is_shown(text.language),
            Content::Preview(_) => true,
            Content::Picture(picture) => is_svg_file(&picture.path),
            _ => false,
        })
    }

    /// From the text to its preview and back.
    pub(super) fn toggle_preview(
        &mut self,
        aside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.active_tab().map(|tab| &tab.content) {
            Some(Content::Preview(preview)) => {
                let path = preview.path.clone();
                self.open(&path, false, window, cx);
            }
            Some(Content::Picture(picture)) if is_svg_file(&picture.path) => {
                let path = picture.path.clone();
                self.open(&path, false, window, cx);
            }
            Some(Content::Text(text)) if is_shown(text.language) => match &text.path {
                Some(path) => {
                    let path = path.clone();
                    self.show_preview(&path, aside, window, cx);
                }
                None => self.notify("Save the file to see its preview", None, cx),
            },
            _ => {}
        }
    }

    pub(super) fn show_preview(
        &mut self,
        path: &Path,
        aside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let known = self.tabs().find_map(|tab| match &tab.content {
            Content::Preview(preview) if preview.path == path => Some(tab.id),
            Content::Picture(picture) if picture.path == path => Some(tab.id),
            _ => None,
        });
        if let Some(id) = known {
            self.show_tab(id, window, cx);
            return;
        }
        let content = if is_svg_file(path) {
            Content::Picture(Box::new(self.new_picture(path, cx)))
        } else if let Some(tab) = self.new_preview(path, cx) {
            Content::Preview(Box::new(tab))
        } else {
            self.notify(format!("Couldn't read {}", name_of(path)), None, cx);
            return;
        };
        let from = self.group;
        if aside {
            if self.groups.len() == 1 {
                self.groups.push(super::tabs::Group::default());
            }
            self.group = 1 - from;
        }
        self.add(content, false, window, cx);
        if aside {
            // The keys stay with the text.
            self.group = from;
            self.focus_active(window, cx);
        }
    }

    pub(super) fn new_preview(&self, path: &Path, cx: &mut Context<Self>) -> Option<PreviewTab> {
        let text = self.text_of_file(path, cx)?;
        let shown = markdown::shown(&text);
        let state = cx.new(|cx| {
            TextViewState::markdown(&shown, cx)
                .selectable(true)
                .scrollable(true)
                .hit_testable(true)
        });
        Some(PreviewTab {
            path: path.to_path_buf(),
            state,
            focus: cx.focus_handle(),
            pictures: RetainAllImageCache::new(cx),
            text,
            shown,
            stamp: Stamp::of(path),
            place: None,
            tries: 0,
        })
    }

    /// The text of a file as its tab has it, or as it is on the disk.
    fn text_of_file(&self, path: &Path, cx: &App) -> Option<String> {
        let open = self
            .text_tabs()
            .find(|text| text.path.as_deref() == Some(path));
        if let Some(text) = open {
            return Some(text.text(cx));
        }
        let fallback = config::settings(cx).charset();
        disk::read(path, None, fallback, true)
            .ok()
            .map(|loaded| loaded.decoded.text)
    }

    /// Bring the previews up to their texts: after typing, and after a change
    /// on the disk.
    pub(super) fn refresh_previews(&mut self, cx: &mut Context<Self>) {
        self.refresh_pictures(cx);
        let wanted: Vec<(u64, PathBuf, Option<Stamp>)> = self
            .tabs()
            .filter_map(|tab| match &tab.content {
                Content::Preview(preview) => Some((tab.id, preview.path.clone(), preview.stamp)),
                _ => None,
            })
            .collect();
        for (id, path, stamp) in wanted {
            let open = self
                .text_tabs()
                .any(|text| text.path.as_deref() == Some(path.as_path()));
            let now = Stamp::of(&path);
            // Without a tab the file is read again only when it was written.
            if !open && now == stamp {
                continue;
            }
            let Some(text) = self.text_of_file(&path, cx) else {
                continue;
            };
            if let Some(Content::Preview(preview)) = self.tab_mut(id).map(|tab| &mut tab.content) {
                preview.stamp = now;
                if preview.text != text {
                    let shown = markdown::shown(&text);
                    preview
                        .state
                        .update(cx, |state, cx| state.set_text(&shown, cx));
                    (preview.text, preview.shown) = (text, shown);
                }
            }
        }
    }

    // Scrolling together

    /// The text and the preview of one file beside each other scroll together.
    /// One leads and the other follows: the preview leads while the pointer
    /// is over it and no key is pressed.
    pub(super) fn scroll_together(&mut self, window: &Window, cx: &mut Context<Self>) {
        let shown: Vec<u64> = self
            .groups
            .iter()
            .filter_map(|group| group.tabs.get(group.active).map(|tab| tab.id))
            .collect();
        let found = shown.iter().find_map(|id| match &self.tab(*id)?.content {
            Content::Preview(preview) => Some((*id, preview.path.clone())),
            _ => None,
        });
        let Some((id, path)) = found else {
            return;
        };
        let editor = shown.iter().find_map(|id| {
            let text = self.tab(*id)?.text_tab()?;
            (text.path.as_ref() == Some(&path)).then(|| text.editor.clone())
        });
        let (Some(editor), Some(Content::Preview(preview))) =
            (editor, self.tab_mut(id).map(|tab| &mut tab.content))
        else {
            return;
        };
        let Some(row) = first_row(editor.read(cx)) else {
            return;
        };
        let state = preview.state.read(cx);
        let (list, area) = (state.list_state().clone(), state.bounds());
        let now = Place {
            row,
            offset: list.scroll_px_offset_for_scrollbar().y,
        };
        let leads = area.contains(&window.mouse_position()) && !window.last_input_was_keyboard();
        let before = preview.place.replace(now);
        let moved = before.is_none_or(|before| {
            if leads {
                before.offset != now.offset
            } else {
                before.row != now.row
            }
        });
        if !moved && preview.tries == 0 {
            return;
        }
        let exact = if row == 0 && !leads {
            // A picture or a tag there has no place in the text.
            list.set_offset_from_scrollbar(point(px(0.), px(0.)));
            true
        } else if leads {
            let corner = area.origin + point(px(24.), px(8.));
            let Some(hit) = state.source_offset_for_point(corner) else {
                return;
            };
            let (line, _) = line_at(&preview.shown, hit.offset());
            line.abs_diff(row) < 2 || scroll_to_row(&editor, line, cx)
        } else {
            let start = markdown::line_start(&preview.shown, row);
            match state.bounds_for_source_offset(start, CaretAffinity::Downstream) {
                Some(place) => {
                    list.scroll_by(place.top() - area.top() - px(8.));
                    true
                }
                // Off the screen: as far down as the text is for now.
                None => {
                    let share = start as f32 / preview.shown.len().max(1) as f32;
                    let way = list.max_offset_for_scrollbar().y * share;
                    list.set_offset_from_scrollbar(point(px(0.), -way));
                    false
                }
            }
        };
        // What isn't on the screen yet is guessed and looked at again with the
        // next frame, but not for ever: an empty line has no place at all.
        preview.tries = if exact || preview.tries > 3 {
            0
        } else {
            preview.tries + 1
        };
        cx.notify();
    }

    // Links, boxes and the way back to the text

    pub(super) fn follow_link(
        &mut self,
        from: &Path,
        address: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match Link::of(from, address) {
            Link::Web(address) => cx.open_url(&address),
            Link::Heading(name) => self.go_to_heading(from, &name, cx),
            Link::File(path, heading) if is_markdown_file(&path) => {
                self.show_preview(&path, false, window, cx);
                if let Some(heading) = heading {
                    self.go_to_heading(&path, &heading, cx);
                }
            }
            Link::File(path, _) if path.is_dir() => self.show_in_tree(&path, cx),
            Link::File(path, _) if path.exists() => self.open(&path, false, window, cx),
            Link::File(path, _) => {
                self.notify(format!("There is no {}", name_of(&path)), None, cx);
            }
        }
    }

    fn go_to_heading(&mut self, path: &Path, name: &str, cx: &mut Context<Self>) {
        let preview = self.tabs().find_map(|tab| match &tab.content {
            Content::Preview(preview) if preview.path == path => Some(preview),
            _ => None,
        });
        let Some(preview) = preview else {
            return;
        };
        match markdown::heading_at(&preview.shown, name) {
            Some(at) => {
                let state = preview.state.clone();
                state.update(cx, |state, cx| {
                    if let Err(e) = state.reveal_range(at..at, cx) {
                        log::debug!("cannot show the heading {name}: {e:?}");
                    }
                });
            }
            None => self.notify(format!("There is no heading {name}"), None, cx),
        }
    }

    /// A box of a list was ticked in the preview: the text changes.
    pub(super) fn tick_task(
        &mut self,
        id: u64,
        at: usize,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Content::Preview(preview)) = self.tab(id).map(|tab| &tab.content) else {
            return;
        };
        let (text, path) = (preview.text.clone(), preview.path.clone());
        let Some(marker) = markdown::box_at(&text, &preview.shown, at) else {
            return;
        };
        let with = if on { "[x]" } else { "[ ]" };
        let editor = self
            .text_tabs()
            .find(|tab| tab.path.as_ref() == Some(&path))
            .map(|tab| tab.editor.clone());
        match editor {
            Some(editor) => editor.update(cx, |editor, cx| {
                let caret = editor.selected_range();
                editor.set_selected_range(marker, cx);
                editor.replace(with.to_string(), window, cx);
                editor.set_selected_range(caret, cx);
            }),
            None => {
                let fallback = config::settings(cx).charset();
                let ticked = std::fs::read(&path)
                    .ok()
                    .and_then(|bytes| ticked(&bytes, &text, marker, on, fallback));
                match ticked {
                    Some(bytes) => {
                        self.put_bytes(&path, &bytes, "Changed", cx);
                        self.look(cx);
                    }
                    None => self.notify("Open the file to tick this box", None, cx),
                }
            }
        }
        self.refresh_previews(cx);
    }

    /// Open the text at the place that was clicked twice.
    fn open_source(
        &mut self,
        id: u64,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Content::Preview(preview)) = self.tab(id).map(|tab| &tab.content) else {
            return;
        };
        let Some(hit) = preview.state.read(cx).source_offset_for_point(at) else {
            return;
        };
        let (line, _) = line_at(&preview.shown, hit.offset());
        let path = preview.path.clone();
        let target = Target {
            line,
            columns: 0..0,
        };
        self.open_at(&path, false, Some(target), window, cx);
    }

    pub(super) fn preview_view(&self, id: u64, cx: &mut Context<Self>) -> Div {
        let Some(Content::Preview(preview)) = self.tab(id).map(|tab| &tab.content) else {
            return div();
        };
        let p = palette(cx);
        let (path, folder) = (
            preview.path.clone(),
            preview.path.parent().map(Path::to_path_buf),
        );
        let (follower, ticker, from) = (cx.weak_entity(), cx.weak_entity(), path.clone());
        let mdx = path.extension().is_some_and(|extension| extension == "mdx");
        let painter = &PAINTERS[usize::from(is_light(cx))];
        let text = TextView::new(&preview.state)
            .style(style(cx))
            .selectable(true)
            .scrollable(true)
            .plugin(FrontmatterPlugin::new())
            // The parts of a page that are components show as they are written.
            .markdown_raw_html(!mdx)
            .shared_code_block_highlighter(painter.clone())
            .image_source(move |address| pictures::source(folder.as_deref(), address))
            .on_link_click(move |address, _, window, cx| {
                let _ = follower.update(cx, |this, cx| {
                    this.follow_link(&from, address, window, cx);
                });
            })
            .on_task_toggle(move |event, window, cx| {
                let _ = ticker.update(cx, |this, cx| {
                    this.tick_task(id, event.marker_range().start, event.checked(), window, cx);
                });
            });
        div()
            .flex_1()
            .min_h_0()
            .key_context("Preview")
            .track_focus(&preview.focus)
            .image_cache(preview.pictures.clone())
            .bg(hsla(p.bg))
            .text_color(hsla(p.text))
            .text_size(u(15.))
            .line_height(relative(1.6))
            .debug_selector(|| "preview".into())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if event.click_count == 2 {
                        this.open_source(id, event.position, window, cx);
                    }
                }),
            )
            .child(div().size_full().px(u(32.)).py(u(8.)).child(text))
    }

    /// The buttons at the end of the tab row.
    pub(super) fn preview_buttons(&self, cx: &App) -> Vec<Stateful<Div>> {
        match self.active_tab().map(|tab| &tab.content) {
            Some(Content::Text(text)) if is_shown(text.language) && text.path.is_some() => vec![
                command_button(Cmd::PreviewAside, "preview", cx),
                command_button(Cmd::Preview, "eye", cx),
            ],
            Some(Content::Preview(_)) => vec![command_button(Cmd::Preview, "open-file", cx)],
            Some(Content::Picture(picture)) if is_svg_file(&picture.path) => {
                vec![command_button(Cmd::Preview, "open-file", cx)]
            }
            _ => Vec::new(),
        }
    }
}

/// How the parts of a page look.
fn style(cx: &App) -> TextViewStyle {
    let p = palette(cx);
    let cell = StyleRefinement::default().px(u(12.)).py(u(6.));
    let head = StyleRefinement::default()
        .bg(hsla(p.panel))
        .text_color(hsla(p.text))
        .font_weight(FontWeight::SEMIBOLD);
    let mut table = StyleRefinement::default().border_color(hsla(p.input));
    table.overflow.x = Some(Overflow::Scroll);
    TextViewStyle::default()
        .with_foreground(hsla(p.text))
        .with_muted_foreground(hsla(p.muted))
        .with_link(hsla(p.accent))
        .with_selection(hsla(p.select))
        .with_border(hsla(p.input))
        .with_code_background(hsla(p.panel))
        .with_dark(!is_light(cx))
        .with_heading(|level| {
            let size = [2., 1.5, 1.25, 1.1, 1., 0.9][usize::from(level.clamp(1, 6)) - 1];
            let heading = StyleRefinement::default()
                .text_size(u(15. * size))
                .line_height(relative(1.3))
                .font_weight(FontWeight::SEMIBOLD);
            heading.pb(u(8.))
        })
        .with_code_block(
            StyleRefinement::default()
                .p(u(12.))
                .rounded(CONTROL)
                .bg(hsla(p.panel))
                .text_color(hsla(p.text))
                .text_size(u(13.5))
                .line_height(relative(1.5))
                .font_family(mono(cx)),
        )
        .with_table(table)
        .with_table_head(head)
        .with_table_cell(cell)
        .with_inline_code(HighlightStyle {
            color: Some(hsla(p.text)),
            background_color: Some(hsla(p.panel)),
            ..HighlightStyle::default()
        })
}

/// What a link of a Markdown file leads to.
#[derive(Debug, PartialEq, Eq)]
enum Link {
    Web(String),
    /// A heading of the same file.
    Heading(String),
    File(PathBuf, Option<String>),
}

impl Link {
    fn of(from: &Path, address: &str) -> Link {
        if let Some(heading) = address.strip_prefix('#') {
            return Link::Heading(decoded(heading));
        }
        // "C:\work" is a path and "mailto:x" is not.
        let scheme = address.split_once(':').map_or("", |(scheme, _)| scheme);
        if scheme.len() > 1 && scheme.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Link::Web(address.to_string());
        }
        let (file, heading) = match address.split_once('#') {
            Some((file, heading)) => (file, Some(decoded(heading))),
            None => (address, None),
        };
        let file = decoded(file.split('?').next().unwrap_or(file));
        let folder = from.parent().unwrap_or(from);
        let path = file
            .split(['/', '\\'])
            .fold(folder.to_path_buf(), |path, part| match part {
                "" | "." => path,
                ".." => path.parent().map(Path::to_path_buf).unwrap_or(path),
                part => path.join(part),
            });
        Link::File(path, heading)
    }
}

/// The bytes of a file with the box at `marker` of its text ticked or not. Only
/// that one character is written, so the encoding and the ends of the other
/// lines stay as they are. `None` when the box is not there any more.
fn ticked(
    bytes: &[u8],
    text: &str,
    marker: Range<usize>,
    on: bool,
    fallback: Charset,
) -> Option<Vec<u8>> {
    let found = encoding::decode(bytes, fallback);
    if found.text != text {
        return None;
    }
    let charset = found.format.charset;
    let body = if found.format.mark {
        charset.mark().len()
    } else {
        0
    };
    let at = body + encoding::raw_offset(&bytes[body..], charset, marker.start + 1);
    let one = Format {
        charset,
        ..Format::default()
    };
    let with = encoding::encode(if on { "x" } else { " " }, one).ok()?;
    let mut out = bytes.to_vec();
    out.get_mut(at..at + with.len())?.copy_from_slice(&with);
    Some(out)
}

/// "%20" and its like as the characters they stand for.
pub(super) fn decoded(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((first, after)) = rest.split_first() {
        let code = (*first == b'%')
            .then(|| after.get(..2))
            .flatten()
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        match code {
            Some(code) => {
                bytes.push(code);
                rest = &after[2..];
            }
            None => {
                bytes.push(*first);
                rest = after;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The colours of a block of code, the same ones as in the editor.
fn paint_block(language: &str, code: &str) -> Vec<(Range<usize>, HighlightStyle)> {
    let word = language
        .split([' ', ',', '{'])
        .next()
        .unwrap_or_default()
        .to_lowercase();
    let by_name = language::LANGUAGES
        .iter()
        .find(|language| language.name.to_lowercase() == word || language.id == word);
    let file = PathBuf::from(format!("x.{word}"));
    let language = by_name.unwrap_or_else(|| language::of(Some(&file), "", ""));
    paint_code(language, code, theme::look())
}

pub(super) fn first_row(editor: &EditorState) -> Option<usize> {
    // The rows of the last frame begin a little above the screen.
    let rows = editor.visible_row_range()?;
    let top = editor.input_bounds().top();
    rows.clone()
        .find(|row| {
            editor
                .row_bounds(*row)
                .is_some_and(|bounds| bounds.bottom() > top + px(1.))
        })
        .or(Some(rows.start))
}

/// Bring a row to the top; returns whether its place was known.
pub(super) fn scroll_to_row(editor: &Entity<EditorState>, row: usize, cx: &mut App) -> bool {
    editor.update(cx, |editor, cx| {
        let Some(height) = editor.line_height() else {
            return true;
        };
        match editor.row_bounds(row) {
            Some(bounds) => {
                let way = editor.input_bounds().top() - bounds.top();
                editor.scroll_by_y_f64(f64::from(f32::from(way)), cx);
                true
            }
            // Wrapped lines make rows of different heights.
            None => {
                let lines = editor.text().lines_len().max(1);
                let each =
                    (editor.content_height_f64() / lines as f64).max(f64::from(f32::from(height)));
                editor.set_scroll_y_f64(-(row as f64) * each, cx);
                false
            }
        }
    })
}

/// The items of a Markdown file in the menus of the tree and the tabs.
pub(super) fn menu_items(menu: NativeMenu, path: &Path) -> NativeMenu {
    if !is_markdown_file(path) && !is_svg_file(path) {
        return menu;
    }
    let act = |act: Act| Box::new(Do(act));
    menu.menu("Open preview", act(Act::Preview(path.to_path_buf(), false)))
        .menu(
            "Open preview on the other side",
            act(Act::Preview(path.to_path_buf(), true)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn links_lead_to_the_web_to_headings_and_to_files() {
        let from = Path::new("/work/docs/guide.md");
        let of = |address: &str| Link::of(from, address);
        assert_eq!(
            of("https://x.org/a#b"),
            Link::Web("https://x.org/a#b".into())
        );
        assert_eq!(
            of("mailto:a@example.com"),
            Link::Web("mailto:a@example.com".into())
        );
        assert_eq!(of("#not-there"), Link::Heading("not-there".into()));
        let file = |path: &str| Link::File(PathBuf::from(path), None);
        assert_eq!(
            of("other.md"),
            Link::File(Path::new("/work/docs").join("other.md"), None)
        );
        assert_eq!(
            of("../README.md"),
            Link::File(Path::new("/work").join("README.md"), None)
        );
        assert_ne!(of("a.md"), file("/work/a.md"));
        assert_eq!(
            of("./my%20file.md?x=1#part-two"),
            Link::File(
                Path::new("/work/docs").join("my file.md"),
                Some("part-two".into())
            )
        );
        assert_eq!(decoded("100%"), "100%");
        assert_eq!(decoded("%D0%B0%zz"), "а%zz");
    }

    #[test]
    fn a_ticked_box_changes_one_character_of_the_file() {
        let tick = |bytes: &[u8]| {
            let found = encoding::decode(bytes, Charset::UTF8);
            let at = found.text.find("[ ]").unwrap();
            ticked(bytes, &found.text, at..at + 3, true, Charset::UTF8)
        };
        // Mixed line endings and a byte that means nothing stay.
        assert_eq!(
            tick(b"one \xff two three\r\n- [ ] four\n").unwrap(),
            b"one \xff two three\r\n- [x] four\n"
        );
        let wide = Format {
            charset: Charset::Web(encoding_rs::UTF_16LE),
            mark: true,
            ..Format::default()
        };
        assert_eq!(
            tick(&encoding::encode("a\n- [ ] b\n", wide).unwrap()),
            encoding::encode("a\n- [x] b\n", wide).ok()
        );
        assert_eq!(
            ticked(b"- [ ] new", "- [ ] old", 2..5, true, Charset::UTF8),
            None
        );
    }

    #[test]
    fn code_has_the_colours_of_the_editor() {
        let code = "const a = 1;\n// why\n";
        for language in ["ts", "TypeScript", "ts {1,2}"] {
            let parts = paint_block(language, code);
            assert!(
                parts
                    .iter()
                    .any(|(range, _)| &code[range.clone()] == "// why")
            );
            assert!(parts.len() > 4);
        }
        assert!(paint_block("", "plain").len() <= 1);
        assert!(is_markdown_file(Path::new("a/README.md")) && !is_markdown_file(Path::new("a.rs")));
    }
}

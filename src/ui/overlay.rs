//! What is drawn over an editor: rulers, the guide of the brackets around the
//! caret, control characters, and the caret itself, which glides (spec 5.1).
//! The wheel comes here first, so that scrolling glides, too.

use super::config;
use super::controls::drawing;
use super::paint::Sheet;
use super::theme::{hsla, mono, palette, style_of, u};
use crate::text::painted::{Bracket, indent, level};
use crate::text::syntax::Role;
use gpui_kit::base::input::{DiagnosticColors, InputEditorStyle};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{EditorState, RopeExt as _};
use gpui_kit::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How far the brackets around the caret are looked for, in rows.
const REACH: usize = 3000;
/// How long the caret is on its way.
const MOVE: Duration = Duration::from_millis(80);
/// The caret stands still for this long before it blinks, is gone for that
/// long, and takes this long to fade.
const SHOWN: Duration = Duration::from_millis(550);
const HIDDEN: Duration = Duration::from_millis(350);
const FADE: Duration = Duration::from_millis(120);
/// An editor that nobody touches stops drawing itself.
const IDLE: Duration = Duration::from_secs(20);
/// The part of the way the text goes in this time when it scrolls.
const GLIDE: f64 = 0.045;

/// The state of the layer of one editor between two frames.
#[derive(Clone, Default)]
pub(crate) struct Layer(Rc<Inner>);

#[derive(Default)]
struct Inner {
    caret: RefCell<Caret>,
    /// Pixels the text still has to scroll.
    way: Cell<f64>,
    gliding: Cell<bool>,
    /// The words about the author of the line, from the corner of the layer.
    author: Cell<Option<Bounds<Pixels>>>,
    /// The pair around the caret with what it was worked out for.
    pair: RefCell<Option<(Key, Option<Pair>)>>,
    /// The indentation around the caret, by its row: the column and the rows.
    level: RefCell<Option<(Key, Option<Level>)>>,
}

impl Layer {
    /// Where the words about the author were drawn last.
    pub fn author_place(&self) -> Option<Bounds<Pixels>> {
        self.0.author.get()
    }
}

/// The place of the caret and the version of the text.
type Key = (usize, u64);

type Level = (usize, std::ops::Range<usize>);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pair {
    open: Bracket,
    close: Bracket,
    /// The column of its guide.
    column: usize,
}

#[derive(Default)]
pub(super) struct Caret {
    /// Where it was and where it goes, in the text, not on the screen.
    from: Point<Pixels>,
    to: Point<Pixels>,
    moved: Option<Instant>,
    /// Wakes the window up for the next change of a blink.
    pub wake: Option<Task<()>>,
}

impl Caret {
    /// Take the place of the caret; returns where it is drawn now and whether
    /// it is still on its way.
    pub fn glide(
        &mut self,
        to: Point<Pixels>,
        line: Pixels,
        now: Instant,
    ) -> (Point<Pixels>, bool) {
        let here = self.at(now);
        if self.moved.is_none() || self.to != to {
            // Across the screen it jumps: a caret flying over the text is
            // followed by the eye for nothing.
            let far = (to.y - here.y).abs() > line * 12.;
            self.from = if self.moved.is_none() || far {
                to
            } else {
                here
            };
            self.to = to;
            self.moved = Some(now);
        }
        (self.at(now), self.since(now) < MOVE)
    }

    pub fn since(&self, now: Instant) -> Duration {
        self.moved
            .map_or(Duration::MAX, |moved| now.duration_since(moved))
    }

    fn at(&self, now: Instant) -> Point<Pixels> {
        let part = (self.since(now).as_secs_f32() / MOVE.as_secs_f32()).min(1.);
        // Fast at first, soft at the end.
        let part = 1. - (1. - part).powi(3);
        point(
            self.from.x + (self.to.x - self.from.x) * part,
            self.from.y + (self.to.y - self.from.y) * part,
        )
    }
}

/// How much of the caret is seen so long after it moved, and when that
/// changes.
pub(super) fn blink(since: Duration) -> (f32, Option<Duration>) {
    const FRAME: Duration = Duration::from_millis(16);
    if since > IDLE {
        return (1., None);
    }
    let round = SHOWN + FADE + HIDDEN + FADE;
    let at = Duration::from_nanos((since.as_nanos() % round.as_nanos()) as u64);
    let part = |from: Duration| (at - from).as_secs_f32() / FADE.as_secs_f32();
    if at < SHOWN {
        (1., Some(SHOWN - at))
    } else if at < SHOWN + FADE {
        (1. - part(SHOWN), Some(FRAME))
    } else if at < SHOWN + FADE + HIDDEN {
        (0., Some(SHOWN + FADE + HIDDEN - at))
    } else {
        (part(SHOWN + FADE + HIDDEN), Some(FRAME))
    }
}

/// The layer of an editor. It has to be the child after the editor: the editor
/// is drawn with the style that this one leaves behind.
#[derive(IntoElement)]
pub(super) struct Overlay {
    pub editor: Entity<EditorState>,
    pub layer: Layer,
    pub sheet: Sheet,
    /// One step of the indentation.
    pub width: usize,
    /// What stands behind the line of the caret.
    pub author: Option<SharedString>,
}

impl RenderOnce for Overlay {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let settings = config::settings(cx).clone();
        let smooth = settings.smooth && !cx.reduce_motion();
        let editor = self.editor.read(cx);
        // Further carets are drawn by the editor, and then this one is, too.
        let own_caret = smooth
            && editor.selections().len() < 2
            && editor.focus_handle(cx).is_focused(window)
            && window.is_window_active();
        if own_caret {
            hide_caret(&self.editor, cx);
        }
        let rulers = settings.ruler_columns();
        let (guides, control) = (settings.bracket_colors, settings.show_control);
        let family = mono(cx);
        let size = px(settings.font_size as f32);
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, cx| {
                self.listen(hitbox, smooth, window);
                let font = font(family);
                let letter = {
                    let text = window.text_system();
                    let id = text.resolve_font(&font);
                    text.ch_advance(id, size).unwrap_or(size * 0.55)
                };
                let state = self.editor.read(cx);
                let (Some(area), Some(line)) = (state.text_bounds(), state.line_height()) else {
                    return;
                };
                let scroll = state.scroll_offset();
                let left = area.left() + state.line_number_width() + scroll.x;
                let p = palette(cx);
                window.with_content_mask(
                    Some(ContentMask {
                        bounds: area.intersect(&bounds),
                    }),
                    |window| {
                        for column in rulers {
                            let x = left + letter * column as f32;
                            let ruler = Bounds::new(
                                point(x, bounds.top()),
                                gpui_kit::size(px(1.), bounds.size.height),
                            );
                            window.paint_quad(fill(ruler, hsla(p.guide)));
                        }
                        if guides {
                            self.paint_pair(left, letter, line, window, cx);
                        }
                        if control {
                            paint_control(&self.editor, &font, size, window, cx);
                        }
                        self.paint_author(bounds, letter, &font, size, window, cx);
                        if own_caret {
                            self.paint_caret(hsla(p.accent), window, cx);
                        }
                    },
                );
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

impl Overlay {
    /// Scrolling and zooming by the wheel. A list that lies over the text
    /// keeps the wheel to itself.
    fn listen(&self, hitbox: Hitbox, smooth: bool, window: &mut Window) {
        let (editor, layer) = (self.editor.clone(), self.layer.clone());
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture || !hitbox.should_handle_scroll(window) {
                return;
            }
            let zooms = config::settings(cx).wheel_zoom && event.modifiers.secondary(cx);
            let ScrollDelta::Lines(lines) = event.delta else {
                // A touchpad sends pixels and glides by itself.
                return;
            };
            if zooms {
                config::update(cx, |settings| {
                    settings.zoom(if lines.y > 0. { 1 } else { -1 })
                });
                cx.stop_propagation();
            } else if smooth && lines.y != 0. && !event.modifiers.shift {
                let line = editor.read(cx).line_height().unwrap_or(px(20.));
                let way = f64::from(f32::from(event.delta.pixel_delta(line).y));
                layer.0.way.set(layer.0.way.get() + way);
                if !layer.0.gliding.replace(true) {
                    glide(editor.clone(), layer.clone(), Instant::now(), window);
                }
                cx.stop_propagation();
            }
        });
    }

    fn pair(&self, cx: &App) -> Option<Pair> {
        let editor = self.editor.read(cx);
        let sheet = self.sheet.borrow();
        let key = (editor.cursor(), sheet.version());
        if let Some((known, pair)) = &*self.layer.0.pair.borrow()
            && *known == key
        {
            return *pair;
        }
        let rope = editor.text();
        let place = rope.offset_to_point(editor.cursor());
        let line = |row: usize| rope.slice_line(row).to_string();
        let found = sheet.pair_around(line, place.row, place.column, REACH);
        let pair = found.map(|(open, close)| Pair {
            open,
            close,
            column: indent(&line(open.row)).min(indent(&line(close.row))),
        });
        *self.layer.0.pair.borrow_mut() = Some((key, pair));
        pair
    }

    /// Both brackets in a frame, and a line from one to the other.
    fn paint_pair(
        &self,
        left: Pixels,
        letter: Pixels,
        line: Pixels,
        window: &mut Window,
        cx: &App,
    ) {
        let Some(pair) = self.pair(cx) else {
            self.paint_level(left, letter, window, cx);
            return;
        };
        let editor = self.editor.read(cx);
        let rope = editor.text();
        let colour = style_of(Role::Bracket(pair.open.depth))
            .color
            .unwrap_or_default();
        let place = |bracket: Bracket| {
            let at = rope.line_start_offset(bracket.row) + bracket.at;
            editor.range_to_bounds(&(at..at + 1))
        };
        let (open, close) = (place(pair.open), place(pair.close));
        for found in [open, close].into_iter().flatten() {
            let frame = outline(found, colour.opacity(0.6), BorderStyle::Solid);
            window.paint_quad(frame);
        }
        if pair.open.row == pair.close.row {
            self.paint_level(left, letter, window, cx);
            return;
        }
        let x = left + letter * pair.column as f32;
        let area = editor.input_bounds();
        let top = open.map_or(area.top(), |open| open.bottom());
        // Off the screen below, the line goes down to the edge.
        let above = editor
            .visible_row_range()
            .is_some_and(|rows| pair.close.row < rows.start);
        let bottom = match close {
            Some(close) => close.bottom(),
            None if above => return,
            None => area.bottom(),
        };
        let mut stroke = |from: Point<Pixels>, to: Point<Pixels>| {
            let bar = Bounds::from_corners(from, to);
            window.paint_quad(fill(bar, colour.opacity(0.55)));
        };
        let end = close.map_or(bottom, |_| bottom - line);
        if end > top {
            stroke(point(x, top), point(x + px(1.), end));
        }
        if let Some(open) = open.filter(|open| open.left() > x) {
            stroke(point(x, top - px(1.)), point(open.left(), top));
        }
        if let Some(close) = close.filter(|close| close.left() > x) {
            stroke(point(x, bottom - px(1.)), point(close.left(), bottom));
        }
    }

    /// The indentation the caret is in, where no brackets say it: Python, YAML.
    fn paint_level(&self, left: Pixels, letter: Pixels, window: &mut Window, cx: &App) {
        let editor = self.editor.read(cx);
        let rope = editor.text();
        let row = editor.cursor_position().line as usize;
        let key = (row, self.sheet.borrow().version());
        let known = self.layer.0.level.borrow().clone();
        let found = match known {
            Some((known, found)) if known == key => found,
            _ => {
                let line = |row: usize| rope.slice_line(row).to_string();
                let found = level(line, rope.lines_len(), row, self.width, REACH);
                *self.layer.0.level.borrow_mut() = Some((key, found.clone()));
                found
            }
        };
        let (Some((column, rows)), Some(shown)) = (found, editor.visible_row_range()) else {
            return;
        };
        let (first, last) = (rows.start.max(shown.start), rows.end.min(shown.end));
        if first >= last {
            return;
        }
        let ends = (editor.row_bounds(first), editor.row_bounds(last - 1));
        if let (Some(top), Some(bottom)) = ends {
            let x = left + letter * column as f32;
            let bar = Bounds::from_corners(point(x, top.top()), point(x + px(1.), bottom.bottom()));
            window.paint_quad(fill(bar, hsla(palette(cx).gutter)));
        }
    }

    fn paint_author(
        &self,
        layer: Bounds<Pixels>,
        letter: Pixels,
        font: &Font,
        size: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) {
        let place = self.author.as_ref().and_then(|words| {
            let editor = self.editor.read(cx);
            let row = editor.cursor_position().line as usize;
            let end = editor.text().line_end_offset(row);
            Some((words.clone(), editor.range_to_bounds(&(end..end))?))
        });
        let Some((words, end)) = place else {
            self.layer.0.author.set(None);
            return;
        };
        let p = palette(cx);
        let run = TextRun {
            len: words.len(),
            font: Font {
                style: FontStyle::Italic,
                ..font.clone()
            },
            color: hsla(p.muted).opacity(0.7),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let size = size * 0.9;
        let shaped = window.text_system().shape_line(words, size, &[run], None);
        let origin = point(end.left() + letter * 4., end.top());
        let area = Bounds::new(
            origin - layer.origin,
            gpui_kit::size(shaped.width, end.size.height),
        );
        // The place under the pointer is laid out before this is drawn.
        if self.layer.0.author.replace(Some(area)) != Some(area) {
            window.request_animation_frame();
        }
        let _ = shaped.paint(origin, end.size.height, TextAlign::Left, None, window, cx);
    }

    fn paint_caret(&self, colour: Hsla, window: &mut Window, cx: &mut App) {
        let editor = self.editor.read(cx);
        let Some(geometry) = editor.prepaint_caret_geometry() else {
            return;
        };
        let bounds = geometry.cursor_bounds();
        let origin = editor.input_bounds().origin + editor.scroll_offset();
        let now = Instant::now();
        let mut caret = self.layer.0.caret.borrow_mut();
        let (place, moving) = caret.glide(bounds.origin - origin, geometry.line_height(), now);
        let (seen, next) = blink(caret.since(now));
        let drawn = Bounds::new(place + origin, gpui_kit::size(px(2.), bounds.size.height));
        window.paint_quad(fill(drawn, colour.opacity(seen)));
        if moving {
            window.request_animation_frame();
        } else if let Some(wait) = next {
            let editor = self.editor.downgrade();
            caret.wake = Some(cx.spawn(async move |cx| {
                cx.background_executor().timer(wait).await;
                let _ = editor.update(cx, |_, cx| cx.notify());
            }));
        }
    }
}

/// Go a part of the way that is left, frame after frame.
fn glide(editor: Entity<EditorState>, layer: Layer, last: Instant, window: &mut Window) {
    window.on_next_frame(move |window, cx| {
        let now = Instant::now();
        let left = layer.0.way.get();
        let part = 1. - (-(now.duration_since(last).as_secs_f64()) / GLIDE).exp();
        let step = if left.abs() < 1. { left } else { left * part };
        let moved = editor.update(cx, |editor, cx| {
            let before = editor.scroll_y_f64();
            editor.scroll_by_y_f64(step, cx);
            (editor.scroll_y_f64() - before).abs() > f64::EPSILON || step == 0.
        });
        let rest = left - step;
        // At an end of the text there is no way left.
        if rest == 0. || !moved {
            layer.0.way.set(0.);
            layer.0.gliding.set(false);
            return;
        }
        layer.0.way.set(rest);
        glide(editor, layer, now, window);
    });
}

/// Names of characters that have no shape, where they stand.
fn paint_control(
    editor: &Entity<EditorState>,
    font: &Font,
    size: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    let (ink, ground) = {
        let p = palette(cx);
        (hsla(p.bg), hsla(p.change))
    };
    let small = (size * 0.6).max(px(8.));
    for (place, name) in control_places(editor.read(cx)) {
        let run = TextRun {
            len: name.len(),
            font: font.clone(),
            color: ink,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let text = window.text_system();
        let shaped = text.shape_line(name.into(), small, &[run], None);
        let area = gpui_kit::size(shaped.width + px(4.), small * 1.3);
        window.paint_quad(fill(Bounds::new(place, area), ground).corner_radii(px(2.)));
        let inside = place + point(px(2.), px(0.));
        let _ = shaped.paint(inside, small * 1.3, TextAlign::Left, None, window, cx);
    }
}

fn control_places(editor: &EditorState) -> Vec<(Point<Pixels>, String)> {
    let rope = editor.text();
    let rows = editor.visible_row_range().unwrap_or_default();
    rows.take_while(|row| *row < rope.lines_len())
        .flat_map(|row| {
            let start = rope.line_start_offset(row);
            control_characters(&rope.slice_line(row).to_string())
                .into_iter()
                .map(move |(at, name)| (start + at, name))
        })
        .filter_map(|(at, name)| Some((editor.range_to_bounds(&(at..at))?.origin, name)))
        .collect()
}

/// The characters of a line that can't be seen, with what they are called.
fn control_characters(line: &str) -> Vec<(usize, String)> {
    const NAMES: [&str; 32] = [
        "NUL", "SOH", "STX", "ETX", "EOT", "ENQ", "ACK", "BEL", "BS", "TAB", "LF", "VT", "FF",
        "CR", "SO", "SI", "DLE", "DC1", "DC2", "DC3", "DC4", "NAK", "SYN", "ETB", "CAN", "EM",
        "SUB", "ESC", "FS", "GS", "RS", "US",
    ];
    line.char_indices()
        .filter(|(_, c)| !matches!(c, '\n' | '\r' | '\t'))
        .filter_map(|(at, c)| {
            let name = match c {
                '\0'..='\u{1f}' => NAMES[c as usize].to_string(),
                '\u{7f}' => "DEL".into(),
                // unslop-allow: the characters that are looked for
                '\u{200b}' => "ZWSP".into(),
                // unslop-allow: the characters that are looked for
                '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' => {
                    format!("U+{:04X}", c as u32)
                }
                // unslop-allow: the characters that are looked for
                '\u{feff}' => "BOM".into(),
                c if c.is_control() => format!("U+{:04X}", c as u32),
                _ => return None,
            };
            Some((at, name))
        })
        .collect()
}

/// The editor takes its colours from the theme when it is rendered. The same
/// ones are given to it again without the caret, which is drawn here.
fn hide_caret(editor: &Entity<EditorState>, cx: &mut App) {
    let theme = cx.theme();
    let style = InputEditorStyle {
        foreground: theme.foreground,
        muted_foreground: theme.muted_foreground,
        background: theme.background,
        border: theme.border,
        selection: theme.selection,
        caret: theme.caret.opacity(0.),
        diagnostics: DiagnosticColors::default(),
        highlight_styles: theme.highlight_theme.clone(),
        editor_invisible: theme.highlight_theme.style.editor_invisible,
        editor_active_line: theme.highlight_theme.style.editor_active_line,
        editor_gutter_background: theme.highlight_theme.style.editor_gutter_background,
        fold_icon_renderer: Some(Rc::new(|_, folded| {
            let name = if folded {
                "chevron-right"
            } else {
                "chevron-down"
            };
            // Without a context here, the colour is the one of the text around.
            div()
                .size(u(14.))
                .child(drawing(name, 14., Hsla::default().opacity(1.)))
                .into_any_element()
        })),
    };
    editor.update(cx, |editor, _| editor.set_editor_style(style));
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn the_caret_glides_to_its_place_and_jumps_over_long_ways() {
        let start = Instant::now();
        let mut caret = Caret::default();
        let line = px(20.);
        let first = point(px(10.), px(0.));
        assert_eq!(caret.glide(first, line, start).0, first);
        let next = point(px(50.), px(20.));
        let later = start + Duration::from_secs(1);
        assert_eq!(caret.glide(next, line, later), (first, true));
        let (half, moving) = caret.glide(next, line, later + MOVE / 2);
        assert!(moving && half.x > first.x && half.x < next.x);
        assert_eq!(caret.glide(next, line, later + MOVE), (next, false));
        let far = point(px(0.), px(900.));
        assert_eq!(caret.glide(far, line, later + MOVE * 2).0, far);
    }

    #[test]
    fn the_caret_fades_out_and_in_and_rests_when_nothing_happens() {
        assert_eq!(blink(Duration::ZERO), (1., Some(SHOWN)));
        let (fading, _) = blink(SHOWN + FADE / 2);
        assert!((fading - 0.5).abs() < 0.01);
        assert_eq!(blink(SHOWN + FADE).0, 0.);
        let (coming, _) = blink(SHOWN + FADE + HIDDEN + FADE / 2);
        assert!((coming - 0.5).abs() < 0.01);
        assert_eq!(blink(IDLE * 2), (1., None));
    }

    #[test]
    fn characters_without_a_shape_have_names() {
        // unslop-allow: the characters that are looked for
        let found = control_characters("a\tb\0\u{200b}\u{1b}\u{202e}\u{85}é\n");
        let names: Vec<&str> = found.iter().map(|(_, name)| name.as_str()).collect();
        assert_eq!(names, ["NUL", "ZWSP", "ESC", "U+202E", "U+0085"]);
        assert_eq!(found[0].0, 3);
        assert!(control_characters("plain\r\n").is_empty());
    }
}

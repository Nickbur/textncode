//! The two palettes of the visual passport and its radii.
//! Views read [`palette`]; no view writes a colour or a radius of its own.
//!
//! The palette is also written into the component library's theme, so its
//! editor, diff view, fields and tooltips follow it.

use crate::settings::{Appearance, Settings};
use crate::text::syntax::{DEPTHS, Role};
use gpui_kit::component::highlighter::{HighlightTheme, HighlightThemeStyle};
use gpui_kit::component::scroll::ScrollbarMode;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    App, FontFeatures, FontStyle, FontWeight, Global, HighlightStyle, Hsla, Pixels, Rems, Rgba,
    SharedString, UnderlineStyle, WindowAppearance, black, px, rems, rgb, white,
};
use std::cell::Cell;
use std::sync::{Arc, LazyLock};

/// Buttons, fields, tabs.
pub const CONTROL: Pixels = px(4.);
/// Menus, dialogs, notices.
pub const POPOVER: Pixels = px(6.);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// The editor and the tab it belongs to.
    pub bg: u32,
    /// The sidebar, bars above a text, menus and dialogs.
    pub panel: u32,
    /// The rail, the row of tabs, the status bar.
    pub deep: u32,
    pub title: u32,
    pub line: u32,
    pub text: u32,
    pub muted: u32,
    /// Live state only: the active section, the unsaved dot, the caret, the
    /// focus.
    pub accent: u32,
    /// The line on the active tab.
    pub tab: u32,
    /// The filled button of a form.
    pub button: u32,
    pub button_fg: u32,
    /// Counts on the rail.
    pub badge: u32,
    pub badge_fg: u32,
    pub add: u32,
    pub change: u32,
    pub remove: u32,
    pub select: u32,
    pub current: u32,
    pub input: u32,
    /// Guides of the indent and rulers.
    pub guide: u32,
    pub gutter: u32,
    syntax: Syntax,
}

/// The colours of code, one for each [`Role`].
#[derive(Clone, Copy, Debug, PartialEq)]
struct Syntax {
    text: u32,
    comment: u32,
    keyword: u32,
    operator: u32,
    tag: u32,
    function: u32,
    number: u32,
    string: u32,
    kind: u32,
    support: u32,
    own: u32,
    faint: u32,
    /// What a name stands for: a variable in a block, a key of an object.
    variable: u32,
    key: u32,
    /// `return`, `await`.
    flow: u32,
    /// `new`, `typeof`.
    word: u32,
    sign: u32,
    type_name: u32,
    /// The values and the selectors of CSS; code inside a text.
    value: u32,
    selector: u32,
    /// Keys of JSON, by their depth.
    keys: [u32; 9],
    brackets: [u32; DEPTHS as usize],
}

/// The colours of the owner's theme in VS Code, Adapta Nokto (spec CV38).
const DARK: Palette = Palette {
    bg: 0x29353B,
    panel: 0x243035,
    deep: 0x222D32,
    title: 0x2F343F,
    line: 0x37464E,
    text: 0xD3DAE3,
    muted: 0x9FB0B8,
    accent: 0x00BCD4,
    tab: 0x5294E2,
    button: 0x3B4E58,
    button_fg: 0xFFFFFF,
    badge: 0x00788A,
    badge_fg: 0xFFFFFF,
    add: 0x73C991,
    change: 0xE2C08D,
    remove: 0xF4848A,
    select: 0x17707E,
    current: 0x374248,
    input: 0x7B8D96,
    guide: 0x3F4E56,
    gutter: 0x77868E,
    syntax: Syntax {
        text: 0xEEFFFF,
        comment: 0x546E7A,
        keyword: 0xC792EA,
        operator: 0x89DDFF,
        tag: 0xF07178,
        function: 0x82AAFF,
        number: 0xF78C6C,
        string: 0xC3E88D,
        kind: 0xFFCB6B,
        support: 0xB2CCD6,
        own: 0xFF5370,
        faint: 0x65737E,
        variable: 0xCF6A4C,
        key: 0x9CDCFE,
        flow: 0x9B859D,
        word: 0x569CD6,
        sign: 0xD4D4D4,
        type_name: 0x4EC9B0,
        value: 0xCE9178,
        selector: 0xD7BA7D,
        keys: [
            0xC792EA, 0xFFCB6B, 0xF78C6C, 0xFF5370, 0xC17E70, 0x82AAFF, 0xF07178, 0xC792EA,
            0xC3E88D,
        ],
        brackets: [0xFFD700, 0xDA70D6, 0x179FFF],
    },
};

/// Its pair: the same blue-grey and cyan on a light ground, every hue dark
/// enough to be read there.
const LIGHT: Palette = Palette {
    bg: 0xF6F9FA,
    panel: 0xEBF0F2,
    deep: 0xE2E9EC,
    title: 0xE2E9EC,
    line: 0xCBD6DB,
    text: 0x1F2C32,
    muted: 0x52636B,
    accent: 0x00707F,
    tab: 0x2F6FB8,
    button: 0x2E4751,
    button_fg: 0xFFFFFF,
    badge: 0x00707F,
    badge_fg: 0xFFFFFF,
    add: 0x2B6E45,
    change: 0x7D5A12,
    remove: 0xB03038,
    select: 0xB5E2E8,
    current: 0xE9EFF1,
    input: 0x6F828B,
    guide: 0xD2DCE0,
    gutter: 0x6F828B,
    syntax: Syntax {
        text: 0x1F2C32,
        comment: 0x5E727B,
        keyword: 0x7B3FA0,
        operator: 0x006C80,
        tag: 0xB8323B,
        function: 0x2A5DB0,
        number: 0xA8481A,
        string: 0x3F7016,
        kind: 0x805A00,
        support: 0x45626D,
        own: 0xB8264A,
        faint: 0x5E727B,
        variable: 0xA34526,
        key: 0x1C6A96,
        flow: 0x7A5C7E,
        word: 0x2A66A8,
        sign: 0x45545C,
        type_name: 0x167360,
        value: 0x9C4F2C,
        selector: 0x7A5F16,
        keys: [
            0x7B3FA0, 0x805A00, 0xA8481A, 0xB8264A, 0x8A4E40, 0x2A5DB0, 0xB8323B, 0x7B3FA0,
            0x3F7016,
        ],
        brackets: [0x8A6500, 0x9B3597, 0x0F6AB4],
    },
};

/// What the editors need to know while they draw, where there is no context
/// to ask.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    palette: Palette,
    brackets: bool,
    trailing: bool,
    words: bool,
    colours: bool,
}

thread_local! {
    static LOOK: Cell<Look> = const {
        Cell::new(Look { palette: DARK, brackets: true, trailing: true, words: true, colours: true })
    };
}

/// The colours of code as they are now, for work beside the window.
pub fn look() -> Look {
    LOOK.get()
}

/// Whether colours in the code show what they look like.
pub fn shows_colours() -> bool {
    LOOK.get().colours
}

/// The first letter of a colour on that colour, readable on any.
pub fn swatch([red, green, blue, alpha]: [f32; 4]) -> HighlightStyle {
    let ground = Hsla::from(rgb(LOOK.get().palette.bg));
    let shown = Rgba {
        r: red,
        g: green,
        b: blue,
        a: alpha,
    };
    let over = ground.to_rgb().blend(shown);
    let bright = 0.299 * over.r + 0.587 * over.g + 0.114 * over.b;
    HighlightStyle {
        color: Some(if bright > 0.55 { black() } else { white() }),
        background_color: Some(over.into()),
        ..HighlightStyle::default()
    }
}

/// How a part of the code is drawn.
pub fn style_of(role: Role) -> HighlightStyle {
    LOOK.get().style_of(role)
}

impl Look {
    pub fn style_of(&self, role: Role) -> HighlightStyle {
        let s = &self.palette.syntax;
        let colour = match role {
            Role::Text => s.text,
            Role::Comment => s.comment,
            Role::Keyword | Role::Attribute => s.keyword,
            Role::Operator | Role::Escape => s.operator,
            Role::Tag | Role::Name | Role::Strong | Role::Emphasis => s.tag,
            Role::Function | Role::Link => s.function,
            Role::Number | Role::Address => s.number,
            Role::Quoted | Role::Added => s.string,
            Role::Type => s.kind,
            Role::Support => s.support,
            Role::Own | Role::Invalid | Role::Removed => s.own,
            Role::Faint => s.faint,
            Role::Variable => s.variable,
            Role::ObjectKey => s.key,
            Role::Flow => s.flow,
            Role::Word => s.word,
            Role::Sign => s.sign,
            Role::TypeName => s.type_name,
            Role::Value => s.value,
            Role::Selector => s.selector,
            Role::Key(depth) => s.keys[usize::from(depth) % s.keys.len()],
            Role::Bracket(depth) if self.brackets => {
                s.brackets[usize::from(depth) % s.brackets.len()]
            }
            Role::Bracket(_) => s.operator,
        };
        HighlightStyle {
            color: Some(hsla(colour)),
            font_style: matches!(role, Role::Comment | Role::Own | Role::Emphasis)
                .then_some(FontStyle::Italic),
            font_weight: (role == Role::Strong).then_some(FontWeight::BOLD),
            underline: (role == Role::Address).then(|| UnderlineStyle {
                thickness: px(1.),
                ..UnderlineStyle::default()
            }),
            ..HighlightStyle::default()
        }
    }
}

/// The ground under spaces at the end of a line, if they are marked.
pub fn trailing() -> Option<Hsla> {
    let look = LOOK.get();
    look.trailing
        .then(|| hsla(look.palette.remove).opacity(0.35))
}

/// How TODO and FIXME are drawn, if they are marked.
pub fn marked_word(urgent: bool) -> Option<HighlightStyle> {
    let look = LOOK.get();
    let p = look.palette;
    look.words.then(|| HighlightStyle {
        color: Some(hsla(p.bg)),
        background_color: Some(hsla(if urgent { p.remove } else { p.change })),
        ..HighlightStyle::default()
    })
}

impl Palette {
    /// Under the pointer.
    pub fn hover(&self) -> Hsla {
        hsla(self.text).opacity(0.06)
    }

    /// A chosen row, the active section of the rail.
    pub fn chosen(&self) -> Hsla {
        hsla(self.accent).opacity(0.16)
    }

    /// The colour of a lane of the history graph. The first belongs to the
    /// branch on top; the rest tell lanes next to each other apart.
    pub fn lane(&self, index: usize) -> Hsla {
        let s = &self.syntax;
        let lanes = [self.tab, s.keyword, s.number, s.string, s.kind, self.muted];
        hsla(lanes[index % lanes.len()])
    }
}

struct Current(Palette);

impl Global for Current {}

/// The palette in use.
pub fn palette(cx: &App) -> Palette {
    cx.try_global::<Current>().map_or(DARK, |current| current.0)
}

pub fn is_light(cx: &App) -> bool {
    palette(cx) == LIGHT
}

pub fn hsla(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// A size of the interface at 100%, in pixels; it follows the interface scale
/// of Settings.
pub fn u(size: f32) -> Rems {
    rems(size / 16.)
}

struct Mono(SharedString);

impl Global for Mono {}

/// The font of code: the first one of the settings that this computer has.
pub fn mono(cx: &App) -> SharedString {
    cx.try_global::<Mono>()
        .map_or_else(|| FALLBACK.into(), |mono| mono.0.clone())
}

const FALLBACK: &str = if cfg!(target_os = "macos") {
    "Menlo"
} else {
    "Consolas"
};

fn first_font(wanted: &str, cx: &App) -> SharedString {
    let there = cx.text_system().all_font_names();
    crate::settings::items(wanted)
        .map(|name| name.trim_matches(['\'', '"']))
        .find_map(|name| there.iter().find(|known| known.eq_ignore_ascii_case(name)))
        .map_or_else(|| FALLBACK.into(), |name| SharedString::from(name.clone()))
}

/// Digits of equal width in the system font, so changing numbers don't make
/// their neighbours jump.
pub fn tabular_numbers() -> FontFeatures {
    static TNUM: LazyLock<FontFeatures> =
        LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])));
    TNUM.clone()
}

fn system_is_dark(cx: &App) -> bool {
    matches!(
        cx.window_appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

/// Apply the theme, the scale and the size of the code from the settings.
pub fn apply(cx: &mut App, settings: &Settings) {
    let appearance: Appearance = settings.appearance;
    // The override goes first: `window_appearance` reports it.
    cx.set_window_appearance(appearance.forced_dark().map(|dark| {
        if dark {
            WindowAppearance::Dark
        } else {
            WindowAppearance::Light
        }
    }));
    let dark = appearance
        .forced_dark()
        .unwrap_or_else(|| system_is_dark(cx));
    let next = if dark { DARK } else { LIGHT };
    cx.set_global(Current(next));
    let mono = first_font(&settings.font, cx);
    cx.set_global(Mono(mono));
    LOOK.set(Look {
        palette: next,
        brackets: settings.bracket_colors,
        trailing: settings.mark_trailing,
        words: settings.mark_words,
        colours: settings.show_colors,
    });
    install(cx, dark, next, settings);
}

/// The mode is set first: changing it reloads that mode's registered theme,
/// which would overwrite colours written in the same update.
fn install(cx: &mut App, dark: bool, p: Palette, settings: &Settings) {
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Theme::change(mode, None, cx);
    let mono = mono(cx);
    let accent = hsla(p.accent);
    let scale = settings.scale;
    // The library multiplies the size of code by the scale of the interface;
    // the two are separate settings here.
    let code = px(settings.font_size as f32 / scale);
    let mut colours = (*HighlightTheme::default_dark()).clone();
    colours.name = "textncode".into();
    colours.appearance = mode;
    colours.style = surfaces(&p);
    Theme::update(cx, |theme| {
        let c = &mut theme.colors;
        c.background = hsla(p.bg);
        c.foreground = hsla(p.text);
        c.muted = hsla(p.panel);
        c.muted_foreground = hsla(p.muted);
        c.border = hsla(p.line);
        c.input = hsla(p.input);
        c.primary = hsla(p.button);
        c.primary_hover = hsla(p.button);
        c.primary_active = hsla(p.button);
        c.primary_foreground = hsla(p.button_fg);
        c.secondary = hsla(p.panel);
        c.secondary_hover = p.hover();
        c.secondary_active = p.chosen();
        c.secondary_foreground = hsla(p.text);
        c.accent = p.hover();
        c.accent_foreground = hsla(p.text);
        c.popover = hsla(p.panel);
        c.popover_foreground = hsla(p.text);
        c.list_hover = p.hover();
        c.caret = accent;
        c.selection = hsla(p.select);
        c.ring = accent;
        c.link = accent;
        c.link_hover = accent;
        c.scrollbar = hsla(p.bg).opacity(0.);
        c.scrollbar_thumb = hsla(p.muted).opacity(0.35);
        c.scrollbar_thumb_hover = hsla(p.muted).opacity(0.6);
        c.success = hsla(p.add);
        c.danger = hsla(p.remove);
        c.danger_hover = hsla(p.remove);
        c.danger_active = hsla(p.remove);
        c.warning = hsla(p.change);
        c.info = hsla(p.syntax.function);
        theme.highlight_theme = Arc::new(colours);
        theme.mono_font_family = mono;
        theme.mono_font_size = code;
        theme.font_size = px(16. * scale);
        theme.scrollbar_mode = ScrollbarMode::Hover;
        theme.radius = CONTROL;
        theme.radius_lg = POPOVER;
        theme.focus_ring = false;
    });
}

/// The colours of the library's editor besides the code, which this app paints
/// itself.
fn surfaces(p: &Palette) -> HighlightThemeStyle {
    serde_json::from_value(serde_json::json!({
        "editor.background": written(p.bg),
        "editor.foreground": written(p.syntax.text),
        "editor.active_line.background": written(p.current),
        "editor.line_number": written(p.gutter),
        "editor.active_line_number": written(p.text),
        "editor.invisible": written(p.guide),
        "editor.gutter.background": written(p.bg),
        // The editor underlines a name one can go to only when this is there.
        "syntax": { "link_text": {} },
    }))
    .expect("the names are the library's own")
}

fn written(hex: u32) -> String {
    format!("#{hex:06X}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG relative luminance of a `0xRRGGBB` colour.
    fn luminance(hex: u32) -> f64 {
        let channel = |shift: u32| {
            let c = f64::from((hex >> shift) & 0xFF) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    fn contrast(a: u32, b: u32) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn text_keeps_its_contrast_on_every_surface() {
        for p in [DARK, LIGHT] {
            for surface in [p.bg, p.panel, p.deep, p.title] {
                for (name, colour) in [
                    ("text", p.text),
                    ("muted", p.muted),
                    ("accent", p.accent),
                    ("add", p.add),
                    ("change", p.change),
                    ("remove", p.remove),
                ] {
                    let ratio = contrast(colour, surface);
                    assert!(ratio >= 4.5, "{name} on {surface:06X}: {ratio:.2}");
                }
                let input = contrast(p.input, surface);
                assert!(input >= 3., "input on {surface:06X}: {input:.2}");
            }
            assert!(contrast(p.button_fg, p.button) >= 4.5);
            assert!(contrast(p.badge_fg, p.badge) >= 4.5);
        }
    }

    #[test]
    fn code_is_readable() {
        // The dark colours are those of the theme they repeat, its red included.
        for (p, least) in [(DARK, 3.4), (LIGHT, 4.5)] {
            let s = p.syntax;
            let mut colours = vec![
                s.text,
                s.keyword,
                s.operator,
                s.tag,
                s.function,
                s.number,
                s.string,
                s.kind,
                s.support,
                s.own,
                s.variable,
                s.key,
                s.flow,
                s.word,
                s.sign,
                s.type_name,
                s.value,
                s.selector,
            ];
            colours.extend(s.keys);
            colours.extend(s.brackets);
            for colour in colours {
                let ratio = contrast(colour, p.bg);
                assert!(ratio >= least, "{colour:06X}: {ratio:.2}");
            }
        }
        // The dark theme keeps the pale comments of the theme it repeats.
        assert!(contrast(LIGHT.syntax.comment, LIGHT.bg) >= 4.5);
    }

    #[test]
    fn every_part_of_code_has_its_style() {
        let look = LOOK.get();
        assert_eq!(style_of(Role::Keyword).color, Some(hsla(0xC792EA)));
        assert_eq!(style_of(Role::Comment).font_style, Some(FontStyle::Italic));
        assert_eq!(style_of(Role::Strong).font_weight, Some(FontWeight::BOLD));
        assert!(style_of(Role::Address).underline.is_some());
        assert_eq!(style_of(Role::Key(1)).color, Some(hsla(0xFFCB6B)));
        assert_eq!(style_of(Role::Bracket(1)).color, Some(hsla(0xDA70D6)));
        assert!(trailing().is_some() && marked_word(true) != marked_word(false));
        LOOK.set(Look {
            brackets: false,
            trailing: false,
            words: false,
            ..look
        });
        assert_eq!(style_of(Role::Bracket(1)), style_of(Role::Operator));
        assert!(trailing().is_none() && marked_word(true).is_none());
        LOOK.set(look);
    }

    #[test]
    fn the_editor_has_the_surfaces_of_the_theme() {
        let style = surfaces(&DARK);
        assert_eq!(style.editor_active_line, Some(hsla(DARK.current)));
        assert_eq!(style.editor_background, Some(hsla(DARK.bg)));
    }

    #[test]
    fn neighbouring_lanes_differ() {
        for p in [DARK, LIGHT] {
            for index in 0..10 {
                assert_ne!(p.lane(index), p.lane(index + 1));
            }
        }
    }
}

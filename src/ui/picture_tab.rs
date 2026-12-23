//! Pictures in a tab and two versions of one beside each other (spec 5.4). They
//! are looked at here, not changed.

use super::Workbench;
use super::command::Cmd;
use super::controls::{chip, icon_button, text_button};
use super::tabs::Content;
use super::theme::{hsla, palette, tabular_numbers, u};
use crate::files::disk::Stamp;
use crate::files::name_of;
use crate::files::picture::{Kind, Picture};
use crate::text::language::{self, Language};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

/// Files above this size are not shown.
const MOST: u64 = 64 * 1024 * 1024;
const ZOOMS: [f32; 9] = [0.1, 0.25, 0.5, 1., 2., 4., 8., 16., 32.];
/// A square of the ground that shows through.
const SQUARE: f32 = 8.;
/// More squares than this only cost time.
const MOST_SQUARES: f32 = 6000.;

/// A picture on the screen.
#[derive(Clone)]
pub(crate) struct Shown {
    pub picture: Picture,
    image: Arc<Image>,
}

impl Shown {
    pub fn new(picture: Picture) -> Shown {
        let format = match picture.kind {
            Kind::Png => ImageFormat::Png,
            Kind::Jpeg => ImageFormat::Jpeg,
            Kind::Webp => ImageFormat::Webp,
            Kind::Gif => ImageFormat::Gif,
            Kind::Bmp => ImageFormat::Bmp,
            Kind::Tiff => ImageFormat::Tiff,
            Kind::Ico => ImageFormat::Ico,
            Kind::Svg => ImageFormat::Svg,
        };
        Shown {
            image: Arc::new(Image::from_bytes(format, (*picture.bytes).clone())),
            picture,
        }
    }
}

/// How large pictures are drawn: into the room there is, or by a factor.
#[derive(Clone)]
pub(crate) struct View {
    pub zoom: Option<f32>,
    /// The factor of the last frame.
    drawn: Rc<Cell<f32>>,
    /// The room, as it was with the last frame.
    room: Rc<Cell<Size<Pixels>>>,
    /// Holds what was decoded for as long as the tab is there.
    cache: Entity<RetainAllImageCache>,
}

impl View {
    pub fn new(cx: &mut App) -> View {
        View {
            zoom: None,
            drawn: Rc::new(Cell::new(1.)),
            room: Rc::default(),
            cache: RetainAllImageCache::new(cx),
        }
    }

    pub fn step(&mut self, larger: bool) {
        let now = self.drawn.get();
        self.zoom = if larger {
            ZOOMS.iter().find(|zoom| **zoom > now).copied()
        } else {
            ZOOMS.iter().rev().find(|zoom| **zoom < now).copied()
        }
        .or(self.zoom);
    }

    /// How large pictures are drawn. Small ones are not blown up to fill the
    /// room, and two versions get the same factor: which of them is larger can
    /// be seen.
    fn factor<'a>(&self, pictures: impl IntoIterator<Item = &'a Picture>, window: &Window) -> f32 {
        let dots = window.scale_factor();
        let room = self.room.get();
        let (across, down) = (f32::from(room.width) * dots, f32::from(room.height) * dots);
        let fitting = pictures.into_iter().map(|picture| {
            if across <= 0. || down <= 0. {
                return 1.;
            }
            (across / picture.width as f32).min(down / picture.height as f32)
        });
        let factor = self.zoom.unwrap_or_else(|| fitting.fold(1., f32::min));
        self.drawn.set(factor);
        factor
    }
}

pub(crate) struct PictureTab {
    pub path: PathBuf,
    /// The title of an old version, which is not what the file is now.
    pub version: Option<String>,
    shown: Result<Shown, &'static str>,
    pub view: View,
    pub focus: FocusHandle,
    stamp: Option<Stamp>,
    /// The text an SVG was drawn from.
    text: Option<String>,
}

impl PictureTab {
    pub fn title(&self) -> String {
        self.version.clone().unwrap_or_else(|| name_of(&self.path))
    }

    /// `None` for what is no picture.
    pub fn of_version(
        title: String,
        path: PathBuf,
        bytes: Vec<u8>,
        cx: &mut App,
    ) -> Option<PictureTab> {
        let kind = Kind::of(&path.to_string_lossy())?;
        Some(PictureTab {
            shown: Picture::read(kind, bytes).map(Shown::new),
            stamp: None,
            path,
            version: Some(title),
            view: View::new(cx),
            focus: cx.focus_handle(),
            text: None,
        })
    }

    #[cfg(test)]
    pub fn size(&self) -> Option<(u32, u32)> {
        let shown = self.shown.as_ref().ok()?;
        Some((shown.picture.width, shown.picture.height))
    }
}

fn read(path: &Path, text: Option<&str>) -> Result<Shown, &'static str> {
    let kind = Kind::of(&path.to_string_lossy()).ok_or("This is no picture")?;
    let bytes = match text {
        Some(text) => text.as_bytes().to_vec(),
        None => {
            if Stamp::of(path).is_some_and(|stamp| stamp.size > MOST) {
                return Err("This picture is too large to show");
            }
            std::fs::read(path).map_err(|_| "This picture can't be read")?
        }
    };
    Picture::read(kind, bytes).map(Shown::new)
}

/// A picture that is a text as well.
pub(super) fn is_svg(language: &Language) -> bool {
    language.name == "SVG"
}

pub(super) fn is_svg_file(path: &Path) -> bool {
    is_svg(language::of(Some(path), "", ""))
}

impl Workbench {
    pub(super) fn new_picture(&self, path: &Path, cx: &mut Context<Self>) -> PictureTab {
        let text = self.text_of_svg(path, cx);
        PictureTab {
            shown: read(path, text.as_deref()),
            stamp: Stamp::of(path),
            path: path.to_path_buf(),
            version: None,
            view: View::new(cx),
            focus: cx.focus_handle(),
            text,
        }
    }

    /// An SVG is drawn from its tab, saved or not.
    fn text_of_svg(&self, path: &Path, cx: &App) -> Option<String> {
        let open = self
            .text_tabs()
            .find(|text| text.path.as_deref() == Some(path));
        open.map(|text| text.text(cx))
    }

    /// Draw the pictures again whose files or texts have changed.
    pub(super) fn refresh_pictures(&mut self, cx: &mut Context<Self>) {
        let changed: Vec<(u64, PathBuf, Option<Stamp>, Option<String>)> = self
            .tabs()
            .filter_map(|tab| {
                let Content::Picture(picture) = &tab.content else {
                    return None;
                };
                if picture.version.is_some() {
                    return None;
                }
                let (now, text) = (
                    Stamp::of(&picture.path),
                    self.text_of_svg(&picture.path, cx),
                );
                // One that is gone stays on the screen until the tab is closed.
                let is_other = now.is_some() && (now != picture.stamp || text != picture.text);
                is_other.then(|| (tab.id, picture.path.clone(), now, text))
            })
            .collect();
        for (id, path, stamp, text) in changed {
            if let Some(Content::Picture(tab)) = self.tab_mut(id).map(|tab| &mut tab.content) {
                tab.shown = read(&path, text.as_deref());
                tab.stamp = stamp;
                tab.text = text;
                cx.notify();
            }
        }
    }

    /// The zoom of the pictures in front; `false` when there are none.
    pub(super) fn zoom_pictures(
        &mut self,
        change: impl FnOnce(&mut View),
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let view = match &mut tab.content {
            Content::Picture(picture) => Some(&mut picture.view),
            _ => tab
                .diff_mut()
                .filter(|diff| diff.shows_pictures())
                .map(|diff| &mut diff.view),
        };
        let has_view = view.is_some();
        if let Some(view) = view {
            change(view);
            cx.notify();
        }
        has_view
    }

    // Drawing

    pub(super) fn picture_view(&self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(Content::Picture(tab)) = self.tab(id).map(|tab| &tab.content) else {
            return div();
        };
        let p = palette(cx);
        let said = match &tab.shown {
            Ok(shown) => shown.picture.said(),
            Err(why) => (*why).to_string(),
        };
        let shown = tab.shown.as_ref().ok();
        let factor = tab.view.factor(shown.map(|shown| &shown.picture), window);
        let path = tab.path.clone();
        let bar = div()
            .min_h(u(38.))
            .px(u(12.))
            .flex()
            .flex_none()
            .items_center()
            .gap(u(8.))
            .border_b_1()
            .border_color(hsla(p.line))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .debug_selector(|| "picture.said".into())
                    .font_features(tabular_numbers())
                    .text_color(hsla(p.muted))
                    .child(said),
            )
            .children(tab.shown.is_ok().then(|| zoom_controls(&tab.view, cx)))
            .when(is_svg_file(&tab.path), |bar| {
                bar.child(text_button("Open the text", cx).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.open(&path, false, window, cx);
                    },
                )))
            });
        let body = match &tab.shown {
            Ok(shown) => framed(shown, &tab.view, factor, "picture", window, cx).into_any_element(),
            Err(_) => div().flex_1().into_any_element(),
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .track_focus(&tab.focus)
            .child(bar)
            .child(body)
    }

    /// Two versions beside each other, or one over the other.
    pub(super) fn pictures_view(
        &self,
        sides: &[Option<Shown>; 2],
        view: &View,
        stacked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let there = sides.iter().flatten().map(|shown| &shown.picture);
        let factor = view.factor(there, window);
        let titles = match sides {
            [None, _] => ["Not there yet", "New"],
            [_, None] => ["Deleted", "Not there any more"],
            _ => ["Before", "After"],
        };
        let side = |index: usize, window: &mut Window, cx: &mut Context<Self>| {
            let shown = &sides[index];
            let said = shown.as_ref().map(|shown| shown.picture.said());
            let name = if index == 0 {
                "picture.before"
            } else {
                "picture.after"
            };
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .h(u(26.))
                        .px(u(12.))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(u(8.))
                        .font_features(tabular_numbers())
                        .child(titles[index])
                        .children(said.map(|said| {
                            div()
                                .min_w_0()
                                .truncate()
                                .debug_selector(move || format!("{name}.said"))
                                .text_color(hsla(p.muted))
                                .child(said)
                        })),
                )
                .children(
                    shown
                        .as_ref()
                        .map(|shown| framed(shown, view, factor, name, window, cx)),
                )
        };
        let (before, after) = (side(0, window, cx), side(1, window, cx));
        let edge = div().flex_none().bg(hsla(p.line));
        let area = div().flex_1().min_h_0().flex();
        if stacked {
            area.flex_col()
                .child(before)
                .child(edge.h(px(1.)).w_full())
                .child(after)
        } else {
            area.child(before)
                .child(edge.w(px(1.)).h_full())
                .child(after)
        }
    }
}

/// "fit", smaller, the factor of the last frame, larger.
pub(super) fn zoom_controls(view: &View, cx: &mut Context<Workbench>) -> Div {
    let p = palette(cx);
    let act = |change: fn(&mut View)| {
        cx.listener(move |this: &mut Workbench, _: &ClickEvent, _, cx| {
            this.zoom_pictures(change, cx);
        })
    };
    let said = format!("{}%", (view.drawn.get() * 100.).round());
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(4.))
        .child(
            chip(
                "picture.fit",
                "fit",
                "As much of it as there is room for",
                view.zoom.is_none(),
                cx,
            )
            .on_click(act(|view| view.zoom = None)),
        )
        .child(
            icon_button(
                "picture.smaller",
                "minus",
                Cmd::ZoomOut.hint_as("Smaller"),
                cx,
            )
            .on_click(act(|view| view.step(false))),
        )
        .child(
            div()
                .id("picture.zoom")
                .debug_selector(|| "picture.zoom".into())
                .w(u(40.))
                .text_center()
                .font_features(tabular_numbers())
                .text_color(hsla(p.muted))
                .cursor_pointer()
                .hover(move |style| style.text_color(hsla(p.text)))
                .tooltip(super::controls::hint(
                    "A dot of the picture is a dot of the screen",
                ))
                .on_click(act(|view| view.zoom = Some(1.)))
                .child(said),
        )
        .child(
            icon_button("picture.larger", "plus", Cmd::ZoomIn.hint_as("Larger"), cx)
                .on_click(act(|view| view.step(true))),
        )
}

/// A picture in the middle of its room, on squares where it can be seen
/// through. It scrolls when it is larger than the room.
fn framed(
    shown: &Shown,
    view: &View,
    factor: f32,
    name: &'static str,
    window: &mut Window,
    cx: &mut Context<Workbench>,
) -> Stateful<Div> {
    let p = palette(cx);
    let dots = window.scale_factor();
    let (width, height) = (
        (shown.picture.width as f32 / dots * factor).max(1.),
        (shown.picture.height as f32 / dots * factor).max(1.),
    );
    let (room, weak) = (view.room.clone(), cx.weak_entity());
    let measure = canvas(
        move |bounds, _, cx| {
            if room.replace(bounds.size) != bounds.size {
                // The size goes by the room, which was another one until now.
                let weak = weak.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |_, cx| cx.notify());
                });
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset(u(16.));
    let square = SQUARE.max((width * height / MOST_SQUARES).sqrt());
    let (light, dark) = (hsla(p.panel), hsla(p.line));
    let ground = canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            window.paint_quad(fill(bounds, light));
            let (across, down) = (
                (width / square).ceil() as usize,
                (height / square).ceil() as usize,
            );
            for row in 0..down {
                for column in (row % 2..across).step_by(2) {
                    let corner =
                        bounds.origin + point(px(column as f32 * square), px(row as f32 * square));
                    let tile = Bounds::new(corner, size(px(square), px(square)));
                    window.paint_quad(fill(tile.intersect(&bounds), dark));
                }
            }
        },
    )
    .absolute()
    .size_full();
    div()
        .image_cache(view.cache.clone())
        .id(name)
        .debug_selector(move || name.into())
        .flex_1()
        .min_h_0()
        .relative()
        .overflow_scroll()
        .child(measure)
        .child(
            div()
                .min_w_full()
                .min_h_full()
                .p(u(16.))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .relative()
                        .flex_none()
                        .w(px(width))
                        .h(px(height))
                        .child(ground)
                        .child(
                            img(ImageSource::Image(shown.image.clone()))
                                .absolute()
                                .size_full(),
                        ),
                ),
        )
}

/// Whether a file is opened as a picture. An SVG is text.
pub(super) fn is_picture(path: &Path) -> bool {
    Kind::of(&path.to_string_lossy()).is_some_and(|kind| kind != Kind::Svg)
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn pictures_are_told_from_texts() {
        assert!(is_picture(Path::new("a/b.png")));
        assert!(!is_picture(Path::new("a/b.svg")), "that is text");
        assert!(!is_picture(Path::new("a/b.rs")));
        assert!(is_svg_file(Path::new("b.svg")) && !is_svg_file(Path::new("b.png")));
    }
}

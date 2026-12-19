//! Where a window stood and where it comes back (spec 11). Screens come and go
//! between two runs, so a place is taken only when it can still be reached.

use crate::session::{Fills, Frame};
use gpui_kit::*;

/// So much of the title bar has to be on a screen for the window to be moved.
const REACH: (f32, f32) = (120., 24.);
/// A new window stands a little beside the one it was opened from.
const ASIDE: Pixels = px(28.);

pub(super) fn frame_of(window: &Window) -> Frame {
    let (bounds, fills) = match window.window_bounds() {
        WindowBounds::Windowed(bounds) => (bounds, Fills::Nothing),
        WindowBounds::Maximized(bounds) => (bounds, Fills::Desktop),
        WindowBounds::Fullscreen(bounds) => (bounds, Fills::Screen),
    };
    Frame {
        x: bounds.origin.x.into(),
        y: bounds.origin.y.into(),
        width: bounds.size.width.into(),
        height: bounds.size.height.into(),
        fills,
    }
}

/// The place for a window: where it stood, beside the window in front, or in
/// the middle of the screen.
pub(super) fn place(kept: Option<Frame>, standard: Size<Pixels>, cx: &App) -> WindowBounds {
    let screens: Vec<Bounds<Pixels>> = cx.displays().iter().map(|screen| screen.bounds()).collect();
    kept.and_then(|frame| back(frame, &screens))
        .unwrap_or_else(|| WindowBounds::centered(None, standard, cx))
}

/// The frame as GPUI takes it, if some screen still shows its title bar.
fn back(frame: Frame, screens: &[Bounds<Pixels>]) -> Option<WindowBounds> {
    let bounds = Bounds::new(
        point(px(frame.x), px(frame.y)),
        size(px(frame.width), px(frame.height)),
    );
    let title = Bounds::new(bounds.origin, size(bounds.size.width, px(34.)));
    let seen = screens.iter().any(|screen| {
        let part = title.intersect(screen);
        part.size.width >= px(REACH.0) && part.size.height >= px(REACH.1)
    });
    // A test or a broken file can hold anything.
    let sound = frame.width >= 300. && frame.height >= 200.;
    (seen && sound).then_some(match frame.fills {
        Fills::Nothing => WindowBounds::Windowed(bounds),
        Fills::Desktop => WindowBounds::Maximized(bounds),
        Fills::Screen => WindowBounds::Fullscreen(bounds),
    })
}

/// The frame of a window that is opened from this one.
pub(super) fn beside(frame: Frame) -> Frame {
    let aside = f32::from(ASIDE);
    Frame {
        x: frame.x + aside,
        y: frame.y + aside,
        fills: Fills::Nothing,
        ..frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    const FRAME: Frame = Frame {
        x: 100.,
        y: 50.,
        width: 1000.,
        height: 700.,
        fills: Fills::Nothing,
    };

    fn screen(x: f32, width: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(0.)), size(px(width), px(1080.)))
    }

    #[test]
    fn a_window_comes_back_where_a_screen_still_is() {
        let left = [screen(0., 1920.)];
        let at = |frame: Frame| back(frame, &left).map(|bounds| bounds.get_bounds().origin.x);
        assert_eq!(at(FRAME), Some(px(100.)));
        // The second screen is gone, or all but a strip of the window is off.
        assert_eq!(at(Frame { x: 2500., ..FRAME }), None);
        assert_eq!(at(Frame { x: 1900., ..FRAME }), None);
        assert_eq!(at(Frame { y: -300., ..FRAME }), None);
        assert_eq!(at(Frame { width: 0., ..FRAME }), None);
        let both = [screen(0., 1920.), screen(1920., 1280.)];
        assert!(back(Frame { x: 2500., ..FRAME }, &both).is_some());
    }

    #[test]
    fn a_filled_screen_is_filled_again_and_a_new_window_stands_aside() {
        let screens = [screen(0., 1920.)];
        let filled = Frame {
            fills: Fills::Desktop,
            ..FRAME
        };
        let bounds = back(filled, &screens);
        assert!(matches!(bounds, Some(WindowBounds::Maximized(_))));
        let next = beside(filled);
        assert_eq!((next.x, next.y, next.fills), (128., 78., Fills::Nothing));
    }
}

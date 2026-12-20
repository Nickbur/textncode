//! Where the window used last stands (spec 2.1). The next window opens there,
//! or a little beside it as long as it is open.

use super::{config, receiving};
use crate::window_frame::{Fills, Frame};
use gpui_kit::*;
use std::path::PathBuf;

/// A new window stands so much beside the one it was opened from.
const ASIDE: f32 = 28.;

#[derive(Default)]
struct Last {
    frame: Option<Frame>,
    /// As the file has it.
    written: Option<Frame>,
}

impl Global for Last {}

fn path(cx: &App) -> PathBuf {
    crate::config::window_path(&config::shared(cx).read(cx).data)
}

/// Read where the last window of the run before was.
pub(super) fn install(cx: &mut App) {
    let frame = std::fs::read_to_string(path(cx))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok());
    cx.set_global(Last {
        frame,
        written: frame,
    });
}

pub(super) fn used(frame: Option<Frame>, cx: &mut App) {
    if frame.is_some() {
        cx.default_global::<Last>().frame = frame;
    }
}

/// Write it down, if it is another place than before.
pub(super) fn write(cx: &mut App) {
    let path = path(cx);
    let last = cx.default_global::<Last>();
    let Some(frame) = last.frame.filter(|_| last.frame != last.written) else {
        return;
    };
    last.written = last.frame;
    let text = serde_json::to_string(&frame).expect("a frame is plain numbers");
    if let Err(e) = std::fs::write(&path, text) {
        log::warn!("the place of the window can't be kept: {e}");
    }
}

/// The place for a window that has none of its own.
pub(super) fn next(cx: &App) -> Option<Frame> {
    let frame = cx.try_global::<Last>()?.frame?;
    Some(if receiving::count(cx) == 0 {
        frame
    } else {
        beside(frame)
    })
}

/// The place for a small window: over the middle of the one used last.
pub(super) fn over(size: Size<Pixels>, cx: &App) -> Option<Frame> {
    let frame = cx.try_global::<Last>()?.frame?;
    let (width, height) = (f32::from(size.width), f32::from(size.height));
    Some(Frame {
        x: frame.x + (frame.width - width) / 2.,
        y: frame.y + (frame.height - height) / 2.,
        width,
        height,
        fills: Fills::Nothing,
        ..frame
    })
}

/// The frame of a window that is opened from this one.
pub(super) fn beside(frame: Frame) -> Frame {
    Frame {
        x: frame.x + ASIDE,
        y: frame.y + ASIDE,
        fills: Fills::Nothing,
        ..frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn a_new_window_stands_aside_and_a_small_one_in_the_middle() {
        let app = TestAppContext::single();
        app.update(|cx| {
            assert_eq!(next(cx), None);
            let last = Frame {
                x: 100.,
                y: 50.,
                width: 1000.,
                height: 700.,
                fills: Fills::Desktop,
                monitor: Some(2),
            };
            used(Some(last), cx);
            used(None, cx);
            assert_eq!(next(cx), Some(last), "no window is open: the same place");
            let aside = beside(last);
            assert_eq!((aside.x, aside.y, aside.fills), (128., 78., Fills::Nothing));
            let small = over(size(px(600.), px(500.)), cx).unwrap();
            assert_eq!((small.x, small.y, small.monitor), (300., 150., Some(2)));
            assert_eq!((small.width, small.fills), (600., Fills::Nothing));
        });
    }
}

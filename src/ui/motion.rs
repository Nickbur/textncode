//! Motion (passport "Motion"): what moves to show that work goes on, and how
//! it follows the system.
//!
//! With "Reduce motion" on in macOS, or "Animation effects" off in Windows,
//! every animation stands at its end, a turning icon stands still and nothing
//! glides. The system is asked at the start and again whenever a window comes
//! to the front, so a change shows without a restart.

use super::Workbench;
use super::controls::drawing;
use super::theme::{hsla, palette, u};
use gpui_kit::{
    Animation, AnimationElement, AnimationExt as _, AnyElement, App, Context, Div, ElementId,
    Global, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Styled, Svg,
    Transformation, Window, div, ease_out_quint, percentage, px,
};
use std::cell::RefCell;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Duration;

/// One turn of an icon that shows work.
pub(super) const TURN: Duration = Duration::from_millis(1000);
/// How long a panel takes to come in: short enough to never wait for. Rows
/// that a fold opens fade in as long.
pub(super) const APPEAR: Duration = Duration::from_millis(120);
/// How long the arrow of a fold takes to turn.
pub(super) const FOLD: Duration = Duration::from_millis(100);
/// How far a panel comes from, towards what opened it.
const COME: f32 = 4.;

/// A place that opens or closes in the layout, such as a tab or the sidebar.
pub(super) fn grow() -> Animation {
    Animation::new(APPEAR).with_easing(ease_out_quint())
}

/// Where a panel comes from: the side of what opened it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum From {
    /// From above: the palette, a list under the caret, the find bar.
    Above,
    /// From below: notices, a list over the caret.
    Below,
    /// In its place: a dialog, which comes from no button.
    Here,
}

/// A panel fades in and moves the last few pixels into its place. Under
/// reduced motion GPUI draws it at its end at once.
pub(super) fn appear<E>(panel: E, id: impl Into<ElementId>, from: From) -> AnimationElement<E>
where
    E: IntoElement + Styled + 'static,
{
    let animation = Animation::new(APPEAR).with_easing(ease_out_quint());
    panel.with_animation(id, animation, move |panel, done| {
        let left = COME * (1. - done);
        let panel = panel.opacity(done);
        match from {
            From::Above => panel.mt(px(-left)),
            // A panel that hangs by its lower edge moves by the space under it.
            From::Below => panel.mb(px(-left)),
            From::Here => panel,
        }
    })
}

/// The arrow of a fold: it points right while the fold is closed and down
/// while it is open, and turns between the two when the fold opens or closes
/// in sight. It remembers how it was drawn, so a row that scrolls into view
/// stands still.
#[derive(IntoElement)]
pub(super) struct FoldArrow {
    icon: Svg,
    open: bool,
}

impl FoldArrow {
    pub fn new(icon: Svg, open: bool) -> FoldArrow {
        FoldArrow { icon, open }
    }
}

impl RenderOnce for FoldArrow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let open = self.open;
        let seen = window.use_keyed_state("fold-arrow", cx, |_, _| (open, 0_usize));
        let (was, mut turns) = *seen.read(cx);
        if was != open {
            turns += 1;
            seen.update(cx, |seen, _| *seen = (open, turns));
        }
        let at = |part: f32| Transformation::rotate(percentage(part / 4.));
        if turns == 0 {
            let still = if open { 1. } else { 0. };
            return self.icon.with_transformation(at(still)).into_any_element();
        }
        let animation = Animation::new(FOLD).with_easing(ease_out_quint());
        self.icon
            .with_animation(("fold-turn", turns), animation, move |icon, done| {
                let part = if open { done } else { 1. - done };
                icon.with_transformation(at(part))
            })
            .into_any_element()
    }
}

/// An icon that turns while `turns`: the sync button while git talks to the
/// server, as in VS Code.
pub(super) fn turning(icon: Svg, id: &'static str, turns: bool) -> AnyElement {
    if !turns {
        return icon.into_any_element();
    }
    let icon = icon.with_animation(id, Animation::new(TURN).repeat(), |icon, turned| {
        icon.with_transformation(Transformation::rotate(percentage(turned)))
    });
    div()
        .flex_none()
        .debug_selector(move || id.into())
        .child(icon)
        .into_any_element()
}

/// A ring whose arc turns while git works, beside the words of the status
/// bar. Under reduced motion the arc stands still.
pub(super) fn ring(size: f32, cx: &App) -> Div {
    let p = palette(cx);
    let arc = drawing("ring-arc", size, hsla(p.accent));
    let arc = arc.with_animation("ring", Animation::new(TURN).repeat(), |arc, turned| {
        arc.with_transformation(Transformation::rotate(percentage(turned)))
    });
    div()
        .debug_selector(|| "working-ring".into())
        .relative()
        .size(u(size))
        .flex_none()
        .child(drawing("ring", size, hsla(p.line)))
        .child(div().absolute().top_0().left_0().child(arc))
}

/// A row that came into a list just now fades in.
pub(super) fn fade_in<E>(row: E, number: u64) -> AnimationElement<E>
where
    E: IntoElement + Styled + 'static,
{
    let animation = Animation::new(APPEAR).with_easing(ease_out_quint());
    row.with_animation(("fresh", number), animation, |row, done| row.opacity(done))
}

/// The rows of a list that came since it was drawn last, such as those a
/// fold opened: they fade in. A list shown for the first time has nothing
/// new: it doesn't come in row by row.
#[derive(Debug)]
pub(super) struct Fresh<K> {
    known: HashSet<K>,
    fresh: HashSet<K>,
    /// Names the animations of one change.
    number: u64,
}

impl<K> Default for Fresh<K> {
    fn default() -> Self {
        Fresh {
            known: HashSet::new(),
            fresh: HashSet::new(),
            number: 0,
        }
    }
}

/// A short name for a row of a list, for [`Fresh`].
pub(super) fn key(of: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    of.hash(&mut hasher);
    hasher.finish()
}

impl<K: Clone + Eq + Hash> Fresh<K> {
    /// Take the rows as they are now. The number of the change when some came:
    /// the caller forgets them with [`Fresh::settle`] once they have been shown.
    pub fn take(&mut self, rows: impl IntoIterator<Item = K>) -> Option<u64> {
        let now: HashSet<K> = rows.into_iter().collect();
        let first = self.known.is_empty();
        let came: HashSet<K> = now.difference(&self.known).cloned().collect();
        self.known = now;
        if first || came.is_empty() {
            return None;
        }
        self.number += 1;
        self.fresh = came;
        Some(self.number)
    }

    /// Under reduced motion nothing is new, and when motion comes back the
    /// list is seen as for the first time.
    fn forget(&mut self) {
        if !self.known.is_empty() {
            *self = Fresh::default();
        }
    }

    /// The change has been shown: what is drawn again later stands still.
    pub fn settle(&mut self, number: u64) {
        if self.number == number {
            self.fresh.clear();
        }
    }

    /// The number of the change that brought this row.
    pub fn of(&self, key: &K) -> Option<u64> {
        self.fresh.contains(key).then_some(self.number)
    }
}

/// The new rows of a list, kept where the list is drawn from `&self`.
pub(super) type FreshRows = RefCell<Fresh<u64>>;

impl Workbench {
    /// Take the rows of a list as they are drawn now, and forget the new ones
    /// once they have been shown. `fresh` finds the list again then.
    pub(super) fn take_rows(
        &self,
        fresh: impl Fn(&Workbench) -> Option<&FreshRows> + 'static,
        rows: impl IntoIterator<Item = u64>,
        cx: &mut Context<Self>,
    ) {
        let Some(list) = fresh(self) else {
            return;
        };
        if cx.reduce_motion() {
            list.borrow_mut().forget();
            return;
        }
        let Some(number) = list.borrow_mut().take(rows) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(APPEAR).await;
            let _ = this.update(cx, |this, _| {
                if let Some(list) = fresh(this) {
                    list.borrow_mut().settle(number);
                }
            });
        })
        .detach();
    }
}

/// A row that faded in just now when it is one of the new rows of `fresh`.
pub(super) fn fresh_row<E>(row: E, key: u64, fresh: Option<&FreshRows>) -> AnyElement
where
    E: IntoElement + Styled + 'static,
{
    match fresh.and_then(|fresh| fresh.borrow().of(&key)) {
        Some(number) => fade_in(row, number).into_any_element(),
        None => row.into_any_element(),
    }
}

/// Present when the program follows the system's choice: the window tests
/// set the motion of their own.
struct FollowSystem;

impl Global for FollowSystem {}

/// Follows the system's choice from now on, at the start of the program.
pub fn follow_system(cx: &mut App) {
    cx.set_global(FollowSystem);
    follow(cx);
}

/// Asks the system again, when the program follows it.
pub(super) fn follow(cx: &mut App) {
    if cx.has_global::<FollowSystem>() {
        cx.set_reduce_motion(system_reduces_motion());
    }
}

#[cfg(target_os = "macos")]
fn system_reduces_motion() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

#[cfg(windows)]
fn system_reduces_motion() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };
    let mut animated: windows_sys::core::BOOL = 1;
    // SAFETY: the call only writes the one BOOL it is given.
    let told = unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut animated).cast(), 0)
    };
    told != 0 && animated == 0
}

#[cfg(not(any(target_os = "macos", windows)))]
fn system_reduces_motion() -> bool {
    false
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's own `test` attribute would come with it.
    use super::{FollowSystem, Fresh, follow, follow_system, system_reduces_motion};
    use gpui_kit::TestAppContext;

    #[test]
    fn rows_that_come_fade_in_until_they_have_been_shown() {
        let mut fresh = Fresh::default();
        // Shown the first time, nothing is new.
        assert_eq!(fresh.take(["src", "a.rs"]), None);
        assert_eq!(fresh.take(["src", "a.rs"]), None);
        let number = fresh.take(["src", "src/b.rs", "a.rs"]).unwrap();
        assert_eq!(
            (fresh.of(&"src/b.rs"), fresh.of(&"a.rs")),
            (Some(number), None)
        );
        // Drawn again before it settles, the row still fades in.
        assert_eq!(fresh.take(["src", "src/b.rs", "a.rs"]), None);
        assert_eq!(fresh.of(&"src/b.rs"), Some(number));
        fresh.settle(number - 1);
        assert_eq!(fresh.of(&"src/b.rs"), Some(number), "an older change");
        fresh.settle(number);
        assert_eq!(fresh.of(&"src/b.rs"), None);
        assert_eq!(
            fresh.take(["src", "a.rs"]),
            None,
            "rows that went are no news"
        );
        fresh.forget();
        assert_eq!(
            fresh.take(["src", "c.rs"]),
            None,
            "seen anew after reduced motion"
        );
    }

    #[test]
    fn the_program_takes_the_systems_choice_and_tests_keep_their_own() {
        let app = TestAppContext::single();
        app.update(|cx| {
            cx.set_reduce_motion(true);
            // Not following the system, the window tests keep what they set.
            follow(cx);
            assert!(cx.reduce_motion());
            follow_system(cx);
            assert!(cx.has_global::<FollowSystem>());
            assert_eq!(cx.reduce_motion(), system_reduces_motion());
        });
    }
}

//! SebChat-caliber zero-ghosting spring motion tokens & transitions for GoodMorning.
//!
//! All transitions prefer solid 100%-opacity directional entrances with instant swap-out so
//! routes, tabs, and inline banners never cross-fade ghost over each other, and every helper
//! degrades cleanly to instant transitions when `prefers_reduced_motion` is enabled.

use rune::{Curve, Easing, Effect, Spring, SpringPair, Transition, Vec2};

/// Smooth critically-damped entrance & hover spring (0.22s, zero bounce).
pub const SNAP: Spring = Spring::new(0.22, 0.0);
/// Crisp exit spring (0.14s, zero bounce).
pub const SNAP_EXIT: Spring = Spring::new(0.14, 0.0);
/// Gentle upward pop spring for drawers, modals, and toasts (0.24s, subtle 0.06 bounce).
pub const POP: Spring = Spring::new(0.24, 0.06);
/// Fluid tab / switch / segmented control glide spring (0.20s, subtle 0.05 bounce).
pub const SWITCH: Spring = Spring::new(0.20, 0.05);
/// Calm surface settle spring without overshoot (0.26s, zero bounce).
pub const SETTLE: Spring = Spring::new(0.26, 0.0);

/// Fast ease-out press-down tween for tactile keycap travel (55ms).
pub const PRESS_DOWN: Curve = Curve::tween(0.055, Easing::EASE_OUT);
/// Smooth editorial enter tween (240ms).
pub const ENTER_TWEEN: Curve = Curve::tween(0.24, Easing::ENTER);
/// Smooth exit tween for drawers and overlays (180ms).
pub const EXIT_TWEEN: Curve = Curve::tween(0.18, Easing::EXIT);
/// Hover hint enter tween (100ms).
pub const HINT_ENTER_TWEEN: Curve = Curve::tween(0.10, Easing::ENTER);
/// Hover hint exit tween (70ms).
pub const HINT_EXIT_TWEEN: Curve = Curve::tween(0.07, Easing::EXIT);
/// Instant zero-duration curve used when `prefers_reduced_motion` is active.
pub const INSTANT_TWEEN: Curve = Curve::Instant;

/// Directional slide vector for [`screen_enter`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SlideDirection {
    /// Slide in from the right (forward navigation).
    Left,
    /// Slide in from the left (back navigation).
    Right,
    /// Slide up slightly from below (default tab / vertical reveal).
    #[default]
    Up,
    /// Slide down slightly from above.
    Down,
    /// Pure instant swap without spatial offset.
    None,
}

impl SlideDirection {
    /// Returns the starting `(dx, dy)` offset in logical points.
    pub const fn offset(self) -> (f32, f32) {
        match self {
            Self::Left => (28.0, 0.0),
            Self::Right => (-28.0, 0.0),
            Self::Up => (0.0, 16.0),
            Self::Down => (0.0, -16.0),
            Self::None => (0.0, 0.0),
        }
    }
}

/// Solid 100%-opacity directional slide-in with instant swap-out so screens and tabs never
/// cross-fade ghost over each other. Returns [`Transition::none`] when `reduced_motion` is true.
pub fn screen_enter(dir: SlideDirection, reduced_motion: bool) -> Transition {
    let (dx, dy) = dir.offset();
    screen_enter_xy(dx, dy, reduced_motion)
}

/// Like [`screen_enter`], accepting explicit `(dx, dy)` starting offsets in logical points.
pub fn screen_enter_xy(dx: f32, dy: f32, reduced_motion: bool) -> Transition {
    if reduced_motion || (dx.abs() < f32::EPSILON && dy.abs() < f32::EPSILON) {
        return Transition::none();
    }
    Transition::asymmetric(
        Transition::offset(dx, dy).springs(SpringPair::new(SNAP, Spring::NONE)),
        Transition::none(),
    )
}

/// Brisk upward spring-pop for floating Quick Chat, Activity drawer, and mobile pickers.
/// Returns [`Transition::none`] when `reduced_motion` is true.
pub fn drawer_rise(reduced_motion: bool) -> Transition {
    if reduced_motion {
        return Transition::none();
    }
    Transition::offset(0.0, 18.0)
        .fade_last(0.06)
        .springs(SpringPair::new(POP, SNAP_EXIT))
}

/// Clean solid-opacity inline entrance with instant swap-out for banners, confirmation strips,
/// collapsible sections, and progressive briefing sections.
/// Returns [`Transition::none`] when `reduced_motion` is true.
pub fn inline_reveal(reduced_motion: bool) -> Transition {
    inline_reveal_dy(8.0, reduced_motion)
}

/// Like [`inline_reveal`], with a custom vertical travel `dy` in logical points.
pub fn inline_reveal_dy(dy: f32, reduced_motion: bool) -> Transition {
    screen_enter_xy(0.0, dy, reduced_motion)
}

/// Non-fade upward scale-pop for Schedule Undo and feedback toasts.
/// Enters at full 100% opacity with a subtle `0.96 -> 1.0` scale + `12pt` upward spring pop.
/// Returns [`Transition::none`] when `reduced_motion` is true.
pub fn toast_pop(reduced_motion: bool) -> Transition {
    if reduced_motion {
        return Transition::none();
    }
    let insertion = Effect {
        opacity: 1.0,
        scale: 0.96,
        offset: Vec2::new(0.0, 12.0),
        ..Effect::IDENTITY
    };
    let removal = Effect {
        opacity: 0.0,
        scale: 0.96,
        offset: Vec2::new(0.0, 12.0),
        opacity_window: (0.0, 0.12),
        ..Effect::IDENTITY
    };
    Transition {
        insertion,
        removal,
        pop_layout: true,
        springs: SpringPair::new(POP, SNAP_EXIT),
    }
}

/// Returns `(enter, exit)` curves for floating hover hints, collapsing to instant when reduced.
pub const fn hint_curves(reduced_motion: bool) -> (Curve, Curve) {
    if reduced_motion {
        (INSTANT_TWEEN, INSTANT_TWEEN)
    } else {
        (HINT_ENTER_TWEEN, HINT_EXIT_TWEEN)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduced_motion_returns_instant_transitions() {
        assert_eq!(screen_enter(SlideDirection::Left, true), Transition::none());
        assert_eq!(drawer_rise(true), Transition::none());
        assert_eq!(inline_reveal(true), Transition::none());
        assert_eq!(toast_pop(true), Transition::none());
    }

    #[test]
    fn normal_motion_preserves_solid_opacity_and_zero_ghosting_exit() {
        let enter = screen_enter(SlideDirection::Left, false);
        assert_eq!(enter.insertion.opacity, 1.0);
        assert_eq!(enter.insertion.offset, Vec2::new(28.0, 0.0));
        assert_eq!(enter.removal, Effect::IDENTITY);
        assert_eq!(enter.springs.exit, Spring::NONE);

        let inline = inline_reveal(false);
        assert_eq!(inline.insertion.opacity, 1.0);
        assert_eq!(inline.insertion.offset, Vec2::new(0.0, 8.0));
        assert_eq!(inline.removal, Effect::IDENTITY);
        assert_eq!(inline.springs.exit, Spring::NONE);

        let toast = toast_pop(false);
        assert_eq!(toast.insertion.opacity, 1.0);
        assert!((toast.insertion.scale - 0.96).abs() < 1e-6);
        assert!(toast.pop_layout);

        let drawer = drawer_rise(false);
        assert_eq!(drawer.insertion.offset, Vec2::new(0.0, 18.0));
    }
}

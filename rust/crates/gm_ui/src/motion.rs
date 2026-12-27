//! SebChat-caliber zero-ghosting spring motion tokens & transitions for GoodMorning.
//!
//! All transitions prefer solid 100%-opacity directional entrances with instant swap-out so
//! routes, tabs, and inline banners never cross-fade ghost over each other, and every helper
//! degrades cleanly to instant transitions when `prefers_reduced_motion` is enabled.

use rune::{Curve, Easing, Effect, Spring, SpringPair, Transition, Vec2};

/// Smooth critically-damped entrance spring (0.24s, zero bounce).
pub const SNAP: Spring = Spring::new(0.24, 0.0);
/// Crisp exit spring (0.14s, zero bounce).
pub const SNAP_EXIT: Spring = Spring::new(0.14, 0.0);
/// Gentle upward pop spring for drawers, modals, and toasts (0.28s, subtle 0.08 bounce).
pub const POP: Spring = Spring::new(0.28, 0.08);
/// Fluid tab / switch / segmented control glide spring (0.26s, subtle 0.08 bounce).
pub const SWITCH: Spring = Spring::new(0.26, 0.08);
/// Smooth gliding pill spring for navigation bars (0.36s, subtle 0.08 bounce).
pub const NAV_GLIDE: Spring = Spring::new(0.36, 0.08);
/// Calm surface settle spring without overshoot (0.32s, zero bounce).
pub const SETTLE: Spring = Spring::new(0.32, 0.0);
/// Calm, smooth Day ↔ Night sky/palette transition spring (0.38s, zero bounce).
pub const COLOR_CROSSFADE: Spring = Spring::new(0.38, 0.0);
/// Smooth card/pill hover lift & color transition spring (0.22s, zero bounce).
pub const HOVER_SPRING: Spring = Spring::new(0.22, 0.0);

/// Scrollbar / section-rail thumb widening under the pointer (0.18s, zero bounce).
pub const RAIL_WIDEN: Spring = Spring::new(0.18, 0.0);
/// Section-rail preview card slide and fade (0.20s, zero bounce).
pub const RAIL_PREVIEW: Spring = Spring::new(0.20, 0.0);

/// Fast ease-out press-down tween for tactile keycap travel (55ms).
pub const PRESS_DOWN: Curve = Curve::tween(0.055, Easing::EASE_OUT);
/// Smooth editorial enter tween (300ms).
pub const ENTER_TWEEN: Curve = Curve::tween(0.30, Easing::EASE_OUT);
/// Smooth exit tween for drawers and overlays (160ms).
pub const EXIT_TWEEN: Curve = Curve::tween(0.16, Easing::EXIT);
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
            Self::Left => (24.0, 0.0),
            Self::Right => (-24.0, 0.0),
            Self::Up => (0.0, 14.0),
            Self::Down => (0.0, -14.0),
            Self::None => (0.0, 0.0),
        }
    }
}

/// Gently eased directional slide-in (`0.35 -> 1.0` opacity) with instant swap-out so outgoing
/// screens and tabs never cross-fade ghost behind the incoming view. Returns [`Transition::none`]
/// when `reduced_motion` is true.
pub fn screen_enter(dir: SlideDirection, reduced_motion: bool) -> Transition {
    let (dx, dy) = dir.offset();
    screen_enter_xy(dx, dy, reduced_motion)
}

/// Like [`screen_enter`], accepting explicit `(dx, dy)` starting offsets in logical points.
pub fn screen_enter_xy(dx: f32, dy: f32, reduced_motion: bool) -> Transition {
    if reduced_motion || (dx.abs() < f32::EPSILON && dy.abs() < f32::EPSILON) {
        return Transition::none();
    }
    let insertion = Effect {
        opacity: 0.35,
        offset: Vec2::new(dx, dy),
        ..Effect::IDENTITY
    };
    Transition {
        insertion,
        removal: Effect::IDENTITY,
        pop_layout: false,
        springs: SpringPair::new(Spring::new(0.30, 0.0), Spring::NONE),
    }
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
    fn normal_motion_preserves_smooth_entry_and_zero_ghosting_exit() {
        let enter = screen_enter(SlideDirection::Left, false);
        assert!((enter.insertion.opacity - 0.35).abs() < 1e-6);
        assert_eq!(enter.insertion.offset, Vec2::new(24.0, 0.0));
        assert_eq!(enter.removal, Effect::IDENTITY);
        assert_eq!(enter.springs.enter, Spring::new(0.30, 0.0));
        assert_eq!(enter.springs.exit, Spring::NONE);

        let up = screen_enter(SlideDirection::Up, false);
        assert_eq!(up.insertion.offset, Vec2::new(0.0, 14.0));

        let inline = inline_reveal(false);
        assert!((inline.insertion.opacity - 0.35).abs() < 1e-6);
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

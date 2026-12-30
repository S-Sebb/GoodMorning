//! SebChat-style tactile Soft & Pixel widget library for GoodMorning (`gm_ui::widgets`).
//!
//! Every widget adapts automatically between [`StyleKind::Soft`] (warm rounded cards, crisp
//! borders, diffused elevation) and [`StyleKind::Pixel`] (true notched 3D-beveled pixel frames
//! with cutaway corners, top-left `bevel_high`, bottom-right `bevel_low`, 2px `outline`, hard
//! offset `drop_shadow`, and `ImageFilter::Nearest` pixel art), while sharing the same tactile
//! press physics, zero-ghosting spring transitions, focus rings, and AccessKit semantics.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;

use rune::a11y::Action as A11yAction;
use rune::{
    Color, Cursor, Drag, El, FocusGroupAxis, Image, ImageFilter, LineCap, Live, LiveRegion,
    Orientation, Path, Phase, Pixels, ScrollPos, ScrollSpec, Shape, SurfaceFit, TextEdit, Tx,
    canvas, canvas_with, child_path, col, el, row, runtime_slot, spacer, text, text_input,
};

use crate::assets::{self, AssetRegistry, SceneArt, SecretaryAvatar};
use crate::motion::{self, SlideDirection};
use crate::theme::{Locale, SceneKind, StyleKind, Theme, contrast_ratio, rgb_hex, rgba_hex};

// ---------------------------------------------------------------------------
// Core Pixel Notched Frame Primitives (SebChat-caliber)
// ---------------------------------------------------------------------------

/// Attaches true notched 3D-beveled pixel-frame layers (cutaway `pixel × pixel` corners,
/// top-left `bevel_high` highlight, bottom-right `bevel_low` shadow, 4 notched `outline` bars,
/// and an optional hard offset `drop_shadow`) as out-of-flow keyed background decorators.
#[allow(clippy::too_many_arguments)]
pub fn attach_notched_frame(
    mut container: El,
    fill: Color,
    bevel_high: Color,
    bevel_low: Color,
    outline: Color,
    drop_shadow: Color,
    pixel: f32,
    shadow: bool,
) -> El {
    let w = pixel.max(1.0);
    if shadow {
        container = container
            .child(
                el().key("px-drop-r")
                    .a11y_hidden()
                    .pin(None, Some(3.0 * w), Some(-w), Some(-w))
                    .w(w)
                    .fill(drop_shadow),
            )
            .child(
                el().key("px-drop-b")
                    .a11y_hidden()
                    .pin(Some(3.0 * w), None, Some(-w), Some(-w))
                    .h(w)
                    .fill(drop_shadow),
            )
            .child(
                el().key("px-drop-c")
                    .a11y_hidden()
                    .pin(None, None, Some(0.0), Some(0.0))
                    .size(w, w)
                    .fill(drop_shadow),
            );
    }

    container
        // Notched interior fill (two overlapping rects leaving 4 cutaway `w×w` corners)
        .child(
            el().key("px-fill-h")
                .a11y_hidden()
                .pin(Some(w), Some(0.0), Some(w), Some(0.0))
                .fill(fill),
        )
        .child(
            el().key("px-fill-v")
                .a11y_hidden()
                .pin(Some(0.0), Some(w), Some(0.0), Some(w))
                .fill(fill),
        )
        // Bottom & right inner lowlight bevel
        .child(
            el().key("px-lo-b")
                .a11y_hidden()
                .pin(Some(w), None, Some(w), Some(w))
                .h(w)
                .fill(bevel_low),
        )
        .child(
            el().key("px-lo-r")
                .a11y_hidden()
                .pin(None, Some(w), Some(w), Some(w))
                .w(w)
                .fill(bevel_low),
        )
        // Top & left inner highlight bevel (drawn above lowlight so top-left meets stay bright)
        .child(
            el().key("px-hi-t")
                .a11y_hidden()
                .pin(Some(w), Some(w), Some(w), None)
                .h(w)
                .fill(bevel_high),
        )
        .child(
            el().key("px-hi-l")
                .a11y_hidden()
                .pin(Some(w), Some(w), None, Some(w))
                .w(w)
                .fill(bevel_high),
        )
        // Four notched outline bars skipping all four `w×w` corners
        .child(
            el().key("px-out-t")
                .a11y_hidden()
                .pin(Some(w), Some(0.0), Some(w), None)
                .h(w)
                .fill(outline),
        )
        .child(
            el().key("px-out-b")
                .a11y_hidden()
                .pin(Some(w), None, Some(w), Some(0.0))
                .h(w)
                .fill(outline),
        )
        .child(
            el().key("px-out-l")
                .a11y_hidden()
                .pin(Some(0.0), Some(w), None, Some(w))
                .w(w)
                .fill(outline),
        )
        .child(
            el().key("px-out-r")
                .a11y_hidden()
                .pin(None, Some(w), Some(0.0), Some(w))
                .w(w)
                .fill(outline),
        )
}

/// Attaches a flat (non-beveled, shadowless) notched pixel frame for static metadata chips such as
/// [`Badge`], keeping cutaway pixel geometry while visually distinguishing non-clickable elements
/// from 3D-beveled buttons and pills.
pub fn attach_flat_notched_frame(container: El, fill: Color, outline: Color, pixel: f32) -> El {
    let w = pixel.max(1.0);
    container
        .child(
            el().key("px-flat-fill-h")
                .a11y_hidden()
                .pin(Some(w), Some(0.0), Some(w), Some(0.0))
                .fill(fill),
        )
        .child(
            el().key("px-flat-fill-v")
                .a11y_hidden()
                .pin(Some(0.0), Some(w), Some(0.0), Some(w))
                .fill(fill),
        )
        .child(
            el().key("px-flat-out-t")
                .a11y_hidden()
                .pin(Some(w), Some(0.0), Some(w), None)
                .h(w)
                .fill(outline),
        )
        .child(
            el().key("px-flat-out-b")
                .a11y_hidden()
                .pin(Some(w), None, Some(w), Some(0.0))
                .h(w)
                .fill(outline),
        )
        .child(
            el().key("px-flat-out-l")
                .a11y_hidden()
                .pin(Some(0.0), Some(w), None, Some(w))
                .w(w)
                .fill(outline),
        )
        .child(
            el().key("px-flat-out-r")
                .a11y_hidden()
                .pin(None, Some(w), Some(0.0), Some(w))
                .w(w)
                .fill(outline),
        )
}

/// Draws a crisp disclosure chevron without relying on font glyph approximations or rotated borders:
/// a stepped 5-block pixel chevron in Pixel mode, or a crisp vector SVG chevron in Soft mode.
pub fn disclosure_chevron(open: bool, t: &Theme) -> El {
    let c = t.accent;
    if t.is_pixel() {
        let px = 2.0;
        // 10x10 pixel grid: 5 crisp 2x2 stepped blocks forming a clean V (open) or > (closed).
        let coords: [(f32, f32); 5] = if open {
            [(0.0, 2.0), (2.0, 4.0), (4.0, 6.0), (6.0, 4.0), (8.0, 2.0)]
        } else {
            [(2.0, 0.0), (4.0, 2.0), (6.0, 4.0), (4.0, 6.0), (2.0, 8.0)]
        };
        let mut grid = el().key("chev-px").a11y_hidden().size(10.0, 10.0);
        for (i, (x, y)) in coords.into_iter().enumerate() {
            grid = grid.child(
                el().key(format!("p{i}"))
                    .size(px, px)
                    .fill(c)
                    .absolute(x, y),
            );
        }
        grid
    } else {
        let chevron = if open {
            Path::new()
                .move_to([3.5, 5.5])
                .line_to([8.0, 10.2])
                .line_to([12.5, 5.5])
        } else {
            Path::new()
                .move_to([5.8, 3.5])
                .line_to([10.5, 8.0])
                .line_to([5.8, 12.5])
        };
        canvas(
            Shape::with_capacity(2)
                .view_box(16.0, 16.0)
                .stroke_path(&chevron, 2.0, LineCap::Round, c),
        )
        .key("chev-soft")
        .a11y_hidden()
        .size(14.0, 14.0)
    }
}

/// Wraps open-air header or hero copy in a warm cream pixel-framed backing panel whenever the
/// active scene requires high-contrast backing (e.g. Grass Block Day over brown dirt), while
/// leaving other scenes completely open-air.
pub fn scenic_header_panel(key: &str, theme: &Theme, padding: f32, content: El) -> El {
    if !theme.needs_scenic_text_backing() {
        return content;
    }
    let py = (padding * 0.72).max(6.0);
    match theme.style {
        StyleKind::Pixel => attach_flat_notched_frame(
            col()
                .key(key)
                .min_w(0.0)
                .px(padding + theme.pixel_unit)
                .py(py + theme.pixel_unit),
            theme.surface,
            theme.outline,
            theme.pixel_unit,
        )
        .child(content),
        StyleKind::Soft => col()
            .key(key)
            .min_w(0.0)
            .px(padding)
            .py(py)
            .fill(theme.surface.alpha(0.95))
            .border(1.0, theme.line)
            .radius(14.0)
            .child(content),
    }
}

// ---------------------------------------------------------------------------
// TactileButton
// ---------------------------------------------------------------------------

/// Visual hierarchy variant for [`TactileButton`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    #[default]
    Secondary,
    Danger,
    Compact,
    Ghost,
}

/// Optional leading icon inside a [`TactileButton`], scaled uniformly with explicit filtering and
/// optional color tinting (e.g. matching `theme.key_ink` on light primary buttons).
#[derive(Clone, Copy)]
pub struct ButtonIcon<'a> {
    pub pixels: &'a Pixels,
    pub size: f32,
    pub filter: ImageFilter,
    pub tint: Option<Color>,
}

impl<'a> ButtonIcon<'a> {
    pub const fn pixel(pixels: &'a Pixels, size: f32) -> Self {
        Self {
            pixels,
            size,
            filter: ImageFilter::Nearest,
            tint: None,
        }
    }

    pub const fn smooth(pixels: &'a Pixels, size: f32) -> Self {
        Self {
            pixels,
            size,
            filter: ImageFilter::Linear,
            tint: None,
        }
    }

    pub const fn tint(mut self, color: Color) -> Self {
        self.tint = Some(color);
        self
    }
}

/// SebChat-caliber tactile button supporting Soft rounded and Pixel notched 3D-beveled chrome,
/// hover brightening, downward `press_offset(0.0, 2.0)` + `press_brightness` with
/// `PRESS_DOWN`/`SNAP` spring physics, crisp focus ring, and AccessKit `Action::Click`.
pub struct TactileButton<'a> {
    pub key: &'a str,
    pub label: &'a str,
    pub a11y_label: Option<&'a str>,
    pub kind: ButtonKind,
    pub icon: Option<ButtonIcon<'a>>,
    pub active: bool,
    pub enabled: bool,
    pub reduced_motion: bool,
    pub locale: Locale,
    pub theme: &'a Theme,
}

impl<'a> TactileButton<'a> {
    pub fn new(key: &'a str, label: &'a str, theme: &'a Theme, locale: Locale) -> Self {
        Self {
            key,
            label,
            a11y_label: None,
            kind: ButtonKind::Secondary,
            icon: None,
            active: false,
            enabled: true,
            reduced_motion: false,
            locale,
            theme,
        }
    }

    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn a11y_label(mut self, label: &'a str) -> Self {
        self.a11y_label = Some(label);
        self
    }

    pub fn icon(mut self, icon: ButtonIcon<'a>) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn reduced_motion(mut self, reduced: bool) -> Self {
        self.reduced_motion = reduced;
        self
    }

    pub fn build<S: 'static>(self, on_click: impl Fn(&mut S) + Clone + 'static) -> El {
        let t = self.theme;
        let is_compact = matches!(self.kind, ButtonKind::Compact);
        let is_ghost = matches!(self.kind, ButtonKind::Ghost);
        let is_primary = matches!(self.kind, ButtonKind::Primary) || (self.active && !is_ghost);
        let is_danger = matches!(self.kind, ButtonKind::Danger);

        let (fill, high, low, fg, soft_border) = if is_danger {
            (
                t.danger,
                t.danger_high,
                t.danger_low,
                t.danger_ink,
                t.danger,
            )
        } else if is_primary {
            (t.key, t.key_high, t.key_low, t.key_ink, t.key)
        } else if is_ghost {
            let ghost_fill = if self.active {
                t.wash
            } else {
                Color::TRANSPARENT
            };
            (
                ghost_fill,
                t.bevel_high,
                t.bevel_low,
                t.ink,
                if self.active {
                    t.line
                } else {
                    Color::TRANSPARENT
                },
            )
        } else {
            (
                t.button_fill,
                t.button_high,
                t.button_low,
                t.button_ink,
                t.line,
            )
        };

        let min_h = if is_compact { 32.0 } else { 40.0 };
        let px = if self.label.is_empty() {
            10.0
        } else if is_compact {
            11.0
        } else {
            16.0
        };
        let py = if is_compact { 6.0 } else { 9.0 };

        let mut content = row()
            .key("btn-content")
            .center()
            .items_center()
            .gap(7.0)
            .px(px)
            .py(py);
        if let Some(ic) = self.icon {
            let mut icon_el = el()
                .size(ic.size, ic.size)
                .pixels_fit(ic.pixels, SurfaceFit::Fit)
                .image_filter(ic.filter);
            if let Some(tint_color) = ic.tint {
                icon_el = icon_el.pixels_tint(tint_color);
            }
            content = content.child(icon_el);
        }
        if !self.label.is_empty() {
            content = content.child(
                text(self.label)
                    .font(t.font_button(self.locale, is_compact))
                    .color(fg),
            );
        }

        let enabled = self.enabled;
        let a11y_name = self.a11y_label.unwrap_or(self.label).to_string();
        let press_cb = on_click.clone();
        let a11y_cb = on_click;

        let base = el()
            .key(self.key)
            .role("button")
            .label(a11y_name)
            .focusable(enabled)
            .disabled(!enabled)
            .min_h(min_h)
            .opacity(if enabled { 1.0 } else { 0.50 })
            .center()
            .hit()
            .cursor(if enabled {
                Cursor::Pointer
            } else {
                Cursor::Default
            });

        let mut btn = match t.style {
            StyleKind::Pixel if !is_ghost => attach_notched_frame(
                base,
                fill,
                high,
                low,
                t.outline,
                t.drop_shadow,
                t.pixel_unit,
                enabled && !self.active,
            ),
            StyleKind::Pixel => base.fill(fill).border(
                if self.active { t.pixel_unit } else { 0.0 },
                if self.active {
                    t.outline
                } else {
                    Color::TRANSPARENT
                },
            ),
            StyleKind::Soft => {
                let mut b = base
                    .fill(fill)
                    .border(
                        if is_ghost && !self.active { 0.0 } else { 1.0 },
                        soft_border,
                    )
                    .radius(if is_compact { 8.0 } else { t.control_radius });
                if !is_ghost && enabled {
                    b = b.box_shadow(t.button_shadow(self.active));
                }
                b
            }
        };

        if enabled {
            let hover_bright = if is_primary || is_danger { 1.08 } else { 1.05 };
            btn = btn
                .hover_brightness(hover_bright)
                .press_brightness(0.94)
                .focus_ring(2.0, 2.0, t.focus_ring);
            if self.reduced_motion {
                btn = btn
                    .instant_changes()
                    .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                    .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
            } else {
                btn = btn
                    .hover_scale(1.015)
                    .hover_motion(motion::HOVER_SPRING, motion::HOVER_SPRING)
                    .press_offset(0.0, 2.0)
                    .press_motion(motion::PRESS_DOWN, motion::SNAP);
            }
        }

        btn.on_press(move |s: &mut S| {
            if enabled {
                press_cb(s);
            }
        })
        .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
            if enabled && action == A11yAction::Click {
                a11y_cb(s);
                true
            } else {
                false
            }
        })
        .child(content)
    }
}

// ---------------------------------------------------------------------------
// TactileSwitch
// ---------------------------------------------------------------------------

/// Spring-animated tactile switch (`Role::Switch`, `checked(on)`) adapting between Soft rounded
/// pill and SebChat's notched-corner 3D-beveled pixel keycap switch.
pub struct TactileSwitch<'a> {
    pub key: &'a str,
    pub a11y_label: &'a str,
    pub on: bool,
    pub compact: bool,
    pub mobile_touch: bool,
    pub reduced_motion: bool,
    pub theme: &'a Theme,
}

impl<'a> TactileSwitch<'a> {
    pub fn new(key: &'a str, a11y_label: &'a str, on: bool, theme: &'a Theme) -> Self {
        Self {
            key,
            a11y_label,
            on,
            compact: false,
            mobile_touch: false,
            reduced_motion: false,
            theme,
        }
    }

    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    pub fn mobile_touch(mut self, mobile_touch: bool) -> Self {
        self.mobile_touch = mobile_touch;
        self
    }

    pub fn reduced_motion(mut self, reduced: bool) -> Self {
        self.reduced_motion = reduced;
        self
    }

    pub fn build<S: 'static>(self, on_toggle: impl Fn(&mut S) + Clone + 'static) -> El {
        let t = self.theme;
        let (w, h): (f32, f32) = if self.compact {
            (40.0, 22.0)
        } else {
            (46.0, 24.0)
        };

        let track = match t.style {
            StyleKind::Pixel => {
                let px = t.pixel_unit;
                let knob_sz = h;
                let dx = if self.on { w - knob_sz } else { 0.0 };

                let cue_el = if self.on {
                    let left_center_x = (px + (w - knob_sz)) * 0.5;
                    el().key("sw-cue")
                        .a11y_hidden()
                        .size(2.0, 6.0)
                        .fill(t.key_ink)
                        .absolute((left_center_x - 1.0).round(), ((h - 6.0) * 0.5).round())
                } else {
                    let right_center_x = (knob_sz + (w - px)) * 0.5;
                    el().key("sw-cue")
                        .a11y_hidden()
                        .size(4.0, 4.0)
                        .border(1.0, t.switch_off_border)
                        .absolute((right_center_x - 2.0).round(), ((h - 4.0) * 0.5).round())
                };

                let mut knob_base = el()
                    .key(format!("{}-knob", self.key))
                    .size(knob_sz, knob_sz)
                    .absolute(0.0, 0.0)
                    .offset(dx, 0.0);
                if self.reduced_motion {
                    knob_base = knob_base.instant_changes();
                } else {
                    knob_base = knob_base.animated_changes().offset_motion(motion::SWITCH);
                }
                let pip_xy = ((knob_sz - 4.0) * 0.5).round();
                let knob_el = attach_notched_frame(
                    knob_base,
                    t.surface,
                    t.bevel_high,
                    t.bevel_low,
                    t.outline,
                    t.drop_shadow,
                    px,
                    false,
                )
                .child(
                    el().key("sw-pip")
                        .a11y_hidden()
                        .size(4.0, 4.0)
                        .fill(if self.on {
                            t.key_high
                        } else {
                            t.switch_off_border
                        })
                        .absolute(pip_xy, pip_xy),
                );

                let (track_fill, track_top_shade, track_bottom_bevel) = if self.on {
                    (t.key, t.key_low, t.key_high.alpha(0.35))
                } else {
                    (t.wash, t.bevel_low, t.surface)
                };

                attach_notched_frame(
                    el().size(w, h),
                    track_fill,
                    track_top_shade,
                    track_bottom_bevel,
                    t.outline,
                    t.drop_shadow,
                    px,
                    false,
                )
                .child(cue_el)
                .child(knob_el)
            }
            StyleKind::Soft => {
                let inset = 3.0_f32;
                let knob_sz = h - inset * 2.0;
                let dx = if self.on {
                    w - knob_sz - inset * 2.0
                } else {
                    0.0
                };
                let mut knob = el()
                    .key(format!("{}-knob", self.key))
                    .size(knob_sz, knob_sz)
                    .absolute(inset, inset)
                    .offset(dx, 0.0)
                    .fill(if self.on {
                        t.surface_elevated
                    } else {
                        t.switch_off_thumb
                    })
                    .border(
                        1.0,
                        if self.on {
                            t.key_low
                        } else {
                            t.switch_off_border
                        },
                    )
                    .radius(999.0);
                if self.reduced_motion {
                    knob = knob.instant_changes();
                } else {
                    knob = knob.animated_changes().offset_motion(motion::SWITCH);
                }

                el().size(w, h)
                    .fill(if self.on { t.key } else { t.wash })
                    .border(1.5, if self.on { t.key } else { t.switch_off_border })
                    .radius(999.0)
                    .child(knob)
            }
        };

        let interactive = if self.mobile_touch {
            el().min_w(w).min_h(44.0).center().child(track)
        } else {
            track
        };

        let press_cb = on_toggle.clone();
        let a11y_cb = on_toggle;
        let mut switch_el = interactive
            .key(self.key)
            .role("switch")
            .label(self.a11y_label.to_string())
            .checked(self.on)
            .focusable(true)
            .hover_brightness(1.06)
            .press_brightness(0.94)
            .focus_ring(2.0, 2.0, t.focus_ring)
            .hit()
            .cursor(Cursor::Pointer);
        if self.reduced_motion {
            switch_el = switch_el
                .instant_changes()
                .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
        }
        switch_el
            .on_press(move |s: &mut S| press_cb(s))
            .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
                if action == A11yAction::Click {
                    a11y_cb(s);
                    true
                } else {
                    false
                }
            })
    }
}

// ---------------------------------------------------------------------------
// SegmentedControl (true WAI-ARIA roving focus via Rune `focus_group`)
// ---------------------------------------------------------------------------

/// Option item inside a [`SegmentedControl`].
#[derive(Clone, Copy, Debug)]
pub struct SegmentOption<'a, T: Copy + PartialEq> {
    pub label: &'a str,
    pub value: T,
}

impl<'a, T: Copy + PartialEq> SegmentOption<'a, T> {
    pub const fn new(label: &'a str, value: T) -> Self {
        Self { label, value }
    }
}

/// Tactile segmented switcher (Soft/Pixel, Week/Day, Day/Night, Edition) using Rune's native
/// roving [`El::focus_group`] + [`El::focus_selected`] so `Tab` enters once at the selected tab
/// and `Left`/`Right`/`Home`/`End` arrows rove focus and auto-activate cleanly.
pub struct SegmentedControl<'a, T: Copy + PartialEq + 'static> {
    pub key_prefix: &'a str,
    pub a11y_label: &'a str,
    pub options: &'a [SegmentOption<'a, T>],
    pub selected: T,
    pub reduced_motion: bool,
    pub locale: Locale,
    pub theme: &'a Theme,
}

impl<'a, T: Copy + PartialEq + 'static> SegmentedControl<'a, T> {
    pub fn new(
        key_prefix: &'a str,
        a11y_label: &'a str,
        options: &'a [SegmentOption<'a, T>],
        selected: T,
        theme: &'a Theme,
        locale: Locale,
    ) -> Self {
        Self {
            key_prefix,
            a11y_label,
            options,
            selected,
            reduced_motion: false,
            locale,
            theme,
        }
    }

    pub fn reduced_motion(mut self, reduced: bool) -> Self {
        self.reduced_motion = reduced;
        self
    }

    pub fn build<S: 'static>(self, on_select: impl Fn(&mut S, T) + Clone + 'static) -> El {
        let t = self.theme;
        let prefix = self.key_prefix;

        let mut bar = row()
            .key(prefix)
            .role("tablist")
            .label(self.a11y_label.to_string())
            .orientation(Orientation::Horizontal)
            .focus_group()
            .focus_group_axis(FocusGroupAxis::Horizontal)
            .focus_group_wrap(true)
            .self_start()
            .items_center()
            .gap(if t.is_pixel() { 4.0 } else { 3.0 })
            .padding(if t.is_pixel() { 4.0 } else { 3.0 });

        bar = match t.style {
            StyleKind::Soft => bar
                .fill(t.wash)
                .border(1.0, t.line)
                .radius(t.control_radius + 2.0),
            StyleKind::Pixel => attach_notched_frame(
                bar,
                t.wash,
                t.bevel_low,
                t.bevel_high,
                t.outline,
                t.drop_shadow,
                t.pixel_unit,
                false,
            ),
        };

        for (idx, opt) in self.options.iter().enumerate() {
            let is_sel = opt.value == self.selected;
            let seg_key = format!("{prefix}-{idx}");
            let val = opt.value;
            let cb_press = on_select.clone();
            let cb_a11y = on_select.clone();

            let fg = if is_sel { t.key_ink } else { t.ink };
            let mut seg_base = el()
                .key(seg_key)
                .role("tab")
                .label(opt.label.to_string())
                .checked(is_sel)
                .focusable(true)
                .focus_selected(is_sel)
                .min_h(30.0)
                .px(12.0)
                .py(5.0)
                .center()
                .hit()
                .cursor(Cursor::Pointer)
                .hover_brightness(if is_sel { 1.05 } else { 1.03 })
                .press_brightness(0.95)
                .focus_ring(2.0, 1.0, t.focus_ring);

            if self.reduced_motion {
                seg_base = seg_base
                    .instant_changes()
                    .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                    .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
            } else {
                seg_base = seg_base
                    .press_offset(0.0, 1.5)
                    .press_motion(motion::PRESS_DOWN, motion::SNAP);
            }

            let seg = match (t.style, is_sel) {
                (StyleKind::Soft, true) => seg_base
                    .fill(t.key)
                    .radius(t.control_radius - 1.0)
                    .box_shadow(t.button_shadow(false)),
                (StyleKind::Soft, false) => seg_base
                    .fill(Color::TRANSPARENT)
                    .radius(t.control_radius - 1.0),
                (StyleKind::Pixel, true) => attach_notched_frame(
                    seg_base,
                    t.key,
                    t.key_high,
                    t.key_low,
                    t.outline,
                    t.drop_shadow,
                    t.pixel_unit,
                    false,
                ),
                (StyleKind::Pixel, false) => seg_base.fill(Color::TRANSPARENT),
            };

            let seg = seg
                .on_press(move |s: &mut S| cb_press(s, val))
                .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
                    if action == A11yAction::Click {
                        cb_a11y(s, val);
                        true
                    } else {
                        false
                    }
                })
                .child(
                    el().key("seg-label").child(
                        text(opt.label)
                            .font(t.font_button(self.locale, true))
                            .color(fg),
                    ),
                );

            bar = bar.child(seg);
        }

        bar
    }
}

// ---------------------------------------------------------------------------
// FilterPill & ActionChip
// ---------------------------------------------------------------------------

/// Toggleable filter pill for Briefing news topics (`role("button")`, `checked(selected)`).
pub struct FilterPill<'a> {
    pub key: &'a str,
    pub label: &'a str,
    pub selected: bool,
    pub count: Option<usize>,
    pub leading: Option<El>,
    pub reduced_motion: bool,
    pub locale: Locale,
    pub theme: &'a Theme,
}

impl<'a> FilterPill<'a> {
    pub fn new(
        key: &'a str,
        label: &'a str,
        selected: bool,
        theme: &'a Theme,
        locale: Locale,
    ) -> Self {
        Self {
            key,
            label,
            selected,
            count: None,
            leading: None,
            reduced_motion: false,
            locale,
            theme,
        }
    }

    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    pub fn leading(mut self, leading: El) -> Self {
        self.leading = Some(leading);
        self
    }

    pub fn reduced_motion(mut self, reduced: bool) -> Self {
        self.reduced_motion = reduced;
        self
    }

    pub fn build<S: 'static>(self, on_toggle: impl Fn(&mut S) + Clone + 'static) -> El {
        let t = self.theme;
        let fg = if self.selected { t.key_ink } else { t.ink };
        let mut inner = row()
            .key("pill-content")
            .items_center()
            .gap(6.0)
            .px(12.0)
            .py(6.0);
        if self.selected {
            inner = inner.child(
                el().key("pill-dot")
                    .a11y_hidden()
                    .size(6.0, 6.0)
                    .fill(t.key_ink)
                    .radius(if t.is_pixel() { 0.0 } else { 999.0 }),
            );
        }
        if let Some(lead) = self.leading {
            inner = inner.child(lead);
        }
        inner = inner.child(
            text(self.label)
                .font(t.font_button(self.locale, true))
                .color(fg),
        );
        if let Some(n) = self.count {
            // Full 100% opacity so both selected and unselected counts exceed WCAG AA >= 4.5:1.
            inner = inner.child(
                text(format!("{n}"))
                    .font(t.font_badge(self.locale))
                    .color(if self.selected { t.key_ink } else { t.muted }),
            );
        }

        let base = el()
            .key(self.key)
            .role("button")
            .label(self.label.to_string())
            .checked(self.selected)
            .focusable(true)
            .min_h(32.0)
            .center()
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.06)
            .press_brightness(0.94)
            .focus_ring(2.0, 2.0, t.focus_ring);

        let mut pill = match t.style {
            StyleKind::Soft => base
                .fill(if self.selected { t.key } else { t.surface })
                .border(1.0, if self.selected { t.key } else { t.line })
                .radius(t.pill_radius),
            StyleKind::Pixel => attach_notched_frame(
                base,
                if self.selected { t.key } else { t.button_fill },
                if self.selected {
                    t.key_high
                } else {
                    t.button_high
                },
                if self.selected {
                    t.key_low
                } else {
                    t.button_low
                },
                t.outline,
                t.drop_shadow,
                t.pixel_unit,
                false,
            ),
        };

        if self.reduced_motion {
            pill = pill
                .instant_changes()
                .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
        } else {
            pill = pill
                .hover_scale(1.02)
                .hover_motion(motion::SNAP, motion::SNAP)
                .press_offset(0.0, 1.5)
                .press_motion(motion::PRESS_DOWN, motion::SNAP);
        }

        let press_cb = on_toggle.clone();
        let a11y_cb = on_toggle;
        pill.on_press(move |s: &mut S| press_cb(s))
            .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
                if action == A11yAction::Click {
                    a11y_cb(s);
                    true
                } else {
                    false
                }
            })
            .child(inner)
    }
}

/// Clickable prompt/action chip for Secretary Chat starters & quick actions.
pub struct ActionChip<'a> {
    pub key: &'a str,
    pub label: &'a str,
    pub reduced_motion: bool,
    pub locale: Locale,
    pub theme: &'a Theme,
}

impl<'a> ActionChip<'a> {
    pub fn new(key: &'a str, label: &'a str, theme: &'a Theme, locale: Locale) -> Self {
        Self {
            key,
            label,
            reduced_motion: false,
            locale,
            theme,
        }
    }

    pub fn reduced_motion(mut self, reduced: bool) -> Self {
        self.reduced_motion = reduced;
        self
    }

    pub fn build<S: 'static>(self, on_click: impl Fn(&mut S) + Clone + 'static) -> El {
        let t = self.theme;
        let base = el()
            .key(self.key)
            .role("button")
            .label(self.label.to_string())
            .focusable(true)
            .min_h(32.0)
            .px(12.0)
            .py(6.0)
            .center()
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.06)
            .press_brightness(0.94)
            .focus_ring(2.0, 2.0, t.focus_ring);

        let mut chip = match t.style {
            StyleKind::Soft => base
                .fill(t.accent_wash)
                .border(1.0, t.line)
                .radius(t.pill_radius),
            StyleKind::Pixel => attach_notched_frame(
                base,
                t.wash,
                t.bevel_high,
                t.bevel_low,
                t.outline,
                t.drop_shadow,
                t.pixel_unit,
                false,
            ),
        };

        if self.reduced_motion {
            chip = chip
                .instant_changes()
                .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
        } else {
            chip = chip
                .hover_scale(1.02)
                .hover_motion(motion::SNAP, motion::SNAP)
                .press_offset(0.0, 1.5)
                .press_motion(motion::PRESS_DOWN, motion::SNAP);
        }

        let press_cb = on_click.clone();
        let a11y_cb = on_click;
        chip.on_press(move |s: &mut S| press_cb(s))
            .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
                if action == A11yAction::Click {
                    a11y_cb(s);
                    true
                } else {
                    false
                }
            })
            .child(
                el().key("chip-label").child(
                    text(self.label)
                        .font(t.font_button(self.locale, true))
                        .color(t.ink),
                ),
            )
    }
}

// ---------------------------------------------------------------------------
// Badge
// ---------------------------------------------------------------------------

/// Semantic tone for [`Badge`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BadgeTone {
    #[default]
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
    Rain,
}

/// Compact non-interactive metadata badge adapting between Soft pill and flat notched Pixel chip
/// (cutaway corners with zero 3D bevel or shadow so badges read clearly non-clickable).
pub struct Badge<'a> {
    pub label: &'a str,
    pub tone: BadgeTone,
    pub locale: Locale,
    pub theme: &'a Theme,
}

impl<'a> Badge<'a> {
    pub fn new(label: &'a str, theme: &'a Theme, locale: Locale) -> Self {
        Self {
            label,
            tone: BadgeTone::Neutral,
            locale,
            theme,
        }
    }

    pub fn tone(mut self, tone: BadgeTone) -> Self {
        self.tone = tone;
        self
    }

    pub fn build(self) -> El {
        let t = self.theme;
        let (bg, fg, border_c) = match self.tone {
            BadgeTone::Neutral => (t.wash, t.muted, t.line),
            BadgeTone::Accent => (t.accent_wash, t.accent_badge_ink, t.accent),
            BadgeTone::Success => (t.success.alpha(0.18), t.ink, t.success),
            BadgeTone::Warning => t.amber_pill(),
            BadgeTone::Danger => (t.danger.alpha(0.20), t.ink, t.danger),
            BadgeTone::Rain => (t.rain.alpha(0.22), t.ink, t.rain),
        };
        let label_el = el()
            .key("badge-label")
            .child(text(self.label).font(t.font_badge(self.locale)).color(fg));
        match t.style {
            StyleKind::Soft => el()
                .px(9.0)
                .py(3.0)
                .fill(bg)
                .border(1.0, border_c)
                .radius(t.pill_radius)
                .child(label_el),
            StyleKind::Pixel => attach_flat_notched_frame(
                el().px(9.0 + t.pixel_unit).py(3.0 + t.pixel_unit),
                bg,
                t.outline,
                t.pixel_unit,
            )
            .child(label_el),
        }
    }
}

// ---------------------------------------------------------------------------
// SurfaceCard & BentoCard
// ---------------------------------------------------------------------------

/// Base surface container automatically switching between Soft rounded card and Pixel notched
/// 3D-beveled frame while preserving sibling identity across live Soft ↔ Pixel switches.
pub struct SurfaceCard<'a> {
    pub key: Option<&'a str>,
    pub theme: &'a Theme,
    pub padding: f32,
    pub gap: f32,
    pub elevated: bool,
    pub shadow: bool,
    pub stretch: bool,
    pub accent_bar: Option<Color>,
}

impl<'a> SurfaceCard<'a> {
    pub fn new(theme: &'a Theme) -> Self {
        Self {
            key: None,
            theme,
            padding: 16.0,
            gap: 12.0,
            elevated: false,
            shadow: true,
            stretch: false,
            accent_bar: None,
        }
    }

    pub fn key(mut self, key: &'a str) -> Self {
        self.key = Some(key);
        self
    }

    pub fn padding(mut self, padding: f32) -> Self {
        self.padding = padding;
        self
    }

    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }

    pub fn elevated(mut self, elevated: bool) -> Self {
        self.elevated = elevated;
        self
    }

    pub fn shadow(mut self, shadow: bool) -> Self {
        self.shadow = shadow;
        self
    }

    /// Takes a share of the free height in its parent `col()`, so paired bento columns end flush.
    ///
    /// With [`Self::build_with`] the keyed `card-body` wrapper stretches too; give `content`
    /// `.grow(1.0)` and put a `spacer()` before a closing note to pin that note to the bottom edge.
    pub fn stretch(mut self, stretch: bool) -> Self {
        self.stretch = stretch;
        self
    }

    pub fn accent_bar(mut self, color: Color) -> Self {
        self.accent_bar = Some(color);
        self
    }

    /// Builds the empty card frame. When switching Soft ↔ Pixel live, prefer [`Self::build_with`]
    /// or attach keyed children so sibling indices never shift behind Pixel decorators.
    pub fn build(self) -> El {
        let t = self.theme;
        let fill = if self.elevated {
            t.surface_elevated
        } else {
            t.surface
        };
        let mut container = col().gap(self.gap);
        if self.stretch {
            container = container.grow(1.0);
        }
        if let Some(k) = self.key {
            container = container.key(k);
        }

        let mut card = match t.style {
            StyleKind::Soft => {
                let mut c = container
                    .padding(self.padding)
                    .fill(fill)
                    .border(1.0, t.line)
                    .radius(t.card_radius);
                if self.shadow {
                    c = c.box_shadow(t.card_shadow());
                }
                c
            }
            StyleKind::Pixel => attach_notched_frame(
                container.padding(self.padding + t.pixel_unit),
                fill,
                t.bevel_high,
                t.bevel_low,
                t.outline,
                t.drop_shadow,
                t.pixel_unit,
                self.shadow,
            ),
        };

        if let Some(bar_color) = self.accent_bar {
            let (left_inset, v_inset, bar_w, bar_r) = if t.is_pixel() {
                (t.pixel_unit * 2.0, t.pixel_unit * 2.0, 4.0, 0.0)
            } else {
                // Clean inset accent pill sitting neatly inside Soft's rounded corner curvature.
                (4.0, t.card_radius.max(14.0), 3.5, 999.0)
            };
            card = card.child(
                el().key("card-accent-bar")
                    .a11y_hidden()
                    .pin(Some(left_inset), Some(v_inset), None, Some(v_inset))
                    .w(bar_w)
                    .radius(bar_r)
                    .fill(bar_color),
            );
        }

        card
    }

    /// Builds the card frame with `content` wrapped in a consistently keyed child (`"card-body"`)
    /// across both Soft and Pixel styles so nested editors and scroll state never remount on a
    /// live Soft ↔ Pixel toggle.
    pub fn build_with(self, content: El) -> El {
        let gap = self.gap;
        let mut body = col().key("card-body").w_full().min_w(0.0).gap(gap);
        if self.stretch {
            body = body.grow(1.0);
        }
        self.build().child(body.child(content))
    }
}

/// Structured GoodMorning bento section card with optional eyebrow/title header, badge, and accent.
pub struct BentoCard<'a> {
    pub key: Option<&'a str>,
    pub title: &'a str,
    pub eyebrow: Option<&'a str>,
    pub badge: Option<(&'a str, BadgeTone)>,
    pub accent_bar: Option<Color>,
    pub padding: f32,
    pub gap: f32,
    pub stretch: bool,
    pub locale: Locale,
    pub theme: &'a Theme,
}

impl<'a> BentoCard<'a> {
    pub fn new(title: &'a str, theme: &'a Theme, locale: Locale) -> Self {
        Self {
            key: None,
            title,
            eyebrow: None,
            badge: None,
            accent_bar: None,
            padding: 16.0,
            gap: 12.0,
            stretch: false,
            locale,
            theme,
        }
    }

    pub fn key(mut self, key: &'a str) -> Self {
        self.key = Some(key);
        self
    }

    pub fn eyebrow(mut self, eyebrow: &'a str) -> Self {
        self.eyebrow = Some(eyebrow);
        self
    }

    pub fn badge(mut self, label: &'a str, tone: BadgeTone) -> Self {
        self.badge = Some((label, tone));
        self
    }

    pub fn accent_bar(mut self, color: Color) -> Self {
        self.accent_bar = Some(color);
        self
    }

    pub fn padding(mut self, padding: f32) -> Self {
        self.padding = padding;
        self
    }

    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }

    /// See [`SurfaceCard::stretch`]; `body` sits in a stretched wrapper.
    pub fn stretch(mut self, stretch: bool) -> Self {
        self.stretch = stretch;
        self
    }

    /// Builds the bento card with a consistently keyed content wrapper across Soft & Pixel styles.
    pub fn build(self, body: El) -> El {
        let t = self.theme;
        let mut sc = SurfaceCard::new(t)
            .padding(self.padding)
            .gap(self.gap)
            .stretch(self.stretch);
        if let Some(k) = self.key {
            sc = sc.key(k);
        }
        if let Some(bar) = self.accent_bar {
            sc = sc.accent_bar(bar);
        }

        let mut heading_col = col().gap(2.0).grow(1.0).min_w(0.0);
        if let Some(eyebrow) = self.eyebrow {
            heading_col = heading_col.child(
                text(eyebrow)
                    .font(t.font_eyebrow(self.locale))
                    .color(t.muted),
            );
        }
        heading_col = heading_col.child(
            text(self.title)
                .font(t.font_heading(self.locale, 17.0))
                .color(t.ink)
                .wrap(),
        );

        let mut header = row()
            .key("bento-header")
            .w_full()
            .items_center()
            .gap(8.0)
            .child(heading_col);
        if let Some((badge_label, tone)) = self.badge {
            header = header.child(Badge::new(badge_label, t, self.locale).tone(tone).build());
        }

        let mut content = col().w_full().min_w(0.0).gap(self.gap);
        let mut body_wrap = col().key("bento-body").w_full().min_w(0.0);
        if self.stretch {
            content = content.grow(1.0);
            body_wrap = body_wrap.grow(1.0);
        }
        sc.build_with(content.child(header).child(body_wrap.child(body)))
    }
}

// ---------------------------------------------------------------------------
// CollapsibleSection
// ---------------------------------------------------------------------------

/// Collapsible disclosure card for Briefing news stories & task project groups with AccessKit
/// `expanded(open)` + `controls(...)`, drawn chevron indicator, and `inline_reveal` body motion.
pub struct CollapsibleSection<'a> {
    pub key: &'a str,
    pub title: &'a str,
    pub subtitle: Option<&'a str>,
    pub count_badge: Option<&'a str>,
    pub open: bool,
    pub reduced_motion: bool,
    pub locale: Locale,
    pub theme: &'a Theme,
}

impl<'a> CollapsibleSection<'a> {
    pub fn new(key: &'a str, title: &'a str, open: bool, theme: &'a Theme, locale: Locale) -> Self {
        Self {
            key,
            title,
            subtitle: None,
            count_badge: None,
            open,
            reduced_motion: false,
            locale,
            theme,
        }
    }

    pub fn subtitle(mut self, subtitle: &'a str) -> Self {
        self.subtitle = Some(subtitle);
        self
    }

    pub fn count_badge(mut self, badge: &'a str) -> Self {
        self.count_badge = Some(badge);
        self
    }

    pub fn reduced_motion(mut self, reduced: bool) -> Self {
        self.reduced_motion = reduced;
        self
    }

    pub fn build<S: 'static>(
        self,
        on_toggle: impl Fn(&mut S) + Clone + 'static,
        body: impl FnOnce() -> El,
    ) -> El {
        let t = self.theme;
        let toggle_key = format!("{}-toggle", self.key);
        let body_key = format!("{}-body", self.key);

        let mut title_col = col().gap(2.0).grow(1.0).min_w(0.0).child(
            text(self.title)
                .font(t.font_heading(self.locale, 17.0))
                .color(t.ink)
                .wrap(),
        );
        if let Some(sub) = self.subtitle {
            title_col = title_col.child(text(sub).font(t.font_caption()).color(t.muted).wrap());
        }

        let chevron_box = el()
            .key("chev-box")
            .a11y_hidden()
            .size(24.0, 24.0)
            .center()
            .fill(t.wash)
            .border(
                if t.is_pixel() { t.pixel_unit } else { 1.0 },
                if t.is_pixel() { t.outline } else { t.line },
            )
            .radius(if t.is_pixel() { 0.0 } else { 7.0 })
            .child(disclosure_chevron(self.open, t));

        let press_cb = on_toggle.clone();
        let a11y_cb = on_toggle;

        let mut header_btn = row()
            .key(toggle_key)
            .role("button")
            .label(self.title.to_string())
            .expanded(self.open)
            .controls(body_key.clone())
            .focusable(true)
            .w_full()
            .min_h(36.0)
            .items_center()
            .gap(10.0)
            .px(4.0)
            .py(2.0)
            .radius(if t.is_pixel() { 0.0 } else { 8.0 })
            .hover_brightness(1.04)
            .focus_ring(2.0, 2.0, t.focus_ring)
            .hit()
            .cursor(Cursor::Pointer);
        if self.reduced_motion {
            header_btn = header_btn
                .instant_changes()
                .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
        }
        let mut header_btn = header_btn
            .on_press(move |s: &mut S| press_cb(s))
            .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
                if action == A11yAction::Click {
                    a11y_cb(s);
                    true
                } else {
                    false
                }
            })
            .child(chevron_box)
            .child(title_col);

        if let Some(count) = self.count_badge {
            header_btn = header_btn.child(Badge::new(count, t, self.locale).build());
        }

        let mut stack = col().w_full().gap(10.0).child(header_btn);

        if self.open {
            let inner = col()
                .key("col-inner")
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .mount_whole()
                .instant_changes()
                .child(body());
            let mut body_wrap = col()
                .key(body_key)
                .w_full()
                .min_w(0.0)
                .pt(8.0)
                .transition(motion::inline_reveal(self.reduced_motion))
                .child(inner);
            if !self.reduced_motion {
                body_wrap = body_wrap.animated_changes();
            }
            stack = stack.child(body_wrap);
        }

        SurfaceCard::new(t)
            .key(self.key)
            .padding(14.0)
            .gap(10.0)
            .build_with(stack)
            .w_full()
    }
}

// ---------------------------------------------------------------------------
// ProgressBar
// ---------------------------------------------------------------------------

/// Reading progress & briefing generation progress bar (`Role::ProgressIndicator`).
pub struct ProgressBar<'a> {
    pub key: Option<&'a str>,
    pub label: Option<&'a str>,
    pub fraction: f32,
    pub width: Option<f32>,
    pub height: f32,
    pub fill_color: Option<Color>,
    pub theme: &'a Theme,
}

impl<'a> ProgressBar<'a> {
    pub fn flex(fraction: f32, theme: &'a Theme) -> Self {
        Self {
            key: None,
            label: None,
            fraction,
            width: None,
            height: 10.0,
            fill_color: None,
            theme,
        }
    }

    pub fn fixed(fraction: f32, width: f32, theme: &'a Theme) -> Self {
        Self {
            width: Some(width),
            ..Self::flex(fraction, theme)
        }
    }

    pub fn key(mut self, key: &'a str) -> Self {
        self.key = Some(key);
        self
    }

    pub fn label(mut self, label: &'a str) -> Self {
        self.label = Some(label);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn fill_color(mut self, color: Color) -> Self {
        self.fill_color = Some(color);
        self
    }

    pub fn build(self) -> El {
        let t = self.theme;
        let clamped = if self.fraction.is_finite() {
            self.fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let pct = f64::from((clamped * 100.0).round());
        let bar_fill = self.fill_color.unwrap_or(t.key);
        let (border_w, border_c, radius, pad) = match t.style {
            StyleKind::Soft => (1.0, t.line, 999.0, 1.0),
            StyleKind::Pixel => (t.pixel_unit, t.outline, 0.0, t.pixel_unit),
        };

        let mut track = row()
            .role("progressbar")
            .range_value(pct, 0.0, 100.0)
            .h(self.height)
            .fill(t.field)
            .border(border_w, border_c)
            .radius(radius)
            .padding(pad);

        if let Some(k) = self.key {
            track = track.key(k);
        }
        if let Some(lbl) = self.label {
            track = track.label(lbl.to_string());
        }
        track = match self.width {
            Some(w) => track.w(w),
            None => track.w_full(),
        };

        if clamped > 0.001 {
            let mut fill_el = el()
                .w(0.0)
                .h_full()
                .grow(clamped.max(0.0001))
                .fill(bar_fill)
                .radius(radius);
            if t.is_pixel() && self.height >= 8.0 {
                fill_el = fill_el.child(
                    el().a11y_hidden()
                        .pin(Some(0.0), Some(0.0), Some(0.0), None)
                        .h(2.0)
                        .fill(Color::WHITE.alpha(0.32)),
                );
            }
            track = track.child(fill_el);
        }
        if clamped < 0.999 {
            track = track.child(el().w(0.0).h_full().grow((1.0 - clamped).max(0.0001)));
        }
        track
    }
}

// ---------------------------------------------------------------------------
// ToastBanner
// ---------------------------------------------------------------------------

/// Non-fade upward scale-pop feedback toast (`toast_pop`) with optional Undo action button.
pub struct ToastBanner<'a> {
    pub key: &'a str,
    pub message: &'a str,
    pub tone: BadgeTone,
    pub action_label: Option<&'a str>,
    pub dismiss_label: Option<&'a str>,
    pub reduced_motion: bool,
    pub locale: Locale,
    pub theme: &'a Theme,
}

impl<'a> ToastBanner<'a> {
    pub fn new(key: &'a str, message: &'a str, theme: &'a Theme, locale: Locale) -> Self {
        Self {
            key,
            message,
            tone: BadgeTone::Accent,
            action_label: None,
            dismiss_label: None,
            reduced_motion: false,
            locale,
            theme,
        }
    }

    pub fn tone(mut self, tone: BadgeTone) -> Self {
        self.tone = tone;
        self
    }

    pub fn action(mut self, label: &'a str) -> Self {
        self.action_label = Some(label);
        self
    }

    pub fn dismiss_label(mut self, label: &'a str) -> Self {
        self.dismiss_label = Some(label);
        self
    }

    pub fn reduced_motion(mut self, reduced: bool) -> Self {
        self.reduced_motion = reduced;
        self
    }

    pub fn build<S: 'static>(
        self,
        on_action: Option<impl Fn(&mut S) + Clone + 'static>,
        on_dismiss: Option<impl Fn(&mut S) + Clone + 'static>,
    ) -> El {
        let t = self.theme;
        let dot_color = match self.tone {
            BadgeTone::Neutral => t.muted,
            BadgeTone::Accent => t.accent,
            BadgeTone::Success => t.success,
            BadgeTone::Warning => t.warning,
            BadgeTone::Danger => t.danger,
            BadgeTone::Rain => t.rain,
        };

        let mut content = row()
            .key("toast-content")
            .w_full()
            .items_center()
            .gap(10.0)
            .child(
                el().a11y_hidden()
                    .size(8.0, 8.0)
                    .fill(dot_color)
                    .radius(if t.is_pixel() { 0.0 } else { 999.0 }),
            )
            .child(
                text(self.message)
                    .font(t.font_body_strong())
                    .color(t.ink)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            );

        if let (Some(act_label), Some(cb)) = (self.action_label, on_action) {
            let act_key = format!("{}-action", self.key);
            content = content.child(
                TactileButton::new(&act_key, act_label, t, self.locale)
                    .kind(ButtonKind::Compact)
                    .reduced_motion(self.reduced_motion)
                    .build(cb),
            );
        }

        if let Some(cb) = on_dismiss {
            let dismiss_key = format!("{}-dismiss", self.key);
            let lbl = self
                .dismiss_label
                .unwrap_or_else(|| self.locale.pick("Dismiss", "关闭"));
            content = content.child(
                TactileButton::new(&dismiss_key, "×", t, self.locale)
                    .a11y_label(lbl)
                    .kind(ButtonKind::Compact)
                    .reduced_motion(self.reduced_motion)
                    .build(cb)
                    .min_w(32.0)
                    .shrink_by(0.0),
            );
        }

        let frame = match t.style {
            StyleKind::Soft => row()
                .key("toast-frame")
                .w_full()
                .px(14.0)
                .py(10.0)
                .fill(t.surface_elevated)
                .border(1.0, t.line)
                .radius(t.card_radius - 4.0)
                .box_shadow(t.card_shadow())
                .mount_whole()
                .instant_changes()
                .child(content),
            StyleKind::Pixel => attach_notched_frame(
                row()
                    .key("toast-frame")
                    .w_full()
                    .px(14.0 + t.pixel_unit)
                    .py(10.0 + t.pixel_unit),
                t.surface_elevated,
                t.bevel_high,
                t.bevel_low,
                t.outline,
                t.drop_shadow,
                t.pixel_unit,
                true,
            )
            .mount_whole()
            .instant_changes()
            .child(content),
        };

        let mut outer = row()
            .key(self.key)
            .role("status")
            .live_region(LiveRegion::Polite)
            .label(self.message.to_string())
            .w_full()
            .transition(motion::toast_pop(self.reduced_motion))
            .child(frame);
        if self.reduced_motion {
            outer = outer.mount_whole().instant_changes();
        } else {
            outer = outer
                .animated_changes()
                .transition_motion(motion::POP, motion::EXIT_TWEEN);
        }
        outer
    }
}

// ---------------------------------------------------------------------------
// DrawerSheet (true Rune modal focus trap + Escape & outside-click dismiss)
// ---------------------------------------------------------------------------

/// Spring-rising modal sheet/overlay (`drawer_rise`) for Quick Chat, Activity drawer, and mobile
/// pickers. Uses Rune's real [`El::modal`] focus trap so background controls stay inert, `Tab`
/// stays trapped inside, and `Escape` or outside clicks dismiss immediately on open.
pub struct DrawerSheet<'a> {
    pub key: &'a str,
    pub title: &'a str,
    pub close_label: Option<&'a str>,
    pub focus_return_key: Option<&'a str>,
    pub max_w: f32,
    pub centered: bool,
    pub reduced_motion: bool,
    pub body_scrolls: bool,
    pub close_key: Option<&'a str>,
    pub body_key: Option<&'a str>,
    pub leading: Option<El>,
    pub footer: Option<El>,
    pub max_h: Option<f32>,
    pub edge_fade: f32,
    pub locale: Locale,
    pub theme: &'a Theme,
}

impl<'a> DrawerSheet<'a> {
    pub fn new(key: &'a str, title: &'a str, theme: &'a Theme, locale: Locale) -> Self {
        Self {
            key,
            title,
            close_label: None,
            focus_return_key: None,
            max_w: 480.0,
            centered: false,
            reduced_motion: false,
            body_scrolls: true,
            close_key: None,
            body_key: None,
            leading: None,
            footer: None,
            max_h: None,
            edge_fade: 0.0,
            locale,
            theme,
        }
    }

    /// Key of the `×` button (default `"{key}-close"`).
    pub fn close_key(mut self, key: &'a str) -> Self {
        self.close_key = Some(key);
        self
    }

    /// Key of the scrolling body (default `"{key}-body-scroll"`). Change it to start a new page
    /// of the same sheet from the top.
    pub fn body_key(mut self, key: &'a str) -> Self {
        self.body_key = Some(key);
        self
    }

    /// Shown before the title, e.g. a portrait.
    pub fn leading(mut self, leading: El) -> Self {
        self.leading = Some(leading);
        self
    }

    /// Stays visible below the scrolling body, e.g. Back and Next.
    pub fn footer(mut self, footer: El) -> Self {
        self.footer = Some(footer);
        self
    }

    pub fn max_h(mut self, max_h: f32) -> Self {
        self.max_h = Some(max_h);
        self
    }

    /// Fades the body's edges (in points) while there is more to scroll to.
    pub fn edge_fade(mut self, width: f32) -> Self {
        self.edge_fade = width.max(0.0);
        self
    }

    pub fn max_w(mut self, max_w: f32) -> Self {
        self.max_w = max_w;
        self
    }

    /// Vertically centers the sheet on desktop viewports when `true`; keeps a bottom sheet when `false`.
    pub fn centered(mut self, centered: bool) -> Self {
        self.centered = centered;
        self
    }

    pub fn close_label(mut self, label: &'a str) -> Self {
        self.close_label = Some(label);
        self
    }

    /// Key of the trigger control that should regain keyboard focus when the drawer closes.
    pub fn focus_return(mut self, trigger_key: &'a str) -> Self {
        self.focus_return_key = Some(trigger_key);
        self
    }

    pub fn reduced_motion(mut self, reduced: bool) -> Self {
        self.reduced_motion = reduced;
        self
    }

    /// Pass `false` when the body has its own scroll pane. Otherwise the sheet's scroll area
    /// clips that pane's bottom edge and scrollbar.
    pub fn body_scrolls(mut self, scrolls: bool) -> Self {
        self.body_scrolls = scrolls;
        self
    }

    pub fn build<S: 'static>(self, on_close: impl Fn(&mut S) + Clone + 'static, body: El) -> El {
        let t = self.theme;
        let close_lbl = self
            .close_label
            .unwrap_or_else(|| self.locale.pick("Close", "关闭"));
        let close_key = self
            .close_key
            .map_or_else(|| format!("{}-close", self.key), str::to_string);
        let body_key = self
            .body_key
            .map_or_else(|| format!("{}-body-scroll", self.key), str::to_string);
        let scrim_key = format!("{}-scrim", self.key);
        let modal_cb = on_close.clone();

        let touch_sz = if self.centered { 36.0 } else { 44.0 };
        let close_icon_color = t.muted;
        let is_pixel = t.is_pixel();
        let close_icon_shape = if is_pixel {
            Shape::with_capacity(10)
                .view_box(16.0, 16.0)
                .rect([3.0, 3.0, 2.0, 2.0], close_icon_color)
                .rect([5.0, 5.0, 2.0, 2.0], close_icon_color)
                .rect([7.0, 7.0, 2.0, 2.0], close_icon_color)
                .rect([9.0, 9.0, 2.0, 2.0], close_icon_color)
                .rect([11.0, 11.0, 2.0, 2.0], close_icon_color)
                .rect([11.0, 3.0, 2.0, 2.0], close_icon_color)
                .rect([9.0, 5.0, 2.0, 2.0], close_icon_color)
                .rect([5.0, 9.0, 2.0, 2.0], close_icon_color)
                .rect([3.0, 11.0, 2.0, 2.0], close_icon_color)
        } else {
            Shape::with_capacity(2)
                .view_box(16.0, 16.0)
                .segment([4.0, 4.0], [12.0, 12.0], 1.8, LineCap::Round, close_icon_color)
                .segment([12.0, 4.0], [4.0, 12.0], 1.8, LineCap::Round, close_icon_color)
        };
        let close_icon = canvas(close_icon_shape).a11y_hidden().size(15.0, 15.0);

        let press_close = on_close.clone();
        let a11y_close = on_close;
        let mut close_btn_base = el()
            .key(&close_key)
            .role("button")
            .label(close_lbl.to_string())
            .focusable(true)
            .min_w(touch_sz)
            .min_h(touch_sz)
            .center()
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.06)
            .press_brightness(0.92)
            .focus_ring(2.0, 2.0, t.focus_ring);
        if self.reduced_motion {
            close_btn_base = close_btn_base
                .instant_changes()
                .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
        } else {
            close_btn_base = close_btn_base
                .press_offset(0.0, 1.0)
                .press_motion(motion::PRESS_DOWN, motion::SNAP);
        }
        let close_btn = match t.style {
            StyleKind::Soft => close_btn_base.fill(t.wash.alpha(0.65)).radius(999.0),
            StyleKind::Pixel => attach_notched_frame(
                close_btn_base,
                t.button_fill,
                t.button_high,
                t.button_low,
                t.outline,
                t.drop_shadow,
                t.pixel_unit,
                false,
            ),
        }
        .on_press(move |s: &mut S| press_close(s))
        .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
            if action == A11yAction::Click {
                a11y_close(s);
                true
            } else {
                false
            }
        })
        .child(close_icon);

        let header = row()
            .w_full()
            .items_center()
            .gap(10.0)
            .children(self.leading)
            .child(
                text(self.title)
                    .font(t.font_heading(self.locale, 18.0))
                    .color(t.ink)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
            .child(close_btn);

        let mut body_scroll = col().key(body_key).w_full().shrink().min_h(0.0);
        if self.body_scrolls {
            body_scroll = body_scroll.scroll(ScrollSpec::default());
            if self.edge_fade > 0.0 {
                body_scroll = body_scroll.scroll_edge_fade(self.edge_fade);
            }
        }
        let body_scroll = body_scroll.child(body);

        let panel_inner = col()
            .key("drawer-content")
            .w_full()
            .shrink()
            .min_h(0.0)
            .gap(12.0)
            .mount_whole()
            .instant_changes()
            .child(header)
            .child(body_scroll)
            .children(self.footer);

        let mut panel_base = col()
            .key(self.key)
            .role("dialog")
            .label(self.title.to_string())
            .modal(true, move |s: &mut S| modal_cb(s))
            .w_full()
            .max_w(self.max_w)
            .shrink()
            .min_h(0.0);
        if let Some(max_h) = self.max_h {
            panel_base = panel_base.max_h(max_h);
        }
        if let Some(trigger) = self.focus_return_key {
            panel_base = panel_base.focus_return(trigger);
        }
        if self.reduced_motion {
            panel_base = panel_base.mount_whole().instant_changes();
        }

        let panel = match t.style {
            StyleKind::Soft => panel_base
                .padding(18.0)
                .fill(t.surface_elevated)
                .border(1.0, t.line)
                .radius(t.card_radius + 4.0)
                .box_shadow(t.card_shadow())
                .child(panel_inner),
            StyleKind::Pixel => attach_notched_frame(
                panel_base.padding(18.0 + t.pixel_unit),
                t.surface_elevated,
                t.bevel_high,
                t.bevel_low,
                t.outline,
                t.drop_shadow,
                t.pixel_unit,
                true,
            )
            .child(panel_inner),
        };

        let mut overlay = el()
            .key(format!("{}-overlay", self.key))
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .transition(motion::drawer_rise(self.reduced_motion));
        if self.reduced_motion {
            overlay = overlay.mount_whole().instant_changes();
        } else {
            overlay = overlay
                .animated_changes()
                .transition_motion(motion::POP, rune::Anim::from(motion::EXIT_TWEEN));
        }

        let mut sheet_host = col()
            .w_full()
            .h_full()
            .padding(16.0)
            .items_center()
            .mount_whole()
            .instant_changes()
            .child(spacer())
            .child(panel);
        if self.centered {
            sheet_host = sheet_host.child(spacer());
        }

        overlay
            .child(
                el().key(scrim_key)
                    .a11y_hidden()
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .fill(t.scrim)
                    .mount_whole()
                    .instant_changes(),
            )
            .child(sheet_host)
    }
}

// ---------------------------------------------------------------------------
// HoverHint
// ---------------------------------------------------------------------------

/// Floating hover hint tooltip rendered cleanly with zero-ghosting enter/exit timing.
pub struct HoverHint<'a> {
    pub key: &'a str,
    pub text: &'a str,
    pub bottom_offset: f32,
    pub reduced_motion: bool,
    pub theme: &'a Theme,
}

impl<'a> HoverHint<'a> {
    pub fn new(key: &'a str, text: &'a str, theme: &'a Theme) -> Self {
        Self {
            key,
            text,
            bottom_offset: 16.0,
            reduced_motion: false,
            theme,
        }
    }

    pub fn bottom_offset(mut self, offset: f32) -> Self {
        self.bottom_offset = offset;
        self
    }

    pub fn reduced_motion(mut self, reduced: bool) -> Self {
        self.reduced_motion = reduced;
        self
    }

    pub fn build(self) -> El {
        let t = self.theme;
        let (enter_curve, exit_curve) = motion::hint_curves(self.reduced_motion);
        let card = SurfaceCard::new(t)
            .padding(10.0)
            .gap(4.0)
            .elevated(true)
            .build_with(text(self.text).font(t.font_caption()).color(t.ink).wrap())
            .instant_changes();

        let mut wrap = el()
            .key(self.key)
            .pin(None, None, Some(14.0), Some(self.bottom_offset))
            .max_w(280.0)
            .transition(motion::screen_enter(
                SlideDirection::Up,
                self.reduced_motion,
            ))
            .transition_motion(enter_curve, exit_curve);
        if self.reduced_motion {
            wrap = wrap.mount_whole();
        }
        wrap.child(card)
    }
}

// ---------------------------------------------------------------------------
// EmptyState & LoadingSkeleton
// ---------------------------------------------------------------------------

/// Friendly empty-state placeholder card with optional icon/art slot and CTA button.
pub struct EmptyState<'a> {
    pub key: &'a str,
    pub title: &'a str,
    pub description: &'a str,
    pub locale: Locale,
    pub theme: &'a Theme,
}

impl<'a> EmptyState<'a> {
    pub fn new(
        key: &'a str,
        title: &'a str,
        description: &'a str,
        theme: &'a Theme,
        locale: Locale,
    ) -> Self {
        Self {
            key,
            title,
            description,
            locale,
            theme,
        }
    }

    pub fn build(self, icon: Option<El>, action: Option<El>) -> El {
        let t = self.theme;
        let mut inner = col().w_full().items_center().gap(8.0).py(12.0);
        if let Some(ic) = icon {
            inner = inner.child(ic);
        }
        inner = inner
            .child(
                text(self.title)
                    .font(t.font_heading(self.locale, 16.0))
                    .color(t.ink),
            )
            .child(
                text(self.description)
                    .font(t.font_body())
                    .color(t.muted)
                    .align(rune::Align::Center)
                    .wrap(),
            );
        if let Some(act) = action {
            inner = inner.child(el().pt(4.0).child(act));
        }

        SurfaceCard::new(t)
            .key(self.key)
            .padding(18.0)
            .gap(8.0)
            .shadow(false)
            .build_with(inner)
            .w_full()
    }
}

/// Non-intrusive loading skeleton placeholder adapting to Soft rounded vs Pixel sharp bars.
pub struct LoadingSkeleton<'a> {
    pub key: &'a str,
    pub lines: usize,
    pub theme: &'a Theme,
}

impl<'a> LoadingSkeleton<'a> {
    pub fn new(key: &'a str, lines: usize, theme: &'a Theme) -> Self {
        Self { key, lines, theme }
    }

    pub fn build(self) -> El {
        let t = self.theme;
        let r = if t.is_pixel() { 0.0 } else { 6.0 };
        let mut box_el = col().key(self.key).busy(true).w_full().gap(8.0);
        let widths = [0.62_f32, 0.96, 0.84, 0.72, 0.90];
        for i in 0..self.lines {
            let frac = widths[i % widths.len()];
            let bar_h = if i == 0 { 16.0 } else { 11.0 };
            let bar_row = row()
                .w_full()
                .child(el().w(0.0).h(bar_h).grow(frac).fill(t.skeleton).radius(r))
                .child(el().w(0.0).h(bar_h).grow((1.0 - frac).max(0.01)));
            box_el = box_el.child(bar_row);
        }
        box_el
    }
}

// ---------------------------------------------------------------------------
// TextInputBox
// ---------------------------------------------------------------------------

/// Framed text input wrapping Rune [`TextEdit`] with Soft rounded or Pixel recessed notched
/// framing, focus ring, WCAG AA placeholder (`>= 4.5:1`), consistent `40pt` height matching
/// [`TactileButton`], optional Enter submit, and Escape blur semantics.
pub struct TextInputBox<'a> {
    pub key: &'a str,
    pub field_label: Option<&'a str>,
    pub a11y_label: &'a str,
    pub placeholder: &'a str,
    pub edit: &'a TextEdit,
    pub single_line: bool,
    pub theme: &'a Theme,
}

impl<'a> TextInputBox<'a> {
    pub fn new(
        key: &'a str,
        a11y_label: &'a str,
        placeholder: &'a str,
        edit: &'a TextEdit,
        theme: &'a Theme,
    ) -> Self {
        Self {
            key,
            field_label: None,
            a11y_label,
            placeholder,
            edit,
            single_line: true,
            theme,
        }
    }

    pub fn field_label(mut self, label: &'a str) -> Self {
        self.field_label = Some(label);
        self
    }

    pub fn multiline(mut self) -> Self {
        self.single_line = false;
        self
    }

    pub fn build<S: 'static>(
        self,
        lens: impl for<'b> Fn(&'b mut S) -> &'b mut TextEdit + 'static,
    ) -> El {
        let mut input = text_input(self.edit, self.theme.font_body())
            .key(self.key)
            .label(self.a11y_label.to_string())
            .placeholder(self.placeholder, self.theme.placeholder)
            .color(self.theme.ink)
            .no_focus_ring()
            .w_full()
            .on_edit(lens);
        if self.single_line {
            input = input.single_line();
        } else {
            input = input.min_h(56.0);
        }
        self.wrap_frame(input)
    }

    pub fn build_with_submit<S: 'static>(
        self,
        lens: impl for<'b> Fn(&'b mut S) -> &'b mut TextEdit + 'static,
        on_submit: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> El {
        let mut input = text_input(self.edit, self.theme.font_body())
            .key(self.key)
            .label(self.a11y_label.to_string())
            .placeholder(self.placeholder, self.theme.placeholder)
            .color(self.theme.ink)
            .no_focus_ring()
            .w_full()
            .on_edit(lens)
            .on_submit(on_submit);
        if self.single_line {
            input = input.single_line();
        } else {
            input = input.min_h(56.0);
        }
        self.wrap_frame(input)
    }

    fn wrap_frame(self, input: El) -> El {
        let t = self.theme;
        let inner = row()
            .key("input-content")
            .w_full()
            .items_center()
            .child(input);
        let min_h = if self.single_line { 40.0 } else { 84.0 };
        let frame = match t.style {
            StyleKind::Soft => row()
                .w_full()
                .min_h(min_h)
                .items_center()
                .px(12.0)
                .py(8.0)
                .fill(t.field)
                .border(1.0, t.line)
                .radius(t.control_radius)
                .focus_within_ring(2.0, 1.0, t.focus_ring)
                .child(inner),
            StyleKind::Pixel => attach_notched_frame(
                row()
                    .w_full()
                    .min_h(min_h)
                    .items_center()
                    .px(12.0 + t.pixel_unit)
                    .py(7.0 + t.pixel_unit),
                t.field,
                t.bevel_low,
                t.field,
                t.outline,
                t.drop_shadow,
                t.pixel_unit,
                false,
            )
            .focus_within_ring(2.0, 1.0, t.focus_ring)
            .child(inner),
        };

        if let Some(lbl) = self.field_label {
            col()
                .w_full()
                .gap(5.0)
                .child(text(lbl).font(t.font_caption()).color(t.muted))
                .child(frame)
        } else {
            frame
        }
    }
}

pub use crate::scroll_rail::{
    RailScrollUpdate, SectionRailItem, SectionRailState, SectionScrollRail,
};

// ---------------------------------------------------------------------------
// ThemedScrollPane (ported & generalized from SebChat's picnic_scroll_pane)
// ---------------------------------------------------------------------------

/// Full (hovered / dragged) thumb width; at rest the thumb draws [`SCROLLBAR_REST_W`] wide.
const SCROLLBAR_W: f32 = 9.0;
const SCROLLBAR_REST_W: f32 = 6.0;
const SCROLLBAR_HIT_W: f32 = 14.0;
const SCROLLBAR_RIGHT_INSET: f32 = 4.0;
const SCROLLBAR_V_INSET: f32 = 6.0;
const SCROLLBAR_MIN_THUMB: f32 = 40.0;
const SCROLLBAR_CACHE_CAP: usize = 128;

#[derive(Clone, Copy, Debug)]
struct ScrollBarMetrics {
    thumb_y: f32,
    thumb_h: f32,
    travel: f32,
    max_y: f32,
}

struct ThemedScrollBarState {
    hit_rect: Live<[f32; 4]>,
    track: Live<[f32; 4]>,
    thumb: Live<[f32; 4]>,
    thumb_fill: Live<Color>,
    /// Drawn thumb width as a fraction of [`SCROLLBAR_W`], sprung between rest and active.
    thumb_w: Live<f32>,
    /// Track visibility: hidden at rest, faded in while hovered or dragged.
    track_opacity: Live<f32>,
    opacity: Live<f32>,
    rest_color: Cell<Color>,
    active_color: Cell<Color>,
    metrics: Cell<Option<ScrollBarMetrics>>,
    hovered: Cell<bool>,
    pressed: Cell<bool>,
    drag_start_thumb_y: Cell<f32>,
}

impl ThemedScrollBarState {
    fn new(rest: Color, active: Color) -> Self {
        Self {
            hit_rect: Live::new([0.0; 4]),
            track: Live::new([0.0; 4]),
            thumb: Live::new([0.0; 4]),
            thumb_fill: Live::new(rest),
            thumb_w: Live::new(SCROLLBAR_REST_W / SCROLLBAR_W),
            track_opacity: Live::new(0.0),
            opacity: Live::new(0.0),
            rest_color: Cell::new(rest),
            active_color: Cell::new(active),
            metrics: Cell::new(None),
            hovered: Cell::new(false),
            pressed: Cell::new(false),
            drag_start_thumb_y: Cell::new(0.0),
        }
    }

    fn update_colors(&self, rest: Color, active: Color) {
        self.rest_color.set(rest);
        self.active_color.set(active);
        self.thumb_fill
            .snap(if self.engaged() { active } else { rest });
    }

    fn engaged(&self) -> bool {
        self.hovered.get() || self.pressed.get()
    }

    /// Retargets thumb color, width, and track fade; bound springs animate them.
    fn sync_engaged(&self) {
        let on = self.engaged();
        self.thumb_fill.set(if on {
            self.active_color.get()
        } else {
            self.rest_color.get()
        });
        self.thumb_w.set(if on {
            1.0
        } else {
            SCROLLBAR_REST_W / SCROLLBAR_W
        });
        self.track_opacity.set(if on { 1.0 } else { 0.0 });
    }

    fn set_hovered(&self, inside: bool) {
        self.hovered.set(inside);
        self.sync_engaged();
    }

    fn update_scroll(&self, pos: ScrollPos) {
        let vw = if pos.drawn[0] > 0.0 {
            pos.drawn[0]
        } else {
            pos.viewport[0]
        };
        let vh = if pos.drawn[1] > 0.0 {
            pos.drawn[1]
        } else {
            pos.viewport[1]
        };
        let max_y = pos.max[1];
        let track_h = (vh - 2.0 * SCROLLBAR_V_INSET).max(0.0);
        let overflows = vh > 0.0 && max_y > 0.5 && track_h > 0.0;
        if !overflows {
            self.hit_rect.snap([0.0; 4]);
            self.track.snap([0.0; 4]);
            self.thumb.snap([0.0; 4]);
            self.opacity.snap(0.0);
            self.metrics.set(None);
            self.pressed.set(false);
            self.hovered.set(false);
            self.sync_engaged();
            return;
        }
        let content_h = vh + max_y;
        let thumb_h = (track_h * vh / content_h)
            .max(SCROLLBAR_MIN_THUMB)
            .min(track_h);
        let travel = (track_h - thumb_h).max(0.0);
        let ratio = (pos.offset[1] / max_y).clamp(0.0, 1.0);
        let thumb_y = ratio * travel;
        let hit_pad = (SCROLLBAR_HIT_W - SCROLLBAR_W) * 0.5;
        let track_x = (vw - SCROLLBAR_W - SCROLLBAR_RIGHT_INSET).max(0.0);
        let hit_x = (track_x - hit_pad).max(0.0);
        let track_local_x = track_x - hit_x;
        self.hit_rect
            .snap([hit_x, SCROLLBAR_V_INSET, SCROLLBAR_HIT_W, track_h]);
        self.track.snap([track_local_x, 0.0, SCROLLBAR_W, track_h]);
        self.thumb
            .snap([track_local_x, thumb_y, SCROLLBAR_W, thumb_h]);
        self.opacity.snap(1.0);
        self.metrics.set(Some(ScrollBarMetrics {
            thumb_y,
            thumb_h,
            travel,
            max_y,
        }));
    }

    fn handle_drag(&self, target: &str, d: &Drag, tx: &mut Tx) {
        match d.phase {
            Phase::Down => {
                let Some(m) = self.metrics.get() else {
                    return;
                };
                self.pressed.set(true);
                self.sync_engaged();
                if d.y >= m.thumb_y && d.y <= m.thumb_y + m.thumb_h {
                    self.drag_start_thumb_y.set(m.thumb_y);
                } else {
                    let target_top = (d.y - m.thumb_h * 0.5).clamp(0.0, m.travel);
                    self.drag_start_thumb_y.set(target_top);
                    let target_scroll = if m.travel > 0.0 {
                        (target_top / m.travel) * m.max_y
                    } else {
                        0.0
                    };
                    tx.scroll_bar_to(target, 0.0, target_scroll);
                }
            }
            Phase::Move => {
                if !self.pressed.get() {
                    return;
                }
                let Some(m) = self.metrics.get() else {
                    return;
                };
                let target_top = (self.drag_start_thumb_y.get() + d.dy).clamp(0.0, m.travel);
                let target_scroll = if m.travel > 0.0 {
                    (target_top / m.travel) * m.max_y
                } else {
                    0.0
                };
                tx.scroll_bar_to(target, 0.0, target_scroll);
            }
            Phase::Up => {
                self.pressed.set(false);
                self.sync_engaged();
            }
        }
    }
}

#[derive(Default)]
struct ThemedBarStore(HashMap<String, Rc<ThemedScrollBarState>>);

fn kept_themed_bar(area_path: &str, rest: Color, active: Color) -> Rc<ThemedScrollBarState> {
    let slot = runtime_slot(ThemedBarStore::default, None);
    let mut guard = slot.borrow_mut();
    if let Some(existing) = guard.0.get(area_path) {
        existing.update_colors(rest, active);
        return Rc::clone(existing);
    }
    if guard.0.len() >= SCROLLBAR_CACHE_CAP {
        guard.0.retain(|_, bar| Rc::strong_count(bar) > 1);
    }
    let created = Rc::new(ThemedScrollBarState::new(rest, active));
    guard.0.insert(area_path.to_owned(), Rc::clone(&created));
    created
}

/// Reusable vertical scroll pane with a Soft rounded or Pixel beveled draggable scrollbar that
/// hides automatically when content fits.
pub struct ThemedScrollPane<'a> {
    pub key: &'a str,
    pub show_scrollbar: bool,
    pub max_h: Option<f32>,
    pub stick_bottom: bool,
    pub edge_fade: f32,
    pub reduced_motion: bool,
    pub theme: &'a Theme,
}

impl<'a> ThemedScrollPane<'a> {
    pub fn new(key: &'a str, theme: &'a Theme) -> Self {
        Self {
            key,
            show_scrollbar: true,
            max_h: None,
            stick_bottom: false,
            edge_fade: 0.0,
            reduced_motion: false,
            theme,
        }
    }

    pub fn show_scrollbar(mut self, show: bool) -> Self {
        self.show_scrollbar = show;
        self
    }

    pub fn max_h(mut self, max_h: f32) -> Self {
        self.max_h = Some(max_h);
        self
    }

    pub fn stick_bottom(mut self, stick: bool) -> Self {
        self.stick_bottom = stick;
        self
    }

    /// Snaps the thumb between its resting and hovered width instead of springing.
    pub fn reduced_motion(mut self, reduced: bool) -> Self {
        self.reduced_motion = reduced;
        self
    }

    /// Adds a gentle top/bottom scroll edge fade cue (in logical points) when content overflows.
    pub fn edge_fade(mut self, width: f32) -> Self {
        self.edge_fade = width.max(0.0);
        self
    }

    pub fn build(self, content: El) -> El {
        self.build_inner(content, |viewport| viewport)
    }

    /// [`Self::build`] that also reports every scroll to the app state. Call [`Tx::live_only`]
    /// when a report changes nothing on screen.
    pub fn build_observed<S: 'static>(
        self,
        content: El,
        on_scroll: impl Fn(&mut S, ScrollPos, &mut Tx) + 'static,
    ) -> El {
        self.build_inner(content, |viewport| {
            viewport.on_scroll_offset_state(on_scroll)
        })
    }

    fn build_inner(self, content: El, observe: impl FnOnce(El) -> El) -> El {
        let spec = ScrollSpec {
            stick_bottom: self.stick_bottom,
        };
        if !self.show_scrollbar {
            let mut vp = col().key(self.key).w_full().scroll(spec).child(content);
            if self.edge_fade > 0.0 {
                vp = vp.scroll_edge_fade(self.edge_fade);
            }
            if let Some(mh) = self.max_h {
                vp = vp.max_h(mh).shrink().min_h(0.0);
            } else {
                vp = vp.grow(1.0).shrink().min_h(0.0);
            }
            return observe(vp);
        }

        let t = *self.theme;
        let reduced = self.reduced_motion;
        let rest_color = if t.is_pixel() {
            t.key_high
        } else {
            t.muted.alpha(0.62)
        };
        let active_color = if t.is_pixel() {
            t.key
        } else {
            t.accent.alpha(0.85)
        };
        let radius = if t.is_pixel() { 0.0 } else { 999.0 };
        // A 6pt Pixel thumb still needs a visible core between its two outline edges.
        let border_w = if t.is_pixel() { 1.0 } else { 0.0 };
        let track_border = if t.is_pixel() {
            t.line
        } else {
            Color::TRANSPARENT
        };
        let thumb_border = if t.is_pixel() {
            t.outline
        } else {
            Color::TRANSPARENT
        };

        let scroll_key = self.key.to_owned();
        let area_key = format!("{}-area", self.key);
        let hit_key = format!("{}-scrollbar-hit", self.key);
        let track_key = format!("{}-scrollbar", self.key);
        let thumb_key = format!("{}-scrollbar-thumb", self.key);

        let mut viewport = col().key(self.key).w_full();
        viewport = if let Some(mh) = self.max_h {
            viewport.max_h(mh).shrink().min_h(0.0)
        } else {
            viewport.grow(1.0).shrink().min_h(0.0)
        };
        let mut viewport = viewport.scroll(spec);
        if self.edge_fade > 0.0 {
            viewport = viewport.scroll_edge_fade(self.edge_fade);
        }
        let viewport = observe(viewport)
            .child(content)
            .bind_path(move |viewport_path, patch| {
                let area_path = viewport_path.rsplit_once('/').map_or("", |(p, _)| p);
                let bar = kept_themed_bar(area_path, rest_color, active_color);
                patch.on_scroll_offset(move |pos| bar.update_scroll(pos));
            });

        let mut outer = col().key(area_key).w_full();
        if let Some(mh) = self.max_h {
            outer = outer.max_h(mh).shrink().min_h(0.0);
        } else {
            outer = outer.grow(1.0).min_h(0.0);
        }
        outer.child(viewport).bind_path(move |area_path, patch| {
            let bar = kept_themed_bar(area_path, rest_color, active_color);
            let target = child_path(area_path, &scroll_key);
            let bar_hover = Rc::clone(&bar);
            let bar_drag = Rc::clone(&bar);
            let drag_target = target.clone();
            // `live_rect` places the thumb exactly on scroll; only its width and color spring.
            let mut thumb = el()
                .key(thumb_key.clone())
                .absolute(0.0, 0.0)
                .live_rect(&bar.thumb)
                .border(border_w, thumb_border)
                .radius(radius);
            let mut track = el()
                .key(track_key.clone())
                .a11y_hidden()
                .absolute(0.0, 0.0)
                .live_rect(&bar.track);
            if reduced {
                thumb = thumb.live_fill(&bar.thumb_fill).live_w_frac(&bar.thumb_w);
                track = track.live_opacity(&bar.track_opacity);
            } else {
                thumb = thumb
                    .live_fill(bar.thumb_fill.smooth(motion::RAIL_WIDEN))
                    .live_w_frac(bar.thumb_w.smooth(motion::RAIL_WIDEN));
                track = track.live_opacity(bar.track_opacity.smooth(motion::RAIL_WIDEN));
            }
            let track = track
                .fill(if t.is_pixel() {
                    t.field
                } else {
                    t.wash.alpha(0.55)
                })
                .border(border_w, track_border)
                .radius(radius);
            let hit_strip = el()
                .key(hit_key.clone())
                .absolute(0.0, 0.0)
                .live_rect(&bar.hit_rect)
                .live_opacity(&bar.opacity)
                .cursor(Cursor::Pointer)
                .a11y_hidden()
                .wheel_scrolls(target)
                .on_hover_change_any(move |inside, tx| {
                    tx.live_only();
                    bar_hover.set_hovered(inside);
                })
                .on_drag_any(move |d, tx| {
                    tx.live_only();
                    bar_drag.handle_drag(&drag_target, d, tx);
                })
                .child(track)
                .child(thumb);
            patch.child(hit_strip);
        })
    }
}

// ---------------------------------------------------------------------------
// Cozy GoodMorning Visual Primitives (Scenery, Celestial Emblem, Editorial
// Section Header, Speech Bubble, Commentary Note, Portrait Avatar, Quick Chat
// Pill, and Task Check Marker)
// ---------------------------------------------------------------------------

/// Full authentic scenic background for every one of GoodMorning's 12 Day & Night color schemes
/// (`MorningSky`, `FirstLight`, `Warm`, `Classic`, `GrassBlock`, `Picnic`, `Starry`, `CityLights`,
/// `MidnightViolet`, etc.), pinned behind foreground content (`a11y_hidden`).
pub struct SceneBackdrop<'a> {
    pub theme: &'a Theme,
    pub assets: Option<&'a AssetRegistry>,
    pub briefing_sky: bool,
    pub viewport: (f32, f32),
}

impl<'a> SceneBackdrop<'a> {
    pub fn new(theme: &'a Theme, assets: Option<&'a AssetRegistry>) -> Self {
        Self {
            theme,
            assets,
            briefing_sky: true,
            viewport: (1440.0, 900.0),
        }
    }

    /// Selects whether `MorningSky` uses the higher-flying `morning-sky-briefing.svg` bird flock
    /// (default `true`) or `morning-sky.svg`.
    pub fn briefing_sky(mut self, briefing: bool) -> Self {
        self.briefing_sky = briefing;
        self
    }

    /// Provides the current viewport `(width, height)` in logical points so scenic artwork keeps
    /// its true aspect ratio and seamless bottom/top gradient dissolves on every screen size.
    pub fn viewport(mut self, viewport: (f32, f32)) -> Self {
        self.viewport = viewport;
        self
    }

    pub fn build(self) -> El {
        let t = self.theme;
        let vw = if self.viewport.0.is_finite() && self.viewport.0 > 0.0 {
            self.viewport.0
        } else {
            1440.0
        };
        let vh = if self.viewport.1.is_finite() && self.viewport.1 > 0.0 {
            self.viewport.1
        } else {
            900.0
        };
        let h_anchor = if vw < 700.0 {
            rune::Align::End
        } else {
            rune::Align::Center
        };
        let mut layer = el()
            .key("gm-scene-backdrop")
            .instant_changes()
            .motion(rune::Spring::NONE)
            .a11y_hidden()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(t.canvas);

        match t.scene {
            SceneKind::MorningSky => {
                // Soft sky-blue atmospheric canopy fading smoothly via linear gradient (supported
                // identically on both live Web WASM CpuPainter and GPU renderers — zero hard seam).
                layer = layer.child(
                    el().key("scene-sky-wash")
                        .pin(Some(0.0), Some(0.0), Some(0.0), None)
                        .w_full()
                        .h(400.0)
                        .gradient(rgb_hex(0xCFE4F3).alpha(0.62), rgb_hex(0xCFE4F3).alpha(0.0)),
                );
                if let Some(reg) = self.assets {
                    // Preserve `morning-clouds.webp`'s natural 1600x1000 aspect ratio (0.625)
                    // and dissolve its lower 260pt seamlessly into `t.canvas`.
                    let clouds_h = (vw * 0.625).clamp(520.0, 1100.0);
                    let fade_h = 260.0_f32.min(clouds_h * 0.55);
                    layer = layer
                        .child(
                            el().key("scene-clouds-top")
                                .pin(Some(0.0), Some(0.0), Some(0.0), None)
                                .w_full()
                                .h(clouds_h)
                                .pixels_fit(
                                    reg.scene_art(SceneArt::MorningCloudsWebp).pixels(),
                                    SurfaceFit::Fill,
                                )
                                .surface_anchor(h_anchor, rune::Align::Start)
                                .image_filter(ImageFilter::Linear),
                        )
                        .child(
                            el().key("scene-clouds-fade")
                                .pin(Some(0.0), Some(clouds_h - fade_h), Some(0.0), None)
                                .w_full()
                                .h(fade_h + 4.0)
                                .gradient(t.canvas.alpha(0.0), t.canvas),
                        );
                }
                // Soft decorative bird flock tucked in open upper-center sky space, clear of
                // top-left brand, top-right nav pills, and schedule controls.
                let bird_color = rgb_hex(0x8FAFC2).alpha(0.46);
                let birds_y_base = if self.briefing_sky { 24.0 } else { 20.0 };
                layer = layer.child(
                    canvas_with(move |[w, _h], _| {
                        if w < 520.0 {
                            return Shape::new();
                        }
                        let ox = w * 0.43;
                        let oy = birds_y_base;
                        let mut s = Shape::with_capacity(8);
                        // Gentle 4-bird flock drifting in open sky
                        for &(dx, dy, sc) in &[
                            (0.0_f32, 6.0_f32, 0.92_f32),
                            (44.0, 14.0, 0.72),
                            (82.0, 4.0, 0.62),
                            (114.0, 12.0, 0.50),
                        ] {
                            let x0 = ox + dx;
                            let y0 = oy + dy;
                            let bird = Path::new()
                                .move_to([x0 - 15.0 * sc, y0 + 2.0 * sc])
                                .quad_to([x0 - 7.0 * sc, y0 - 6.0 * sc], [x0, y0 + 1.5 * sc])
                                .quad_to(
                                    [x0 + 7.5 * sc, y0 - 7.5 * sc],
                                    [x0 + 16.0 * sc, y0 - 4.0 * sc],
                                );
                            s = s.stroke_path(&bird, 2.0 * sc.max(0.65), LineCap::Round, bird_color);
                        }
                        s
                    })
                    .key("scene-sky-birds")
                    .pin(Some(0.0), Some(0.0), Some(0.0), None)
                    .w_full()
                    .h(120.0),
                );
            }
            SceneKind::FirstLight => {
                // Use real linear gradients instead of `.mask_fade_y` so WebGL2 and CpuPainter
                // both dissolve seamlessly with zero horizontal cut. Preserve `first-light.svg`'s
                // natural 1600x1800 aspect ratio (1.125) anchored at the top.
                layer = layer.child(
                    el().key("scene-first-light-glow")
                        .pin(Some(0.0), Some(0.0), Some(0.0), None)
                        .w_full()
                        .h(320.0)
                        .gradient(rgba_hex(0xF6D3A2, 0x42), rgba_hex(0xF6D3A2, 0x00)),
                );
                if let Some(reg) = self.assets {
                    let art_h = (vw * 1.125).clamp(760.0, 1800.0);
                    let fade_h = 320.0_f32.min(art_h * 0.4);
                    layer = layer
                        .child(
                            el().key("scene-first-light-svg")
                                .pin(Some(0.0), Some(0.0), Some(0.0), None)
                                .w_full()
                                .h(art_h)
                                .pixels_fit(
                                    reg.scene_art(SceneArt::FirstLightSvg).pixels(),
                                    SurfaceFit::Fill,
                                )
                                .surface_anchor(h_anchor, rune::Align::Start)
                                .image_filter(ImageFilter::Linear),
                        )
                        .child(
                            el().key("scene-first-light-fade")
                                .pin(Some(0.0), Some(art_h - fade_h), Some(0.0), None)
                                .w_full()
                                .h(fade_h + 4.0)
                                .gradient(t.canvas.alpha(0.0), t.canvas),
                        );
                }
            }
            SceneKind::WarmDay => {
                // Silky multi-step sunlit parchment glow (12 feathered rings, zero banding)
                layer = layer.child(
                    canvas_with(|[w, h], _| {
                        if w <= 0.0 || h <= 0.0 {
                            return Shape::new();
                        }
                        let mut s = Shape::with_capacity(14);
                        let cx = w * 0.86;
                        let cy = h * 0.14;
                        let max_r = w.max(h) * 0.48;
                        for i in 0..12 {
                            let t = 1.0 - (i as f32 / 12.0);
                            let r = max_r * t;
                            s = s.rounded_rect(
                                [cx - r, cy - r, r * 2.0, r * 2.0],
                                r,
                                rgb_hex(0xE8B96A).alpha(0.016),
                            );
                        }
                        s
                    })
                    .key("scene-warm-glow")
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)),
                );
            }
            SceneKind::ClassicDay => {
                layer = layer.child(
                    el().key("scene-classic-day-wash")
                        .pin(Some(0.0), Some(0.0), Some(0.0), None)
                        .w_full()
                        .h(260.0)
                        .gradient(rgba_hex(0xDCE7D8, 0x55), rgba_hex(0xDCE7D8, 0x00)),
                );
            }
            SceneKind::GrassBlockDay => {
                if let Some(reg) = self.assets {
                    let grass_h = (vw * 0.9375).clamp(520.0, vh.max(600.0) * 1.15);
                    let stone_top = (grass_h * 0.45).max(220.0);
                    layer = layer
                        .child(
                            el().key("scene-grass-stone-day")
                                .pin(Some(0.0), Some(stone_top), Some(0.0), Some(0.0))
                                .pixels_tile(
                                    reg.scene_art(SceneArt::GrassBlockStoneDaySvg).pixels(),
                                    [128.0, 128.0],
                                )
                                .image_filter(ImageFilter::Nearest),
                        )
                        .child(
                            el().key("scene-grass-top-day")
                                .pin(Some(0.0), Some(0.0), Some(0.0), None)
                                .w_full()
                                .h(grass_h)
                                .pixels_fit(
                                    reg.scene_art(SceneArt::GrassBlockDaySvg).pixels(),
                                    SurfaceFit::Fill,
                                )
                                .surface_anchor(h_anchor, rune::Align::Start)
                                .image_filter(ImageFilter::Nearest),
                        );
                }
            }
            SceneKind::GrassBlockNight => {
                if let Some(reg) = self.assets {
                    let grass_h = (vw * 0.9375).clamp(520.0, vh.max(600.0) * 1.15);
                    let stone_top = (grass_h * 0.45).max(220.0);
                    layer = layer
                        .child(
                            el().key("scene-grass-stone-night")
                                .pin(Some(0.0), Some(stone_top), Some(0.0), Some(0.0))
                                .pixels_tile(
                                    reg.scene_art(SceneArt::GrassBlockStoneNightSvg).pixels(),
                                    [128.0, 128.0],
                                )
                                .image_filter(ImageFilter::Nearest),
                        )
                        .child(
                            el().key("scene-grass-top-night")
                                .pin(Some(0.0), Some(0.0), Some(0.0), None)
                                .w_full()
                                .h(grass_h)
                                .pixels_fit(
                                    reg.scene_art(SceneArt::GrassBlockNightSvg).pixels(),
                                    SurfaceFit::Fill,
                                )
                                .surface_anchor(h_anchor, rune::Align::Start)
                                .image_filter(ImageFilter::Nearest),
                        );
                }
            }
            SceneKind::PicnicDay => {
                if let Some(reg) = self.assets {
                    layer = layer.child(
                        el().key("scene-picnic-day")
                            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                            .pixels_tile(
                                reg.scene_art(SceneArt::PicnicDaySvg).pixels(),
                                [48.0, 48.0],
                            )
                            .image_filter(ImageFilter::Nearest),
                    );
                }
            }
            SceneKind::PicnicNight => {
                if let Some(reg) = self.assets {
                    layer = layer.child(
                        el().key("scene-picnic-night")
                            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                            .pixels_tile(
                                reg.scene_art(SceneArt::PicnicNightSvg).pixels(),
                                [48.0, 48.0],
                            )
                            .image_filter(ImageFilter::Nearest),
                    );
                }
            }
            SceneKind::Starry => {
                // Upper cosmic nebula glow (12 feathered rings matching `radial-gradient(ellipse at 65% 12%, #24385b66, transparent 65%)`)
                layer = layer.child(
                    canvas_with(|[w, h], _| {
                        if w <= 0.0 || h <= 0.0 {
                            return Shape::new();
                        }
                        let mut s = Shape::with_capacity(14);
                        let cx = w * 0.65;
                        let cy = h * 0.14;
                        let max_r = w.max(h) * 0.54;
                        for i in 0..12 {
                            let t = 1.0 - (i as f32 / 12.0);
                            let r = max_r * t;
                            s = s.rounded_rect(
                                [cx - r, cy - r * 0.72, r * 2.0, r * 1.44],
                                r,
                                rgb_hex(0x2A436D).alpha(0.032),
                            );
                        }
                        s
                    })
                    .key("scene-starry-glow")
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)),
                );
                if let Some(reg) = self.assets {
                    layer = layer.child(
                        el().key("scene-starry-svg")
                            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                            .opacity(0.92)
                            .pixels_fit(
                                reg.scene_art(SceneArt::StarrySkySvg).pixels(),
                                SurfaceFit::Fill,
                            )
                            .surface_anchor(rune::Align::Center, rune::Align::Start)
                            .image_filter(ImageFilter::Linear),
                    );
                }
            }
            SceneKind::CityLights => {
                layer = layer.child(
                    el().key("scene-city-horizon")
                        .pin(Some(0.0), None, Some(0.0), Some(0.0))
                        .w_full()
                        .h(260.0)
                        .gradient(rgba_hex(0xF2C27B, 0x00), rgba_hex(0xF2C27B, 0x16)),
                );
                if let Some(reg) = self.assets {
                    // Preserve `city-lights.svg`'s 1600x1000 aspect ratio anchored at the bottom
                    // with a soft upper fade scrim into `t.canvas`.
                    let city_h = (vw * 0.625).clamp(320.0, 960.0);
                    let fade_h = 140.0_f32.min(city_h * 0.45);
                    layer = layer
                        .child(
                            el().key("scene-city-lights-svg")
                                .pin(Some(0.0), None, Some(0.0), Some(0.0))
                                .w_full()
                                .h(city_h)
                                .pixels_fit(
                                    reg.scene_art(SceneArt::CityLightsSvg).pixels(),
                                    SurfaceFit::Fill,
                                )
                                .surface_anchor(rune::Align::Center, rune::Align::End)
                                .image_filter(ImageFilter::Linear),
                        )
                        .child(
                            el().key("scene-city-lights-fade")
                                .pin(Some(0.0), None, Some(0.0), Some(city_h - fade_h))
                                .w_full()
                                .h(fade_h + 4.0)
                                .gradient(t.canvas, t.canvas.alpha(0.0)),
                        );
                }
            }
            SceneKind::MidnightViolet => {
                layer = layer.child(
                    canvas_with(|[w, h], _| {
                        if w <= 0.0 || h <= 0.0 {
                            return Shape::new();
                        }
                        let mut s = Shape::with_capacity(6);
                        let r1 = w.max(h) * 0.44;
                        s = s
                            .rounded_rect(
                                [w * 0.78 - r1, h * 0.12 - r1, r1 * 2.0, r1 * 2.0],
                                r1,
                                rgb_hex(0xBD93F9).alpha(0.09),
                            )
                            .rounded_rect(
                                [
                                    w * 0.78 - r1 * 0.55,
                                    h * 0.12 - r1 * 0.55,
                                    r1 * 1.1,
                                    r1 * 1.1,
                                ],
                                r1 * 0.55,
                                rgb_hex(0xFF79C6).alpha(0.07),
                            );
                        s
                    })
                    .key("scene-mv-glow")
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)),
                );
            }
            SceneKind::ClassicNight => {
                layer = layer.child(
                    canvas_with(|[w, h], _| {
                        if w <= 0.0 || h <= 0.0 {
                            return Shape::new();
                        }
                        let r = w.max(h) * 0.40;
                        Shape::with_capacity(2).rounded_rect(
                            [w * 0.80 - r, h * 0.14 - r, r * 2.0, r * 2.0],
                            r,
                            rgb_hex(0xD8BD8B).alpha(0.08),
                        )
                    })
                    .key("scene-classic-night-glow")
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)),
                );
            }
        }

        layer
    }
}

/// Convenience helper for [`SceneBackdrop`].
pub fn scene_backdrop(theme: &Theme, assets: Option<&AssetRegistry>) -> El {
    SceneBackdrop::new(theme, assets).build()
}

/// Drawn cozy celestial hero emblem matching `morning-mobile.png` & `evening.png`:
/// - Day (`!is_night`): pixel sun with a pixel cloud and golden sparkles.
/// - Night (`is_night`): stepped pixel crescent moon with golden sparkles.
///
/// Soft and Pixel styles share the same pixel sprites, drawn in whole device pixels.
pub struct HeroSkyEmblem<'a> {
    pub theme: &'a Theme,
    pub is_night: bool,
    pub rainy: bool,
    pub width: f32,
    pub height: f32,
}

impl<'a> HeroSkyEmblem<'a> {
    pub fn new(theme: &'a Theme, is_night: bool) -> Self {
        Self {
            theme,
            is_night,
            rainy: false,
            width: 196.0,
            height: 162.0,
        }
    }

    pub fn rainy(mut self, rainy: bool) -> Self {
        self.rainy = rainy;
        self
    }

    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    pub fn build(self) -> El {
        let is_night = self.is_night;
        let rainy = self.rainy;
        let warm_spark = if is_night {
            rgb_hex(0xD8BD8B)
        } else {
            rgb_hex(0xD9A85A)
        };

        canvas_with(move |size, scale| {
            if is_night {
                pixel_moon(size, scale, warm_spark)
            } else if rainy {
                pixel_rain(size, scale, rgb_hex(0x7DA8C8))
            } else {
                pixel_sun(size, scale, warm_spark)
            }
        })
        .key(if is_night {
            "gm-hero-emblem-night"
        } else if rainy {
            "gm-hero-emblem-rain"
        } else {
            "gm-hero-emblem-day"
        })
        .a11y_hidden()
        .size(self.width, self.height)
    }
}

/// Cell grid shared by everything in one sky emblem. Coordinates are in cells from the center of a
/// `SUN_CELLS` or `MOON_CELLS` wide body, so body, halo and sparkles stay concentric.
struct SkyGrid {
    center: [f32; 2],
    /// Side of one cell in points: always a whole number of device pixels.
    cell: f32,
    /// Half the body width in cells. Its fraction (`.5` for an odd body) is where cell edges lie.
    half: f32,
}

const SUN_CELLS: usize = 13;
const MOON_CELLS: usize = 16;

impl SkyGrid {
    fn new([w, h]: [f32; 2], scale: f32, body_cells: usize) -> Self {
        let snap = |v: f32| (v * scale).round() / scale;
        let cell = (((w / 24.2).min(h / 21.5) * scale).floor() / scale).max(1.0 / scale);
        let half = body_cells as f32 * 0.5;
        let center = |len: f32| snap(len * 0.5 - half * cell) + half * cell;
        Self {
            center: [center(w), center(h)],
            cell,
            half,
        }
    }

    fn rect(&self, s: Shape, [x, y, w, h]: [f32; 4], color: Color) -> Shape {
        let ([cx, cy], c) = (self.center, self.cell);
        s.rect([cx + x * c, cy + y * c, w * c, h * c], color)
    }

    /// Paints rows of one-byte cells from `origin`; `color` maps a byte to its fill.
    fn sprite(
        &self,
        mut s: Shape,
        rows: &[&str],
        [ox, oy]: [f32; 2],
        color: impl Fn(u8) -> Option<Color>,
    ) -> Shape {
        for (y, line) in rows.iter().enumerate() {
            let mut x = 0;
            for run in line.as_bytes().chunk_by(|a, b| a == b) {
                if let Some(fill) = color(run[0]) {
                    let rect = [ox + x as f32, oy + y as f32, run.len() as f32, 1.0];
                    s = self.rect(s, rect, fill);
                }
                x += run.len();
            }
        }
        s
    }

    /// Two flat stepped halo rings around the body.
    fn halo(&self, mut s: Shape, color: Color) -> Shape {
        let edge = self.half.fract();
        for radius in [self.half + 2.3, self.half + 1.2] {
            let rows = (radius - edge).ceil() + edge;
            for i in 0..(rows * 2.0) as usize {
                let y = i as f32 - rows;
                let dy = y + 0.5;
                let reach = (radius * radius - dy * dy).max(0.0).sqrt();
                let half = (reach - edge).round() + edge;
                if reach > 0.0 && half > 0.0 {
                    s = self.rect(s, [-half, y, half * 2.0, 1.0], color);
                }
            }
        }
        s
    }

    /// Sparkles just outside the halo: one four-pointed star and two single cells.
    fn sparkles(&self, s: Shape, color: Color) -> Shape {
        let r = self.half;
        let s = self.rect(s, [r + 1.0, -r - 1.0, 3.0, 1.0], color);
        let s = self.rect(s, [r + 2.0, -r - 2.0, 1.0, 3.0], color);
        let s = self.rect(s, [-r - 2.0, -r, 1.0, 1.0], color);
        self.rect(s, [r + 3.0, -2.0 - r.fract(), 1.0, 1.0], color.alpha(0.8))
    }
}

/// The sun, with a cloud tucked under its lower left. It has fewer cells than [`pixel_moon`]
/// because a full disc looks heavier than a crescent of the same width.
fn pixel_sun(size: [f32; 2], scale: f32, spark: Color) -> Shape {
    // `o` outline, `h` highlight, `m` body, `s` shade
    const SUN: [&str; SUN_CELLS] = [
        "    ooooo    ",
        "  oohhhmmoo  ",
        " ohhhhmmmmso ",
        " ohhhmmmmmso ",
        "ohhhmmmmmmsso",
        "ohhmmmmmmmsso",
        "ohmmmmmmmmsso",
        "ommmmmmmmmsso",
        "ommmmmmmmssso",
        " ommmmmmssso ",
        " osmmmmsssso ",
        "  oosssssoo  ",
        "    ooooo    ",
    ];
    // `w` cloud, `e` its shaded underside
    const CLOUD: [&str; 5] = [
        "   www   ww   ",
        "  wwwwwwwwwww ",
        " wwwwwwwwwwww ",
        "wwwwwwwwwwwwww",
        "eeeeeeeeeeeeee",
    ];
    let grid = SkyGrid::new(size, scale, SUN_CELLS);
    let s = grid.halo(Shape::with_capacity(160), rgb_hex(0xFFD978).alpha(0.30));
    let s = grid.sprite(s, &SUN, [-grid.half, -grid.half], |c| match c {
        b'o' => Some(rgb_hex(0xD98F3A)),
        b'h' => Some(rgb_hex(0xFFF1BF)),
        b'm' => Some(rgb_hex(0xFAD479)),
        b's' => Some(rgb_hex(0xF2B456)),
        _ => None,
    });
    let s = grid.sprite(s, &CLOUD, [-9.5, 3.5], |c| match c {
        b'w' => Some(rgb_hex(0xFFFFFF)),
        b'e' => Some(rgb_hex(0xEFE1CE)),
        _ => None,
    });
    grid.sparkles(s, spark)
}

/// Cute rainy pixel cloud with soft falling droplets when peak rain probability is high.
fn pixel_rain(size: [f32; 2], scale: f32, drop: Color) -> Shape {
    const CLOUD: [&str; 7] = [
        "     oooo       ",
        "   oohhhhoo     ",
        "  ohhhhhhhhooo  ",
        " ohhhmmmmhhhhho ",
        "ohhmmmmmmsmmmhho",
        "ommmsssssssmmsso",
        " oossssssssssso ",
    ];
    const DROPS: [&str; 5] = [
        "   d    d   d   ",
        "  d    d   d    ",
        "                ",
        "     d    d     ",
        "    d    d      ",
    ];
    let grid = SkyGrid::new(size, scale, 13);
    let s = grid.halo(Shape::with_capacity(160), rgb_hex(0x9BC1DF).alpha(0.26));
    let s = grid.sprite(s, &CLOUD, [-8.0, -5.5], |c| match c {
        b'o' => Some(rgb_hex(0x6C8CA8)),
        b'h' => Some(rgb_hex(0xF6FAFE)),
        b'm' => Some(rgb_hex(0xDCE8F2)),
        b's' => Some(rgb_hex(0xB5CAE0)),
        _ => None,
    });
    grid.sprite(s, &DROPS, [-8.0, 2.5], |c| match c {
        b'd' => Some(drop),
        _ => None,
    })
}

fn pixel_moon(size: [f32; 2], scale: f32, spark: Color) -> Shape {
    // `o` outline, `h` lit limb, `m` body, `s` terminator shade, `c` crater, `d` crater wall,
    // `.` unlit disc
    const MOON: [&str; MOON_CELLS] = [
        "     ooo...     ",
        "   ooms......   ",
        "  ohms........  ",
        " ohhs.......... ",
        " ohds.......... ",
        "ohhms...........",
        "ohdms...........",
        "ohmms...........",
        "ohmdds..........",
        "ohmccs..........",
        "ohmmmms........o",
        " ohmmmdss.....o ",
        " ohmmmccmssssso ",
        "  ohhmmmmdmhho  ",
        "   oohhhhhhoo   ",
        "     oooooo     ",
    ];
    let grid = SkyGrid::new(size, scale, MOON_CELLS);
    let s = grid.halo(Shape::with_capacity(160), rgb_hex(0xF2DC9B).alpha(0.06));
    let s = grid.sprite(s, &MOON, [-grid.half, -grid.half], |c| match c {
        b'o' => Some(rgb_hex(0x8F7747)),
        b'h' => Some(rgb_hex(0xFFF8DC)),
        b'm' => Some(rgb_hex(0xF4E2AC)),
        b's' => Some(rgb_hex(0xD3BC82)),
        b'c' => Some(rgb_hex(0xDCC48A)),
        b'd' => Some(rgb_hex(0xB99C61)),
        b'.' => Some(rgb_hex(0x28355A)),
        _ => None,
    });
    grid.sparkles(s, spark)
}

/// Convenience helper for [`HeroSkyEmblem`].
pub fn hero_sky_emblem(theme: &Theme, is_night: bool) -> El {
    HeroSkyEmblem::new(theme, is_night).build()
}

/// Icon payload for [`EditorialSectionHeader`]'s tinted icon tile.
///
/// Both Soft and Pixel styles use the same [`SectionHeaderIcon::Desk`] artwork (matching
/// `assets/web/briefing.css` + `assets/web/pixel.css`); [`SectionHeaderIcon::Gen`] is reserved
/// for briefing-generation / waiting-room / activity-desk illustrations.
pub enum SectionHeaderIcon<'a> {
    /// Cute kawaii `desk-*.svg` icon (rendered smoothly in both Soft and Pixel styles).
    Desk(&'a Image),
    /// Generation / waiting-room / activity-desk `gen-*.png` illustration (`ImageFilter::Nearest`).
    Gen(&'a Image),
    /// Arbitrary custom icon element.
    Custom(El),
}

/// Quiet metadata pill in the theme accent (`"4 open"`, `"2 done · 1 partial"`, item counts).
pub fn accent_pill(label: &str, t: &Theme, locale: Locale) -> El {
    accent_pill_inner(label, t, locale, false)
}

fn accent_pill_inner(label: &str, t: &Theme, locale: Locale, wrap: bool) -> El {
    let (fill, line) = (t.accent_wash, t.tint_line(t.accent));
    let mut base = el().px(9.0 + t.pixel_unit).py(3.0 + t.pixel_unit);
    if wrap {
        base = base.min_w(0.0);
    }
    let base = if t.is_pixel() {
        attach_flat_notched_frame(base, fill, line, t.pixel_unit)
    } else {
        base.fill(fill).border(1.0, line).radius(t.pill_radius)
    };
    let mut lbl = text(label)
        .font(t.font_badge(locale))
        .color(t.accent_badge_ink);
    if wrap {
        lbl = lbl.wrap();
    }
    base.child(lbl)
}

/// GoodMorning's signature editorial section header matching `weather.png`, `tasks.png`,
/// `news.png`, and `stocks.png`:
/// large tinted icon tile (`DeskIcon` in both Soft and Pixel) + warm editorial title (`Weather`,
/// `Tasks`) + optional status pill + quiet `(01)` index badge on the right. An
/// optional hairline rule ([`EditorialSectionHeader::show_rule`]) is off by default.
/// Pass an empty `number` on unnumbered pages.
pub struct EditorialSectionHeader<'a> {
    pub number: &'a str,
    pub title: &'a str,
    pub subtitle: Option<&'a str>,
    pub icon: Option<SectionHeaderIcon<'a>>,
    pub icon_tint: Option<Color>,
    pub icon_fill: Option<Color>,
    pub icon_border: Option<Color>,
    pub status: Option<&'a str>,
    pub show_rule: bool,
    pub compact: bool,
    pub locale: Locale,
    pub theme: &'a Theme,
}

impl<'a> EditorialSectionHeader<'a> {
    pub fn new(
        number: &'a str,
        title: &'a str,
        icon: Option<SectionHeaderIcon<'a>>,
        theme: &'a Theme,
        locale: Locale,
    ) -> Self {
        Self {
            number,
            title,
            subtitle: None,
            icon,
            icon_tint: None,
            icon_fill: None,
            icon_border: None,
            status: None,
            show_rule: false,
            compact: false,
            locale,
            theme,
        }
    }

    pub fn subtitle(mut self, subtitle: &'a str) -> Self {
        self.subtitle = Some(subtitle);
        self
    }

    /// Short state summary such as `"4 open"`, shown as an accent pill: beside the index badge, or
    /// under the title when compact.
    pub fn status(mut self, status: &'a str) -> Self {
        self.status = Some(status);
        self
    }

    /// Section identity color (e.g. `theme.section_tints.weather`). It colors the icon tile only;
    /// the rest of the header follows the theme palette.
    pub fn tint(mut self, color: Color) -> Self {
        self.icon_tint = Some(color);
        self
    }

    pub fn icon_fill(mut self, color: Color) -> Self {
        self.icon_fill = Some(color);
        self
    }

    pub fn icon_border(mut self, color: Color) -> Self {
        self.icon_border = Some(color);
        self
    }

    pub fn show_rule(mut self, show: bool) -> Self {
        self.show_rule = show;
        self
    }

    /// Phone scale (`22pt` title, `28pt` number badge, `38pt` icon tile) when `true`; desktop
    /// editorial scale (`29pt` title, `34pt` badge, `48pt` tile) when `false`.
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    /// `(01)` ring badge (a square-cornered plate in Pixel mode).
    fn number_badge(&self) -> El {
        let t = self.theme;
        let sz = if self.compact { 28.0 } else { 34.0 };
        let base = el().key("sec-number").a11y_hidden().size(sz, sz).center();
        let (fill, ink) = (t.wash, t.accent_badge_ink);
        let line = if t.is_pixel() {
            t.line
        } else {
            t.accent.alpha(0.55)
        };
        let base = if t.is_pixel() {
            attach_flat_notched_frame(base, fill, line, t.pixel_unit)
        } else {
            base.fill(fill).border(1.0, line).radius(999.0)
        };
        base.child(text(self.number).font(t.font_badge(self.locale)).color(ink))
    }

    /// Pastel icon tile (`.sec-icon`) tinted by [`Self::tint`].
    fn icon_tile(&self, icon: SectionHeaderIcon<'_>) -> El {
        let t = self.theme;
        let (tile, art) = if self.compact {
            (38.0, 24.0)
        } else {
            (48.0, 32.0)
        };
        let tint = self.icon_tint.unwrap_or(t.accent);
        let fill = self
            .icon_fill
            .unwrap_or_else(|| t.tint_wash(t.surface, tint));
        let line = self.icon_border.unwrap_or(t.line);
        let base = el().key("sec-icon").a11y_hidden().size(tile, tile).center();
        let base = if t.is_pixel() {
            attach_flat_notched_frame(base, fill, line, t.pixel_unit)
        } else {
            base.fill(fill).border(1.0, line).radius(tile * 0.29)
        };
        base.child(match icon {
            SectionHeaderIcon::Desk(img) => el()
                .size(art, art)
                .child(assets::smooth_image_el(img.pixels(), SurfaceFit::Fit)),
            SectionHeaderIcon::Gen(img) => el()
                .size(art, art)
                .child(assets::pixel_image_el(img.pixels(), SurfaceFit::Fit)),
            SectionHeaderIcon::Custom(custom) => custom,
        })
    }

    pub fn build(mut self) -> El {
        let t = self.theme;
        let title_size = if self.compact { 22.0 } else { 29.0 };
        let icon = self.icon.take().map(|ic| self.icon_tile(ic));

        let mut title_block = col().grow(1.0).min_w(0.0).gap(1.0).child(
            text(self.title)
                .font(t.font_display(self.locale, title_size))
                .color(t.ink)
                .wrap(),
        );
        if let Some(sub) = self.subtitle {
            title_block = title_block.child(text(sub).font(t.font_caption()).color(t.muted).wrap());
        }

        let pill_below = self
            .status
            .is_some_and(|s| s.chars().count() > if self.compact { 14 } else { 22 });
        let status = self.status.map(|label| {
            accent_pill_inner(label, t, self.locale, pill_below).key("sec-status-pill")
        });
        let top_pb = if pill_below && status.is_some() {
            8.0
        } else if !self.show_rule {
            2.0
        } else if self.compact {
            10.0
        } else {
            14.0
        };
        let mut top_row = row()
            .w_full()
            .items_center()
            .gap(if self.compact { 10.0 } else { 14.0 })
            .pb(top_pb);
        if let Some(ic) = icon {
            top_row = top_row.child(ic);
        }
        top_row = top_row.child(title_block);
        let below_pill = if pill_below {
            status
        } else {
            if let Some(pill) = status {
                top_row = top_row.child(pill);
            }
            None
        };
        if !self.number.is_empty() {
            top_row = top_row.child(self.number_badge());
        }

        let mut header = col().w_full().min_w(0.0).child(top_row);
        if let Some(pill) = below_pill {
            header = header.child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .pb(match (self.show_rule, self.compact) {
                        (false, _) => 2.0,
                        (true, true) => 10.0,
                        (true, false) => 14.0,
                    })
                    .child(pill),
            );
        }
        if self.show_rule {
            header = header.child(
                el().key("sec-rule")
                    .a11y_hidden()
                    .w_full()
                    .h(if t.is_pixel() { 2.0 } else { 1.0 })
                    .fill(t.line),
            );
        }
        header
    }
}

/// Convenience helper for [`EditorialSectionHeader`].
pub fn editorial_section_header(
    number: &str,
    title: &str,
    icon: Option<SectionHeaderIcon<'_>>,
    theme: &Theme,
    locale: Locale,
) -> El {
    EditorialSectionHeader::new(number, title, icon, theme, locale).build()
}

/// Direction of the speech-bubble tail on [`SpeechBubbleCard`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpeechTailSide {
    /// Upward-pointing tail for phone/stacked layouts where the secretary sits above the bubble.
    #[default]
    Top,
    /// Left-pointing tail for desktop layouts where the secretary illustration/avatar sits to the left.
    Left,
}

/// Cozy speech-bubble card with either an upward pointer notch (phone) or a left-pointing
/// speech-bubble tail (desktop) directed toward the secretary, supporting both Soft and Pixel.
pub struct SpeechBubbleCard<'a> {
    pub key: Option<&'a str>,
    pub tail_side: SpeechTailSide,
    pub pointer_x: f32,
    pub pointer_y: f32,
    pub padding: f32,
    pub hug: bool,
    pub theme: &'a Theme,
}

impl<'a> SpeechBubbleCard<'a> {
    pub fn new(theme: &'a Theme) -> Self {
        Self {
            key: None,
            tail_side: SpeechTailSide::Top,
            pointer_x: 44.0,
            pointer_y: 16.0,
            padding: 14.0,
            hug: false,
            theme,
        }
    }

    pub fn key(mut self, key: &'a str) -> Self {
        self.key = Some(key);
        self
    }

    /// Chooses whether the speech-bubble tail points `Top` (phone) or `Left` (desktop).
    pub fn tail_side(mut self, side: SpeechTailSide) -> Self {
        self.tail_side = side;
        self
    }

    /// Horizontal offset (in pt from left edge) of the upward speech pointer tip.
    pub fn pointer_x(mut self, x: f32) -> Self {
        self.pointer_x = x;
        self
    }

    /// Vertical offset (in pt from top edge) of the left-pointing speech tail.
    pub fn pointer_y(mut self, y: f32) -> Self {
        self.pointer_y = y;
        self
    }

    pub fn padding(mut self, padding: f32) -> Self {
        self.padding = padding;
        self
    }

    /// Sizes the bubble to its text (up to the parent's width) instead of filling the row.
    pub fn hug(mut self, hug: bool) -> Self {
        self.hug = hug;
        self
    }

    pub fn build(self, content: El) -> El {
        if self.hug {
            return row().w_full().min_w(0.0).child(
                self.build_card(content.min_w(0.0).shrink())
                    .min_w(0.0)
                    .shrink(),
            );
        }
        self.build_card(content).w_full()
    }

    fn build_card(self, content: El) -> El {
        let t = *self.theme;
        let fill = t.surface;
        let hug = self.hug;
        let body_base = move || {
            let body = el().key("speech-body");
            if hug {
                body.min_w(0.0).shrink()
            } else {
                body.w_full()
            }
        };
        let line_c = if t.is_pixel() { t.outline } else { t.line };
        let px = t.pixel_unit.max(2.0);

        if matches!(self.tail_side, SpeechTailSide::Left) {
            return match t.style {
                StyleKind::Soft => {
                    let tail_w: f32 = 8.0;
                    let bw: f32 = 1.0;
                    let tail_top = self.pointer_y.max(10.0);
                    let body_card = body_base()
                        .min_w(0.0)
                        .padding(self.padding)
                        .fill(fill)
                        .border(bw, line_c)
                        .corners([12.0, 16.0, 16.0, 14.0])
                        .box_shadow(t.card_shadow())
                        .child(content);

                    let canvas_w = tail_w + bw + 3.5;
                    let x_line = tail_w + bw * 0.5;
                    let x_inner = tail_w + bw + 2.0;
                    let c1x = tail_w * 0.66;
                    let c2x = tail_w * 0.62;
                    let stroke_path = Path::new()
                        .move_to([x_line, 2.0])
                        .quad_to([c1x, 5.2], [1.20, 6.8])
                        .quad_to([0.35, 7.35], [1.30, 8.0])
                        .quad_to([c2x, 10.6], [x_line, 13.5]);
                    let fill_path = Path::new()
                        .move_to([x_inner, 2.0])
                        .line_to([x_line, 2.0])
                        .quad_to([c1x, 5.2], [1.20, 6.8])
                        .quad_to([0.35, 7.35], [1.30, 8.0])
                        .quad_to([c2x, 10.6], [x_line, 13.5])
                        .line_to([x_inner, 13.5])
                        .close();
                    let tail = canvas(
                        Shape::with_capacity(4)
                            .fill_path(&fill_path, fill)
                            .stroke_path(&stroke_path, bw, LineCap::Round, line_c),
                    )
                    .key("speech-pointer")
                    .a11y_hidden()
                    .pin(Some(0.0), Some(tail_top), None, None)
                    .size(canvas_w, 16.0);

                    let mut wrap = el().min_w(0.0).pl(tail_w).child(body_card).child(tail);
                    if let Some(k) = self.key {
                        wrap = wrap.key(k);
                    }
                    wrap
                }
                StyleKind::Pixel => {
                    let steps: f32 = 4.0;
                    let tail_w = steps * px;
                    let tail_top = self.pointer_y.max(5.0 * px);
                    let body_card = attach_notched_frame(
                        body_base().min_w(0.0).padding(self.padding + t.pixel_unit),
                        fill,
                        t.bevel_high,
                        t.bevel_low,
                        t.outline,
                        t.drop_shadow,
                        t.pixel_unit,
                        true,
                    )
                    .child(content);

                    let canvas_w = (steps + 3.0) * px;
                    let canvas_h = (steps * 2.0 + 1.0) * px;
                    let mouth_h = (steps * 2.0 - 1.0) * px;
                    let mut tail_shape = Shape::with_capacity(14)
                        .rect([steps * px, px, 2.5 * px, mouth_h], fill);
                    let step_count = steps as i32;
                    for i in 1..step_count {
                        let f = i as f32;
                        let col_x = (steps - f) * px;
                        let row_y = (f + 1.0) * px;
                        let col_h = ((step_count - i) * 2 - 1) as f32 * px;
                        tail_shape = tail_shape.rect([col_x, row_y, px, col_h], fill);
                    }
                    for i in 0..step_count {
                        let f = i as f32;
                        let col_x = f * px;
                        let top_y = (steps - f) * px;
                        let bot_y = (steps + f) * px;
                        tail_shape = tail_shape.rect([col_x, top_y, px, px], line_c);
                        if i > 0 {
                            tail_shape = tail_shape.rect([col_x, bot_y, px, px], line_c);
                        }
                    }
                    let tail = canvas(tail_shape)
                    .key("speech-pointer")
                    .a11y_hidden()
                    .pin(Some(0.0), Some(tail_top), None, None)
                    .size(canvas_w, canvas_h);

                    let mut wrap = el().min_w(0.0).pl(tail_w).child(body_card).child(tail);
                    if let Some(k) = self.key {
                        wrap = wrap.key(k);
                    }
                    wrap
                }
            };
        }

        let ptr_x = self.pointer_x.max(16.0);
        let body_card = match t.style {
            StyleKind::Soft => body_base()
                .padding(self.padding)
                .fill(fill)
                .border(1.0, line_c)
                .radius(16.0)
                .box_shadow(t.card_shadow())
                .child(content),
            StyleKind::Pixel => attach_notched_frame(
                body_base().padding(self.padding + t.pixel_unit),
                fill,
                t.bevel_high,
                t.bevel_low,
                t.outline,
                t.drop_shadow,
                t.pixel_unit,
                true,
            )
            .child(content),
        };

        let mut ptr_shape = Shape::with_capacity(14);
        if t.is_pixel() {
            // Stepped upward pixel pointer fused seamlessly across the top border & bevel
            // Top border of `body_card` sits at y = 8..10, bevel_high at y = 10..12.
            ptr_shape = ptr_shape
                // Erase top outline & bevel under the pointer base so interior flows cleanly
                .rect([ptr_x - 2.0 * px, 3.0 * px, 5.0 * px, 3.0 * px], fill)
                .rect([ptr_x - px, 2.0 * px, 3.0 * px, px], fill)
                // Stepped outline pixels rising to the tip
                .rect([ptr_x, px, px, px], line_c)
                .rect([ptr_x - px, 2.0 * px, px, px], line_c)
                .rect([ptr_x + px, 2.0 * px, px, px], line_c)
                .rect([ptr_x - 2.0 * px, 3.0 * px, px, px], line_c)
                .rect([ptr_x + 2.0 * px, 3.0 * px, px, px], line_c);
        } else {
            // Smooth upward speech-bubble triangle seamlessly covering the 1px top border
            let tip = [ptr_x, 1.0];
            let left = [ptr_x - 9.0, 10.5];
            let right = [ptr_x + 9.0, 10.5];
            ptr_shape = ptr_shape
                .fill([tip, right, left], fill)
                .rect([ptr_x - 8.0, 9.5, 16.0, 2.5], fill)
                .segment(left, tip, 1.2, LineCap::Round, line_c)
                .segment(tip, right, 1.2, LineCap::Round, line_c);
        }
        let pointer = canvas(ptr_shape)
        .key("speech-pointer")
        .a11y_hidden()
        .pin(Some(0.0), Some(0.0), Some(0.0), None)
        .h(14.0);

        let mut wrap = col()
            .pt(if t.is_pixel() { 8.0 } else { 9.0 })
            .child(body_card)
            .child(pointer);
        if let Some(k) = self.key {
            wrap = wrap.key(k);
        }
        wrap
    }
}

/// Convenience helper for [`SpeechBubbleCard`].
pub fn speech_bubble_card(theme: &Theme, content: El) -> El {
    SpeechBubbleCard::new(theme).build(content)
}

/// Warm `--wash` tinted editorial closing note with a vertical left accent bar and italic `Lora`
/// commentary text (matching the bottom of `tasks.png`, `news.png`, and `stocks.png`).
pub struct CommentaryNote<'a> {
    pub key: Option<&'a str>,
    pub note: &'a str,
    pub accent: Option<Color>,
    pub avatar: Option<El>,
    pub locale: Locale,
    pub theme: &'a Theme,
}

impl<'a> CommentaryNote<'a> {
    pub fn new(note: &'a str, theme: &'a Theme, locale: Locale) -> Self {
        Self {
            key: None,
            note,
            accent: None,
            avatar: None,
            locale,
            theme,
        }
    }

    pub fn key(mut self, key: &'a str) -> Self {
        self.key = Some(key);
        self
    }

    pub fn accent(mut self, color: Color) -> Self {
        self.accent = Some(color);
        self
    }

    pub fn avatar(mut self, avatar: El) -> Self {
        self.avatar = Some(avatar);
        self
    }

    pub fn build(self) -> El {
        let t = self.theme;
        let bar_color = self.accent.unwrap_or(t.accent);
        let note_text = text(self.note)
            .w_full()
            .min_w(0.0)
            .font(t.font_commentary(self.locale))
            .color(t.ink)
            .wrap();
        let body = if let Some(av) = self.avatar {
            row()
                .w_full()
                .min_w(0.0)
                .items_start()
                .gap(10.0)
                .child(av.shrink_by(0.0).pt(1.0))
                .child(col().w(0.0).grow(1.0).min_w(0.0).child(note_text))
        } else {
            col().w_full().min_w(0.0).child(note_text)
        };

        let mut card = match t.style {
            StyleKind::Soft => col()
                .w_full()
                .min_w(0.0)
                .pl(16.0)
                .pr(14.0)
                .py(11.0)
                .fill(t.wash)
                .border(1.0, t.line)
                .radius(12.0)
                .child(
                    el().key("note-bar")
                        .a11y_hidden()
                        .pin(Some(0.0), Some(0.0), None, Some(0.0))
                        .w(3.0)
                        .fill(bar_color),
                )
                .clip_rounded(12.0)
                .child(body),
            StyleKind::Pixel => attach_flat_notched_frame(
                col()
                    .w_full()
                    .min_w(0.0)
                    .pl(16.0 + t.pixel_unit)
                    .pr(14.0 + t.pixel_unit)
                    .py(10.0 + t.pixel_unit),
                t.wash,
                t.outline,
                t.pixel_unit,
            )
            .child(
                el().key("note-bar")
                    .a11y_hidden()
                    .pin(
                        Some(t.pixel_unit),
                        Some(t.pixel_unit),
                        None,
                        Some(t.pixel_unit),
                    )
                    .w(4.0)
                    .fill(bar_color),
            )
            .child(body),
        };
        if let Some(k) = self.key {
            card = card.key(k);
        }
        card
    }
}

/// Convenience helper for [`CommentaryNote`].
pub fn commentary_note(theme: &Theme, locale: Locale, note: &str) -> El {
    CommentaryNote::new(note, theme, locale).build()
}

/// Smiling close-up secretary portrait (`desk-secretary-profile.png` etc.) rendered with smooth
/// pre-scaled downscaling (`ImageFilter::Linear`) so the cheerful smile stays crisp and clear at
/// 28–44 px as well as larger sizes, in a circular Soft frame or notched square Pixel frame.
pub struct PortraitAvatar<'a> {
    pub assets: &'a AssetRegistry,
    pub avatar: SecretaryAvatar,
    pub custom_image: Option<&'a Image>,
    pub size: f32,
    pub ring: Option<Color>,
    pub theme: &'a Theme,
}

impl<'a> PortraitAvatar<'a> {
    pub fn new(
        assets: &'a AssetRegistry,
        avatar: SecretaryAvatar,
        size: f32,
        theme: &'a Theme,
    ) -> Self {
        Self {
            assets,
            avatar,
            custom_image: None,
            size,
            ring: None,
            theme,
        }
    }

    pub fn custom_image(mut self, image: Option<&'a Image>) -> Self {
        self.custom_image = image;
        self
    }

    pub fn ring(mut self, color: Color) -> Self {
        self.ring = Some(color);
        self
    }

    pub fn build(self) -> El {
        let t = self.theme;
        let img = self.custom_image.unwrap_or_else(|| {
            self.assets
                .secretary_avatar_for_size(self.avatar, self.size)
        });
        let photo = assets::smooth_image_el(img.pixels(), SurfaceFit::Fill);

        match t.style {
            StyleKind::Soft => {
                let border_c = self.ring.unwrap_or(t.line);
                el().size(self.size, self.size)
                    .fill(t.wash)
                    .border(1.5, border_c)
                    .radius(999.0)
                    .clip_rounded(999.0)
                    .child(photo)
            }
            StyleKind::Pixel => attach_flat_notched_frame(
                el().size(self.size, self.size).padding(t.pixel_unit),
                t.wash,
                self.ring.unwrap_or(t.outline),
                t.pixel_unit,
            )
            .child(photo),
        }
    }
}

/// Convenience helper for [`PortraitAvatar`].
pub fn portrait_avatar(
    assets: &AssetRegistry,
    avatar: SecretaryAvatar,
    size: f32,
    theme: &Theme,
) -> El {
    PortraitAvatar::new(assets, avatar, size, theme).build()
}

/// Viewport width from which the page gutter beside the 1360pt content column is wide enough to
/// hold the whole floating Quick Chat portrait. Narrower windows dock it in the top bar instead,
/// so it never covers a card.
pub const QUICK_CHAT_FLOAT_MIN_W: f32 = 1400.0;

/// Distance from the window's right edge that keeps the 52pt portrait inside that gutter.
pub const QUICK_CHAT_FLOAT_INSET: f32 = 12.0;

/// GoodMorning's signature floating bottom-right `"Ask Aria"` portrait button. It stays a compact
/// orb so it never covers content; desktop reveals its label beside it on hover or focus.
pub struct QuickChatPill<'a> {
    pub key: &'a str,
    pub assets: &'a AssetRegistry,
    pub avatar: SecretaryAvatar,
    pub custom_image: Option<&'a Image>,
    pub label: &'a str,
    pub compact_orb: bool,
    pub unread: bool,
    pub reduced_motion: bool,
    pub locale: Locale,
    pub theme: &'a Theme,
}

impl<'a> QuickChatPill<'a> {
    pub fn new(
        key: &'a str,
        assets: &'a AssetRegistry,
        avatar: SecretaryAvatar,
        label: &'a str,
        theme: &'a Theme,
        locale: Locale,
    ) -> Self {
        Self {
            key,
            assets,
            avatar,
            custom_image: None,
            label,
            compact_orb: false,
            unread: false,
            reduced_motion: false,
            locale,
            theme,
        }
    }

    pub fn custom_image(mut self, image: Option<&'a Image>) -> Self {
        self.custom_image = image;
        self
    }

    /// Drops the hover label for touch layouts. The full accessible `label` always stays in Rune's
    /// `[data-rune-a11y]` tree.
    pub fn compact_orb(mut self, compact: bool) -> Self {
        self.compact_orb = compact;
        self
    }

    pub fn unread(mut self, unread: bool) -> Self {
        self.unread = unread;
        self
    }

    pub fn reduced_motion(mut self, reduced: bool) -> Self {
        self.reduced_motion = reduced;
        self
    }

    pub fn build<S: 'static>(self, on_click: impl Fn(&mut S) + Clone + 'static) -> El {
        let t = self.theme;
        let avatar_sz = 42.0;
        let avatar_el = PortraitAvatar::new(self.assets, self.avatar, avatar_sz, t)
            .custom_image(self.custom_image)
            .build()
            .a11y_hidden();

        let mut content = el()
            .key("qc-pill-inner")
            .size(avatar_sz, avatar_sz)
            .center()
            .child(avatar_el);
        if self.unread {
            content = content.child(
                el().key("qc-unread-dot")
                    .a11y_hidden()
                    .size(10.0, 10.0)
                    .fill(t.warm)
                    .border(2.0, t.surface_elevated)
                    .radius(if t.is_pixel() { 0.0 } else { 999.0 })
                    .pin(None, Some(-1.0), Some(-1.0), None),
            );
        }
        // Desktop names the button on hover or focus, floated beside it so nothing moves.
        let hover_label = (!self.compact_orb).then(|| {
            let bubble = el()
                .key("qc-hover-label")
                .a11y_hidden()
                .pin(None, Some(9.0), Some(60.0), None)
                .h(34.0)
                .px(14.0)
                .center();
            let bubble = if t.is_pixel() {
                attach_flat_notched_frame(bubble, t.surface_elevated, t.outline, t.pixel_unit)
            } else {
                bubble
                    .fill(t.surface_elevated)
                    .border(1.0, t.line_strong())
                    .radius(999.0)
            };
            bubble.group_opacity(0.0, 1.0).child(
                text(self.label)
                    .font(t.font_button(self.locale, true))
                    .color(t.ink),
            )
        });

        let mut base = el()
            .key(self.key)
            .role("button")
            .label(self.label.to_string())
            .focusable(true)
            .center()
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.04)
            .press_brightness(0.95)
            .focus_ring(2.0, 2.0, t.focus_ring);
        base = base.size(52.0, 52.0);
        if hover_label.is_some() {
            base = base.hover_group();
        }

        let mut pill = match t.style {
            StyleKind::Soft => base
                .fill(t.surface_elevated)
                .border(1.5, if self.unread { t.warm } else { t.line })
                .radius(999.0)
                .box_shadow(t.card_shadow()),
            StyleKind::Pixel => attach_notched_frame(
                base,
                t.button_fill,
                t.button_high,
                t.button_low,
                t.outline,
                t.drop_shadow,
                t.pixel_unit,
                true,
            ),
        };

        if self.reduced_motion {
            pill = pill
                .instant_changes()
                .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
        } else {
            pill = pill
                .press_offset(0.0, 2.0)
                .press_motion(motion::PRESS_DOWN, motion::SNAP);
        }

        // Omit `.on_a11y_action` so Rune's web a11y mirror emits a native `<button>` wired directly
        // to `on_press` in `[data-rune-a11y]`.
        let pill = pill.on_press(move |s: &mut S| on_click(s)).child(content);
        match hover_label {
            Some(label) => pill.child(label),
            None => pill,
        }
    }
}

/// Convenience helper for [`QuickChatPill`].
pub fn quick_chat_pill<S: 'static>(
    key: &str,
    assets: &AssetRegistry,
    avatar: SecretaryAvatar,
    label: &str,
    theme: &Theme,
    locale: Locale,
    on_click: impl Fn(&mut S) + Clone + 'static,
) -> El {
    QuickChatPill::new(key, assets, avatar, label, theme, locale).build(on_click)
}

/// Visual state for [`TaskCheckMarker`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TaskMarkerStatus {
    #[default]
    Open,
    Partial,
    Done,
    Blocked,
}

/// GoodMorning's charming task status indicator matching `tasks.png`, `weekly-schedule.png`, and
/// `evening.png`:
/// - Soft style: circular open ring (`○`), half-filled partial-moon (`◐`), filled warm checkmark
///   circle (`✓`), or amber blocked ring.
/// - Pixel style: crisp square pixel box (`2px` outline) with matching open, half-filled,
///   stepped-checkmark, or blocked states.
pub struct TaskCheckMarker<'a> {
    pub status: TaskMarkerStatus,
    pub size: f32,
    pub theme: &'a Theme,
}

impl<'a> TaskCheckMarker<'a> {
    pub fn new(status: TaskMarkerStatus, theme: &'a Theme) -> Self {
        Self {
            status,
            size: 18.0,
            theme,
        }
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub fn build(self) -> El {
        static RING_PATH: OnceLock<Path> = OnceLock::new();
        static HALF_PATH: OnceLock<Path> = OnceLock::new();
        static CHECK_PATH: OnceLock<Path> = OnceLock::new();

        let open_stroke = self.theme.open_marker_stroke();
        let t = *self.theme;
        let status = self.status;

        let mut s = Shape::with_capacity(14).view_box(24.0, 24.0);
        if t.is_pixel() {
            let frame = match status {
                TaskMarkerStatus::Blocked => t.warm,
                // Some Night outlines are near-black and vanish on the card.
                _ if contrast_ratio(t.outline, t.surface_elevated) < 3.0 => open_stroke,
                _ => t.outline,
            };
            // 2px crisp square pixel box
            s = s
                .rect([2.0, 2.0, 20.0, 2.0], frame)
                .rect([2.0, 20.0, 20.0, 2.0], frame)
                .rect([2.0, 2.0, 2.0, 20.0], frame)
                .rect([20.0, 2.0, 2.0, 20.0], frame);
            match status {
                TaskMarkerStatus::Open => {
                    s = s.rect([4.0, 4.0, 16.0, 16.0], t.surface);
                }
                TaskMarkerStatus::Partial => {
                    s = s
                        .rect([4.0, 4.0, 16.0, 16.0], t.surface)
                        .rect([4.0, 4.0, 8.0, 16.0], t.accent);
                }
                TaskMarkerStatus::Done => {
                    s = s
                        .rect([4.0, 4.0, 16.0, 16.0], t.accent)
                        // Stepped pixel checkmark
                        .rect([6.0, 12.0, 3.0, 3.0], t.accent_ink)
                        .rect([9.0, 15.0, 3.0, 3.0], t.accent_ink)
                        .rect([12.0, 12.0, 3.0, 3.0], t.accent_ink)
                        .rect([15.0, 9.0, 3.0, 3.0], t.accent_ink);
                }
                TaskMarkerStatus::Blocked => {
                    s = s
                        .rect([4.0, 4.0, 16.0, 16.0], t.surface)
                        .rect([10.0, 10.0, 4.0, 4.0], t.warm);
                }
            }
        } else {
            let ring = RING_PATH
                .get_or_init(|| Path::from_svg("M12 3a9 9 0 1 0 0 18 9 9 0 1 0 0-18Z"));
            match status {
                TaskMarkerStatus::Open => {
                    s = s.stroke_path(ring, 2.0, LineCap::Round, open_stroke);
                }
                TaskMarkerStatus::Partial => {
                    let half = HALF_PATH.get_or_init(|| Path::from_svg("M12 3a9 9 0 0 0 0 18Z"));
                    // Left half filled partial-moon (`◐`) inside crisp circular ring
                    s = s
                        .fill_path(half, t.accent)
                        .stroke_path(ring, 2.0, LineCap::Round, t.accent);
                }
                TaskMarkerStatus::Done => {
                    let check = CHECK_PATH.get_or_init(|| {
                        Path::new()
                            .move_to([7.2, 12.4])
                            .line_to([10.6, 15.8])
                            .line_to([17.0, 8.6])
                    });
                    s = s
                        .rounded_rect([2.0, 2.0, 20.0, 20.0], 10.0, t.accent)
                        .stroke_path(check, 2.3, LineCap::Round, t.accent_ink);
                }
                TaskMarkerStatus::Blocked => {
                    s = s
                        .stroke_path(ring, 2.0, LineCap::Round, t.warm)
                        .rounded_rect([9.5, 9.5, 5.0, 5.0], 2.5, t.warm);
                }
            }
        }

        canvas(s).a11y_hidden().size(self.size, self.size)
    }
}

/// Convenience helper for [`TaskCheckMarker`].
pub fn task_check_marker(status: TaskMarkerStatus, theme: &Theme) -> El {
    TaskCheckMarker::new(status, theme).build()
}

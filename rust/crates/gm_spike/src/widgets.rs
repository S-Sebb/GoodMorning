//! SebChat-aligned tactile Soft & Pixel widgets driven by GoodMorning's active theme tokens
//! and zero-ghosting analytic springs (`theme::motion`).

use rune::a11y::Action as A11yAction;
use rune::{Cursor, El, col, el, row, text};
use rune_kit::MarkdownStyle;

use crate::theme::{Locale, Palette, StyleKind, motion, typo};

/// Surface card adapting cleanly between Soft (rounded, diffused shadow, 1px hairline)
/// and Pixel (square 3px outline, hard offset shadow).
pub fn card(p: Palette, style: StyleKind, padding: f32, gap: f32) -> El {
    match style {
        StyleKind::Soft => col()
            .fill(p.surface)
            .border(1.0, p.line)
            .radius(14.0)
            .box_shadow(p.card_shadow(style))
            .padding(padding)
            .gap(gap)
            .motion(motion::SETTLE),
        StyleKind::Pixel => col()
            .fill(p.surface)
            .border(3.0, p.pixel_outline)
            .radius(0.0)
            .box_shadow(p.card_shadow(style))
            .padding(padding)
            .gap(gap)
            .motion(motion::SETTLE),
    }
}

/// Tactile pill / notched key button with solid-opacity hover/press brightness feedback,
/// analytic spring motion, keyboard focus ring, and full AccessKit `Action::Click` dispatch.
pub struct TactileButton<'a> {
    pub key: &'a str,
    pub label: &'a str,
    pub primary: bool,
    pub active: bool,
    pub style: StyleKind,
    pub locale: Locale,
    pub palette: Palette,
}

impl<'a> TactileButton<'a> {
    pub fn build<S: 'static>(self, on_click: impl Fn(&mut S) + Clone + 'static) -> El {
        let p = self.palette;
        let solid = self.primary || self.active;
        let fill = if solid { p.accent } else { p.surface };
        let fg = if solid { p.accent_ink } else { p.ink };
        let border_w = match self.style {
            StyleKind::Soft => 1.0,
            StyleKind::Pixel => 3.0,
        };
        let border_c = match (self.style, solid) {
            (StyleKind::Soft, true) => p.accent,
            (StyleKind::Soft, false) => p.line,
            (StyleKind::Pixel, _) => p.pixel_outline,
        };
        let radius = match self.style {
            StyleKind::Soft => 10.0,
            StyleKind::Pixel => 0.0,
        };

        let press_cb = on_click.clone();
        let a11y_cb = on_click;

        el().key(self.key)
            .role("button")
            .label(self.label.to_string())
            .focusable(true)
            .hover_brightness(1.06)
            .press_brightness(0.94)
            .focus_ring(2.0, 2.0, p.accent)
            .min_h(38.0)
            .px(14.0)
            .py(7.0)
            .fill(fill)
            .border(border_w, border_c)
            .radius(radius)
            .box_shadow(p.button_shadow(self.style, self.active))
            .motion(motion::TACTILE)
            .center()
            .hit()
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut S| press_cb(s))
            .on_a11y_action(move |s: &mut S, _key: &str, action: A11yAction, _| {
                if action == A11yAction::Click {
                    a11y_cb(s);
                    true
                } else {
                    false
                }
            })
            .child(
                row().center().items_center().gap(6.0).child(
                    text(self.label)
                        .font(typo::button(self.style, self.locale))
                        .color(fg),
                ),
            )
    }
}

/// SebChat-aligned tactile toggle switch (`role("switch")`, `checked(on)`, spring-animated thumb,
/// zero-ghosting solid opacity) adapting between Soft pill and Pixel keycap chrome.
pub struct TactileSwitch<'a> {
    pub key: &'a str,
    pub label: &'a str,
    pub on: bool,
    pub style: StyleKind,
    pub palette: Palette,
}

impl<'a> TactileSwitch<'a> {
    pub fn build<S: 'static>(self, on_toggle: impl Fn(&mut S) + Clone + 'static) -> El {
        let p = self.palette;
        let (track_w, track_h) = (46.0_f32, 24.0_f32);
        let (inset, knob_sz, track_radius, knob_radius, border_w) = match self.style {
            StyleKind::Soft => (3.0_f32, 18.0_f32, 999.0_f32, 999.0_f32, 1.0_f32),
            StyleKind::Pixel => (2.0_f32, 20.0_f32, 0.0_f32, 0.0_f32, 2.0_f32),
        };
        let dx = if self.on {
            track_w - knob_sz - inset * 2.0
        } else {
            0.0
        };
        let track_fill = if self.on { p.accent } else { p.wash };
        let track_border = match self.style {
            StyleKind::Soft => {
                if self.on {
                    p.accent
                } else {
                    p.line
                }
            }
            StyleKind::Pixel => p.pixel_outline,
        };

        let press_cb = on_toggle.clone();
        let a11y_cb = on_toggle;

        let knob = el()
            .key(format!("{}-knob", self.key))
            .animated_changes()
            .size(knob_sz, knob_sz)
            .absolute(inset, inset)
            .offset(dx, 0.0)
            .offset_motion(motion::SWITCH)
            .fill(p.surface)
            .border(
                if self.style == StyleKind::Pixel {
                    2.0
                } else {
                    1.0
                },
                if self.style == StyleKind::Pixel {
                    p.pixel_outline
                } else {
                    p.line
                },
            )
            .radius(knob_radius);

        el().key(self.key)
            .role("switch")
            .label(self.label.to_string())
            .checked(self.on)
            .focusable(true)
            .hover_brightness(1.06)
            .press_brightness(0.94)
            .focus_ring(2.0, 2.0, p.accent)
            .size(track_w, track_h)
            .fill(track_fill)
            .border(border_w, track_border)
            .radius(track_radius)
            .hit()
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut S| press_cb(s))
            .on_a11y_action(move |s: &mut S, _key: &str, action: A11yAction, _| {
                if action == A11yAction::Click {
                    a11y_cb(s);
                    true
                } else {
                    false
                }
            })
            .child(knob)
    }
}

/// Compact metadata badge (Soft pill or Pixel chip).
pub fn badge(label: impl Into<String>, p: Palette, style: StyleKind) -> El {
    let (radius, border_w, border_c) = match style {
        StyleKind::Soft => (999.0, 1.0, p.line),
        StyleKind::Pixel => (0.0, 2.0, p.pixel_outline),
    };
    el().px(9.0)
        .py(3.0)
        .fill(p.wash)
        .border(border_w, border_c)
        .radius(radius)
        .child(text(label.into()).font(typo::caption()).color(p.muted))
}

/// Builds a GoodMorning-themed `rune_kit::MarkdownStyle` matching the active palette and style.
pub fn markdown_style(p: Palette, style: StyleKind) -> MarkdownStyle {
    let radius = match style {
        StyleKind::Soft => 8.0,
        StyleKind::Pixel => 0.0,
    };
    MarkdownStyle::neutral(p.dark)
        .text(p.ink)
        .muted(p.muted)
        .link_underline(p.accent)
        .inline_code_bg(p.wash)
        .inline_code_text(p.accent)
        .code_block(p.wash, p.line)
        .code_block_radius(radius)
}

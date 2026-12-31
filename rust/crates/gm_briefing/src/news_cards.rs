//! Featured news and responsive category grids. Story keys follow the edition, even after promotion.

use gm_core::briefing::{CachedImage, NewsBlock, NewsStory};
use gm_ui::assets;
use gm_ui::motion;
use gm_ui::theme::{FAMILY_SANS, FAMILY_SERIF, Locale as UiLocale, StyleKind, Theme};
use gm_ui::widgets::{FilterPill, attach_flat_notched_frame};
use rune::a11y::Action as A11yAction;
use rune::tok::TextStyle;
use rune::{Color, Cursor, El, Shape, SurfaceFit, canvas_with, col, el, row, spacer, text};

use crate::state::{BriefingAction, BriefingViewState, is_safe_external_url, tr_or};

fn star_points(cx: f32, cy: f32, outer_r: f32, inner_r: f32, rot_deg: f32) -> Vec<[f32; 2]> {
    let mut pts = Vec::with_capacity(10);
    let base = (rot_deg - 90.0).to_radians();
    for i in 0..10 {
        let r = if i % 2 == 0 { outer_r } else { inner_r };
        let ang = base + (i as f32) * (std::f32::consts::PI / 5.0);
        pts.push([cx + r * ang.cos(), cy + r * ang.sin()]);
    }
    pts
}

fn draw_union_jack(mut shape: Shape, ox: f32, oy: f32, w: f32, h: f32) -> Shape {
    let sx = w / 30.0;
    let sy = h / 20.0;
    let navy = Color::srgb_u8(0x21, 0x43, 0x7a);
    let red = Color::srgb_u8(0xca, 0x30, 0x47);
    let white = Color::srgb_u8(0xff, 0xff, 0xff);
    let avg = (sx + sy) * 0.5;
    shape = shape
        .rect([ox, oy, w, h], navy)
        .segment(
            [ox, oy],
            [ox + w, oy + h],
            5.0 * avg,
            rune::LineCap::Butt,
            white,
        )
        .segment(
            [ox + w, oy],
            [ox, oy + h],
            5.0 * avg,
            rune::LineCap::Butt,
            white,
        )
        .segment(
            [ox, oy],
            [ox + w, oy + h],
            2.0 * avg,
            rune::LineCap::Butt,
            red,
        )
        .segment(
            [ox + w, oy],
            [ox, oy + h],
            2.0 * avg,
            rune::LineCap::Butt,
            red,
        )
        .rect([ox + 11.5 * sx, oy, 7.0 * sx, h], white)
        .rect([ox, oy + 6.5 * sy, w, 7.0 * sy], white)
        .rect([ox + 13.0 * sx, oy, 4.0 * sx, h], red)
        .rect([ox, oy + 8.0 * sy, w, 4.0 * sy], red);
    shape
}

fn normalized_country_code(code: &str) -> String {
    let upper = code.trim().to_ascii_uppercase();
    if upper == "UK" {
        "GB".to_string()
    } else {
        upper
    }
}

fn is_supported_flag_code(code: &str) -> bool {
    matches!(
        code,
        "CN" | "GB" | "US" | "CA" | "AU" | "JP" | "DE" | "FR" | "KR" | "EU"
    )
}

/// Renders a crisp vector country flag (`18×12pt`) — never regional-indicator Unicode emoji,
/// which render as dotted tofu boxes under Rune's bundled fonts.
fn render_country_flag(code: &str, theme: &Theme) -> El {
    country_flag(code, theme, 18.0, 12.0)
}

fn country_flag(code: &str, theme: &Theme, width: f32, height: f32) -> El {
    let norm = normalized_country_code(code);
    let radius = if theme.is_pixel() { 0.0 } else { 2.5 };
    if !is_supported_flag_code(&norm) {
        let fallback = if norm.is_empty() {
            "??".to_string()
        } else {
            norm.chars().take(2).collect()
        };
        return el()
            .a11y_hidden()
            .shrink_by(0.0)
            .px(4.0)
            .py(1.0)
            .fill(theme.wash)
            .border(1.0, theme.line)
            .radius(radius)
            .child(
                text(fallback)
                    .font(TextStyle::new(9.5, 600.0).family(FAMILY_SANS))
                    .color(theme.muted),
            );
    }

    let canvas = canvas_with(move |[w, h], _| {
        if w <= 1.0 || h <= 1.0 {
            return Shape::new();
        }
        let sx = w / 30.0;
        let sy = h / 20.0;
        let white = Color::srgb_u8(0xff, 0xff, 0xff);
        let mut shape = Shape::with_capacity(24);
        match norm.as_str() {
            "CN" => {
                let red = Color::srgb_u8(0xde, 0x35, 0x44);
                let gold = Color::srgb_u8(0xff, 0xe2, 0x8b);
                shape = shape.rect([0.0, 0.0, w, h], red);
                shape = shape.fill(
                    star_points(5.0 * sx, 5.0 * sy, 3.0 * sx, 1.18 * sx, 0.0),
                    gold,
                );
                for (x, y, rot) in [
                    (10.0, 2.0, -32.0),
                    (12.0, 4.0, -68.0),
                    (12.0, 7.0, -104.0),
                    (10.0, 9.0, -142.0),
                ] {
                    shape =
                        shape.fill(star_points(x * sx, y * sy, 1.05 * sx, 0.42 * sx, rot), gold);
                }
            }
            "GB" => {
                shape = draw_union_jack(shape, 0.0, 0.0, w, h);
            }
            "US" => {
                let red = Color::srgb_u8(0xc8, 0x44, 0x50);
                let navy = Color::srgb_u8(0x29, 0x4a, 0x7c);
                shape = shape.rect([0.0, 0.0, w, h], white);
                let sh = h / 13.0;
                for row_idx in (0..13).step_by(2) {
                    shape = shape.rect([0.0, row_idx as f32 * sh, w, sh], red);
                }
                shape = shape.rect([0.0, 0.0, 12.0 * sx, 10.77 * sy], navy);
                for r in 0..4 {
                    for c in 0..5 {
                        let cx = (1.6 + c as f32 * 2.2) * sx;
                        let cy = (1.5 + r as f32 * 2.4) * sy;
                        shape = shape.rounded_rect(
                            [cx - 0.35 * sx, cy - 0.35 * sy, 0.7 * sx, 0.7 * sy],
                            0.35 * sx,
                            white,
                        );
                    }
                }
            }
            "CA" => {
                let red = Color::srgb_u8(0xd7, 0x3b, 0x4d);
                shape = shape
                    .rect([0.0, 0.0, w, h], white)
                    .rect([0.0, 0.0, 7.0 * sx, h], red)
                    .rect([23.0 * sx, 0.0, 7.0 * sx, h], red);
                let leaf = [
                    [15.0, 3.0],
                    [16.3, 7.0],
                    [18.3, 6.0],
                    [17.6, 10.0],
                    [20.6, 9.0],
                    [19.6, 11.0],
                    [21.6, 12.0],
                    [15.9, 15.0],
                    [16.3, 17.0],
                    [15.0, 17.0],
                    [15.0, 19.0],
                    [14.0, 19.0],
                    [14.0, 17.0],
                    [12.7, 17.0],
                    [13.1, 15.0],
                    [7.5, 12.0],
                    [9.5, 11.0],
                    [8.5, 9.0],
                    [11.5, 10.0],
                    [10.8, 6.0],
                    [12.8, 7.0],
                ]
                .into_iter()
                .map(|[px, py]| [px * sx, py * sy])
                .collect::<Vec<_>>();
                shape = shape.fill(leaf, red);
            }
            "AU" => {
                let navy = Color::srgb_u8(0x21, 0x43, 0x7a);
                shape = shape.rect([0.0, 0.0, w, h], navy);
                shape = draw_union_jack(shape, 0.0, 0.0, w * 0.5, h * 0.5);
                for (x, y, size) in [
                    (7.0, 15.0, 2.0),
                    (23.0, 4.0, 1.5),
                    (26.0, 10.0, 1.5),
                    (22.0, 16.0, 1.5),
                    (18.0, 9.0, 1.5),
                    (24.0, 12.0, 0.85),
                ] {
                    shape = shape.fill(
                        star_points(x * sx, y * sy, size * sx, size * 0.42 * sx, 0.0),
                        white,
                    );
                }
            }
            "JP" => {
                let red = Color::srgb_u8(0xbc, 0x00, 0x2d);
                shape = shape.rect([0.0, 0.0, w, h], white).rounded_rect(
                    [9.0 * sx, 4.0 * sy, 12.0 * sx, 12.0 * sy],
                    6.0 * sy,
                    red,
                );
            }
            "DE" => {
                shape = shape
                    .rect([0.0, 0.0, w, h / 3.0], Color::srgb_u8(0x1f, 0x1f, 0x1f))
                    .rect([0.0, h / 3.0, w, h / 3.0], Color::srgb_u8(0xdd, 0x00, 0x00))
                    .rect(
                        [0.0, h * 2.0 / 3.0, w, h / 3.0],
                        Color::srgb_u8(0xff, 0xce, 0x00),
                    );
            }
            "FR" => {
                shape = shape
                    .rect([0.0, 0.0, w / 3.0, h], Color::srgb_u8(0x00, 0x55, 0xa4))
                    .rect([w / 3.0, 0.0, w / 3.0, h], white)
                    .rect(
                        [w * 2.0 / 3.0, 0.0, w / 3.0, h],
                        Color::srgb_u8(0xef, 0x41, 0x35),
                    );
            }
            "KR" => {
                let red = Color::srgb_u8(0xcd, 0x2e, 0x3a);
                let blue = Color::srgb_u8(0x00, 0x47, 0xa0);
                let ink = Color::srgb_u8(0x1f, 0x1f, 0x1f);
                shape = shape
                    .rect([0.0, 0.0, w, h], white)
                    .rounded_rect([10.5 * sx, 5.5 * sy, 9.0 * sx, 9.0 * sy], 4.5 * sy, blue)
                    .rounded_rect([10.5 * sx, 5.5 * sy, 9.0 * sx, 4.5 * sy], 4.5 * sy, red)
                    .rect([5.0 * sx, 4.0 * sy, 3.0 * sx, 1.0 * sy], ink)
                    .rect([22.0 * sx, 4.0 * sy, 3.0 * sx, 1.0 * sy], ink)
                    .rect([5.0 * sx, 15.0 * sy, 3.0 * sx, 1.0 * sy], ink)
                    .rect([22.0 * sx, 15.0 * sy, 3.0 * sx, 1.0 * sy], ink);
            }
            "EU" => {
                let blue = Color::srgb_u8(0x00, 0x33, 0x99);
                let gold = Color::srgb_u8(0xff, 0xcc, 0x00);
                shape = shape.rect([0.0, 0.0, w, h], blue);
                for i in 0..12 {
                    let ang = (i as f32) * std::f32::consts::TAU / 12.0;
                    let cx = (15.0 + 6.0 * ang.cos()) * sx;
                    let cy = (10.0 + 6.0 * ang.sin()) * sy;
                    shape = shape.fill(star_points(cx, cy, 1.05 * sx, 0.45 * sx, 0.0), gold);
                }
            }
            _ => {}
        }
        shape
    })
    .size(width, height);

    el().a11y_hidden()
        .shrink_by(0.0)
        .size(width, height)
        .radius(radius)
        .clip_rounded(radius)
        .border(1.0, theme.line)
        .child(canvas)
}

fn country_display_name(code: &str, raw_cat: &str, ui_locale: UiLocale) -> String {
    let trimmed = raw_cat.trim();
    if ui_locale == UiLocale::Zh {
        return trimmed.to_string();
    }
    let up = code.trim().to_ascii_uppercase();
    let label = match up.as_str() {
        "CN" => "China",
        "GB" | "UK" => "UK",
        "US" => "US",
        "CA" => "Canada",
        "AU" => "Australia",
        "JP" => "Japan",
        "DE" => "Germany",
        "FR" => "France",
        "KR" => "South Korea",
        "EU" => "Europe",
        _ => "",
    };
    if !label.is_empty()
        && (trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case(code.trim())
            || trimmed.eq_ignore_ascii_case("uk"))
    {
        label.to_string()
    } else if trimmed.starts_with("National — ") || trimmed.starts_with("National - ") {
        if !label.is_empty() {
            label.to_string()
        } else {
            trimmed.to_string()
        }
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn is_life_block(block: &NewsBlock) -> bool {
    if let Some(kind) = block
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
    {
        return kind.eq_ignore_ascii_case("life");
    }
    let trimmed = block.category.trim();
    let is_sep = |c: char| matches!(c, '·' | '•' | '—' | '–' | ':' | '：' | '-' | '|' | '/');
    let rest = if trimmed.len() >= 4
        && trimmed.is_char_boundary(4)
        && trimmed[..4].eq_ignore_ascii_case("life")
    {
        Some(&trimmed[4..])
    } else {
        trimmed
            .strip_prefix("民生")
            .or_else(|| trimmed.strip_prefix("本地生活"))
    };
    let Some(rest) = rest else {
        return false;
    };
    let rest_trimmed = rest.trim_start();
    rest_trimmed.is_empty() || rest_trimmed.starts_with(is_sep)
}

/// Renders a crisp vector location-pin icon (`14×14pt`) with explicit foreground/hole colors
/// so both unselected headers/pills and selected accent filter pills keep crisp contrast.
pub(crate) fn render_life_icon_on(pin_color: Color, hole_color: Color, is_pixel: bool) -> El {
    location_pin(pin_color, hole_color, is_pixel, 14.0)
}

fn location_pin(pin_color: Color, hole_color: Color, is_pixel: bool, size: f32) -> El {
    let canvas = canvas_with(move |[w, h], _| {
        if w <= 1.0 || h <= 1.0 {
            return Shape::new();
        }
        let mut shape = Shape::with_capacity(12);
        if is_pixel {
            let ux = w / 7.0;
            let uy = h / 7.0;
            shape = shape
                .rect([2.0 * ux, 0.0, 3.0 * ux, uy], pin_color)
                .rect([1.0 * ux, uy, 5.0 * ux, 2.5 * uy], pin_color)
                .rect([2.0 * ux, 3.5 * uy, 3.0 * ux, 1.5 * uy], pin_color)
                .rect([3.0 * ux, 5.0 * uy, 1.0 * ux, 1.5 * uy], pin_color)
                .rect([2.5 * ux, 1.5 * uy, 2.0 * ux, 1.5 * uy], hole_color);
        } else {
            let cx = w * 0.5;
            let cy = h * 0.38;
            let r = w.min(h) * 0.34;
            let mut pts = Vec::with_capacity(20);
            // Smooth upper head arc (from 25° clockwise over the top to 155° in screen coordinates)
            // plus the lower teardrop tip at (cx, h * 0.92).
            let start_deg = 25.0_f32;
            let end_deg = -205.0_f32;
            let steps = 16;
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let ang = (start_deg + (end_deg - start_deg) * t).to_radians();
                pts.push([cx + r * ang.cos(), cy + r * ang.sin()]);
            }
            pts.push([cx, h * 0.92]);
            let inner_r = r * 0.42;
            shape = shape.fill(pts, pin_color).rounded_rect(
                [cx - inner_r, cy - inner_r, inner_r * 2.0, inner_r * 2.0],
                inner_r,
                hole_color,
            );
        }
        shape
    })
    .size(size, size);

    el().a11y_hidden()
        .shrink_by(0.0)
        .size(size, size)
        .child(canvas)
}

/// Renders a crisp vector location-pin icon (`14×14pt`) for local `Life` news blocks
/// in both Soft (smooth teardrop pin) and Pixel (stepped pixel-grid pin) themes.
pub(crate) fn render_life_icon(theme: &Theme) -> El {
    render_life_icon_on(
        theme.tint_ink(theme.accent),
        theme.surface_elevated,
        theme.is_pixel(),
    )
}

fn render_category_header(block: &NewsBlock, theme: &Theme, ui_locale: UiLocale) -> Option<El> {
    let code = block
        .country_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let cat = if let Some(cc) = code {
        country_display_name(cc, &block.category, ui_locale)
    } else {
        block.category.trim().to_string()
    };
    if cat.is_empty() && code.is_none() {
        return None;
    }
    let mut header = row().w_full().min_w(0.0).items_center().gap(6.0);
    if let Some(cc) = code {
        header = header.child(render_country_flag(cc, theme));
    } else if is_life_block(block) {
        header = header.child(render_life_icon(theme));
    }
    if !cat.is_empty() {
        header = header.child(
            text(cat)
                .shrink()
                .min_w(0.0)
                .font(theme.font_eyebrow(ui_locale))
                .color(theme.tint_ink(theme.accent))
                .wrap(),
        );
    }
    Some(header)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_news_blocks<S: 'static>(
    section_scope: &str,
    news_blocks: &[&NewsBlock],
    state: &BriefingViewState,
    theme: &Theme,
    is_desktop: bool,
    paired: bool,
    available_w: f32,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let total_stories: usize = news_blocks.iter().map(|b| b.stories.len()).sum();

    let wide = is_desktop && !paired;
    let show_filter_chips = news_blocks.len() > 1;
    let active_cat: Option<&str> = if show_filter_chips {
        state
            .active_news_category(section_scope)
            .filter(|cat| news_blocks.iter().any(|b| b.category == *cat))
    } else {
        None
    };

    let mut stack = col()
        .key(format!("news-{section_scope}"))
        .w_full()
        .min_w(0.0)
        .gap(if wide { 16.0 } else { 12.0 });

    if show_filter_chips {
        let mut pills = row().w_full().flex_wrap().items_center().gap(6.0);
        let all_selected = active_cat.is_none();
        let l_all = lens.clone();
        let scope_all = section_scope.to_string();
        pills = pills.child(
            FilterPill::new(
                &format!("news-filter-{section_scope}-all"),
                &tr_or(locale, "All", "全部"),
                all_selected,
                theme,
                ui_locale,
            )
            .count(total_stories)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| l_all(s).set_news_category(scope_all.clone(), None)),
        );

        for (c_idx, block) in news_blocks.iter().enumerate() {
            let cat = block.category.clone();
            let is_sel = active_cat == Some(cat.as_str());
            let l_cat = lens.clone();
            let cat_clone = cat.clone();
            let scope_cat = section_scope.to_string();
            let filter_key = format!("news-filter-{section_scope}-{c_idx}");
            let pill_label = if let Some(cc) = block
                .country_code
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                country_display_name(cc, &block.category, ui_locale)
            } else {
                block.category.clone()
            };
            let mut pill = FilterPill::new(&filter_key, &pill_label, is_sel, theme, ui_locale)
                .count(block.stories.len())
                .reduced_motion(reduced_motion);
            if let Some(code) = block
                .country_code
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                pill = pill.leading(render_country_flag(code, theme));
            } else if is_life_block(block) {
                let icon = if is_sel {
                    render_life_icon_on(theme.key_ink, theme.key, theme.is_pixel())
                } else {
                    render_life_icon(theme)
                };
                pill = pill.leading(icon);
            }
            pills = pills.child(pill.build(move |s: &mut S| {
                let st = l_cat(s);
                if st.active_news_category(&scope_cat) == Some(cat_clone.as_str()) {
                    st.set_news_category(scope_cat.clone(), None);
                } else {
                    st.set_news_category(scope_cat.clone(), Some(cat_clone.clone()));
                }
            }));
        }
        stack = stack.child(pills);
    }

    // Resolve each image once. Keep original indices for filters and expansion keys.
    let mut lead = None;
    let mut groups = Vec::new();
    for (c_idx, &block) in news_blocks.iter().enumerate() {
        if active_cat.is_some_and(|active| active != block.category) {
            continue;
        }
        let mut stories = Vec::new();
        for (s_idx, story) in block.stories.iter().enumerate() {
            let image = story.image.as_ref().and_then(|img| {
                img.small_src
                    .as_deref()
                    .into_iter()
                    .chain([img.src.as_str()])
                    .filter_map(|src| state.loaded_media.get(src))
                    .find(|i| i.error().is_none() && i.is_ready())
                    .map(|loaded| (img, loaded))
            });
            let key = format!("news-story-{section_scope}-{c_idx}-{s_idx}");
            if lead.is_none() && image.is_some() {
                lead = Some((block, key, story, image));
            } else {
                stories.push((key, story, image));
            }
        }
        if !stories.is_empty() {
            groups.push((c_idx, block, stories));
        }
    }

    let card = |block, key: &str, story, image, layout| {
        render_news_story(
            key,
            block,
            story,
            state.is_news_story_expanded(key, true),
            layout,
            ui_locale,
            image,
            reduced_motion,
            theme,
            lens.clone(),
            on_action.clone(),
        )
    };
    let single = lead.is_none() && groups.len() == 1 && groups[0].2.len() == 1;
    if let Some((block, key, story, image)) = lead {
        stack = stack.child(
            panel(theme, if wide { 16.0 } else { 14.0 })
                .key(format!("news-lead-{section_scope}"))
                .w_full()
                .child(card(block, &key, story, image, StoryLayout::Lead { wide })),
        );
    } else if groups.is_empty() {
        return stack.child(
            text(tr_or(
                locale,
                "No stories match this filter.",
                "暂无符合筛选的新闻。",
            ))
            .font(theme.font_caption())
            .color(theme.muted)
            .wrap(),
        );
    }

    for (c_idx, block, stories) in groups {
        let mut group = col()
            .key(format!("news-group-{section_scope}-{c_idx}"))
            .w_full()
            .min_w(0.0)
            .gap(if wide { 16.0 } else { 12.0 });
        if let Some(header) = render_category_header(block, theme, ui_locale) {
            group = group.child(
                header
                    .child(
                        el().px(7.0)
                            .py(2.0)
                            .radius(if theme.is_pixel() { 0.0 } else { 9.0 })
                            .fill(theme.wash)
                            .child(
                                text(stories.len().to_string())
                                    .font(theme.font_caption())
                                    .color(theme.muted),
                            ),
                    )
                    .child(el().grow(1.0).h(1.0).fill(theme.line)),
            );
        }
        if wide {
            let mut stories = stories.into_iter();
            while stories.len() > 0 {
                // Leave pairs for the final four, avoiding a 3 + 1 orphan.
                let n = if available_w >= 960.0 && stories.len() >= 3 && stories.len() != 4 {
                    3
                } else {
                    stories.len().min(2)
                };
                let columns = n.max(2) as f32;
                let layout = StoryLayout::Grid {
                    width: if single {
                        available_w.min(580.0)
                    } else {
                        (available_w - (columns - 1.0) * 16.0) / columns
                    },
                    height: if n == 3 { 152.0 } else { 168.0 },
                };
                let mut line = row().w_full().min_w(0.0).gap(16.0);
                for (key, story, image) in stories.by_ref().take(n) {
                    let item = card(block, &key, story, image, layout);
                    line = line.child(if single {
                        item.w_full().max_w(580.0)
                    } else {
                        item.w(0.0).grow(1.0)
                    });
                }
                if n == 1 && !single {
                    line = line.child(el().w(0.0).grow(1.0));
                }
                group = group.child(line);
            }
        } else {
            for (key, story, image) in stories {
                group = group.child(card(block, &key, story, image, StoryLayout::Compact));
            }
        }
        stack = stack.child(group);
    }
    stack
}

#[derive(Clone, Copy)]
enum StoryLayout {
    Lead { wide: bool },
    Grid { width: f32, height: f32 },
    Compact,
}

fn panel(theme: &Theme, pad: f32) -> El {
    let base = col().min_w(0.0);
    match theme.style {
        StyleKind::Soft => base
            .padding(pad)
            .fill(theme.surface_elevated)
            .border(1.0, theme.line)
            .radius(14.0)
            .clip_rounded(14.0),
        StyleKind::Pixel => attach_flat_notched_frame(
            base.padding(pad + theme.pixel_unit),
            theme.surface_elevated,
            theme.line,
            theme.pixel_unit,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_news_story<S: 'static>(
    story_key: &str,
    block: &NewsBlock,
    story: &NewsStory,
    open: bool,
    layout: StoryLayout,
    ui_locale: UiLocale,
    image: Option<(&CachedImage, &rune::Image)>,
    reduced_motion: bool,
    theme: &Theme,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let key_owned = story_key.to_string();
    let toggle_key = format!("{story_key}-toggle");
    let l_press = lens.clone();
    let l_a11y = lens;
    let key_a11y = key_owned.clone();

    let default_open = true;
    let lead = matches!(layout, StoryLayout::Lead { .. });
    let detail_size = if lead { 15.0 } else { 14.0 };
    let detail_font = TextStyle::new(detail_size, 400.0)
        .family(FAMILY_SANS)
        .lh(detail_size * 1.45);
    let title_size = match layout {
        StoryLayout::Lead { wide: true } => 26.0,
        StoryLayout::Lead { wide: false } => 21.0,
        StoryLayout::Grid { .. } => 17.0,
        StoryLayout::Compact => 16.0,
    };
    let title_font = if lead && !theme.is_pixel() && ui_locale == UiLocale::En {
        TextStyle::new(title_size, 500.0)
            .family(FAMILY_SERIF)
            .lh(title_size * 1.22)
    } else {
        TextStyle::new(title_size, 600.0)
            .family(FAMILY_SANS)
            .lh(title_size * 1.25)
    };
    let mut copy_col = col().min_w(0.0).gap(8.0);
    copy_col = match layout {
        StoryLayout::Lead { wide: true } => copy_col.w(0.0).grow(1.0),
        StoryLayout::Grid { .. } => copy_col.w_full().grow(1.0).px(16.0).pt(14.0).pb(16.0),
        _ => copy_col.w_full(),
    };
    if lead && let Some(header) = render_category_header(block, theme, ui_locale) {
        copy_col = copy_col.child(header);
    }
    let thumb = match image {
        Some((img, loaded)) => {
            render_news_thumbnail(img, loaded, layout, theme).key(format!("{story_key}-thumb"))
        }
        None => render_news_fallback_thumbnail(story_key, block, layout, theme),
    };
    let has_summary = !story.summary.trim().is_empty();
    let headline_el = if has_summary {
        el().key(toggle_key)
            .role("button")
            .label(story.headline.clone())
            .expanded(open)
            .focusable(true)
            .w_full()
            .min_w(0.0)
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.04)
            .focus_ring(2.0, 1.0, theme.focus_ring)
            .on_press(move |s: &mut S| {
                l_press(s).toggle_news_story(key_owned.clone(), default_open)
            })
            .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
                if action == A11yAction::Click {
                    l_a11y(s).toggle_news_story(key_a11y.clone(), default_open);
                    true
                } else {
                    false
                }
            })
            .child(
                text(&story.headline)
                    .w_full()
                    .min_w(0.0)
                    .font(title_font)
                    .color(theme.ink)
                    .wrap(),
            )
    } else {
        el().key(format!("{story_key}-headline"))
            .w_full()
            .min_w(0.0)
            .child(
                text(&story.headline)
                    .w_full()
                    .min_w(0.0)
                    .font(title_font)
                    .color(theme.ink)
                    .wrap(),
            )
    };
    let base = match layout {
        StoryLayout::Compact => {
            copy_col = copy_col.child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(12.0)
                    .child(headline_el.w(0.0).grow(1.0))
                    .child(thumb),
            );
            panel(theme, 14.0).w_full()
        }
        StoryLayout::Grid { .. } => {
            copy_col = copy_col.child(headline_el);
            panel(theme, 0.0).child(thumb)
        }
        StoryLayout::Lead { wide } => {
            copy_col = copy_col.child(headline_el);
            let base = if wide {
                row().items_center().gap(20.0)
            } else {
                col().gap(12.0)
            };
            base.w_full().min_w(0.0).child(thumb)
        }
    };

    if open && has_summary {
        let mut story_body = col()
            .key(format!("{story_key}-body"))
            .w_full()
            .min_w(0.0)
            .gap(4.0)
            .transition(motion::inline_reveal(reduced_motion));
        if reduced_motion {
            story_body = story_body.mount_whole().instant_changes();
        }
        let summary_el = text(story.summary.trim())
            .font(detail_font)
            .color(theme.muted)
            .wrap();
        story_body = story_body.child(summary_el);
        copy_col = copy_col.child(story_body);
    }

    // Soft clickable source chips (`Demo source ↗`) matching `assets/readme/news.png`.
    let mut source_row = row().w_full().flex_wrap().items_center().gap(6.0);
    let mut has_sources = false;
    for (idx, src) in story.sources.iter().enumerate() {
        if src.label.trim().is_empty() {
            continue;
        }
        has_sources = true;
        let chip_radius = if theme.is_pixel() { 0.0 } else { 8.0 };
        if is_safe_external_url(&src.url) {
            let url_p = src.url.clone();
            let url_a = src.url.clone();
            let cb_p = on_action.clone();
            let cb_a = on_action.clone();
            let lbl = format!("{} ↗", src.label);
            let mut chip = el()
                .key(format!("{story_key}-src-{idx}"))
                .role("button")
                .label(lbl.clone())
                .focusable(true)
                .hit()
                .cursor(Cursor::Pointer)
                .fill(theme.wash)
                .radius(chip_radius)
                .px(10.0)
                .py(if lead { 5.0 } else { 3.0 })
                .hover_brightness(1.06)
                .focus_ring(1.5, 1.0, theme.focus_ring)
                .on_press(move |s: &mut S| {
                    cb_p(s, BriefingAction::OpenExternalUrl(url_p.clone()));
                })
                .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
                    if action == A11yAction::Click {
                        cb_a(s, BriefingAction::OpenExternalUrl(url_a.clone()));
                        true
                    } else {
                        false
                    }
                });
            if theme.is_pixel() {
                chip = chip.border(1.0, theme.line);
            }
            if !reduced_motion {
                chip = chip
                    .hover_fill(theme.line.alpha(0.35))
                    .hover_motion(motion::SNAP, motion::SNAP);
            }
            source_row = source_row
                .child(chip.child(text(lbl).font(theme.font_caption()).color(theme.accent)));
        } else {
            let mut chip = el()
                .key(format!("{story_key}-src-{idx}"))
                .fill(theme.wash)
                .radius(chip_radius)
                .px(10.0)
                .py(if lead { 5.0 } else { 3.0 });
            if theme.is_pixel() {
                chip = chip.border(1.0, theme.line);
            }
            source_row = source_row.child(
                chip.child(
                    text(&src.label)
                        .font(theme.font_caption())
                        .color(theme.muted),
                ),
            );
        }
    }
    if has_sources {
        if matches!(layout, StoryLayout::Grid { .. }) {
            copy_col = copy_col.child(spacer());
        }
        copy_col = copy_col.child(source_row);
    }
    base.key(story_key).child(copy_col)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NewsIllustration {
    Ai,
    World,
    National,
    Life,
    Newspaper,
}

fn news_illustration(block: &NewsBlock) -> NewsIllustration {
    let kind = block.kind.as_deref().unwrap_or_default().trim();
    let category = block.category.trim();
    if is_life_block(block) {
        NewsIllustration::Life
    } else if block.country_code.is_some() || kind == "national" {
        NewsIllustration::National
    } else if kind == "ai" || category.eq_ignore_ascii_case("AI") || category == "人工智能" {
        NewsIllustration::Ai
    } else if matches!(kind, "world" | "major")
        || category.eq_ignore_ascii_case("World")
        || category == "国际"
    {
        NewsIllustration::World
    } else {
        NewsIllustration::Newspaper
    }
}

fn render_news_fallback_thumbnail(
    story_key: &str,
    block: &NewsBlock,
    layout: StoryLayout,
    theme: &Theme,
) -> El {
    let scale = if matches!(layout, StoryLayout::Grid { .. }) {
        2.0
    } else {
        1.0
    };
    let illustration = news_illustration(block);
    let pixel = theme.is_pixel();
    let paper = theme.wash;
    let ink = match illustration {
        NewsIllustration::Ai => theme.accent,
        NewsIllustration::World => theme.rain,
        NewsIllustration::Life => theme.amber_pill().1,
        _ => theme.muted,
    };
    let backdrop = canvas_with(move |[w, h], _| {
        let (x, y) = ((w * 0.5).round(), (h * 0.5).round());
        let radius = if pixel { 0.0 } else { 3.0 };
        let faint = ink.alpha(0.18);
        let mut art = Shape::with_capacity(16).rect([0.0, 0.0, w, h], ink.alpha(0.07));
        match illustration {
            NewsIllustration::Ai => {
                for sign in [-1.0, 1.0] {
                    for (dx, dy) in [(26.0, -10.0), (32.0, 0.0), (26.0, 10.0)] {
                        let end = x + sign * dx;
                        art = art
                            .stroke(
                                [
                                    [x + sign * 8.0, y],
                                    [x + sign * 18.0, y + dy],
                                    [end, y + dy],
                                ],
                                2.0,
                                ink.alpha(0.55),
                            )
                            .rounded_rect([end - 3.0, y + dy - 3.0, 6.0, 6.0], radius, ink);
                    }
                }
                art.fill(
                    [
                        [x, y - 17.0],
                        [x + 5.0, y - 5.0],
                        [x + 15.0, y],
                        [x + 5.0, y + 5.0],
                        [x, y + 17.0],
                        [x - 5.0, y + 5.0],
                        [x - 15.0, y],
                        [x - 5.0, y - 5.0],
                    ],
                    ink,
                )
            }
            NewsIllustration::World => {
                let ellipse = |rx: f32, ry: f32| {
                    (0..=32)
                        .map(|i| {
                            let angle = std::f32::consts::TAU * i as f32 / 32.0;
                            [x + rx * angle.cos(), y + ry * angle.sin()]
                        })
                        .collect::<Vec<_>>()
                };
                art.stroke(ellipse(17.0, 17.0), 2.0, ink)
                    .stroke(ellipse(8.0, 17.0), 1.5, ink)
                    .stroke(ellipse(17.0, 6.0), 1.5, ink)
                    .rect([x - 1.0, y - 17.0, 2.0, 34.0], ink)
                    .rect([x - 32.0, y - 1.0, 10.0, 2.0], faint)
                    .rect([x + 22.0, y - 1.0, 10.0, 2.0], faint)
            }
            NewsIllustration::National | NewsIllustration::Life => {
                for (i, height) in [8.0, 13.0, 19.0, 10.0, 6.0, 4.0, 8.0, 16.0, 11.0, 7.0]
                    .into_iter()
                    .enumerate()
                {
                    let step = w / 10.0;
                    art = art.rect(
                        [
                            (i as f32 * step).round(),
                            y + 17.0 - height,
                            step.round() - 2.0,
                            height,
                        ],
                        faint,
                    );
                }
                art.rect([0.0, y + 17.0, w, 2.0], ink.alpha(0.35))
            }
            NewsIllustration::Newspaper => art
                .rounded_rect([x - 16.0, y - 12.0, 32.0, 24.0], radius, ink)
                .rounded_rect([x - 14.0, y - 10.0, 28.0, 20.0], radius, paper)
                .rect([x - 11.0, y - 7.0, 22.0, 2.0], ink)
                .rect([x - 11.0, y - 2.0, 9.0, 9.0], ink)
                .rect([x + 1.0, y - 2.0, 10.0, 2.0], ink)
                .rect([x + 1.0, y + 3.0, 8.0, 2.0], ink),
        }
    })
    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
    let frame = news_thumbnail_frame(layout, theme)
        .key(format!("{story_key}-thumb-fallback"))
        .a11y_hidden()
        .items_center()
        .justify_center()
        .child(backdrop.scale(scale));
    match illustration {
        NewsIllustration::Life => frame.child(location_pin(ink, paper, pixel, 28.0 * scale)),
        NewsIllustration::National => {
            let code = block.country_code.as_deref().unwrap_or_default();
            if is_supported_flag_code(&normalized_country_code(code)) {
                frame.child(country_flag(code, theme, 36.0 * scale, 24.0 * scale))
            } else {
                // No supported flag: use a civic building without inventing a country.
                frame.child(
                    canvas_with(move |_, _| {
                        Shape::with_capacity(6)
                            .fill([[0.0, 9.0], [18.0, 0.0], [36.0, 9.0]], ink)
                            .rect([5.0, 11.0, 4.0, 10.0], ink)
                            .rect([16.0, 11.0, 4.0, 10.0], ink)
                            .rect([27.0, 11.0, 4.0, 10.0], ink)
                            .rect([1.0, 23.0, 34.0, 3.0], ink)
                    })
                    .size(36.0, 26.0)
                    .scale(scale),
                )
            }
        }
        _ => frame,
    }
}

fn news_thumbnail_frame(layout: StoryLayout, theme: &Theme) -> El {
    let radius = if theme.is_pixel() {
        0.0
    } else {
        match layout {
            StoryLayout::Lead { .. } => 10.0,
            StoryLayout::Compact => 7.0,
            StoryLayout::Grid { .. } => 0.0,
        }
    };
    let frame = el()
        .fill(theme.wash)
        .radius(radius)
        .clip_rounded(radius)
        .shrink_by(0.0);
    let frame = if theme.is_pixel() {
        frame.border(theme.pixel_unit, theme.line)
    } else if matches!(layout, StoryLayout::Grid { .. }) {
        frame
    } else {
        frame.border(1.0, theme.line)
    };
    match layout {
        StoryLayout::Lead { wide: true } => frame.size(380.0, 214.0),
        StoryLayout::Lead { wide: false } => frame.w_full().h(148.0),
        StoryLayout::Grid { height, .. } => frame.w_full().h(height),
        StoryLayout::Compact => frame.size(84.0, 56.0),
    }
}

fn render_news_thumbnail(
    img: &CachedImage,
    loaded: &rune::Image,
    layout: StoryLayout,
    theme: &Theme,
) -> El {
    let mut frame = news_thumbnail_frame(layout, theme);
    if let Some(alt) = img.alt.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        frame = frame.role("img").label(alt.to_string());
    } else {
        frame = frame.a11y_hidden();
    }
    let mut photo = assets::smooth_image_el(loaded.pixels(), SurfaceFit::Fill);
    if let StoryLayout::Grid { width, height } = layout
        && let Some([w, h]) = loaded.size()
        && w > 0
    {
        // Give portraits more headroom in shallow banners. Clip the extra height
        // below the frame so the upper quarter of the available crop is used.
        let overflow = (width * h as f32 / w as f32 - height).max(0.0);
        photo = photo
            .h(height + (overflow * 0.5).min(height))
            .shrink_by(0.0);
    }
    frame.child(photo)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gm_ui::theme::{DayScheme, NightScheme};

    fn stub_block(category: &str, kind: Option<&str>) -> NewsBlock {
        NewsBlock {
            category: category.to_string(),
            kind: kind.map(str::to_string),
            country_code: None,
            story_count: 1,
            stories: vec![],
        }
    }

    #[test]
    fn is_life_block_matches_explicit_kind_and_localized_prefixes_without_false_positives() {
        assert!(is_life_block(&stub_block("Local", Some("life"))));
        assert!(is_life_block(&stub_block("Life", None)));
        assert!(is_life_block(&stub_block("Life · London", None)));
        assert!(is_life_block(&stub_block("Life：London", None)));
        assert!(is_life_block(&stub_block("life - Seattle", None)));
        assert!(is_life_block(&stub_block("民生", None)));
        assert!(is_life_block(&stub_block("民生 · 上海", None)));
        assert!(!is_life_block(&stub_block("民生银行", None)));
        assert!(is_life_block(&stub_block("本地生活", None)));
        assert!(is_life_block(&stub_block("本地生活 · 上海", None)));
        assert!(is_life_block(&stub_block("本地生活：上海", None)));
        // Explicit non-life kind is authoritative even if category starts with "Life".
        assert!(!is_life_block(&stub_block("Life Sciences", Some("world"))));
        assert!(!is_life_block(&stub_block("Life", Some("world"))));
        // Bare whitespace without a separator (e.g. "Life Sciences") does not match.
        assert!(!is_life_block(&stub_block("Life Sciences", None)));
        assert!(!is_life_block(&stub_block("Lifestyle", None)));
        assert!(!is_life_block(&stub_block("Lifeline", None)));
        assert!(!is_life_block(&stub_block("本地生活指南", None)));
        assert!(!is_life_block(&stub_block("World", Some("world"))));
        assert!(!is_life_block(&stub_block("AI", Some("ai"))));
    }

    #[test]
    fn fallback_art_matches_news_categories_in_both_styles() {
        use NewsIllustration::*;
        let mut uk = stub_block("UK", None);
        uk.country_code = Some("GB".into());
        for style in [StyleKind::Soft, StyleKind::Pixel] {
            let theme = Theme::resolve(style, DayScheme::default(), NightScheme::default(), false);
            for (block, expected) in [
                (stub_block("AI", None), Ai),
                (stub_block("人工智能", None), Ai),
                (stub_block("Science", Some("ai")), Ai),
                (stub_block("World", None), World),
                (stub_block("国际", None), World),
                (stub_block("Global", Some("major")), World),
                (uk.clone(), National),
                (stub_block("国内", Some("national")), National),
                (stub_block("Life · London", None), Life),
                (stub_block("民生 · 上海", None), Life),
                (stub_block("本地生活 · 上海", None), Life),
                (stub_block("Culture", None), Newspaper),
            ] {
                assert_eq!(news_illustration(&block), expected);
                let _ =
                    render_news_fallback_thumbnail("test", &block, StoryLayout::Compact, &theme);
            }
        }
    }

    #[test]
    fn render_life_icon_builds_in_soft_and_pixel_themes() {
        let soft = Theme::resolve(
            StyleKind::Soft,
            DayScheme::default(),
            NightScheme::default(),
            false,
        );
        let pixel = Theme::resolve(
            StyleKind::Pixel,
            DayScheme::default(),
            NightScheme::default(),
            true,
        );
        let _soft_el = render_life_icon(&soft);
        let _pixel_el = render_life_icon(&pixel);
        let _selected_soft = render_life_icon_on(soft.key_ink, soft.key, false);
        let _selected_pixel = render_life_icon_on(pixel.key_ink, pixel.key, true);
    }
}

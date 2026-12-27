//! `v0.22`-style News section renderer (`news_cards`).
//!
//! Renders grouped uppercase category headers, real bordered rounded `.news-card` story cards
//! (with `StyleKind::Pixel` notched-frame parity), a 2-column `.news-grid` on wide screens when a
//! category has two or more stories, always-visible rounded thumbnails (with a calm tinted loading
//! frame while fetching/decoding), and soft source link chips matching `assets/web/briefing.css`
//! and `assets/readme/news.png`.

use gm_core::briefing::{CachedImage, NewsBlock, NewsStory};
use gm_ui::assets;
use gm_ui::motion;
use gm_ui::theme::{FAMILY_SANS, Locale as UiLocale, StyleKind, Theme};
use gm_ui::widgets::{FilterPill, attach_flat_notched_frame};
use rune::a11y::Action as A11yAction;
use rune::tok::TextStyle;
use rune::{Cursor, El, SurfaceFit, col, el, row, spacer, text};

use crate::state::{BriefingAction, BriefingViewState, is_safe_external_url, tr_or};

fn country_flag(code: &str) -> String {
    let upper = code.trim().to_ascii_uppercase();
    if upper.len() != 2 || !upper.bytes().all(|b| b.is_ascii_uppercase()) {
        return upper;
    }
    let b = upper.as_bytes();
    let c1 = char::from_u32(0x1F1E6 + u32::from(b[0] - b'A')).unwrap_or(' ');
    let c2 = char::from_u32(0x1F1E6 + u32::from(b[1] - b'A')).unwrap_or(' ');
    format!("{c1}{c2}")
}

fn format_category_label(block: &NewsBlock) -> String {
    let cat = block.category.trim().to_uppercase();
    match &block.country_code {
        Some(code) if !code.trim().is_empty() => {
            if cat.is_empty() {
                country_flag(code)
            } else {
                format!("{} {cat}", country_flag(code))
            }
        }
        _ => cat,
    }
}

fn render_category_header(label: &str, theme: &Theme, ui_locale: UiLocale) -> El {
    row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(8.0)
        .child(
            text(label)
                .font(theme.font_eyebrow(ui_locale))
                .color(theme.tint_ink(theme.section_tints.news))
                .wrap(),
        )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_news_blocks<S: 'static>(
    section_scope: &str,
    news_blocks: &[&NewsBlock],
    state: &BriefingViewState,
    theme: &Theme,
    is_desktop: bool,
    paired: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let total_stories: usize = news_blocks.iter().map(|b| b.stories.len()).sum();

    // Hide category filter chips when < 6 stories AND ignore any stale category filter so
    // refreshing below 6 stories can never leave the list stuck filtered.
    let show_filter_chips = news_blocks.len() > 1 && total_stories >= 6;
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
        .gap(if is_desktop { 22.0 } else { 18.0 });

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
            let pill_label = match &block.country_code {
                Some(code) if !code.is_empty() => {
                    format!("{} {}", country_flag(code), block.category)
                }
                _ => block.category.clone(),
            };
            let l_cat = lens.clone();
            let cat_clone = cat.clone();
            let scope_cat = section_scope.to_string();
            pills = pills.child(
                FilterPill::new(
                    &format!("news-filter-{section_scope}-{c_idx}"),
                    &pill_label,
                    is_sel,
                    theme,
                    ui_locale,
                )
                .count(block.stories.len())
                .reduced_motion(reduced_motion)
                .build(move |s: &mut S| {
                    let st = l_cat(s);
                    if st.active_news_category(&scope_cat) == Some(cat_clone.as_str()) {
                        st.set_news_category(scope_cat.clone(), None);
                    } else {
                        st.set_news_category(scope_cat.clone(), Some(cat_clone.clone()));
                    }
                }),
            );
        }
        stack = stack.child(pills);
    }

    let mut global_story_idx: usize = 0;
    let mut visible_total: usize = 0;

    for (c_idx, block) in news_blocks.iter().enumerate() {
        if let Some(active) = active_cat
            && active != block.category
        {
            continue;
        }
        if block.stories.is_empty() {
            continue;
        }

        let cat_header_label = format_category_label(block);
        let mut group_col = col()
            .key(format!("news-group-{section_scope}-{c_idx}"))
            .w_full()
            .min_w(0.0)
            .gap(12.0);

        if !cat_header_label.is_empty() {
            group_col = group_col.child(render_category_header(&cat_header_label, theme, ui_locale));
        }

        let use_two_col = is_desktop && !paired && block.stories.len() >= 2;
        let mut cards: Vec<El> = Vec::with_capacity(block.stories.len());
        let story_count = block.stories.len();
        for (s_idx, story) in block.stories.iter().enumerate() {
            let story_key = format!("news-story-{section_scope}-{c_idx}-{s_idx}");
            let default_open = global_story_idx < 3;
            let open = state.is_news_story_expanded(&story_key, default_open);
            global_story_idx += 1;
            visible_total += 1;
            // Stretch cards in paired 2-col rows so they end level with source chips at the bottom.
            let stretch = use_two_col && (s_idx + 1 < story_count || story_count.is_multiple_of(2));

            cards.push(render_news_story(
                &story_key,
                story,
                open,
                default_open,
                is_desktop,
                stretch,
                reduced_motion,
                state,
                theme,
                lens.clone(),
                on_action.clone(),
            ));
        }

        if use_two_col {
            let mut grid_col = col().w_full().min_w(0.0).gap(16.0);
            let mut iter = cards.into_iter();
            let mut row_idx = 0usize;
            while let Some(first) = iter.next() {
                if let Some(second) = iter.next() {
                    grid_col = grid_col.child(
                        row()
                            .key(format!("news-grid-row-{section_scope}-{c_idx}-{row_idx}"))
                            .w_full()
                            .min_w(0.0)
                            .gap(16.0)
                            .child(col().w(0.0).grow(1.0).min_w(0.0).child(first))
                            .child(col().w(0.0).grow(1.0).min_w(0.0).child(second)),
                    );
                } else {
                    // Lone trailing story spans the full row cleanly.
                    grid_col = grid_col.child(first);
                }
                row_idx += 1;
            }
            group_col = group_col.child(grid_col);
        } else {
            let mut list_col = col().w_full().min_w(0.0).gap(12.0);
            for card in cards {
                list_col = list_col.child(card);
            }
            group_col = group_col.child(list_col);
        }

        stack = stack.child(group_col);
    }

    if visible_total == 0 {
        stack = stack.child(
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

    stack
}

#[allow(clippy::too_many_arguments)]
fn render_news_story<S: 'static>(
    story_key: &str,
    story: &NewsStory,
    open: bool,
    default_open: bool,
    is_desktop: bool,
    stretch: bool,
    reduced_motion: bool,
    state: &BriefingViewState,
    theme: &Theme,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let key_owned = story_key.to_string();
    let toggle_key = format!("{story_key}-toggle");
    let l_press = lens.clone();
    let l_a11y = lens;
    let key_a11y = key_owned.clone();

    let has_image = story.image.is_some();
    let loaded_img = story.image.as_ref().and_then(|img| {
        img.small_src
            .as_deref()
            .and_then(|s| state.loaded_media.get(s))
            .or_else(|| state.loaded_media.get(&img.src))
    });

    let detail_font = TextStyle::new(13.5, 400.0).family(FAMILY_SANS);

    let mut copy_col = if is_desktop && has_image {
        col().w(0.0).grow(1.0).min_w(0.0).gap(8.0)
    } else {
        col()
            .w_full()
            .min_w(0.0)
            .gap(if is_desktop { 8.0 } else { 7.0 })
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
                    .font(theme.font_card_title())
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
                    .font(theme.font_card_title())
                    .color(theme.ink)
                    .wrap(),
            )
    };
    copy_col = copy_col.child(headline_el);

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
        story_body = story_body.child(
            text(story.summary.trim())
                .font(detail_font)
                .color(theme.muted)
                .wrap(),
        );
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
                .py(5.0)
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
            source_row = source_row.child(
                chip.child(text(lbl).font(theme.font_caption()).color(theme.accent)),
            );
        } else {
            let mut chip = el()
                .key(format!("{story_key}-src-{idx}"))
                .fill(theme.wash)
                .radius(chip_radius)
                .px(10.0)
                .py(5.0);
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
        if stretch {
            copy_col = copy_col.child(spacer());
        }
        copy_col = copy_col.child(source_row);
    }
    if stretch && !(is_desktop && has_image) {
        copy_col = copy_col.grow(1.0);
    }

    // Always show the thumbnail slot whenever `story.image.is_some()`:
    // decoded image when loaded, calm tinted loading frame while fetching/decoding.
    let mut inner = if let Some(img) = story.image.as_ref() {
        let thumb = render_news_thumbnail(img, loaded_img, is_desktop, theme);
        if is_desktop {
            row()
                .w_full()
                .min_w(0.0)
                .gap(16.0)
                .child(col().items_start().child(thumb))
                .child(copy_col)
        } else {
            col()
                .w_full()
                .min_w(0.0)
                .gap(12.0)
                .child(thumb)
                .child(copy_col)
        }
    } else {
        col().w_full().min_w(0.0).child(copy_col)
    };
    if stretch {
        inner = inner.grow(1.0);
    }

    let pad_x = if is_desktop { 18.0 } else { 15.0 };
    let pad_y = if is_desktop { 15.0 } else { 14.0 };
    let mut card_base = col().key(story_key).w_full().min_w(0.0);
    if stretch {
        card_base = card_base.grow(1.0);
    }
    match theme.style {
        StyleKind::Soft => {
            let mut card = card_base
                .px(pad_x)
                .py(pad_y)
                .fill(theme.surface_elevated)
                .border(1.0, theme.line)
                .radius(14.0);
            if !reduced_motion {
                card = card
                    .hover_border(theme.line_strong())
                    .hover_brightness(1.02)
                    .hover_motion(motion::SNAP, motion::SNAP);
            }
            card.child(inner)
        }
        StyleKind::Pixel => attach_flat_notched_frame(
            card_base
                .px(pad_x + theme.pixel_unit)
                .py(pad_y + theme.pixel_unit),
            theme.surface_elevated,
            theme.line,
            theme.pixel_unit,
        )
        .child(inner),
    }
}

/// Renders a crisp visible news story thumbnail (`108×110pt` rounded card on desktop, full-width
/// `136pt` banner on phone) directly on the `.news-card`. When the decoded image is not yet in
/// `loaded_media`, renders a calm tinted loading frame so the slot never vanishes.
fn render_news_thumbnail(
    img: &CachedImage,
    handle: Option<&rune::Image>,
    is_desktop: bool,
    theme: &Theme,
) -> El {
    let r = if theme.is_pixel() { 0.0 } else { 12.0 };
    let border_w = if theme.is_pixel() {
        theme.pixel_unit
    } else {
        1.0
    };
    let border_c = theme.line;
    let mut frame = el()
        .fill(theme.wash)
        .border(border_w, border_c)
        .radius(r)
        .clip_rounded(r);
    if is_desktop {
        frame = frame.size(108.0, 110.0);
    } else {
        frame = frame.w_full().h(136.0);
    }
    if let Some(alt) = img.alt.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        frame = frame.role("img").label(alt.to_string());
    } else {
        frame = frame.a11y_hidden();
    }
    if let Some(loaded) = handle {
        frame.child(assets::smooth_image_el(loaded.pixels(), SurfaceFit::Fill))
    } else {
        frame
    }
}

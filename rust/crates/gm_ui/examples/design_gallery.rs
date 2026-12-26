//! GoodMorning Rune UI Design System Gallery (`gm_ui`).
//!
//! Renders 6 crisp 2× HiDPI showcase PNGs covering the full GoodMorning design system (buttons,
//! switches, segmented controls, filter pills, action chips, bento cards, collapsible sections,
//! progress bars, toast banners, input boxes, loading skeletons, 54-frame APNG desk art,
//! nearest-filtered pixel icons, SVGs, WebP clouds, `rune-kit::Markdown`, Pixel Night contrast,
//! and an interactive state matrix showing Default, Hover, Pressed, Keyboard Focus Ring, and
//! Disabled states side-by-side) into an output directory passed as CLI argument 1 (defaults to
//! `$TMPDIR/gm-ui-gallery`).
//!
//! Usage:
//!   WGPU_ADAPTER_NAME=llvmpipe cargo run --manifest-path rust/Cargo.toml -p gm_ui \
//!     --features tooling --example design_gallery -- "$OUT_DIR"

use std::path::{Path, PathBuf};

use gm_ui::assets::{self, AssetRegistry, PixelIcon, SvgIcon};
use gm_ui::testing::{HarnessConfig, UiTestHarness};
use gm_ui::theme::{DayScheme, Locale, NightScheme, SceneKind, StyleKind, Theme};
use gm_ui::widgets::{
    ActionChip, Badge, BadgeTone, BentoCard, ButtonIcon, ButtonKind, CollapsibleSection,
    FilterPill, LoadingSkeleton, ProgressBar, SegmentOption, SegmentedControl, SurfaceCard,
    TactileButton, TactileSwitch, TextInputBox, ToastBanner,
};
use rune::{
    App, AppSpec, Cx, El, ImageFilter, Key, SurfaceFit, TextEdit, col, el, row, spacer, text,
};
use rune_kit::Markdown;

const MD_EN: &str = "\
### Morning Highlights

- **Weather:** 17°C (13–19°C), clear skies until 16:00.
- **Focus (`Atlas`):** Polish tactile Pixel bevels & Spring motion.

> *Typed JSON -> Rune native rendering with zero HTML patching.*";

const MD_ZH: &str = "\
### 晨间要点

- **天气：** 17°C（13–19°C），16:00 前晴朗，傍晚微风。
- **今日重点（`Atlas`）：** 校验像素倒角与弹簧动效。

> *原生 Rust + Rune 渲染，直接消费结构化 JSON。*";

struct GalleryState {
    style: StyleKind,
    day: DayScheme,
    night: NightScheme,
    is_night: bool,
    locale: Locale,
    composer: TextEdit,
    assets: Option<AssetRegistry>,
}

impl Default for GalleryState {
    fn default() -> Self {
        Self::new(
            StyleKind::Soft,
            DayScheme::MorningSky,
            NightScheme::Starry,
            false,
            Locale::En,
        )
    }
}

impl GalleryState {
    fn new(
        style: StyleKind,
        day: DayScheme,
        night: NightScheme,
        is_night: bool,
        locale: Locale,
    ) -> Self {
        Self {
            style,
            day,
            night,
            is_night,
            locale,
            composer: TextEdit::new(""),
            assets: None,
        }
    }
}

fn gallery_view(s: &GalleryState, _cx: &mut Cx<GalleryState>) -> El {
    let t = Theme::resolve(s.style, s.day, s.night, s.is_night);
    let l = s.locale;

    let style_opts = [
        SegmentOption::new(StyleKind::Soft.label(l), StyleKind::Soft),
        SegmentOption::new(StyleKind::Pixel.label(l), StyleKind::Pixel),
    ];
    let edition_opts = [
        SegmentOption::new(l.pick("Day", "日间"), false),
        SegmentOption::new(l.pick("Night", "夜间"), true),
    ];

    let scheme_name = if s.is_night {
        s.night.label(l)
    } else {
        s.day.label(l)
    };

    // Masthead
    let masthead = row()
        .w_full()
        .items_center()
        .gap(12.0)
        .child(
            col()
                .gap(2.0)
                .child(
                    text(l.pick("GoodMorning", "早安 · GoodMorning"))
                        .font(t.font_wordmark(l))
                        .color(t.ink),
                )
                .child(
                    text(l.pick(
                        "Rune Theme System & Tactile Widget Gallery",
                        "Rune 主题系统与触感组件画廊",
                    ))
                    .font(t.font_subtitle(l))
                    .color(t.muted),
                ),
        )
        .child(spacer())
        .child(
            Badge::new(scheme_name, &t, l)
                .tone(BadgeTone::Accent)
                .build(),
        )
        .child(
            SegmentedControl::new("gal-style", "Style", &style_opts, s.style, &t, l)
                .build(|st: &mut GalleryState, v| st.style = v),
        )
        .child(
            SegmentedControl::new("gal-edition", "Edition", &edition_opts, s.is_night, &t, l)
                .build(|st: &mut GalleryState, v| st.is_night = v),
        );

    // Left column: Tactile Controls + Progress & Feedback
    let primary_btn = if let Some(reg) = &s.assets {
        let icon_img = if s.is_night {
            reg.svg_icon(SvgIcon::Evening)
        } else {
            reg.svg_icon(SvgIcon::Morning)
        };
        let mut icon = ButtonIcon::smooth(icon_img.pixels(), 16.0);
        // On light primary buttons (e.g. Starry Night's soft lavender `#B8C9F4` key), tint the
        // moon icon to `t.key_ink` so it has crisp dark contrast instead of blending in.
        if s.is_night && gm_ui::theme::relative_luminance(t.key) > 0.35 {
            icon = icon.tint(t.key_ink);
        }
        TactileButton::new("gal-primary", l.pick("Primary", "主操作"), &t, l)
            .kind(ButtonKind::Primary)
            .icon(icon)
            .build(|_: &mut GalleryState| {})
    } else {
        TactileButton::new("gal-primary", l.pick("Primary", "主操作"), &t, l)
            .kind(ButtonKind::Primary)
            .build(|_: &mut GalleryState| {})
    };

    let buttons_row = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(primary_btn)
        .child(
            TactileButton::new("gal-secondary", l.pick("Secondary", "次要"), &t, l)
                .kind(ButtonKind::Secondary)
                .build(|_: &mut GalleryState| {}),
        )
        .child(
            TactileButton::new("gal-danger", l.pick("Delete", "删除"), &t, l)
                .kind(ButtonKind::Danger)
                .build(|_: &mut GalleryState| {}),
        )
        .child(
            TactileButton::new("gal-compact", l.pick("Compact", "紧凑"), &t, l)
                .kind(ButtonKind::Compact)
                .build(|_: &mut GalleryState| {}),
        )
        .child(
            TactileButton::new("gal-ghost", l.pick("Ghost", "轻按钮"), &t, l)
                .kind(ButtonKind::Ghost)
                .build(|_: &mut GalleryState| {}),
        );

    let switches_row = row()
        .w_full()
        .items_center()
        .gap(10.0)
        .child(
            row()
                .items_center()
                .gap(6.0)
                .child(
                    TactileSwitch::new("gal-sw-on", "Active toggle", true, &t)
                        .build(|_: &mut GalleryState| {}),
                )
                .child(
                    text(l.pick("Enabled", "已开启"))
                        .font(t.font_caption())
                        .color(t.ink),
                ),
        )
        .child(
            row()
                .items_center()
                .gap(6.0)
                .child(
                    TactileSwitch::new("gal-sw-off", "Inactive toggle", false, &t)
                        .build(|_: &mut GalleryState| {}),
                )
                .child(
                    text(l.pick("Off", "关闭"))
                        .font(t.font_caption())
                        .color(t.muted),
                ),
        )
        .child(spacer())
        .child(
            Badge::new(l.pick("AQI 28", "空气优"), &t, l)
                .tone(BadgeTone::Success)
                .build(),
        )
        .child(
            Badge::new(l.pick("Rain 30%", "降雨 30%"), &t, l)
                .tone(BadgeTone::Rain)
                .build(),
        )
        .child(
            Badge::new(l.pick("Alert", "提醒"), &t, l)
                .tone(BadgeTone::Warning)
                .build(),
        );

    let pills_row = row()
        .w_full()
        .items_center()
        .gap(7.0)
        .child(
            FilterPill::new("gal-p1", l.pick("All", "全部"), true, &t, l)
                .count(12)
                .build(|_: &mut GalleryState| {}),
        )
        .child(
            FilterPill::new("gal-p2", l.pick("World", "国际"), false, &t, l)
                .count(5)
                .build(|_: &mut GalleryState| {}),
        )
        .child(
            FilterPill::new("gal-p3", l.pick("Tech", "科技"), true, &t, l)
                .count(4)
                .build(|_: &mut GalleryState| {}),
        )
        .child(
            FilterPill::new("gal-p4", l.pick("Weather", "天气"), false, &t, l)
                .build(|_: &mut GalleryState| {}),
        );

    let chips_row = row()
        .w_full()
        .items_center()
        .gap(7.0)
        .child(
            ActionChip::new("gal-c1", l.pick("Plan my evening", "规划今晚安排"), &t, l)
                .build(|_: &mut GalleryState| {}),
        )
        .child(
            ActionChip::new("gal-c2", l.pick("Add umbrella reminder", "提醒带伞"), &t, l)
                .build(|_: &mut GalleryState| {}),
        )
        .child(
            ActionChip::new("gal-c3", l.pick("Summarize inbox", "总结消息"), &t, l)
                .build(|_: &mut GalleryState| {}),
        );

    let controls_card = BentoCard::new(
        l.pick("Tactile Controls & Chips", "触感按钮与筛选标签"),
        &t,
        l,
    )
    .key("gal-controls-card")
    .eyebrow(l.pick("CONTROLS", "控件系统"))
    .badge(s.style.label(l), BadgeTone::Neutral)
    .accent_bar(t.accent)
    .build(
        col()
            .w_full()
            .gap(12.0)
            .child(buttons_row)
            .child(switches_row)
            .child(pills_row)
            .child(chips_row),
    );

    let progress_and_toast_card = BentoCard::new(
        l.pick("Progress, Toast & Skeleton", "进度条、提示条与骨架屏"),
        &t,
        l,
    )
    .key("gal-feedback-card")
    .eyebrow(l.pick("FEEDBACK", "反馈与状态"))
    .badge("72%", BadgeTone::Accent)
    .build(
        col()
            .w_full()
            .gap(12.0)
            .child(
                col()
                    .w_full()
                    .gap(5.0)
                    .child(
                        text(l.pick("Briefing reading progress", "简报阅读进度"))
                            .font(t.font_caption())
                            .color(t.muted),
                    )
                    .child(ProgressBar::flex(0.72, &t).height(11.0).build()),
            )
            .child(
                col()
                    .w_full()
                    .gap(5.0)
                    .child(
                        text(l.pick("Precipitation forecast bar", "降水概率进度条"))
                            .font(t.font_caption())
                            .color(t.muted),
                    )
                    .child(
                        ProgressBar::flex(0.45, &t)
                            .height(10.0)
                            .fill_color(t.chart.rain_bar)
                            .build(),
                    ),
            )
            .child(
                ToastBanner::new(
                    "gal-toast",
                    l.pick("Completed: Morning run (30 min)", "已完成：晨跑 30 分钟"),
                    &t,
                    l,
                )
                .tone(BadgeTone::Success)
                .action(l.pick("Undo", "撤销"))
                .build(
                    Some(|_: &mut GalleryState| {}),
                    Some(|_: &mut GalleryState| {}),
                ),
            )
            .child(LoadingSkeleton::new("gal-skel", 2, &t).build()),
    );

    // Right column: Desk APNG + Pixel/SVG/WebP Assets + Markdown + Collapsible + Input
    let media_row = if let Some(reg) = &s.assets {
        let apng_el = if let Some(apng) = reg.desk_apng(s.is_night) {
            el().size(136.0, 136.0)
                .fill(t.wash)
                .border(
                    if t.is_pixel() { t.pixel_unit } else { 1.0 },
                    if t.is_pixel() { t.outline } else { t.line },
                )
                .radius(if t.is_pixel() { 0.0 } else { 12.0 })
                .clip_rounded(if t.is_pixel() { 0.0 } else { 12.0 })
                .child(assets::animated_apng_el(
                    apng,
                    &reg.desk_anim,
                    SurfaceFit::Fill,
                ))
        } else {
            el().size(136.0, 136.0).fill(t.wash)
        };

        let px_icon = el()
            .size(54.0, 54.0)
            .fill(t.wash)
            .border(
                if t.is_pixel() { t.pixel_unit } else { 1.0 },
                if t.is_pixel() { t.outline } else { t.line },
            )
            .radius(if t.is_pixel() { 0.0 } else { 10.0 })
            .center()
            .child(el().size(40.0, 40.0).child(assets::pixel_image_el(
                reg.pixel_icon(PixelIcon::PersonWoman).pixels(),
                SurfaceFit::Fit,
            )));

        let svg_icon = el()
            .size(54.0, 54.0)
            .fill(t.wash)
            .border(
                if t.is_pixel() { t.pixel_unit } else { 1.0 },
                if t.is_pixel() { t.outline } else { t.line },
            )
            .radius(if t.is_pixel() { 0.0 } else { 10.0 })
            .center()
            .child(el().size(32.0, 32.0).child(assets::smooth_image_el(
                reg.svg_icon(SvgIcon::Schedule).pixels(),
                SurfaceFit::Fit,
            )));

        let scene_thumb = el()
            .w(150.0)
            .h(54.0)
            .fill(if s.is_night { t.canvas_alt } else { t.wash })
            .border(
                if t.is_pixel() { t.pixel_unit } else { 1.0 },
                if t.is_pixel() { t.outline } else { t.line },
            )
            .radius(if t.is_pixel() { 0.0 } else { 10.0 })
            .clip_rounded(if t.is_pixel() { 0.0 } else { 10.0 })
            .child(match t.scene {
                SceneKind::GrassBlockNight => {
                    assets::pixel_image_el(reg.scene_grass_block_night.pixels(), SurfaceFit::Fill)
                }
                SceneKind::GrassBlockDay => {
                    assets::pixel_image_el(reg.scene_grass_block_day.pixels(), SurfaceFit::Fill)
                }
                _ if s.is_night => {
                    assets::smooth_image_el(reg.scene_starry.pixels(), SurfaceFit::Fill)
                }
                _ => assets::smooth_image_el(reg.morning_clouds.pixels(), SurfaceFit::Fill),
            });

        row()
            .w_full()
            .items_center()
            .gap(12.0)
            .child(apng_el)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(8.0)
                    .child(
                        text(l.pick(
                            "54f APNG · Nearest Pixel · SVG · WebP",
                            "54 帧动图 · 像素图标 · SVG · WebP",
                        ))
                        .font(t.font_caption())
                        .color(t.muted),
                    )
                    .child(
                        row()
                            .items_center()
                            .gap(8.0)
                            .child(px_icon)
                            .child(svg_icon)
                            .child(scene_thumb),
                    )
                    .child(
                        row()
                            .items_center()
                            .gap(6.0)
                            .child(
                                el().size(14.0, 14.0)
                                    .fill(t.chart.temp_warm)
                                    .radius(if t.is_pixel() { 0.0 } else { 4.0 }),
                            )
                            .child(
                                el().size(14.0, 14.0)
                                    .fill(t.chart.temp_cool)
                                    .radius(if t.is_pixel() { 0.0 } else { 4.0 }),
                            )
                            .child(
                                el().size(14.0, 14.0)
                                    .fill(t.chart.rain_bar)
                                    .radius(if t.is_pixel() { 0.0 } else { 4.0 }),
                            )
                            .child(
                                el().size(14.0, 14.0)
                                    .fill(t.chart.aqi_good)
                                    .radius(if t.is_pixel() { 0.0 } else { 4.0 }),
                            )
                            .child(
                                el().size(14.0, 14.0)
                                    .fill(t.chart.aqi_moderate)
                                    .radius(if t.is_pixel() { 0.0 } else { 4.0 }),
                            )
                            .child(
                                el().size(14.0, 14.0)
                                    .fill(t.chart.aqi_poor)
                                    .radius(if t.is_pixel() { 0.0 } else { 4.0 }),
                            )
                            .child(
                                text(l.pick("Chart tokens", "图表色标"))
                                    .font(t.font_caption())
                                    .color(t.muted),
                            ),
                    ),
            )
    } else {
        el().h(136.0).w_full().fill(t.wash)
    };

    let media_md_card = BentoCard::new(
        l.pick("Desk Art & Briefing Markdown", "桌景素材与简报排版"),
        &t,
        l,
    )
    .key("gal-media-card")
    .eyebrow(l.pick("ASSETS & TYPOGRAPHY", "素材与排版"))
    .badge("rune-kit", BadgeTone::Neutral)
    .build(
        col()
            .w_full()
            .gap(12.0)
            .child(media_row)
            .child(el().w_full().h(1.0).fill(t.line).a11y_hidden())
            .child(
                Markdown::new(l.pick(MD_EN, MD_ZH))
                    .key("gal-md")
                    .render(&t.markdown_style()),
            ),
    );

    let collapsible_card = CollapsibleSection::new(
        "gal-collapsible",
        l.pick("Secretary Quick Reply", "秘书快捷回复"),
        true,
        &t,
        l,
    )
    .subtitle(l.pick("CollapsibleSection + TextInputBox", "折叠卡片与输入框"))
    .count_badge("2")
    .build(
        |_: &mut GalleryState| {},
        || {
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(
                    el().grow(1.0).min_w(0.0).child(
                        TextInputBox::new(
                            "gal-input",
                            "Ask secretary",
                            l.pick(
                                "Ask about today's schedule or weather…",
                                "询问今日日程、天气或添加待办…",
                            ),
                            &s.composer,
                            &t,
                        )
                        .build(|st: &mut GalleryState| &mut st.composer),
                    ),
                )
                .child(
                    TactileButton::new("gal-send", l.pick("Send", "发送"), &t, l)
                        .kind(ButtonKind::Primary)
                        .build(|_: &mut GalleryState| {}),
                )
        },
    );

    let columns = row()
        .w_full()
        .gap(16.0)
        .child(
            col()
                .w(560.0)
                .gap(14.0)
                .child(controls_card.w_full())
                .child(progress_and_toast_card.w_full()),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(14.0)
                .child(media_md_card.w_full())
                .child(collapsible_card),
        );

    let foreground = col()
        .w_full()
        .h_full()
        .padding(22.0)
        .gap(16.0)
        .child(masthead)
        .child(columns);

    let mut root = el().w_full().h_full().fill(t.canvas);

    // Subtle atmospheric scene backdrop matching GoodMorning's scheme identity
    if let Some(reg) = &s.assets {
        match t.scene {
            SceneKind::PicnicDay => {
                root = root.child(
                    el().a11y_hidden()
                        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                        .pixels_tile(reg.scene_picnic_day.pixels(), [64.0, 64.0])
                        .image_filter(ImageFilter::Nearest),
                );
            }
            SceneKind::PicnicNight => {
                root = root.child(
                    el().a11y_hidden()
                        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                        .pixels_tile(reg.scene_picnic_night.pixels(), [64.0, 64.0])
                        .image_filter(ImageFilter::Nearest),
                );
            }
            SceneKind::Starry => {
                root = root.child(
                    el().a11y_hidden()
                        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                        .opacity(0.65)
                        .pixels_fit(reg.scene_starry.pixels(), SurfaceFit::Fill),
                );
            }
            SceneKind::MorningSky => {
                // Smooth bottom mask fade into `t.canvas` so there is zero hard horizontal seam.
                root = root.child(
                    el().a11y_hidden()
                        .pin(Some(0.0), Some(0.0), Some(0.0), None)
                        .w_full()
                        .h(340.0)
                        .opacity(0.45)
                        .mask_fade_y(0.0, 150.0)
                        .pixels_fit(reg.morning_clouds.pixels(), SurfaceFit::Fill)
                        .image_filter(ImageFilter::Linear),
                );
            }
            _ => {}
        }
    }

    root.child(foreground)
}

// ---------------------------------------------------------------------------
// Interaction States Matrix Showcase (`gallery-interaction-states.png`)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct StatesStripState;

fn states_panel(title: &str, eyebrow: &str, t: Theme, key_prefix: &str) -> El {
    let l = Locale::En;
    let state_col = |heading: &str, child: El| {
        col()
            .grow(1.0)
            .min_w(0.0)
            .items_center()
            .gap(8.0)
            .child(text(heading).font(t.font_eyebrow(l)).color(t.muted))
            .child(child)
    };

    let row_buttons = row()
        .w_full()
        .items_center()
        .gap(12.0)
        .child(state_col(
            "DEFAULT",
            TactileButton::new(&format!("{key_prefix}-default"), "Save", &t, l)
                .kind(ButtonKind::Primary)
                .build(|_: &mut StatesStripState| {}),
        ))
        .child(state_col(
            "HOVER",
            TactileButton::new(&format!("{key_prefix}-hover"), "Save", &t, l)
                .kind(ButtonKind::Primary)
                .build(|_: &mut StatesStripState| {}),
        ))
        .child(state_col(
            "PRESSED",
            TactileButton::new(&format!("{key_prefix}-pressed"), "Save", &t, l)
                .kind(ButtonKind::Primary)
                .build(|_: &mut StatesStripState| {}),
        ))
        .child(state_col(
            "FOCUS RING",
            TactileButton::new(&format!("{key_prefix}-focus"), "Save", &t, l)
                .kind(ButtonKind::Primary)
                .build(|_: &mut StatesStripState| {}),
        ))
        .child(state_col(
            "DISABLED",
            TactileButton::new(&format!("{key_prefix}-disabled"), "Save", &t, l)
                .kind(ButtonKind::Primary)
                .enabled(false)
                .build(|_: &mut StatesStripState| {}),
        ));

    let row_secondary = row()
        .w_full()
        .items_center()
        .gap(12.0)
        .child(state_col(
            "SECONDARY",
            TactileButton::new(&format!("{key_prefix}-sec"), "Cancel", &t, l)
                .kind(ButtonKind::Secondary)
                .build(|_: &mut StatesStripState| {}),
        ))
        .child(state_col(
            "DANGER",
            TactileButton::new(&format!("{key_prefix}-dan"), "Delete", &t, l)
                .kind(ButtonKind::Danger)
                .build(|_: &mut StatesStripState| {}),
        ))
        .child(state_col(
            "SWITCH ON",
            TactileSwitch::new(&format!("{key_prefix}-sw-on"), "On", true, &t)
                .build(|_: &mut StatesStripState| {}),
        ))
        .child(state_col(
            "SWITCH OFF",
            TactileSwitch::new(&format!("{key_prefix}-sw-off"), "Off", false, &t)
                .build(|_: &mut StatesStripState| {}),
        ))
        .child(state_col(
            "DISABLED SEC",
            TactileButton::new(&format!("{key_prefix}-sec-dis"), "Cancel", &t, l)
                .kind(ButtonKind::Secondary)
                .enabled(false)
                .build(|_: &mut StatesStripState| {}),
        ));

    let inner = SurfaceCard::new(&t)
        .padding(18.0)
        .gap(16.0)
        .build_with(
            col()
                .w_full()
                .gap(14.0)
                .child(
                    col()
                        .gap(2.0)
                        .child(text(eyebrow).font(t.font_eyebrow(l)).color(t.muted))
                        .child(text(title).font(t.font_heading(l, 17.0)).color(t.ink)),
                )
                .child(row_buttons)
                .child(el().w_full().h(1.0).fill(t.line).a11y_hidden())
                .child(row_secondary),
        )
        .w_full();

    col().w_full().padding(16.0).fill(t.canvas).child(inner)
}

fn states_view(_s: &StatesStripState, _cx: &mut Cx<StatesStripState>) -> El {
    let soft = Theme::resolve(
        StyleKind::Soft,
        DayScheme::MorningSky,
        NightScheme::Starry,
        false,
    );
    let pixel = Theme::resolve(
        StyleKind::Pixel,
        DayScheme::Picnic,
        NightScheme::Picnic,
        false,
    );
    let pixel_night = Theme::resolve(
        StyleKind::Pixel,
        DayScheme::GrassBlock,
        NightScheme::GrassBlock,
        true,
    );

    col()
        .w_full()
        .h_full()
        .fill(pixel_night.canvas)
        .child(states_panel(
            "Soft Chrome · Morning Sky Day",
            "INTERACTION STATES (SOFT)",
            soft,
            "st-soft",
        ))
        .child(states_panel(
            "Pixel Chrome · Picnic Day",
            "INTERACTION STATES (PIXEL DAY)",
            pixel,
            "st-px",
        ))
        .child(states_panel(
            "Pixel Chrome · Grass Block Night (Gold Focus Ring + Purple Keycap)",
            "INTERACTION STATES (PIXEL NIGHT)",
            pixel_night,
            "st-pxn",
        ))
}

fn render_gallery(
    out_dir: &Path,
    filename: &str,
    style: StyleKind,
    day: DayScheme,
    night: NightScheme,
    is_night: bool,
    locale: Locale,
) {
    let size = (1200.0, 780.0);
    let mut spec = AppSpec::new(
        "GoodMorning Design Gallery",
        size,
        GalleryState::default,
        gallery_view,
    );
    assets::apply_spec_fonts(&mut spec);
    spec.setup = Some(|s: &mut GalleryState, waker| {
        s.assets = Some(AssetRegistry::load(waker, ""));
    });

    let app = App::new(spec).init(move || GalleryState::new(style, day, night, is_night, locale));
    let mut harness = UiTestHarness::new(
        app,
        HarnessConfig::default()
            .size(size.0, size.1)
            .scale(2.0)
            .dark(is_night),
    )
    .expect("create UiTestHarness");

    if let Some(reg) = &harness.state().assets {
        reg.wait_ready();
        reg.desk_anim.pause();
        reg.desk_anim.seek_frame(12);
    }
    harness.step_frames(8);

    let out_path = out_dir.join(filename);
    let (w, h, bytes) = harness.save_png(&out_path).expect("save gallery PNG");
    println!("rendered {} ({w}x{h}, {bytes} bytes)", out_path.display());
}

fn blit_key_region(
    dst: &mut rune::tooling::RgbaFrame,
    src: &rune::tooling::RgbaFrame,
    rect: [f32; 4],
    scale: f32,
    pad_pt: f32,
) {
    let x0 = (((rect[0] - pad_pt).max(0.0)) * scale).floor() as u32;
    let y0 = (((rect[1] - pad_pt).max(0.0)) * scale).floor() as u32;
    let x1 = (((rect[0] + rect[2] + pad_pt) * scale).ceil() as u32).min(dst.width);
    let y1 = (((rect[1] + rect[3] + pad_pt) * scale).ceil() as u32).min(dst.height);
    let stride = dst.width as usize;
    for y in y0.min(dst.height)..y1 {
        let row_start = (y as usize * stride + x0.min(dst.width) as usize) * 4;
        let row_end = (y as usize * stride + x1 as usize) * 4;
        dst.bytes[row_start..row_end].copy_from_slice(&src.bytes[row_start..row_end]);
    }
}

fn render_interaction_states(out_dir: &Path, filename: &str) {
    // Capture a neutral baseline, then drive REAL Rune pointer hover, pointer-down press, and
    // keyboard Tab focus on each theme's respective column and blit the live button regions so
    // every column authentically displays its rendered Rune interaction state simultaneously.
    let size = (1080.0, 822.0);
    let scale = 2.0_f32;
    let mut spec = AppSpec::new(
        "GoodMorning Interaction States",
        size,
        StatesStripState::default,
        states_view,
    );
    assets::apply_spec_fonts(&mut spec);
    let app = App::new(spec);
    let mut harness = UiTestHarness::new(
        app,
        HarnessConfig::default()
            .size(size.0, size.1)
            .scale(scale)
            .dark(false),
    )
    .expect("create states harness");
    harness.settle(12);

    let mut composite = harness.capture_rgba().expect("capture neutral states RGBA");

    for prefix in ["st-soft", "st-px", "st-pxn"] {
        let hover_key = format!("{prefix}-hover");
        let pressed_key = format!("{prefix}-pressed");
        let focus_key = format!("{prefix}-focus");

        // 1. Live Hover
        harness.hover_by_key(&hover_key);
        harness.step_ms(90.0);
        if let Some((rect, _)) = harness.presented(&hover_key) {
            let frame = harness.capture_rgba().expect("capture hover RGBA");
            blit_key_region(&mut composite, &frame, rect, scale, 10.0);
        }

        // 2. Live Pressed (2pt downward travel + press brightness)
        harness.pointer_down_on_key(&pressed_key);
        harness.step_ms(90.0);
        if let Some((rect, _)) = harness.presented(&pressed_key) {
            let frame = harness.capture_rgba().expect("capture pressed RGBA");
            blit_key_region(&mut composite, &frame, rect, scale, 12.0);
        }
        harness.runtime_mut().pointer_up(0.0, 0.0);
        harness.runtime_mut().pointer_move(0.0, 0.0);
        harness.step_ms(90.0);

        // 3. Live Keyboard Focus Ring (Tab-driven so Rune displays `.focus_ring`)
        for _ in 0..48 {
            harness.press_key(Key::Tab);
            let focused = harness
                .runtime()
                .elements()
                .into_iter()
                .any(|e| e.focused && e.key.as_deref() == Some(focus_key.as_str()));
            if focused {
                break;
            }
        }
        harness.step_ms(90.0);
        if let Some((rect, _)) = harness.presented(&focus_key) {
            let frame = harness.capture_rgba().expect("capture focus RGBA");
            blit_key_region(&mut composite, &frame, rect, scale, 14.0);
        }
    }

    let png = rune::encode_png_rgba8(composite.width, composite.height, &composite.bytes)
        .expect("encode states PNG");
    let out_path = out_dir.join(filename);
    std::fs::write(&out_path, &png).expect("write states PNG");
    println!(
        "rendered {} ({}x{}, {} bytes)",
        out_path.display(),
        composite.width,
        composite.height,
        png.len()
    );
}

fn main() {
    let out_dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("gm-ui-gallery"));
    std::fs::create_dir_all(&out_dir).expect("create gallery output dir");

    render_gallery(
        &out_dir,
        "gallery-soft-morning-sky-en.png",
        StyleKind::Soft,
        DayScheme::MorningSky,
        NightScheme::Starry,
        false,
        Locale::En,
    );
    render_gallery(
        &out_dir,
        "gallery-pixel-grass-block-zh.png",
        StyleKind::Pixel,
        DayScheme::GrassBlock,
        NightScheme::GrassBlock,
        false,
        Locale::Zh,
    );
    render_gallery(
        &out_dir,
        "gallery-soft-starry-en.png",
        StyleKind::Soft,
        DayScheme::MorningSky,
        NightScheme::Starry,
        true,
        Locale::En,
    );
    render_gallery(
        &out_dir,
        "gallery-pixel-picnic-en.png",
        StyleKind::Pixel,
        DayScheme::Picnic,
        NightScheme::Picnic,
        false,
        Locale::En,
    );
    render_gallery(
        &out_dir,
        "gallery-pixel-grass-block-night-en.png",
        StyleKind::Pixel,
        DayScheme::GrassBlock,
        NightScheme::GrassBlock,
        true,
        Locale::En,
    );
    render_interaction_states(&out_dir, "gallery-interaction-states.png");
}

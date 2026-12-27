//! GoodMorning Rune UI Cute Visual Identity & Tactile Design Gallery (`gm_ui`).
//!
//! Renders 4 crisp 2× HiDPI showcase PNGs demonstrating GoodMorning's authentic warm, cozy,
//! personal-secretary visual identity across Soft and Pixel styles:
//! 1. `cute-soft-warm-en.png` — Soft Warm Day (cozy parchment, warm peach chat bubbles, pastel weather cards, serif headings, kawaii icons)
//! 2. `cute-soft-morning-sky-en.png` — Soft Morning Sky Day (open-air clouds & birds backdrop, sun-behind-cloud emblem, speech bubble, pastel weather tiles)
//! 3. `cute-soft-starry-en.png` — Soft Starry Night (starry sky + cosmic glow, crescent moon & stars, lamp-lit desk secretary, partial-moon tasks)
//! 4. `cute-pixel-picnic-zh.png` — Pixel Picnic Day (`zh-CN`, gingham tablecloth, berry 3D bevels, unified `DeskIcon` icons inside Pixel frames)
//!
//! Usage:
//!   WGPU_ADAPTER_NAME=llvmpipe cargo run --manifest-path rust/Cargo.toml -p gm_ui \
//!     --features tooling --example design_gallery -- "$OUT_DIR"

use std::path::{Path, PathBuf};

use gm_ui::assets::{self, AssetRegistry, DeskIcon, SecretaryAvatar, TodoIcon};
use gm_ui::testing::{HarnessConfig, UiTestHarness};
use gm_ui::theme::{DayScheme, Locale, NightScheme, StyleKind, Theme, WeatherTileKind};
use gm_ui::widgets::{
    Badge, BadgeTone, ButtonKind, CommentaryNote, EditorialSectionHeader, FilterPill,
    HeroSkyEmblem, PortraitAvatar, QuickChatPill, SceneBackdrop, SectionHeaderIcon,
    SectionRailItem, SectionRailState, SectionScrollRail, SpeechBubbleCard, SurfaceCard,
    TactileButton, TactileSwitch, TaskCheckMarker, TaskMarkerStatus, TextInputBox,
    attach_flat_notched_frame, attach_notched_frame,
};
use rune::{
    App, AppSpec, Color, Cx, El, LineCap, ScrollSpec, Shape, SurfaceFit, TextEdit, TextStyle,
    canvas_with, col, el, row, spacer, text,
};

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
            DayScheme::Warm,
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

struct WeatherTileSpec<'a> {
    kind: WeatherTileKind,
    eyebrow: &'a str,
    source: &'a str,
    big_value: &'a str,
    sub_value: &'a str,
    detail: &'a str,
}

/// Renders a single cute pastel weather tile matching `assets/web/briefing.css` & `weather.png`.
fn weather_tile_card(spec: WeatherTileSpec<'_>, chart: El, t: &Theme, l: Locale) -> El {
    let (bg, accent) = t.weather_tiles.pair(spec.kind);
    let source_pill = el()
        .px(8.0)
        .py(3.0)
        .border(1.0, accent.alpha(0.42))
        .radius(if t.is_pixel() { 0.0 } else { 999.0 })
        .child(text(spec.source).font(t.font_badge(l)).color(accent));

    let body = col()
        .w_full()
        .gap(6.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(6.0)
                .child(text(spec.eyebrow).font(t.font_eyebrow(l)).color(accent))
                .child(spacer())
                .child(source_pill),
        )
        .child(
            text(spec.big_value)
                .font(t.font_display(
                    l,
                    if t.is_pixel() && l == Locale::Zh {
                        24.0
                    } else {
                        29.0
                    },
                ))
                .color(accent)
                .wrap(),
        )
        .child(
            text(spec.sub_value)
                .font(t.font_body_strong())
                .color(accent),
        )
        .child(text(spec.detail).font(t.font_caption()).color(t.ink).wrap())
        .child(el().pt(4.0).w_full().child(chart));

    match t.style {
        StyleKind::Soft => col()
            .grow(1.0)
            .min_w(0.0)
            .padding(14.0)
            .fill(bg)
            .border(1.0, t.line)
            .radius(14.0)
            .child(body),
        StyleKind::Pixel => attach_notched_frame(
            col().grow(1.0).min_w(0.0).padding(14.0 + t.pixel_unit),
            bg,
            t.bevel_high,
            t.bevel_low,
            t.outline,
            t.drop_shadow,
            t.pixel_unit,
            false,
        )
        .child(body),
    }
}

fn mini_temp_sparkline(accent: Color, line_c: Color) -> El {
    canvas_with(move |[w, h], _| {
        if w <= 0.0 || h <= 0.0 {
            return Shape::new();
        }
        let mut s = Shape::with_capacity(20);
        let pts = [
            [0.05 * w, 0.72 * h],
            [0.24 * w, 0.56 * h],
            [0.44 * w, 0.28 * h],
            [0.64 * w, 0.22 * h],
            [0.80 * w, 0.48 * h],
            [0.95 * w, 0.62 * h],
        ];
        // Subtle night shade on right
        s = s.rect([0.68 * w, 0.0, 0.32 * w, h], accent.alpha(0.08));
        // Area under curve
        let mut poly = pts.to_vec();
        poly.push([0.95 * w, h]);
        poly.push([0.05 * w, h]);
        s = s.fill(poly, accent.alpha(0.11));
        for pair in pts.windows(2) {
            s = s.segment(pair[0], pair[1], 2.2, LineCap::Round, accent);
        }
        for p in [pts[2], pts[3], pts[4]] {
            s = s.rounded_rect([p[0] - 3.0, p[1] - 3.0, 6.0, 6.0], 3.0, accent);
        }
        s = s.segment([0.0, h - 1.0], [w, h - 1.0], 1.0, LineCap::Butt, line_c);
        s
    })
    .w_full()
    .h(46.0)
}

fn mini_rain_bars(accent: Color, line_c: Color) -> El {
    canvas_with(move |[w, h], _| {
        if w <= 0.0 || h <= 0.0 {
            return Shape::new();
        }
        let mut s = Shape::with_capacity(20);
        let vals = [
            0.08_f32, 0.14, 0.24, 0.42, 0.76, 0.92, 0.72, 0.40, 0.20, 0.12,
        ];
        let gap = 4.0;
        let bar_w = ((w - gap * (vals.len() as f32 - 1.0)) / vals.len() as f32).max(4.0);
        for (i, v) in vals.into_iter().enumerate() {
            let bh = (v * (h - 6.0)).max(3.0);
            let x = i as f32 * (bar_w + gap);
            let y = h - 2.0 - bh;
            let col = if v >= 0.65 {
                accent
            } else {
                accent.alpha(0.38)
            };
            s = s.rounded_rect([x, y, bar_w, bh], 2.0, col);
        }
        s = s.segment([0.0, h - 1.0], [w, h - 1.0], 1.0, LineCap::Butt, line_c);
        s
    })
    .w_full()
    .h(46.0)
}

fn mini_aqi_strip(bands: [Color; 6], accent: Color, line_c: Color) -> El {
    canvas_with(move |[w, h], _| {
        if w <= 0.0 || h <= 0.0 {
            return Shape::new();
        }
        let mut s = Shape::with_capacity(18);
        let pts = [
            [0.06 * w, 0.56 * h],
            [0.28 * w, 0.36 * h],
            [0.52 * w, 0.24 * h],
            [0.74 * w, 0.46 * h],
            [0.94 * w, 0.52 * h],
        ];
        for pair in pts.windows(2) {
            s = s.segment(pair[0], pair[1], 2.0, LineCap::Round, accent);
        }
        s = s.rounded_rect([pts[2][0] - 3.0, pts[2][1] - 3.0, 6.0, 6.0], 3.0, accent);
        let seg_w = (w - 10.0) / 6.0;
        for (i, c) in bands.into_iter().enumerate() {
            s = s.rounded_rect([i as f32 * (seg_w + 2.0), h - 9.0, seg_w, 6.0], 3.0, c);
        }
        s = s.segment([0.0, h - 12.0], [w, h - 12.0], 1.0, LineCap::Butt, line_c);
        s
    })
    .w_full()
    .h(46.0)
}

fn nav_pill(label: &str, icon: Option<El>, selected: bool, t: &Theme, l: Locale) -> El {
    let fg = if selected { t.key_ink } else { t.ink };
    let mut inner = row().items_center().gap(6.0).px(12.0).py(7.0);
    if let Some(ic) = icon {
        inner = inner.child(ic);
    }
    inner = inner.child(text(label).font(t.font_button(l, true)).color(fg));

    match (t.style, selected) {
        (StyleKind::Soft, true) => el()
            .fill(t.key)
            .radius(999.0)
            .box_shadow(t.button_shadow(false))
            .child(inner),
        (StyleKind::Soft, false) => el()
            .fill(t.surface.alpha(0.76))
            .border(1.0, t.line.alpha(0.85))
            .radius(999.0)
            .child(inner),
        (StyleKind::Pixel, true) => attach_notched_frame(
            el(),
            t.key,
            t.key_high,
            t.key_low,
            t.outline,
            t.drop_shadow,
            t.pixel_unit,
            true,
        )
        .child(inner),
        (StyleKind::Pixel, false) => attach_notched_frame(
            el(),
            t.button_fill,
            t.button_high,
            t.button_low,
            t.outline,
            t.drop_shadow,
            t.pixel_unit,
            false,
        )
        .child(inner),
    }
}

fn gallery_view(s: &GalleryState, _cx: &mut Cx<GalleryState>) -> El {
    let t = Theme::resolve(s.style, s.day, s.night, s.is_night);
    let l = s.locale;
    let reg = s.assets.as_ref();

    let scheme_name = if s.is_night {
        s.night.label(l)
    } else {
        s.day.label(l)
    };

    // 1. Open-air Masthead (editorial serif GoodMorning + cute desk-*.svg nav pills)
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
                    text(l.pick("A personal secretary just for you", "专属你的温暖私人秘书"))
                        .font(t.font_subtitle(l))
                        .color(t.muted),
                ),
        )
        .child(spacer())
        .child(nav_pill(
            l.pick("Morning", "早安"),
            reg.map(|r| assets::desk_icon_el(r, DeskIcon::Morning, 18.0)),
            !s.is_night,
            &t,
            l,
        ))
        .child(nav_pill(
            l.pick("Evening", "晚安"),
            reg.map(|r| assets::desk_icon_el(r, DeskIcon::Evening, 18.0)),
            s.is_night,
            &t,
            l,
        ))
        .child(nav_pill(
            l.pick("Schedule", "日程"),
            reg.map(|r| assets::desk_icon_el(r, DeskIcon::Schedule, 18.0)),
            false,
            &t,
            l,
        ))
        .child(nav_pill(
            l.pick("Secretary", "秘书"),
            reg.map(|r| assets::desk_icon_el(r, DeskIcon::Secretary, 18.0)),
            false,
            &t,
            l,
        ))
        .child(
            Badge::new(scheme_name, &t, l)
                .tone(BadgeTone::Accent)
                .build(),
        );

    // 2. Open-air Scenic Hero Stage (NO white box around the desk secretary!)
    let is_night = s.is_night;
    let is_pixel = t.is_pixel();
    let warm_glow = t.warm;
    let desk_art = el()
        .size(134.0, 134.0)
        .center()
        .child(
            canvas_with(move |[w, h], _| {
                if w <= 0.0 || h <= 0.0 {
                    return Shape::new();
                }
                let mut s = Shape::with_capacity(14);
                if is_pixel {
                    // Match pixel.css: crisp pixel desk shadow bar only, no circular halo
                    s = s.rect(
                        [w * 0.18, h * 0.86, w * 0.64, 6.0],
                        Color::BLACK.alpha(if is_night { 0.30 } else { 0.16 }),
                    );
                } else {
                    // Feathered soft warm lamp glow (10 gentle concentric rings, zero harsh edge)
                    let max_r = w.min(h) * 0.54;
                    let step_a = if is_night { 0.024 } else { 0.022 };
                    for i in 0..10 {
                        let k = 1.0 - (i as f32 / 10.0);
                        let r = max_r * k;
                        s = s.rounded_rect(
                            [w * 0.5 - r, h * 0.5 - r, r * 2.0, r * 2.0],
                            r,
                            warm_glow.alpha(step_a),
                        );
                    }
                    // Soft feathered shadow under the desk
                    s = s.rounded_rect(
                        [w * 0.16, h * 0.85, w * 0.68, h * 0.09],
                        6.0,
                        Color::BLACK.alpha(if is_night { 0.28 } else { 0.09 }),
                    );
                }
                s
            })
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)),
        )
        .child(if let Some(r) = reg {
            if let Some(apng) = r.desk_apng(s.is_night) {
                el().size(126.0, 126.0).child(assets::animated_apng_el(
                    apng,
                    &r.desk_anim,
                    SurfaceFit::Fit,
                ))
            } else {
                el().size(126.0, 126.0)
            }
        } else {
            el().size(126.0, 126.0)
        });

    let hero_eyebrow = if s.is_night {
        l.pick("EVENING EDITION", "晚间简报")
    } else {
        l.pick("MORNING EDITION", "晨间简报")
    };
    let hero_title = if s.is_night {
        l.pick(
            "Good evening. You can put the day down.",
            "晚上好，今天可以慢慢收尾了。",
        )
    } else {
        l.pick(
            "Good morning. A little room for today.",
            "早上好，给今天留一点从容。",
        )
    };
    let hero_bubble_text = if s.is_night {
        l.pick(
            "Some things finished, some still open — gentle progress, ready for tomorrow.",
            "已完成的事情都替你记好了，剩下的留给明天也来得及。",
        )
    } else {
        l.pick(
            "London · A clear plan, one useful step at a time. Bring a light layer for the afternoon.",
            "晴转微风 · 按自己的节奏一步步来，下午出门带件轻薄外套。",
        )
    };

    let hero_stage = row()
        .w_full()
        .items_center()
        .gap(18.0)
        .px(4.0)
        .child(desk_art)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .child(text(hero_eyebrow).font(t.font_eyebrow(l)).color(t.muted))
                .child(
                    text(hero_title)
                        .font(t.font_display(l, 31.0))
                        .color(t.ink)
                        .wrap(),
                )
                .child(
                    SpeechBubbleCard::new(&t)
                        .key("hero-speech")
                        .pointer_x(36.0)
                        .padding(12.0)
                        .build(
                            text(hero_bubble_text)
                                .font(t.font_commentary(l))
                                .color(t.ink)
                                .wrap(),
                        ),
                ),
        )
        .child(
            HeroSkyEmblem::new(&t, s.is_night)
                .size(152.0, 112.0)
                .build(),
        );

    // 3. Left Column: Pastel Weather Section + Tasks Section + Cute Icon Strip
    let weather_icon = reg.map(|r| SectionHeaderIcon::Desk(r.desk_icon(DeskIcon::Morning)));
    let weather_card = SurfaceCard::new(&t)
        .key("gal-weather-card")
        .padding(18.0)
        .gap(14.0)
        .build_with(
            col()
                .w_full()
                .gap(14.0)
                .child(
                    EditorialSectionHeader::new(
                        "01",
                        l.pick("Weather", "天气"),
                        weather_icon,
                        &t,
                        l,
                    )
                    .tint(t.section_tints.weather)
                    .build(),
                )
                .child(
                    row()
                        .w_full()
                        .gap(12.0)
                        .child(weather_tile_card(
                            WeatherTileSpec {
                                kind: WeatherTileKind::Cool,
                                eyebrow: l.pick("TEMPERATURE", "气温"),
                                source: "Open-Meteo ↗",
                                big_value: "18°",
                                sub_value: l.pick("High · low 12°", "最高 18° · 最低 12°"),
                                detail: l.pick(
                                    "A cool start, softer afternoon.",
                                    "微凉清晨，午后舒适。",
                                ),
                            },
                            mini_temp_sparkline(t.weather_tiles.cool_accent, t.line),
                            &t,
                            l,
                        ))
                        .child(weather_tile_card(
                            WeatherTileSpec {
                                kind: WeatherTileKind::Precipitation,
                                eyebrow: l.pick("PRECIPITATION", "降水"),
                                source: "Open-Meteo ↗",
                                big_value: l.pick("Dry until 15:00", "15:00 前无雨"),
                                sub_value: l.pick("Rain likely · 70%", "午后阵雨 · 70%"),
                                detail: l.pick("Pack a small umbrella.", "回家路上备把小伞。"),
                            },
                            mini_rain_bars(t.weather_tiles.precip_accent, t.line),
                            &t,
                            l,
                        ))
                        .child(weather_tile_card(
                            WeatherTileSpec {
                                kind: WeatherTileKind::Air,
                                eyebrow: "AQI",
                                source: "WAQI ↗",
                                big_value: l.pick("Good", "空气优"),
                                sub_value: l.pick("AQI 22–35 today", "全天 AQI 22–35"),
                                detail: l.pick("Comfortable for a walk.", "很适合出去散散步。"),
                            },
                            mini_aqi_strip(
                                t.weather_tiles.aqi_bands,
                                t.weather_tiles.air_accent,
                                t.line,
                            ),
                            &t,
                            l,
                        )),
                ),
        );

    let tasks_icon = reg.map(|r| SectionHeaderIcon::Desk(r.desk_icon(DeskIcon::Done)));

    let task_row = |status: TaskMarkerStatus, title: &str, note: &str, todo: Option<TodoIcon>| {
        let mut r = row()
            .w_full()
            .items_center()
            .gap(10.0)
            .px(12.0)
            .py(9.0)
            .fill(t.surface_elevated)
            .border(1.0, t.line)
            .radius(if t.is_pixel() { 0.0 } else { 11.0 })
            .child(TaskCheckMarker::new(status, &t).size(18.0).build())
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(1.0)
                    .child(text(title).font(t.font_body_strong()).color(t.ink))
                    .child(text(note).font(t.font_caption()).color(t.muted)),
            );
        if let (Some(ti), Some(assets)) = (todo, reg) {
            r = r.child(assets::todo_icon_el(assets, ti, 18.0));
        }
        r
    };

    let icon_shelf = if let Some(r) = reg {
        let mut strip = row().w_full().items_center().gap(7.0);
        for (di, tint) in [
            (DeskIcon::Morning, t.section_tints.weather),
            (DeskIcon::Schedule, t.section_tints.schedule),
            (DeskIcon::Done, t.section_tints.tasks),
            (DeskIcon::Letters, t.section_tints.news),
            (DeskIcon::Idea, t.section_tints.attention),
            (DeskIcon::Gift, t.section_tints.other),
            (DeskIcon::Habit, t.section_tints.tasks),
            (DeskIcon::Stocks, t.section_tints.weather),
            (DeskIcon::Tv, t.section_tints.other),
        ] {
            let mut box_el = el()
                .size(30.0, 30.0)
                .center()
                .fill(tint.alpha(0.16))
                .child(assets::desk_icon_el(r, di, 19.0));
            box_el = if t.is_pixel() {
                box_el.border(t.pixel_unit, t.outline)
            } else {
                box_el.border(1.0, tint.alpha(0.32)).radius(9.0)
            };
            strip = strip.child(box_el);
        }
        row()
            .w_full()
            .items_center()
            .gap(10.0)
            .child(
                text(l.pick("Kawaii desk icons", "可爱桌景图标"))
                    .font(t.font_caption())
                    .color(t.muted),
            )
            .child(strip)
    } else {
        el()
    };

    let tasks_card = SurfaceCard::new(&t)
        .key("gal-tasks-card")
        .padding(18.0)
        .gap(10.0)
        .build_with(
            col()
                .w_full()
                .gap(10.0)
                .child(
                    EditorialSectionHeader::new("02", l.pick("Tasks", "今日待办"), tasks_icon, &t, l)
                        .tint(t.section_tints.tasks)
                        .build(),
                )
                .child(task_row(
                    TaskMarkerStatus::Done,
                    l.pick("Review the comparison outline", "确认对比实验大纲"),
                    l.pick("Project: Atlas · Finished this morning", "项目：Atlas · 今早已完成"),
                    Some(TodoIcon::Project),
                ))
                .child(task_row(
                    TaskMarkerStatus::Partial,
                    l.pick("Draft the methods section", "撰写方法章节初稿"),
                    l.pick("Partial · First baseline written", "进行中 · 已完成第一组基线"),
                    Some(TodoIcon::Prep),
                ))
                .child(task_row(
                    TaskMarkerStatus::Open,
                    l.pick("Water the balcony plants", "给阳台小植物浇水"),
                    l.pick("Routine · Optional gentle break", "日常习惯 · 轻松休息一下"),
                    Some(TodoIcon::Routine),
                ))
                .child(
                    CommentaryNote::new(
                        l.pick(
                            "Atlas is the main thread today. Keep the comparison focused; the walk is optional.",
                            "今天的核心是 Atlas 方法稿；其余按心情轻松安排就好。",
                        ),
                        &t,
                        l,
                    )
                    .build(),
                )
                .child(icon_shelf),
        );

    // 4. Right Column: Cozy Secretary Chat Paper Card (with smiling PortraitAvatar & warm peach bubbles)
    let chat_paper = {
        let portraits_row = if let Some(r) = reg {
            row()
                .items_center()
                .gap(6.0)
                .child(
                    PortraitAvatar::new(r, SecretaryAvatar::F1, 44.0, &t)
                        .ring(t.chat.warm)
                        .build(),
                )
                .child(
                    col()
                        .gap(1.0)
                        .child(
                            text(l.pick("Aria", "小雅 · 秘书"))
                                .font(t.font_display(l, 22.0))
                                .color(t.ink),
                        )
                        .child(
                            text(l.pick("Personal Secretary", "随时陪你整理今天"))
                                .font(t.font_caption())
                                .color(t.muted),
                        ),
                )
                .child(spacer())
                .child(PortraitAvatar::new(r, SecretaryAvatar::F2, 26.0, &t).build())
                .child(PortraitAvatar::new(r, SecretaryAvatar::M1, 26.0, &t).build())
                .child(PortraitAvatar::new(r, SecretaryAvatar::M2, 26.0, &t).build())
        } else {
            row()
        };

        let user_bubble = col()
            .w(320.0)
            .min_w(0.0)
            .px(14.0)
            .py(10.0)
            .fill(t.chat.your_bubble)
            .border(
                if t.is_pixel() { t.pixel_unit } else { 1.0 },
                t.chat.your_line,
            )
            .radius(if t.is_pixel() { 0.0 } else { 16.0 })
            .child(
                text(l.pick(
                    "Save the Atlas slides for tomorrow. Keep the balcony garden as an idea.",
                    "把 Atlas 演示文稿留到明天，阳台小花园先记成灵感吧。",
                ))
                .font(t.font_body())
                .color(t.ink)
                .w_full()
                .wrap(),
            );

        let assistant_bubble = row()
            .w_full()
            .items_start()
            .gap(8.0)
            .child(if let Some(r) = reg {
                PortraitAvatar::new(r, SecretaryAvatar::F1, 30.0, &t).build()
            } else {
                el().size(30.0, 30.0)
            })
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(6.0)
                    .px(14.0)
                    .py(11.0)
                    .fill(t.chat.bubble)
                    .border(
                        if t.is_pixel() { t.pixel_unit } else { 1.0 },
                        t.chat.bubble_line,
                    )
                    .radius(if t.is_pixel() { 0.0 } else { 16.0 })
                    .child(
                        text(l.pick("A little room for the review", "已经替你留出空档啦"))
                            .font(t.font_body_strong())
                            .color(t.ink),
                    )
                    .child(
                        text(l.pick(
                            "The slides are saved for tomorrow. The balcony garden stays a gentle idea, not another obligation.",
                            "演示文稿已移到明天日程；阳台小花园放进了灵感本，不给你加负担。",
                        ))
                        .font(t.font_body())
                        .color(t.ink)
                        .wrap(),
                    )
                    .child(
                        row()
                            .items_center()
                            .gap(6.0)
                            .px(10.0)
                            .py(5.0)
                            .fill(t.chat.special_added.alpha(0.14))
                            .border(1.0, t.chat.special_added.alpha(0.42))
                            .radius(if t.is_pixel() { 0.0 } else { 10.0 })
                            .child(
                                el().size(7.0, 7.0)
                                    .fill(t.chat.special_added)
                                    .radius(if t.is_pixel() { 0.0 } else { 999.0 }),
                            )
                            .child(
                                text(l.pick("Saved to tomorrow · Idea noted", "已安排到明天 · 已记为灵感"))
                                    .font(t.font_caption())
                                    .color(t.ink),
                            ),
                    ),
            );

        let chat_composer = row()
            .w_full()
            .items_center()
            .gap(8.0)
            .child(
                el().grow(1.0).min_w(0.0).child(
                    TextInputBox::new(
                        "gal-chat-input",
                        "Message secretary",
                        l.pick("Your message…", "说点什么给秘书听…"),
                        &s.composer,
                        &t,
                    )
                    .build(|st: &mut GalleryState| &mut st.composer),
                ),
            )
            .child(
                TactileButton::new("gal-chat-send", l.pick("Send", "发送"), &t, l)
                    .kind(ButtonKind::Primary)
                    .build(|_: &mut GalleryState| {}),
            );

        let inner = col()
            .w_full()
            .gap(12.0)
            .child(portraits_row)
            .child(
                col()
                    .w_full()
                    .gap(10.0)
                    .padding(12.0)
                    .fill(t.chat.chat_paper)
                    .border(
                        if t.is_pixel() { t.pixel_unit } else { 1.5 },
                        t.chat.chat_border,
                    )
                    .radius(if t.is_pixel() { 0.0 } else { 16.0 })
                    .child(row().w_full().child(spacer()).child(user_bubble))
                    .child(assistant_bubble),
            )
            .child(chat_composer);

        SurfaceCard::new(&t)
            .key("gal-chat-card")
            .padding(16.0)
            .gap(12.0)
            .build_with(inner)
    };

    // Compact tactile controls card to verify SebChat Pixel bevels & Soft polish
    let tactile_card = SurfaceCard::new(&t)
        .key("gal-tactile-card")
        .padding(14.0)
        .gap(10.0)
        .build_with(
            col()
                .w_full()
                .gap(10.0)
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .gap(8.0)
                        .child(
                            FilterPill::new("gal-f1", l.pick("Weather", "天气"), true, &t, l)
                                .build(|_: &mut GalleryState| {}),
                        )
                        .child(
                            FilterPill::new("gal-f2", l.pick("News", "资讯"), false, &t, l)
                                .count(4)
                                .build(|_: &mut GalleryState| {}),
                        )
                        .child(
                            FilterPill::new("gal-f3", l.pick("Stocks", "行情"), false, &t, l)
                                .build(|_: &mut GalleryState| {}),
                        )
                        .child(spacer())
                        .child(
                            TactileSwitch::new("gal-sw", "Quiet mode", true, &t)
                                .build(|_: &mut GalleryState| {}),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .gap(8.0)
                        .child(
                            TactileButton::new(
                                "gal-btn-new",
                                l.pick("+ New chat", "+ 新对话"),
                                &t,
                                l,
                            )
                            .kind(ButtonKind::Primary)
                            .build(|_: &mut GalleryState| {}),
                        )
                        .child(
                            TactileButton::new(
                                "gal-btn-help",
                                l.pick("? What can I ask?", "? 我可以问什么"),
                                &t,
                                l,
                            )
                            .kind(ButtonKind::Secondary)
                            .build(|_: &mut GalleryState| {}),
                        )
                        .child(
                            Badge::new(s.style.label(l), &t, l)
                                .tone(BadgeTone::Accent)
                                .build(),
                        ),
                ),
        );

    let columns = row()
        .w_full()
        .gap(16.0)
        .items_start()
        .child(
            col()
                .w(690.0)
                .gap(14.0)
                .child(weather_card.w_full())
                .child(tasks_card.w_full()),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(14.0)
                .child(chat_paper.w_full())
                .child(tactile_card.w_full()),
        );

    let foreground = col()
        .w_full()
        .h_full()
        .px(24.0)
        .py(18.0)
        .gap(14.0)
        .child(masthead)
        .child(hero_stage)
        .child(columns);

    let mut root = el()
        .w_full()
        .h_full()
        .child(SceneBackdrop::new(&t, reg).build())
        .child(foreground);

    // Floating signature bottom-right "Ask Aria" pill with smiling cropped portrait
    if let Some(r) = reg {
        let qc = QuickChatPill::new(
            "gal-quick-chat",
            r,
            SecretaryAvatar::F1,
            l.pick("Ask Aria", "问问小雅"),
            &t,
            l,
        )
        .unread(true)
        .build(|_: &mut GalleryState| {});
        root = root.child(
            el().key("gal-qc-pin")
                .pin(None, None, Some(22.0), Some(16.0))
                .child(qc),
        );
    }

    root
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
    let size = (1260.0, 920.0);
    let mut spec = AppSpec::new(
        "GoodMorning Cute Identity Gallery",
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

// ---------------------------------------------------------------------------
// Briefing foundation page: surface ladder, flush bento columns, section rail
// ---------------------------------------------------------------------------

struct PageState {
    look: (StyleKind, DayScheme, NightScheme, bool, Locale),
    rail: SectionRailState,
    assets: Option<AssetRegistry>,
}

impl Default for PageState {
    fn default() -> Self {
        Self {
            look: (
                StyleKind::Soft,
                DayScheme::MorningSky,
                NightScheme::Starry,
                false,
                Locale::En,
            ),
            rail: SectionRailState::new(),
            assets: None,
        }
    }
}

const PAGE_SIZE: (f32, f32) = (1280.0, 720.0);

fn page_view(s: &PageState, cx: &mut Cx<PageState>) -> El {
    let (style, day, night, is_night, l) = s.look;
    let t = Theme::resolve(style, day, night, is_night);
    let Some(reg) = &s.assets else {
        return el();
    };
    let tints = t.section_tints;
    let sections = [
        (
            "tasks",
            l.pick("Tasks", "今日待办"),
            DeskIcon::Done,
            tints.tasks,
            520.0,
            l.pick(
                "Four small wins planned, starting with the comparison outline.",
                "今天有四件小事，先从对比大纲开始。",
            ),
        ),
        (
            "schedule",
            l.pick("Schedule", "今日日程"),
            DeskIcon::Schedule,
            tints.schedule,
            260.0,
            l.pick("Two meetings, both before lunch.", "午饭前有两场会议。"),
        ),
        (
            "reminders",
            l.pick("Reminders", "提醒"),
            DeskIcon::Notifications,
            tints.attention,
            220.0,
            l.pick("Return the library books.", "记得还图书馆的书。"),
        ),
        (
            "stocks",
            l.pick("Stocks", "股票"),
            DeskIcon::Stocks,
            tints.news,
            420.0,
            l.pick(
                "A calm green day: +1.24% overall, led by Northwind.",
                "今天整体小涨 1.24%，北风领涨。",
            ),
        ),
    ];
    let header = |i: usize| {
        let (_, title, icon, tint, _, _) = sections[i];
        EditorialSectionHeader::new(
            ["01", "02", "03", "04"][i],
            title,
            Some(SectionHeaderIcon::Desk(reg.desk_icon(icon))),
            &t,
            l,
        )
        .tint(tint)
        .build()
    };
    let line = |title: &str, meta: &str| {
        col()
            .w_full()
            .gap(2.0)
            .child(text(title).font(t.font_body_strong()).color(t.ink).wrap())
            .child(text(meta).font(t.font_caption()).color(t.muted).wrap())
    };
    let card = |i: usize, body: El, note: &str| {
        SurfaceCard::new(&t)
            .key(sections[i].0)
            .padding(20.0)
            .stretch(true)
            .build_with(
                col()
                    .w_full()
                    .grow(1.0)
                    .gap(14.0)
                    .child(header(i))
                    .child(body)
                    .child(spacer())
                    .child(CommentaryNote::new(note, &t, l).build()),
            )
    };
    // Attach the frame before the content: Pixel frames are child layers and paint in order.
    let framed = |base: El, fill: Color, radius: f32| {
        if t.is_pixel() {
            attach_flat_notched_frame(base, fill, t.line, t.pixel_unit)
        } else {
            base.fill(fill).border(1.0, t.line).radius(radius)
        }
    };
    let task = |status: TaskMarkerStatus, title: &str, meta: &str| {
        let base = row().w_full().items_center().gap(12.0).px(14.0).py(12.0);
        framed(base, t.surface_elevated, 12.0)
            .child(TaskCheckMarker::new(status, &t).build())
            .child(line(title, meta).grow(1.0).min_w(0.0))
    };
    let project = |name: &str, tasks: [El; 2]| {
        framed(col().w_full().padding(12.0).gap(8.0), t.field, 14.0)
            .child(text(name).font(t.font_body_strong()).color(t.ink))
            .children(tasks)
    };
    let tasks = col()
        .w_full()
        .gap(12.0)
        .child(project(
            "Atlas",
            [
                task(
                    TaskMarkerStatus::Done,
                    "Review the comparison outline",
                    "Finished this morning",
                ),
                task(
                    TaskMarkerStatus::Partial,
                    "Draft the methods section",
                    "First baseline written",
                ),
            ],
        ))
        .child(project(
            "General",
            [
                task(
                    TaskMarkerStatus::Open,
                    "Water the balcony plants",
                    "Habit · 3 day streak",
                ),
                task(
                    TaskMarkerStatus::Open,
                    "Reply to the reading group",
                    "Letters · by Friday",
                ),
            ],
        ));
    let bento = row()
        .w_full()
        .gap(18.0)
        .child(col().w(0.0).grow(1.05).child(card(
            0,
            tasks,
            "Start small; the outline unlocks everything else.",
        )))
        .child(
            col()
                .w(0.0)
                .grow(1.0)
                .gap(18.0)
                .child(card(
                    1,
                    line("Group meeting", "10:00 – 11:00 · Room 4"),
                    "Both meetings are before lunch.",
                ))
                .child(card(
                    2,
                    line("Return the library books", "Any time before 18:00"),
                    "It is on your way home.",
                )),
        );

    let gain = t.gain_loss(true, l);
    let loss = t.gain_loss(false, l);
    let summary = col()
        .w_full()
        .padding(16.0)
        .gap(4.0)
        .fill(t.wash)
        .radius(if t.is_pixel() { 0.0 } else { 14.0 })
        .child(
            text("US MARKETS · FRI, DEC 26")
                .font(t.font_eyebrow(l))
                .color(t.muted),
        )
        .child(
            text("▲ +$1,284.20  +1.24%")
                .font(TextStyle {
                    size: 24.0,
                    line_height: 30.0,
                    ..t.font_body_strong()
                })
                .color(gain),
        )
        .child(
            text("Total value $104,860.12")
                .font(t.font_caption())
                .color(t.muted),
        );
    let holding = |name: &str, meta: &str, amount: &str, up: bool| {
        row()
            .w_full()
            .items_center()
            .px(16.0)
            .py(10.0)
            .child(line(name, meta).grow(1.0).min_w(0.0))
            .child(
                text(amount)
                    .font(t.font_body_strong())
                    .color(if up { gain } else { loss }),
            )
    };
    let rule = || el().w_full().h(1.0).fill(t.line);
    let holdings = col()
        .w_full()
        .fill(t.surface_elevated)
        .border(1.0, t.line)
        .radius(if t.is_pixel() { 0.0 } else { 14.0 })
        .child(holding(
            "Northwind",
            "NWND · 40 shares · $182.10",
            "+$912.00",
            true,
        ))
        .child(rule())
        .child(holding(
            "Contoso",
            "CNTS · 25 shares · $96.44",
            "−$118.50",
            false,
        ))
        .child(rule())
        .child(holding(
            "Fabrikam",
            "FBKM · 60 shares · $41.02",
            "+$490.70",
            true,
        ));
    let stocks = card(
        3,
        col().w_full().gap(14.0).child(summary).child(holdings),
        "A calm day; nothing needs a decision.",
    )
    .min_h(420.0);

    let items: Vec<_> = sections
        .iter()
        .enumerate()
        .map(|(i, (key, title, icon, _, weight, excerpt))| {
            SectionRailItem::new(i, *key, *title)
                .eyebrow(match l {
                    Locale::En => format!("SECTION {:02} / MORNING EDITION", i + 1),
                    Locale::Zh => format!("栏目 {:02} / 早间版", i + 1),
                })
                .excerpt(*excerpt)
                .icon(*icon)
                .weight(*weight)
        })
        .collect();
    let rail = SectionScrollRail::new("rail", "page-scroll", "page-doc", &items, &s.rail, &t, l)
        .assets(Some(reg))
        .viewport_height(PAGE_SIZE.1)
        .reduced_motion(cx.system_reduced_motion())
        .build(|s: &mut PageState, i, tx| s.rail.jump_to(i, tx));
    let doc = col()
        .key("page-doc")
        .w_full()
        .max_w(1120.0)
        .self_center()
        .py(24.0)
        .gap(22.0)
        .child(bento)
        .child(stocks);
    let scroller = col()
        .key("page-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .on_scroll_offset_state(|s: &mut PageState, pos, tx| {
            if !s.rail.update_scroll(pos, tx).needs_rebuild() {
                tx.live_only();
            }
        })
        .child(doc);
    col()
        .size(PAGE_SIZE.0, PAGE_SIZE.1)
        .child(SceneBackdrop::new(&t, Some(reg)).build())
        .child(scroller)
        .child(rail)
}

fn render_page(
    out_dir: &Path,
    filename: &str,
    look: (StyleKind, DayScheme, NightScheme, bool, Locale),
    wheel: f32,
) {
    let mut spec = AppSpec::new(
        "Briefing foundation",
        PAGE_SIZE,
        PageState::default,
        page_view,
    );
    assets::apply_spec_fonts(&mut spec);
    spec.setup = Some(|s: &mut PageState, waker| s.assets = Some(AssetRegistry::load(waker, "")));
    let app = App::new(spec).init(move || PageState {
        look,
        ..PageState::default()
    });
    let mut harness = UiTestHarness::new(
        app,
        HarnessConfig::default()
            .size(PAGE_SIZE.0, PAGE_SIZE.1)
            .scale(1.25)
            .dark(look.3),
    )
    .expect("create UiTestHarness");
    if let Some(reg) = &harness.state().assets {
        reg.wait_ready();
    }
    harness.settle(60);
    harness.runtime_mut().wheel(400.0, 300.0, -wheel);
    harness.settle(120);
    harness.hover_by_key("rail-seg-3");
    harness.settle(60);
    let out_path = out_dir.join(filename);
    let (w, h, bytes) = harness.save_png(&out_path).expect("save page PNG");
    println!("rendered {} ({w}x{h}, {bytes} bytes)", out_path.display());
}

fn main() {
    let out_dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("gm-ui-gallery-cute"));
    std::fs::create_dir_all(&out_dir).expect("create gallery output dir");

    render_gallery(
        &out_dir,
        "cute-soft-warm-en.png",
        StyleKind::Soft,
        DayScheme::Warm,
        NightScheme::Starry,
        false,
        Locale::En,
    );
    render_gallery(
        &out_dir,
        "cute-soft-morning-sky-en.png",
        StyleKind::Soft,
        DayScheme::MorningSky,
        NightScheme::Starry,
        false,
        Locale::En,
    );
    render_gallery(
        &out_dir,
        "cute-soft-starry-en.png",
        StyleKind::Soft,
        DayScheme::MorningSky,
        NightScheme::Starry,
        true,
        Locale::En,
    );
    render_gallery(
        &out_dir,
        "cute-pixel-picnic-zh.png",
        StyleKind::Pixel,
        DayScheme::Picnic,
        NightScheme::Picnic,
        false,
        Locale::Zh,
    );

    let (soft, pixel) = (StyleKind::Soft, StyleKind::Pixel);
    let (sky, starry) = (DayScheme::MorningSky, NightScheme::Starry);
    let (picnic, picnic_night) = (DayScheme::Picnic, NightScheme::Picnic);
    for (filename, look, wheel) in [
        (
            "page-soft-day.png",
            (soft, sky, starry, false, Locale::En),
            0.0,
        ),
        (
            "page-soft-night.png",
            (soft, sky, starry, true, Locale::En),
            0.0,
        ),
        (
            "page-soft-night-zh-scrolled.png",
            (soft, sky, starry, true, Locale::Zh),
            900.0,
        ),
        (
            "page-pixel-day.png",
            (pixel, picnic, picnic_night, false, Locale::En),
            0.0,
        ),
        (
            "page-pixel-night-scrolled.png",
            (pixel, picnic, picnic_night, true, Locale::En),
            900.0,
        ),
    ] {
        render_page(&out_dir, filename, look, wheel);
    }
}

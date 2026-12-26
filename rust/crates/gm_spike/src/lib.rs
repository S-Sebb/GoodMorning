//! GoodMorning Phase 0 Rust + Rune prototype spike (Issue #504).
//!
//! Proves all Phase 0 cross-platform constraints in one shared codebase:
//! - Headless rendering & AccessKit / a11y tree inspection (`Runtime::accessibility_tree`, `HeadlessStepper`)
//! - CJK + English text rendering & interactive `TextEdit` IME composer (`Ime::Preedit` / `Ime::Commit` + `Key::Escape` blur)
//! - `ImageFilter::Nearest` pixel art scaling, 54-frame APNG desk animation playback (`AnimationControl`),
//!   SVG rendering (`rune-svg`), `rune-kit` Markdown rendering, and SebChat-style tactile Soft/Pixel
//!   buttons & switches with analytic spring motion across all 6 GoodMorning day/night color schemes
//! - `wasm32-unknown-unknown` web `cdylib` **without `jspi`**, with same-origin cookie +
//!   `X-Briefing-CSRF` `POST` and raw binary `/api/chat-uploads/<32-hex>?name=...` (`application/octet-stream`) bridge (`web_bridge`)
//! - `aarch64-linux-android` native `cdylib` exporting `JNI_OnLoad` via `rune::android_main!`

pub mod theme;
pub mod widgets;

#[cfg(target_arch = "wasm32")]
pub mod web_bridge;

use std::sync::Arc;

use rune::{
    AnimationControl, App, AppSpec, Cx, El, Image, ImageCache, ImageFilter, ImageLimits,
    ScrollSpec, SurfaceFit, TextEdit, col, el, row, spacer, text, text_input,
};
use rune_kit::Markdown;

use crate::theme::{ColorScheme, Edition, FONT_FAMILIES, Locale, Palette, StyleKind, typo};
use crate::widgets::{TactileButton, TactileSwitch, badge, card, markdown_style};

/// Representative English GoodMorning briefing Markdown rendered via `rune-kit::Markdown`.
/// Kept pure Latin so English web sessions trigger zero CJK WOFF2 font downloads until the user
/// switches to `zh-CN` or enters CJK text.
const BRIEFING_MD_EN: &str = "\
### Morning Highlights

- **Weather:** 16°C (12–18°C), dry until 15:00 — bring a small umbrella.
- **Focus (`Atlas`):** Draft methods & check comparison figure axis labels.
- **Schedule:** 3 items today; team check-in at 09:30 in Studio 2.

> *Tactile Rune cards render directly from typed JSON — zero HTML string patching.*";

/// Representative Simplified Chinese briefing Markdown rendered via `rune-kit::Markdown`.
const BRIEFING_MD_ZH: &str = "\
### 晨间要点 · Morning Highlights

- **天气：** 16°C（12–18°C），15:00 前干燥，傍晚出门记得带伞。
- **今日重点（`Atlas`）：** 起草方法章节，核对对比图坐标轴标签。
- **English check:** Team check-in at 09:30 in Studio 2.

> *基于 Rust + Rune 原生渲染，直接消费结构化 JSON，无 HTML 拼接与 XSS 风险。*";

/// Loaded visual assets for the spike (real GoodMorning APNG, pixel icon, and SVGs).
pub struct SpikeAssets {
    pub cache: ImageCache,
    pub desk_apng: Option<Image>,
    pub desk_anim: AnimationControl,
    pub pixel_icon: Image,
    pub svg_morning: Image,
    pub svg_starry: Image,
}

impl SpikeAssets {
    pub fn load(waker: Arc<dyn Fn() + Send + Sync>) -> Self {
        let cache = ImageCache::new(waker);
        let desk_anim = AnimationControl::new();

        // Native: GoodMorning's 1024x1024 54-frame APNG expands to ~288 MiB with mips, which
        // exceeds Rune's default 256 MiB eager animation budget. Streaming over 16 MiB decodes
        // all 54 frames smoothly on a worker thread while keeping resident RAM bounded.
        #[cfg(feature = "embedded-assets")]
        let (desk_apng, pixel_icon, svg_morning, svg_starry) = {
            let apng_limits = ImageLimits::new().with_stream_animations_over(16 * 1024 * 1024);
            (
                Some(cache.load_with_limits(theme::bundled::DESK_APNG_DAY, apng_limits)),
                cache.load(theme::bundled::PIXEL_PERSON_ICON),
                cache.svg(theme::bundled::SVG_DESK_MORNING, 36.0, 2.0),
                cache.svg(theme::bundled::SVG_STARRY_SKY, 180.0, 2.0),
            )
        };

        // Web (`wasm32`, no embedded assets): `desk_apng` starts as `None` and is fetched as raw
        // PNG bytes in `setup` -> `load_scaled_with_limits(..., 168.0, 2.0, ...)` so Rust's `png`
        // + `animated` decoder decodes all 54 frames within the 256 MiB eager budget across
        // Chromium, Firefox, AND Safari without hitting browser `ImageDecoder` limits.
        #[cfg(not(feature = "embedded-assets"))]
        let (desk_apng, pixel_icon, svg_morning, svg_starry) = {
            #[cfg(target_arch = "wasm32")]
            let apng = None;
            #[cfg(not(target_arch = "wasm32"))]
            let apng = {
                let apng_limits = ImageLimits::new().with_stream_animations_over(16 * 1024 * 1024);
                Some(cache.file_with_limits(
                    "assets/desk-secretary-day-animated.png",
                    168.0,
                    2.0,
                    apng_limits,
                ))
            };
            (
                apng,
                cache.file("assets/icons/desk-person-woman.png", 48.0, 2.0),
                cache.file("assets/icons/desk-morning.svg", 36.0, 2.0),
                cache.file("assets/starry-sky.svg", 180.0, 2.0),
            )
        };

        Self {
            cache,
            desk_apng,
            desk_anim,
            pixel_icon,
            svg_morning,
            svg_starry,
        }
    }

    /// Blocks until embedded assets finish decoding (used in headless tests & preview captures).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait_ready(&self) {
        if let Some(apng) = &self.desk_apng {
            let _ = apng.wait();
        }
        let _ = self.pixel_icon.wait();
        let _ = self.svg_morning.wait();
        let _ = self.svg_starry.wait();
    }
}

pub struct SpikeState {
    pub style: StyleKind,
    pub edition: Edition,
    pub scheme: ColorScheme,
    pub locale: Locale,
    pub composer: TextEdit,
    pub submitted: Vec<String>,
    pub apng_playing: bool,
    pub apng_step_clicks: usize,
    pub bridge_status: String,
    pub assets: Option<SpikeAssets>,
    #[cfg(target_arch = "wasm32")]
    pub handle: Option<rune::AppHandle<SpikeState>>,
    #[cfg(target_arch = "wasm32")]
    pub fetch_seq: u64,
}

impl Default for SpikeState {
    fn default() -> Self {
        Self::new(
            StyleKind::Soft,
            Edition::Day,
            ColorScheme::MorningSkyOrCityLights,
            Locale::En,
        )
    }
}

impl SpikeState {
    pub fn new(style: StyleKind, edition: Edition, scheme: ColorScheme, locale: Locale) -> Self {
        let initial_msg = match locale {
            Locale::En => "09:30 Team check-in in Studio 2".to_string(),
            Locale::Zh => "09:30 团队晨会 · Studio 2".to_string(),
        };
        Self {
            style,
            edition,
            scheme,
            locale,
            composer: TextEdit::new(""),
            submitted: vec![initial_msg],
            apng_playing: true,
            apng_step_clicks: 0,
            bridge_status: "Ready: POST /api/language (same-origin + X-Briefing-CSRF)".to_string(),
            assets: None,
            #[cfg(target_arch = "wasm32")]
            handle: None,
            #[cfg(target_arch = "wasm32")]
            fetch_seq: 0,
        }
    }

    pub fn submit_message(&mut self) {
        let trimmed = self.composer.text.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        self.submitted.push(trimmed);
        self.composer = TextEdit::new("");
    }

    pub fn toggle_edition(&mut self) {
        self.edition = match self.edition {
            Edition::Day => Edition::Night,
            Edition::Night => Edition::Day,
        };
    }

    pub fn next_scheme(&mut self) {
        self.scheme = self.scheme.next();
    }

    pub fn toggle_apng(&mut self) {
        self.apng_playing = !self.apng_playing;
        if let Some(assets) = &self.assets {
            if self.apng_playing {
                assets.desk_anim.play();
            } else {
                assets.desk_anim.pause();
            }
        }
    }

    pub fn step_apng_frame(&mut self) {
        self.apng_step_clicks += 1;
        if let Some(assets) = &self.assets {
            assets.desk_anim.pause();
            self.apng_playing = false;
            let total = assets
                .desk_apng
                .as_ref()
                .map_or(1, |img| img.frame_count().max(1));
            let next = (assets.desk_anim.current_frame() + 1) % total;
            assets.desk_anim.seek_frame(next);
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn trigger_csrf_probe(&mut self) {
        let Some(handle) = self.handle.clone() else {
            self.bridge_status = "No AppHandle bound".to_string();
            return;
        };
        let lang = match self.locale {
            Locale::En => "en",
            Locale::Zh => "zh-CN",
        };
        self.fetch_seq = self.fetch_seq.wrapping_add(1);
        let seq = self.fetch_seq;
        self.bridge_status = format!("POST /api/language ({lang}) with X-Briefing-CSRF…");
        js_sys::futures::spawn_local(async move {
            let csrf = web_bridge::resolve_csrf_token().await;
            let body = format!(r#"{{"language":"{lang}"}}"#);
            let result = web_bridge::fetch_same_origin_json(
                "/api/language",
                "POST",
                csrf.as_deref(),
                Some(&body),
            )
            .await;
            handle.update_if(move |s, _tx| {
                if s.fetch_seq != seq {
                    return false;
                }
                s.bridge_status = match result {
                    Ok(resp_body) => format!("POST 200 OK: {resp_body}"),
                    Err(err) => format!("POST rejected: {err}"),
                };
                true
            });
        });
    }
}

pub fn view(s: &SpikeState, cx: &mut Cx<SpikeState>) -> El {
    let p = Palette::for_theme(s.edition, s.scheme);
    let [top, right, bottom, left] = cx.safe_area();
    let bottom_pad = bottom.max(cx.keyboard_inset());
    let (vw, _vh) = cx.window_size();
    let narrow = vw < 720.0;
    let l = s.locale;
    let st = s.style;
    let night_on = s.edition == Edition::Night;

    // 1. Top Masthead: wordmark + Soft/Pixel + 6-theme cycle + Night switch + EN/中文 switch
    let title_block = col()
        .gap(2.0)
        .child(
            text(l.pick("GoodMorning", "早安 · GoodMorning"))
                .font(typo::wordmark(st, l))
                .color(p.ink),
        )
        .child(
            text(l.pick(
                "Phase 0 Rune Spike — Web WASM + Android Native + Headless",
                "Phase 0 Rune 原型 — Web WASM + Android 原生 + 无头测试",
            ))
            .font(typo::subtitle(st, l))
            .color(p.muted),
        );

    let controls_style_and_scheme = row()
        .items_center()
        .gap(8.0)
        .child(
            TactileButton {
                key: "style-soft",
                label: l.pick("Soft", "柔和"),
                primary: false,
                active: st == StyleKind::Soft,
                style: st,
                locale: l,
                palette: p,
            }
            .build(|s: &mut SpikeState| s.style = StyleKind::Soft),
        )
        .child(
            TactileButton {
                key: "style-pixel",
                label: l.pick("Pixel", "像素"),
                primary: false,
                active: st == StyleKind::Pixel,
                style: st,
                locale: l,
                palette: p,
            }
            .build(|s: &mut SpikeState| s.style = StyleKind::Pixel),
        )
        .child(
            TactileButton {
                key: "scheme-cycle",
                label: s.scheme.label(s.edition, l),
                primary: false,
                active: false,
                style: st,
                locale: l,
                palette: p,
            }
            .build(|s: &mut SpikeState| s.next_scheme()),
        );

    let controls_night_and_locale = row()
        .items_center()
        .gap(8.0)
        .child(
            row()
                .items_center()
                .gap(6.0)
                .child(
                    text(l.pick("Night", "夜间"))
                        .font(typo::caption())
                        .color(p.muted),
                )
                .child(
                    TactileSwitch {
                        key: "night-switch",
                        label: l.pick("Night edition", "夜间模式"),
                        on: night_on,
                        style: st,
                        palette: p,
                    }
                    .build(|s: &mut SpikeState| s.toggle_edition()),
                ),
        )
        .child(
            TactileButton {
                key: "locale-toggle",
                label: l.pick("zh-CN", "EN"),
                primary: false,
                active: false,
                style: st,
                locale: l,
                palette: p,
            }
            .build(|s: &mut SpikeState| {
                s.locale = match s.locale {
                    Locale::En => Locale::Zh,
                    Locale::Zh => Locale::En,
                };
            }),
        );

    let masthead = if narrow {
        col()
            .w_full()
            .gap(10.0)
            .child(title_block)
            .child(controls_style_and_scheme)
            .child(controls_night_and_locale)
    } else {
        row()
            .w_full()
            .items_center()
            .gap(10.0)
            .child(title_block)
            .child(spacer())
            .child(controls_style_and_scheme)
            .child(controls_night_and_locale)
    };

    // 2. Visual primitives proof (54-frame APNG + Nearest pixel art + rune-svg)
    let apng_box_sz = if narrow { 136.0 } else { 168.0 };
    let (apng_view, pixel_view, svg_icon_view, svg_scene_view, frame_badge_text) =
        if let Some(assets) = &s.assets {
            let (apng_el, label) = if let Some(desk_apng) = &assets.desk_apng {
                let frames = desk_apng.frame_count();
                let cur = assets.desk_anim.current_frame();
                let el_node = el()
                    .key("desk-apng")
                    .size(apng_box_sz, apng_box_sz)
                    .radius(if st == StyleKind::Soft { 12.0 } else { 0.0 })
                    .fill(p.wash)
                    .border(
                        if st == StyleKind::Soft { 1.0 } else { 3.0 },
                        p.pixel_outline,
                    )
                    .clip_rounded(if st == StyleKind::Soft { 12.0 } else { 0.0 })
                    .child(
                        el().w_full()
                            .h_full()
                            .pixels_fit(&desk_apng.controlled(&assets.desk_anim), SurfaceFit::Fill)
                            .image_filter(ImageFilter::Nearest),
                    );
                (el_node, format!("APNG {frames}f · #{cur}"))
            } else {
                (
                    el().key("desk-apng")
                        .size(apng_box_sz, apng_box_sz)
                        .radius(if st == StyleKind::Soft { 12.0 } else { 0.0 })
                        .fill(p.wash)
                        .border(
                            if st == StyleKind::Soft { 1.0 } else { 3.0 },
                            p.pixel_outline,
                        )
                        .center()
                        .child(
                            text(l.pick("Loading APNG…", "加载动画中…"))
                                .font(typo::caption())
                                .color(p.muted),
                        ),
                    "APNG loading…".to_string(),
                )
            };
            let px_el = el()
                .key("pixel-icon-nearest")
                .size(64.0, 64.0)
                .fill(p.wash)
                .border(2.0, p.pixel_outline)
                .center()
                .child(
                    el().size(48.0, 48.0)
                        .pixels_fit(assets.pixel_icon.pixels(), SurfaceFit::Fit)
                        .image_filter(ImageFilter::Nearest),
                );
            let svg_ic = el()
                .key("svg-morning-icon")
                .size(48.0, 48.0)
                .fill(p.wash)
                .border(1.0, p.line)
                .radius(if st == StyleKind::Soft { 10.0 } else { 0.0 })
                .center()
                .child(
                    el().size(32.0, 32.0)
                        .pixels_fit(assets.svg_morning.pixels(), SurfaceFit::Fit),
                );
            let svg_sc = el()
                .key("svg-starry-scene")
                .w(if narrow { 148.0 } else { 180.0 })
                .h(56.0)
                .fill(crate::theme::rgb_hex(0x080F20))
                .radius(if st == StyleKind::Soft { 10.0 } else { 0.0 })
                .clip_rounded(if st == StyleKind::Soft { 10.0 } else { 0.0 })
                .border(1.0, p.line)
                .child(
                    el().w_full()
                        .h_full()
                        .pixels_fit(assets.svg_starry.pixels(), SurfaceFit::Fill),
                );
            (apng_el, px_el, svg_ic, svg_sc, label)
        } else {
            (
                el().size(apng_box_sz, apng_box_sz).fill(p.wash),
                el().size(64.0, 64.0).fill(p.wash),
                el().size(48.0, 48.0).fill(p.wash),
                el().w(148.0).h(56.0).fill(p.wash),
                "APNG loading…".to_string(),
            )
        };

    let mut visual_card = card(p, st, 16.0, 12.0).key("visual-primitives-card");
    visual_card = if narrow {
        visual_card.w_full()
    } else {
        visual_card.w(372.0)
    };
    let visual_card = visual_card
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(
                    text(l.pick("Visual Primitives", "视觉原语验证"))
                        .font(typo::heading(st, l, 17.0))
                        .color(p.ink),
                )
                .child(spacer())
                .child(badge(frame_badge_text, p, st)),
        )
        .child(
            row()
                .w_full()
                .gap(12.0)
                .items_center()
                .child(apng_view)
                .child(
                    col()
                        .gap(8.0)
                        .grow(1.0)
                        .shrink()
                        .child(
                            text(l.pick("Nearest Pixel Art", "像素最近邻缩放"))
                                .font(typo::caption())
                                .color(p.muted),
                        )
                        .child(
                            row()
                                .gap(8.0)
                                .items_center()
                                .child(pixel_view)
                                .child(svg_icon_view),
                        )
                        .child(
                            row()
                                .gap(6.0)
                                .child(
                                    TactileButton {
                                        key: "apng-toggle",
                                        label: if s.apng_playing {
                                            l.pick("Pause", "暂停")
                                        } else {
                                            l.pick("Play", "播放")
                                        },
                                        primary: false,
                                        active: false,
                                        style: st,
                                        locale: l,
                                        palette: p,
                                    }
                                    .build(|s: &mut SpikeState| s.toggle_apng()),
                                )
                                .child(
                                    TactileButton {
                                        key: "apng-step",
                                        label: l.pick("Step +1", "单帧+1"),
                                        primary: false,
                                        active: false,
                                        style: st,
                                        locale: l,
                                        palette: p,
                                    }
                                    .build(|s: &mut SpikeState| s.step_apng_frame()),
                                ),
                        ),
                ),
        )
        .child(
            row()
                .w_full()
                .items_center()
                .gap(10.0)
                .child(svg_scene_view)
                .child(
                    col()
                        .gap(2.0)
                        .grow(1.0)
                        .shrink()
                        .child(
                            text(l.pick("rune-svg", "SVG 矢量渲染"))
                                .font(typo::heading(st, l, 13.0))
                                .color(p.ink),
                        )
                        .child(
                            text("starry-sky.svg\ndesk-morning.svg")
                                .font(typo::mono())
                                .color(p.muted),
                        ),
                ),
        );

    // 3. Markdown + Interactive CJK/EN Composer + Platform Bridge status
    let md_source = match l {
        Locale::En => BRIEFING_MD_EN,
        Locale::Zh => BRIEFING_MD_ZH,
    };
    let md_card = card(p, st, 16.0, 10.0)
        .key("markdown-card")
        .w_full()
        .child(
            row()
                .w_full()
                .items_center()
                .child(
                    text(l.pick("rune-kit Markdown", "Markdown 简报渲染"))
                        .font(typo::heading(st, l, 17.0))
                        .color(p.ink),
                )
                .child(spacer())
                .child(badge("rune-kit", p, st)),
        )
        .child(
            Markdown::new(md_source)
                .key("briefing-md")
                .render(&markdown_style(p, st)),
        );

    let input_radius = match st {
        StyleKind::Soft => 10.0,
        StyleKind::Pixel => 0.0,
    };
    let input_border_w = match st {
        StyleKind::Soft => 1.0,
        StyleKind::Pixel => 3.0,
    };
    let composer_field = text_input(&s.composer, typo::body())
        .key("chat-composer")
        .label(l.pick("Ask secretary", "给秘书发消息"))
        .placeholder(
            l.pick(
                "Type a message (IME ready)…",
                "输入中文或 English（支持系统输入法）…",
            ),
            p.muted,
        )
        .color(p.ink)
        .grow(1.0)
        .h(42.0)
        .padding(10.0)
        .radius(input_radius)
        .fill(p.wash)
        .border(
            input_border_w,
            if st == StyleKind::Pixel {
                p.pixel_outline
            } else {
                p.line
            },
        )
        .on_edit(|s: &mut SpikeState| &mut s.composer)
        .on_submit(|s: &mut SpikeState, _| s.submit_message());

    let send_btn = TactileButton {
        key: "chat-send",
        label: l.pick("Send", "发送"),
        primary: true,
        active: false,
        style: st,
        locale: l,
        palette: p,
    }
    .build(|s: &mut SpikeState| s.submit_message());

    let mut messages = col().w_full().gap(4.0);
    for (idx, msg) in s.submitted.iter().enumerate() {
        messages = messages.child(
            el().key(format!("msg-{idx}"))
                .w_full()
                .px(10.0)
                .py(6.0)
                .fill(p.wash)
                .radius(if st == StyleKind::Soft { 8.0 } else { 0.0 })
                .child(text(msg.clone()).font(typo::body()).color(p.ink)),
        );
    }

    let composer_card = card(p, st, 16.0, 10.0)
        .key("composer-card")
        .w_full()
        .child(
            row()
                .w_full()
                .items_center()
                .child(
                    text(l.pick("CJK IME & Platform Bridge", "中文输入与平台桥接"))
                        .font(typo::heading(st, l, 17.0))
                        .color(p.ink),
                )
                .child(spacer())
                .child(badge("no-jspi · a11y", p, st)),
        )
        .child(messages)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(composer_field)
                .child(send_btn),
        )
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(
                    text(s.bridge_status.clone())
                        .font(typo::mono())
                        .color(p.muted)
                        .grow(1.0)
                        .shrink(),
                )
                .child(
                    TactileButton {
                        key: "bridge-ping",
                        label: l.pick("CSRF POST", "CSRF 请求"),
                        primary: false,
                        active: false,
                        style: st,
                        locale: l,
                        palette: p,
                    }
                    .build(|s: &mut SpikeState| {
                        #[cfg(target_arch = "wasm32")]
                        s.trigger_csrf_probe();
                        #[cfg(not(target_arch = "wasm32"))]
                        {
                            s.bridge_status =
                                "Native/Headless: browser fetch bridge inactive (web-only)"
                                    .to_string();
                        }
                    }),
                ),
        );

    let body = if narrow {
        col()
            .w_full()
            .gap(14.0)
            .child(visual_card)
            .child(md_card)
            .child(composer_card)
    } else {
        row().w_full().gap(16.0).child(visual_card).child(
            col()
                .grow(1.0)
                .shrink()
                .gap(14.0)
                .child(md_card)
                .child(composer_card),
        )
    };

    let side_pad = if narrow { 12.0 } else { 20.0 };
    col()
        .key("spike-root")
        .w_full()
        .h_full()
        .pt(16.0 + top)
        .pr(side_pad + right)
        .pb(18.0 + bottom_pad)
        .pl(side_pad + left)
        .gap(16.0)
        .fill(p.bg)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(masthead)
        .child(body)
}

/// Builds the cross-platform Rune [`AppSpec`] configured with GoodMorning's fonts and setup hook.
pub fn app_spec(size: (f32, f32)) -> AppSpec<SpikeState> {
    let mut spec = AppSpec::new("GoodMorning Rune Spike", size, SpikeState::default, view);
    spec.families = FONT_FAMILIES;
    #[cfg(feature = "embedded-assets")]
    {
        spec.fonts = theme::bundled::FONTS;
    }
    spec.setup = Some(|s: &mut SpikeState, waker| {
        s.assets = Some(SpikeAssets::load(waker));
        // On `wasm32` without embedded assets, fetch raw APNG bytes and decode through Rust's
        // pure-Rust `png` + `animated` decoder at display resolution (`336x336` = 168 pt @ 2x)
        // so all 54 frames fit well inside Rune's 256 MiB eager budget (~32.5 MiB) and animate
        // identically across Chromium, Firefox, and Safari (avoiding WebCodecs `ImageDecoder`).
        #[cfg(all(target_arch = "wasm32", not(feature = "embedded-assets")))]
        if let Some(handle) = s.handle.clone() {
            js_sys::futures::spawn_local(async move {
                match web_bridge::fetch_bytes_same_origin("assets/desk-secretary-day-animated.png")
                    .await
                {
                    Ok(bytes) => {
                        let shared: Arc<[u8]> = bytes.into();
                        handle.update_if(move |state, _tx| {
                            let Some(assets) = &mut state.assets else {
                                return false;
                            };
                            // `with_stream_animations_over(256 MiB)` enables animated decoding on
                            // `load_scaled_with_limits` while preserving the full 256 MiB eager
                            // budget on single-threaded `wasm32`.
                            let limits =
                                ImageLimits::new().with_stream_animations_over(256 * 1024 * 1024);
                            assets.desk_apng = Some(
                                assets
                                    .cache
                                    .load_scaled_with_limits(shared, 168.0, 2.0, limits),
                            );
                            true
                        });
                    }
                    Err(err) => {
                        handle.update_if(move |state, _tx| {
                            state.bridge_status = format!("APNG fetch failed: {err}");
                            true
                        });
                    }
                }
            });
        }
    });
    spec
}

/// Builds a configured [`App`] with web font URLs on `wasm32` and embedded WOFF2 fonts on native.
pub fn build_app(initial: SpikeState, size: (f32, f32)) -> App<SpikeState> {
    let app = App::new(app_spec(size));
    #[cfg(target_arch = "wasm32")]
    let app = {
        let handle = app.handle();
        let init_handle = handle.clone();
        let (style, edition, scheme, locale) = (
            initial.style,
            initial.edition,
            initial.scheme,
            initial.locale,
        );
        app.init(move || {
            let mut s = SpikeState::new(style, edition, scheme, locale);
            s.handle = Some(init_handle);
            s
        })
        // On web, fetch WOFF2 brand & CJK fonts on demand instead of bloating `app_bg.wasm`.
        .font_url("fonts/pixelify-sans.woff2")
        .font_url_later("fonts/jersey-10.woff2")
        .font_url_later("fonts/lora-italic.woff2")
        .font_url_for(
            "fonts/fusion-pixel-zh.woff2",
            &[0x3000..=0x303F, 0x4E00..=0x9FFF, 0xFF00..=0xFFEF],
        )
    };
    #[cfg(not(target_arch = "wasm32"))]
    let app = {
        let (style, edition, scheme, locale) = (
            initial.style,
            initial.edition,
            initial.scheme,
            initial.locale,
        );
        app.init(move || SpikeState::new(style, edition, scheme, locale))
    };
    app
}

/// Web WASM (`wasm32-unknown-unknown`) & Android native entry point.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen(start))]
pub fn start() {
    build_app(SpikeState::default(), (960.0, 640.0)).run();
}

#[cfg(target_os = "android")]
rune::android_main!(start);

#[cfg(test)]
mod tests {
    use super::*;
    use rune::a11y::{Action as A11yAction, Role};
    use rune::tooling::HeadlessStepperConfig;
    use rune::{Env, Ime, Key, KeyEvent, Mods, encode_png_rgba8};

    #[test]
    fn headless_a11y_tree_cjk_ime_switch_and_themes() {
        let mut rt = build_app(SpikeState::default(), (1024.0, 680.0))
            .headless_runtime((1024.0, 680.0), Env::new(false, 2.0));
        if let Some(assets) = &rt.state.assets {
            assets.wait_ready();
        }
        rt.frame(0.0);

        // Verify AccessKit / accessibility tree exposes interactive controls, switch, and Markdown.
        let tree = rt.accessibility_tree();
        assert!(
            tree.nodes
                .iter()
                .any(|(_, node)| node.role() == Role::Button && node.label() == Some("Send")),
            "a11y tree must expose the Send button"
        );
        assert!(
            tree.nodes
                .iter()
                .any(|(_, node)| node.role() == Role::Button && node.label() == Some("Pixel")),
            "a11y tree must expose the Pixel style button"
        );
        assert!(
            tree.nodes.iter().any(|(_, node)| {
                node.role() == Role::Switch && node.label() == Some("Night edition")
            }),
            "a11y tree must expose the tactile Night edition switch"
        );
        assert!(
            rt.find("briefing-md").is_some(),
            "rune-kit Markdown container must lay out cleanly"
        );

        // Toggle Night edition via the tactile switch (pointer click + a11y click).
        let (sx, sy) = rt.find("night-switch").expect("night-switch present");
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.edition, Edition::Night);
        assert!(
            rt.accessibility_action("night-switch", A11yAction::Click, None),
            "a11y Click action on night-switch must toggle back to Day"
        );
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.edition, Edition::Day);

        // Cycle through all 6 GoodMorning color schemes via the UI button and verify palettes.
        let start_scheme = rt.state.scheme;
        for step in 0..ColorScheme::ALL.len() {
            let day_p = Palette::for_theme(Edition::Day, rt.state.scheme);
            let night_p = Palette::for_theme(Edition::Night, rt.state.scheme);
            assert!(!day_p.dark && night_p.dark);
            let (tx, ty) = rt
                .find("scheme-cycle")
                .expect("scheme-cycle button present");
            rt.pointer_down(tx, ty);
            rt.pointer_up(tx, ty);
            rt.frame(1.0 / 60.0);
            if step + 1 < ColorScheme::ALL.len() {
                assert_ne!(rt.state.scheme, start_scheme);
            }
        }
        assert_eq!(
            rt.state.scheme, start_scheme,
            "cycling 6 times must return to the starting color scheme"
        );

        // Switch style Soft -> Pixel via real pointer click and verify state update.
        let (px, py) = rt.find("style-pixel").expect("style-pixel button present");
        rt.pointer_down(px, py);
        rt.pointer_up(px, py);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.style, StyleKind::Pixel);

        // Switch locale EN -> zh-CN and verify localized a11y label updates.
        let (lx, ly) = rt
            .find("locale-toggle")
            .expect("locale-toggle button present");
        rt.pointer_down(lx, ly);
        rt.pointer_up(lx, ly);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.locale, Locale::Zh);
        let zh_tree = rt.accessibility_tree();
        assert!(
            zh_tree
                .nodes
                .iter()
                .any(|(_, n)| n.role() == Role::Button && n.label() == Some("发送")),
            "a11y tree must update Send button label to 发送 in zh-CN"
        );

        // Focus composer, exercise real CJK IME Preedit -> Commit composition, submit, then Escape blur.
        let (cx, cy) = rt.find("chat-composer").expect("composer input present");
        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
        rt.frame(1.0 / 60.0);
        assert!(rt.has_focus(), "composer should accept focus on click");

        rt.ime(Ime::Enabled);
        rt.ime(Ime::Preedit("jintian".into(), Some((0, 7)), Vec::new()));
        rt.frame(1.0 / 60.0);
        assert!(
            rt.state.composer.is_composing(),
            "composer must enter IME composing state on Preedit"
        );
        assert_eq!(
            rt.state.composer.preedit(),
            Some(("jintian", Some((0, 7)))),
            "composer must retain active IME preedit text and cursor range"
        );

        rt.ime(Ime::Commit("今天下午三点记得带伞 Umbrella".into()));
        rt.frame(1.0 / 60.0);
        assert!(
            !rt.state.composer.is_composing(),
            "IME Commit must clear active composition"
        );
        assert_eq!(rt.state.composer.text, "今天下午三点记得带伞 Umbrella");

        assert!(
            rt.accessibility_action("chat-send", A11yAction::Click, None),
            "a11y Click action on chat-send must dispatch"
        );
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.submitted.last().map(String::as_str),
            Some("今天下午三点记得带伞 Umbrella")
        );
        assert!(rt.state.composer.text.is_empty());

        // Android Back -> Escape must blur focused text input.
        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
        rt.frame(1.0 / 60.0);
        assert!(rt.has_focus());
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
        assert!(!rt.has_focus(), "Escape must blur focused composer");
    }

    #[test]
    fn narrow_phone_viewport_stacks_without_horizontal_overflow() {
        let mut rt = build_app(SpikeState::default(), (390.0, 844.0))
            .headless_runtime((390.0, 844.0), Env::new(false, 2.0));
        if let Some(assets) = &rt.state.assets {
            assets.wait_ready();
        }
        rt.frame(0.0);

        let vis = rt
            .find("visual-primitives-card")
            .expect("visual-primitives-card laid out");
        let md = rt.find("markdown-card").expect("markdown-card laid out");
        let send = rt.find("chat-send").expect("chat-send laid out");
        assert!(
            md.1 > vis.1,
            "narrow viewport must stack markdown-card below visual-primitives-card (vis={vis:?}, md={md:?})"
        );
        assert!(
            send.0 < 390.0,
            "send button must stay within 390 pt phone viewport (send={send:?})"
        );
    }

    #[test]
    fn visual_primitives_apng_54_frames_svg_and_nearest_pixel_icon() {
        let assets = SpikeAssets::load(Arc::new(|| {}));
        assets.wait_ready();

        let desk_apng = assets
            .desk_apng
            .as_ref()
            .expect("embedded APNG must be loaded");
        // 54-frame APNG desk secretary scene
        assert!(
            desk_apng.is_animated(),
            "desk-secretary-day-animated.png must decode as animated APNG"
        );
        assert_eq!(
            desk_apng.frame_count(),
            54,
            "desk-secretary-day-animated.png must decode all 54 frames"
        );
        assert_eq!(desk_apng.size(), Some([1024, 1024]));

        // AnimationControl deterministic frame seeking
        let _controlled = desk_apng.controlled(&assets.desk_anim);
        assets.desk_anim.pause();
        assets.desk_anim.seek_frame(27);
        assert_eq!(assets.desk_anim.current_frame(), 27);

        // Crisp pixel art icon decoded at intrinsic pixel dimensions
        let icon_size = assets.pixel_icon.size().expect("pixel icon decoded");
        assert!(icon_size[0] > 0 && icon_size[1] > 0);

        // SVGs rasterized via rune-svg
        let morning_sz = assets.svg_morning.size().expect("desk-morning.svg decoded");
        assert!(morning_sz[0] > 0 && morning_sz[1] > 0);
        let starry_sz = assets.svg_starry.size().expect("starry-sky.svg decoded");
        assert!(starry_sz[0] > 0 && starry_sz[1] > 0);
    }

    #[test]
    fn headless_renders_valid_non_empty_png_and_distinct_apng_frames() {
        let mut stepper = build_app(
            SpikeState::new(
                StyleKind::Pixel,
                Edition::Day,
                ColorScheme::GrassBlock,
                Locale::Zh,
            ),
            (1024.0, 680.0),
        )
        .headless_stepper(
            HeadlessStepperConfig::default()
                .size(1024.0, 680.0)
                .scale(1.0)
                .dark(false),
        )
        .expect("headless stepper creation");

        if let Some(assets) = &stepper.state().assets {
            assets.wait_ready();
            assets.desk_anim.pause();
            assets.desk_anim.seek_frame(0);
        }
        // Step a few frames so analytic springs settle cleanly on frame 0.
        for _ in 0..6 {
            let _ = stepper.step_frame().expect("step frame");
        }
        let (rgba_frame0, _timings) = stepper
            .step_and_read_rgba()
            .expect("read headless RGBA frame 0");
        assert_eq!(rgba_frame0.size(), (1024, 680));

        // Seek to frame 27 and verify rendered RGBA pixels inside the APNG region actually change
        // (distinct from the frame-counter badge text above it). Native `StreamMotion` decodes
        // frames on a background worker when requested, so step once to enqueue frame 27 and wait
        // briefly for the worker to publish the decoded frame.
        if let Some(assets) = &stepper.state().assets {
            assets.desk_anim.seek_frame(27);
        }
        let _ = stepper.step_frame().expect("step frame to enqueue seek");
        // In the 1024x680 layout (scale 1.0), `desk-apng` sits inside x=[36..204], y=[130..300],
        // well below the top-right `APNG 54f · #N` badge row.
        let count_apng_diff_pixels = |a: &[u8], b: &[u8], stride_px: usize| -> usize {
            let mut changed = 0usize;
            for y in 130..300 {
                for x in 36..204 {
                    let i = (y * stride_px + x) * 4;
                    if a[i..i + 4] != b[i..i + 4] {
                        changed += 1;
                    }
                }
            }
            changed
        };
        let mut rgba_frame27 = None;
        let mut apng_diff_pixels = 0usize;
        for _ in 0..80 {
            let (rgba, _) = stepper
                .step_and_read_rgba()
                .expect("read headless RGBA frame 27");
            apng_diff_pixels =
                count_apng_diff_pixels(&rgba_frame0.bytes, &rgba.bytes, rgba.width as usize);
            rgba_frame27 = Some(rgba);
            if apng_diff_pixels > 20 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        let rgba_frame27 = rgba_frame27.expect("frame 27 captured");
        assert!(
            apng_diff_pixels > 20,
            "APNG frame 0 and frame 27 must render visibly distinct pixels inside desk-apng (apng_diff_pixels={apng_diff_pixels})"
        );

        let png = encode_png_rgba8(rgba_frame27.width, rgba_frame27.height, &rgba_frame27.bytes)
            .expect("encode headless RGBA to PNG");
        // Valid PNG magic bytes and non-trivial rendered image
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert!(
            png.len() > 4096,
            "rendered PNG unexpectedly small: {} B",
            png.len()
        );
    }
}

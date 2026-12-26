//! Renders Phase 0 headless PNG previews (Soft Morning Sky EN, Pixel Grass Block zh-CN,
//! and Soft Starry Night EN) using `HeadlessStepper` without requiring a display server.
//!
//! Usage:
//!   WGPU_ADAPTER_NAME=llvmpipe cargo run --manifest-path rust/Cargo.toml -p gm_spike \
//!     --features tooling --example preview -- /home/tony/t3-apps/GoodMorning/scratch/phase0-preview

use std::path::{Path, PathBuf};

use gm_spike::SpikeState;
use gm_spike::build_app;
use gm_spike::theme::{ColorScheme, Edition, Locale, StyleKind};
use rune::encode_png_rgba8;
use rune::tooling::HeadlessStepperConfig;

fn render_shot(
    out_dir: &Path,
    filename: &str,
    style: StyleKind,
    edition: Edition,
    scheme: ColorScheme,
    locale: Locale,
) {
    let dark = matches!(edition, Edition::Night);
    let mut stepper = build_app(
        SpikeState::new(style, edition, scheme, locale),
        (1080.0, 680.0),
    )
    .headless_stepper(
        HeadlessStepperConfig::default()
            .size(1080.0, 680.0)
            .scale(2.0)
            .dark(dark),
    )
    .expect("create HeadlessStepper");

    if let Some(assets) = &stepper.state().assets {
        assets.wait_ready();
        assets.desk_anim.pause();
        assets.desk_anim.seek_frame(12);
    }

    // Step frames so initial images & analytic springs settle cleanly.
    for _ in 0..8 {
        let _ = stepper.step_frame().expect("step frame");
    }
    let (rgba, _timings) = stepper.step_and_read_rgba().expect("read RGBA frame");
    let png = encode_png_rgba8(rgba.width, rgba.height, &rgba.bytes).expect("encode PNG");
    let out_path = out_dir.join(filename);
    std::fs::write(&out_path, &png).expect("write PNG");
    println!(
        "rendered {} ({}x{}, {} bytes)",
        out_path.display(),
        rgba.width,
        rgba.height,
        png.len(),
    );
}

fn main() {
    let out_dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("previews"));
    std::fs::create_dir_all(&out_dir).expect("create preview dir");

    render_shot(
        &out_dir,
        "spike-soft-morning-en.png",
        StyleKind::Soft,
        Edition::Day,
        ColorScheme::MorningSkyOrCityLights,
        Locale::En,
    );
    render_shot(
        &out_dir,
        "spike-pixel-grass-zh.png",
        StyleKind::Pixel,
        Edition::Day,
        ColorScheme::GrassBlock,
        Locale::Zh,
    );
    render_shot(
        &out_dir,
        "spike-soft-starry-en.png",
        StyleKind::Soft,
        Edition::Night,
        ColorScheme::WarmOrStarry,
        Locale::En,
    );
}

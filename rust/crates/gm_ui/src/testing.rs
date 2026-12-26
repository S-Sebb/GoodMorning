//! Reusable headless visual & AccessKit test harness for GoodMorning Rune crates
//! (`gm_ui::testing`).
//!
//! Wraps both Rune's GPU/llvmpipe [`HeadlessStepper`] (for offscreen RGBA readback, PNG export,
//! and region pixel-diff assertions) and fast layout-only [`Runtime`] execution (for sweeping all
//! 12 themes × 2 chrome styles without GPU setup cost) behind a unified [`UiTestHarness<S>`] API.

use std::path::Path;

use rune::a11y::{Action as A11yAction, NodeId, Role, Toggled};
use rune::tooling::{HeadlessStepper, HeadlessStepperConfig, RgbaFrame};
use rune::{App, Env, Ime, Key, KeyEvent, Mods, Runtime, Tx, encode_png_rgba8};

/// Configuration for [`UiTestHarness`].
#[derive(Clone, Copy, Debug)]
pub struct HarnessConfig {
    pub size: (f32, f32),
    pub scale: f32,
    pub dark: bool,
    pub fps: f64,
    pub reduced_motion: bool,
}

impl Default for HarnessConfig {
    fn default() -> Self {
        Self {
            size: (1024.0, 680.0),
            scale: 1.0,
            dark: false,
            fps: 60.0,
            reduced_motion: false,
        }
    }
}

impl HarnessConfig {
    pub const fn size(mut self, w: f32, h: f32) -> Self {
        self.size = (w, h);
        self
    }

    pub const fn scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    pub const fn dark(mut self, dark: bool) -> Self {
        self.dark = dark;
        self
    }

    pub const fn fps(mut self, fps: f64) -> Self {
        self.fps = fps;
        self
    }

    pub const fn reduced_motion(mut self, reduced: bool) -> Self {
        self.reduced_motion = reduced;
        self
    }
}

/// Owned snapshot of an AccessKit node inspected through [`UiTestHarness`].
#[derive(Clone, Debug)]
pub struct A11yNodeSnapshot {
    pub id: NodeId,
    pub role: Role,
    pub label: Option<String>,
    /// Logical bounds `[x, y, width, height]`, if present.
    pub bounds: Option<[f32; 4]>,
    pub toggled: Option<Toggled>,
    pub expanded: Option<bool>,
    pub disabled: bool,
}

impl A11yNodeSnapshot {
    /// Center point `(x, y)` in logical points, if bounds are available.
    pub fn center(&self) -> Option<(f32, f32)> {
        self.bounds.map(|[x, y, w, h]| (x + w * 0.5, y + h * 0.5))
    }
}

/// Physical pixel rectangle for RGBA region diffing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl PixelRect {
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Converts a logical `[x, y, w, h]` rect (e.g. from `Runtime::presented`) at `scale`
    /// into clamped physical pixel coordinates.
    pub fn from_logical(rect: [f32; 4], scale: f32) -> Self {
        let x0 = (rect[0] * scale).floor().max(0.0) as u32;
        let y0 = (rect[1] * scale).floor().max(0.0) as u32;
        let x1 = ((rect[0] + rect[2]) * scale).ceil().max(0.0) as u32;
        let y1 = ((rect[1] + rect[3]) * scale).ceil().max(0.0) as u32;
        Self {
            x: x0,
            y: y0,
            width: x1.saturating_sub(x0),
            height: y1.saturating_sub(y0),
        }
    }
}

enum Backend<S: 'static> {
    Stepper(Box<HeadlessStepper<S>>),
    Layout(Box<Runtime<S>>),
}

/// Unified headless UI test & snapshot harness for GoodMorning screens and widgets.
pub struct UiTestHarness<S: 'static> {
    backend: Backend<S>,
    config: HarnessConfig,
}

impl<S: 'static> UiTestHarness<S> {
    /// Creates a full offscreen GPU/llvmpipe harness backed by [`HeadlessStepper`],
    /// supporting RGBA pixel readback, PNG export, and region diff assertions.
    pub fn new(app: App<S>, config: HarnessConfig) -> Result<Self, String> {
        let stepper_cfg = HeadlessStepperConfig::default()
            .size(config.size.0, config.size.1)
            .scale(config.scale)
            .dark(config.dark)
            .fps(config.fps);
        let mut stepper = app.headless_stepper(stepper_cfg)?;
        if config.reduced_motion {
            stepper.runtime_mut().set_system_reduced_motion(true);
        }
        let _ = stepper.step_frame()?;
        Ok(Self {
            backend: Backend::Stepper(Box::new(stepper)),
            config,
        })
    }

    /// Creates a fast layout & AccessKit harness backed directly by `App::headless_runtime`
    /// (zero GPU initialization; ideal for sweeping all 12 themes × Soft & Pixel).
    pub fn layout_only(app: App<S>, config: HarnessConfig) -> Self {
        let mut rt = app.headless_runtime(config.size, Env::new(config.dark, config.scale));
        if config.reduced_motion {
            rt.set_system_reduced_motion(true);
        }
        rt.frame(0.0);
        Self {
            backend: Backend::Layout(Box::new(rt)),
            config,
        }
    }

    pub fn config(&self) -> HarnessConfig {
        self.config
    }

    pub fn runtime(&self) -> &Runtime<S> {
        match &self.backend {
            Backend::Stepper(s) => s.runtime(),
            Backend::Layout(rt) => rt,
        }
    }

    pub fn runtime_mut(&mut self) -> &mut Runtime<S> {
        match &mut self.backend {
            Backend::Stepper(s) => s.runtime_mut(),
            Backend::Layout(rt) => rt,
        }
    }

    pub fn state(&self) -> &S {
        &self.runtime().state
    }

    pub fn state_mut(&mut self) -> &mut S {
        &mut self.runtime_mut().state
    }

    pub fn update(&mut self, f: impl FnOnce(&mut S, &mut Tx)) {
        self.runtime_mut().update(f);
    }

    /// Updates `prefers_reduced_motion` on the underlying runtime and steps one frame.
    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.config.reduced_motion = reduced;
        self.runtime_mut().set_system_reduced_motion(reduced);
        self.step_frames(1);
    }

    /// Advances the virtual clock by `count` frames at `config.fps`.
    pub fn step_frames(&mut self, count: usize) {
        let dt = 1.0 / self.config.fps.max(1.0);
        match &mut self.backend {
            Backend::Stepper(s) => {
                for _ in 0..count {
                    let _ = s.step_frame().expect("HeadlessStepper::step_frame");
                }
            }
            Backend::Layout(rt) => {
                for _ in 0..count {
                    rt.frame(dt);
                }
            }
        }
    }

    /// Advances the virtual clock by `ms` milliseconds in fixed `1 / fps` steps (plus remainder).
    pub fn step_ms(&mut self, ms: f64) {
        let secs = (ms / 1000.0).max(0.0);
        let dt = 1.0 / self.config.fps.max(1.0);
        let full = (secs / dt).floor() as usize;
        let rem = secs - (full as f64 * dt);
        if full > 0 {
            self.step_frames(full);
        }
        if rem > 1e-6 {
            match &mut self.backend {
                Backend::Stepper(s) => {
                    let _ = s.step_by(rem).expect("HeadlessStepper::step_by");
                }
                Backend::Layout(rt) => {
                    rt.frame(rem);
                }
            }
        }
    }

    /// Steps frames until all animations settle (`!runtime().animating()`) or `max_frames` is
    /// reached. Returns the number of frames stepped.
    pub fn settle(&mut self, max_frames: usize) -> usize {
        let mut stepped = 0;
        while stepped < max_frames {
            self.step_frames(1);
            stepped += 1;
            if !self.runtime().animating() {
                break;
            }
        }
        stepped
    }

    /// Returns whether any spring or transition is still animating.
    pub fn is_animating(&self) -> bool {
        self.runtime().animating()
    }

    /// Returns all AccessKit nodes matching `role`.
    pub fn find_by_role(&self, role: Role) -> Vec<A11yNodeSnapshot> {
        let scale = f64::from(self.config.scale.max(0.001));
        self.runtime()
            .accessibility_tree()
            .nodes
            .into_iter()
            .filter(|(_, node)| node.role() == role)
            .map(|(id, node)| snapshot_node(id, &node, scale))
            .collect()
    }

    /// Returns all AccessKit nodes whose accessible name equals `name`.
    pub fn find_by_name(&self, name: &str) -> Vec<A11yNodeSnapshot> {
        let scale = f64::from(self.config.scale.max(0.001));
        self.runtime()
            .accessibility_tree()
            .nodes
            .into_iter()
            .filter(|(_, node)| node.label() == Some(name))
            .map(|(id, node)| snapshot_node(id, &node, scale))
            .collect()
    }

    /// Returns the first AccessKit node matching both `role` and exact accessible `name`.
    pub fn find_by_role_and_name(&self, role: Role, name: &str) -> Option<A11yNodeSnapshot> {
        let scale = f64::from(self.config.scale.max(0.001));
        self.runtime()
            .accessibility_tree()
            .nodes
            .into_iter()
            .find(|(_, node)| node.role() == role && node.label() == Some(name))
            .map(|(id, node)| snapshot_node(id, &node, scale))
    }

    /// Finds an element's logical center by key.
    pub fn find_key(&self, key: &str) -> Option<(f32, f32)> {
        self.runtime().find(key)
    }

    /// Returns an element's presented logical rect `[x, y, w, h]` and opacity, if visible.
    pub fn presented(&self, key: &str) -> Option<([f32; 4], f32)> {
        self.runtime().presented(key)
    }

    /// Clicks an element by key via pointer down/up and advances a frame.
    pub fn click_by_key(&mut self, key: &str) {
        let (x, y) = self
            .runtime()
            .find(key)
            .unwrap_or_else(|| panic!("expected element key {key:?} to be laid out"));
        self.click_point(x, y);
    }

    /// Clicks the first visible element whose accessible name equals `name` via its window-space
    /// bounds center, then steps a frame.
    pub fn click_by_name(&mut self, name: &str) {
        let elements = self.runtime().elements();
        let target = elements
            .iter()
            .find(|e| {
                !e.exiting
                    && e.rect[2] > 0.0
                    && e.rect[3] > 0.0
                    && (e.accessible_name.as_deref() == Some(name)
                        || e.label.as_deref() == Some(name))
            })
            .unwrap_or_else(|| panic!("expected accessible element named {name:?} with bounds"));
        let cx = target.rect[0] + target.rect[2] * 0.5;
        let cy = target.rect[1] + target.rect[3] * 0.5;
        self.click_point(cx, cy);
    }

    /// Moves pointer to the center of `key` (triggering hover state) and steps a frame.
    pub fn hover_by_key(&mut self, key: &str) {
        let (x, y) = self
            .runtime()
            .find(key)
            .unwrap_or_else(|| panic!("expected element key {key:?} to be laid out"));
        self.runtime_mut().pointer_move(x, y);
        self.step_frames(1);
    }

    /// Moves pointer to `(x, y)` and presses down without releasing (for verifying press offset
    /// and press brightness mid-press).
    pub fn pointer_down_on_key(&mut self, key: &str) {
        let (x, y) = self
            .runtime()
            .find(key)
            .unwrap_or_else(|| panic!("expected element key {key:?} to be laid out"));
        self.runtime_mut().pointer_move(x, y);
        self.runtime_mut().pointer_down(x, y);
        self.step_frames(1);
    }

    /// Releases pointer at `(x, y)` of `key`.
    pub fn pointer_up_on_key(&mut self, key: &str) {
        let (x, y) = self
            .runtime()
            .find(key)
            .unwrap_or_else(|| panic!("expected element key {key:?} to be laid out"));
        self.runtime_mut().pointer_up(x, y);
        self.step_frames(1);
    }

    /// Clicks at logical coordinates `(x, y)` and steps one frame.
    pub fn click_point(&mut self, x: f32, y: f32) {
        let rt = self.runtime_mut();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        self.step_frames(1);
    }

    /// Dispatches an AccessKit `Action::Click` directly on `key` and steps a frame.
    pub fn a11y_click(&mut self, key: &str) -> bool {
        let handled = self
            .runtime_mut()
            .accessibility_action(key, A11yAction::Click, None);
        self.step_frames(1);
        handled
    }

    /// Sends a single key press without modifiers and steps a frame.
    pub fn press_key(&mut self, key: Key) {
        self.runtime_mut().key(KeyEvent {
            key,
            mods: Mods::default(),
        });
        self.step_frames(1);
    }

    /// Sends an IME event and steps a frame.
    pub fn ime(&mut self, event: Ime) {
        self.runtime_mut().ime(event);
        self.step_frames(1);
    }

    /// Returns whether any element currently holds keyboard focus.
    pub fn has_focus(&self) -> bool {
        self.runtime().has_focus()
    }

    /// Asserts that every named element key is presented inside `[0.0, viewport_w]` horizontally
    /// (zero horizontal overflow).
    pub fn assert_no_horizontal_overflow(&self, keys: &[&str]) {
        let vw = self.config.size.0;
        for key in keys {
            let (rect, _) = self.presented(key).unwrap_or_else(|| {
                panic!("expected element {key:?} to be presented for overflow check")
            });
            assert!(
                rect[0] >= -1.0 && rect[0] + rect[2] <= vw + 1.5,
                "element {key:?} overflows horizontal viewport {vw}pt: rect={rect:?}"
            );
        }
    }

    /// Asserts that every visible named or interactive element fits inside `[0.0, viewport_w]`.
    /// Descendants inside an explicit horizontal scroll container (`scroll_axes[0]`) are checked
    /// by their clipped `visible` rect while the scroll container itself is checked by `rect`.
    pub fn assert_a11y_no_horizontal_overflow(&self) {
        let vw = self.config.size.0;
        let elements = self.runtime().elements();
        for elem in &elements {
            if elem.exiting || elem.rect[2] <= 0.0 || elem.rect[3] <= 0.0 {
                continue;
            }
            if elem.accessible_name.is_none() && !elem.focusable {
                continue;
            }
            let mut in_h_scroll = false;
            let mut cur = elem.parent;
            while let Some(idx) = cur {
                if let Some(anc) = elements.get(idx) {
                    if anc.scroll_axes[0] {
                        in_h_scroll = true;
                        break;
                    }
                    cur = anc.parent;
                } else {
                    break;
                }
            }
            let check_rect = if in_h_scroll {
                if elem.visible[2] <= 0.0 || elem.visible[3] <= 0.0 {
                    continue;
                }
                elem.visible
            } else {
                elem.rect
            };
            assert!(
                check_rect[0] >= -2.0 && check_rect[0] + check_rect[2] <= vw + 2.0,
                "element role={:?} name={:?} key={:?} overflows horizontal viewport {vw}pt: rect={:?}",
                elem.role,
                elem.accessible_name,
                elem.key,
                check_rect,
            );
        }
    }

    /// Steps one frame and captures the offscreen RGBA8 framebuffer (`HeadlessStepper` mode only).
    pub fn capture_rgba(&mut self) -> Result<RgbaFrame, String> {
        match &mut self.backend {
            Backend::Stepper(s) => {
                let (frame, _) = s.step_and_read_rgba()?;
                Ok(frame)
            }
            Backend::Layout(_) => {
                Err("capture_rgba requires UiTestHarness::new (HeadlessStepper mode)".into())
            }
        }
    }

    /// Captures the current offscreen framebuffer and writes it as a PNG file.
    pub fn save_png(&mut self, path: impl AsRef<Path>) -> Result<(u32, u32, usize), String> {
        let rgba = self.capture_rgba()?;
        let png = encode_png_rgba8(rgba.width, rgba.height, &rgba.bytes)
            .map_err(|e| format!("encode png failed: {e}"))?;
        if let Some(parent) = path.as_ref().parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| format!("create dir failed: {e}"))?;
        }
        std::fs::write(path.as_ref(), &png).map_err(|e| format!("write png failed: {e}"))?;
        Ok((rgba.width, rgba.height, png.len()))
    }
}

/// Counts pixels inside `rect` whose RGBA values differ between two equal-sized [`RgbaFrame`]s.
pub fn count_region_pixel_diffs(a: &RgbaFrame, b: &RgbaFrame, rect: PixelRect) -> usize {
    assert_eq!(a.size(), b.size(), "RGBA frames must have identical sizes");
    let max_x = (rect.x.saturating_add(rect.width)).min(a.width);
    let max_y = (rect.y.saturating_add(rect.height)).min(a.height);
    let stride = a.width as usize;
    let mut changed = 0usize;
    for y in rect.y.min(a.height)..max_y {
        for x in rect.x.min(a.width)..max_x {
            let idx = (y as usize * stride + x as usize) * 4;
            if a.bytes[idx..idx + 4] != b.bytes[idx..idx + 4] {
                changed += 1;
            }
        }
    }
    changed
}

/// Asserts that at least `min_diff_pixels` differ between `a` and `b` within `rect`.
pub fn assert_region_pixels_differ(
    a: &RgbaFrame,
    b: &RgbaFrame,
    rect: PixelRect,
    min_diff_pixels: usize,
) {
    let diff = count_region_pixel_diffs(a, b, rect);
    assert!(
        diff >= min_diff_pixels,
        "expected >= {min_diff_pixels} differing pixels in {rect:?}, observed {diff}"
    );
}

fn snapshot_node(id: NodeId, node: &rune::a11y::Node, scale: f64) -> A11yNodeSnapshot {
    // AccessKit bounds in Rune are stored in physical pixels; normalize back to logical points.
    let bounds = node.bounds().map(|r| {
        let x0 = (r.x0 / scale) as f32;
        let y0 = (r.y0 / scale) as f32;
        let x1 = (r.x1 / scale) as f32;
        let y1 = (r.y1 / scale) as f32;
        [x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)]
    });
    A11yNodeSnapshot {
        id,
        role: node.role(),
        label: node.label().map(str::to_owned),
        bounds,
        toggled: node.toggled(),
        expanded: node.is_expanded(),
        disabled: node.is_disabled(),
    }
}

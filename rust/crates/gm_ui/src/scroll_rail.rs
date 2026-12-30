//! Right-edge segmented section rail: one proportional bar per page section, a live reading fill,
//! and a floating mini-preview on hover or keyboard focus.
//!
//! Scrolling only writes [`Live`] values held by [`SectionRailState`], so a page can follow the
//! reader without rebuilding its view:
//!
//! ```ignore
//! // Page state owns `rail: SectionRailState`; the scroll viewport reports to it.
//! viewport.on_scroll_offset_state(|s: &mut Page, pos, tx| {
//!     if !s.rail.update_scroll(pos, tx).needs_rebuild() {
//!         tx.live_only();
//!     }
//! });
//! // Overlay the rail as a sibling of the scroll pane, inside the same (non-clipping) parent.
//! SectionScrollRail::new("page-rail", "page-scroll", "page-doc", items, &s.rail, theme, locale)
//!     .viewport_height(pane_h)
//!     .build(|s: &mut Page, index, tx| s.rail.jump_to(index, tx));
//! ```

use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::Rc;

use rune::{
    Align, Cursor, El, FocusGroupAxis, Key, LineCap, Live, Path, Phase, ScrollPos, Shape, Side,
    Tx, canvas, col, el, row, spacer, text,
};

use crate::assets::{self, AssetRegistry, DeskIcon};
use crate::motion;
use crate::theme::{Locale, Theme};
use crate::widgets::{attach_flat_notched_frame, attach_notched_frame};

/// Pointer column width.
const RAIL_W: f32 = 44.0;
/// Fully hovered bar width; resting and active bars draw a fraction of it.
const BAR_W: f32 = 14.0;
const BAR_REST: f32 = 5.0 / BAR_W;
const BAR_ACTIVE: f32 = 10.0 / BAR_W;
/// Empty half-gap above and below each bar (part of the segment's hit area).
const BAR_V_INSET: f32 = 3.0;
const SEGMENT_MIN_H: f32 = 28.0;
const PREVIEW_W: f32 = 236.0;
/// Gap between the bars and the edge of the capsule behind them.
const CAPSULE_PAD: f32 = 5.0;
/// Distance from the rail's right edge to the bars.
const BAR_RIGHT: f32 = 6.0;
/// The active section's number chip, centered on the capsule so it stays in the page gutter and
/// never touches the cards beside it.
const CHIP_W: f32 = 26.0;
const CHIP_H: f32 = 22.0;
/// Transparent hover bridge between a preview card and its segment.
const PREVIEW_GAP: f32 = 10.0;
const PREVIEW_SLIDE: f32 = 8.0;
/// Travel away from a jump's closest approach that hands the active section back to scrolling.
const JUMP_RELEASE: f32 = 2.0;
/// Space left above a section after a jump.
const JUMP_GAP: f32 = 16.0;

/// One page section as the rail shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct SectionRailItem {
    pub index: usize,
    /// Element key of the section on the page; used to measure it and to jump to it.
    pub target_key: String,
    /// Two-digit cue such as `"01"`.
    pub number_label: String,
    pub title: String,
    /// Preview kicker such as `"SECTION 01 / MORNING EDITION"`.
    pub edition_eyebrow: String,
    pub excerpt: String,
    pub icon: Option<DeskIcon>,
    /// Relative bar length (any positive scale); lengths are clamped so short sections stay
    /// clickable.
    pub weight: f32,
}

impl SectionRailItem {
    /// Item with the `"01"`-style number derived from `index`, no icon or excerpt, and weight `1`.
    pub fn new(index: usize, target_key: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            index,
            target_key: target_key.into(),
            number_label: format!("{:02}", index + 1),
            title: title.into(),
            edition_eyebrow: String::new(),
            excerpt: String::new(),
            icon: None,
            weight: 1.0,
        }
    }

    pub fn eyebrow(mut self, eyebrow: impl Into<String>) -> Self {
        self.edition_eyebrow = eyebrow.into();
        self
    }

    pub fn excerpt(mut self, excerpt: impl Into<String>) -> Self {
        self.excerpt = excerpt.into();
        self
    }

    pub fn icon(mut self, icon: DeskIcon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn weight(mut self, weight: f32) -> Self {
        self.weight = weight;
        self
    }
}

/// What a scroll event changed, from [`SectionRailState::update_scroll`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RailScrollUpdate {
    /// Position in the rail's item list (not [`SectionRailItem::index`]).
    pub active: usize,
    pub active_changed: bool,
    pub overflow_changed: bool,
}

impl RailScrollUpdate {
    /// Only gaining or losing overflow (the rail appearing or hiding) needs a view rebuild.
    pub const fn needs_rebuild(self) -> bool {
        self.overflow_changed
    }
}

#[derive(Clone)]
struct SegmentLive {
    /// Read portion of the section, `0..=1`.
    progress: Live<f32>,
    /// `1` on the section being read.
    active: Live<f32>,
    width: Live<f32>,
    number: Live<f32>,
    preview: Live<f32>,
    preview_shift: Live<[f32; 2]>,
}

impl SegmentLive {
    fn new() -> Self {
        Self {
            progress: Live::new(0.0),
            active: Live::new(0.0),
            width: Live::new(BAR_REST),
            number: Live::new(0.0),
            preview: Live::new(0.0),
            preview_shift: Live::new([PREVIEW_SLIDE, 0.0]),
        }
    }
}

struct Jump {
    segment: usize,
    y: f32,
    /// Closest the offset has come to `y`. It only shrinks, so slow scrolling cannot carry it along.
    min_distance: f32,
}

#[derive(Default)]
struct Inner {
    scroll_key: String,
    content_key: String,
    targets: Vec<String>,
    weights: Vec<f32>,
    segments: Vec<SegmentLive>,
    /// Measured `(top, height)` of each section in content points; empty until measured.
    spans: Vec<(f32, f32)>,
    measuring: Vec<Option<(f32, f32)>>,
    measure_gen: u64,
    content_top: Option<f32>,
    needs_measure: bool,
    offset: f32,
    max: f32,
    viewport: f32,
    active: usize,
    overflow: bool,
    notify_active_rebuild: bool,
    /// Holds the chosen segment active until the reader scrolls away from it.
    jump: Option<Jump>,
    hovered: Option<usize>,
    focused: Option<usize>,
    open: Option<usize>,
    dragging: bool,
    drag_offset: f32,
}

impl Inner {
    fn ensure_segments(&mut self, n: usize) {
        while self.segments.len() < n {
            self.segments.push(SegmentLive::new());
        }
    }

    fn content_h(&self) -> f32 {
        self.max + self.viewport
    }

    fn span(&self, i: usize) -> (f32, f32) {
        if let Some(&span) = self.spans.get(i) {
            return span;
        }
        // Estimate from weights until the first measurement lands.
        let total: f32 = self.weights.iter().sum::<f32>().max(f32::EPSILON);
        let before: f32 = self.weights[..i].iter().sum();
        let h = self.content_h();
        (before / total * h, self.weights[i] / total * h)
    }

    /// Writes progress and active state for the current offset; returns whether active changed.
    fn sync_scroll(&mut self) -> bool {
        let n = self.targets.len();
        if n == 0 {
            return false;
        }
        if let Some(jump) = &mut self.jump {
            let distance = (self.offset - jump.y).abs();
            jump.min_distance = jump.min_distance.min(distance);
            if distance > jump.min_distance + JUMP_RELEASE {
                self.jump = None;
            }
        }
        // The reading line runs from the content's top to its bottom as the page scrolls, so the
        // first and last sections are both reachable.
        let frac = if self.max > 0.0 {
            (self.offset / self.max).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let line = frac * self.content_h();
        let mut active = 0;
        let mut best = f32::NEG_INFINITY;
        for i in 0..n {
            let (top, h) = self.span(i);
            let progress = if h > 0.0 {
                ((line - top) / h).clamp(0.0, 1.0)
            } else {
                0.0
            };
            self.segments[i].progress.snap(progress);
            if top <= line + JUMP_GAP && top > best + 1.0 {
                active = i;
                best = top;
            }
        }
        if let Some(jump) = &self.jump {
            active = jump.segment.min(n - 1);
        }
        let changed = active != self.active;
        self.active = active;
        self.sync_look();
        changed
    }

    fn sync_look(&self) {
        for (i, seg) in self.segments.iter().enumerate() {
            let active = i == self.active;
            let lit = !self.dragging && (self.hovered == Some(i) || self.open == Some(i));
            seg.active.set(f32::from(u8::from(active)));
            seg.width.set(if lit || (active && self.dragging) {
                1.0
            } else if active {
                BAR_ACTIVE
            } else {
                BAR_REST
            });
            seg.number.set(f32::from(u8::from(active || lit)));
            let open = self.open == Some(i);
            seg.preview.set(f32::from(u8::from(open)));
            seg.preview_shift
                .set([if open { 0.0 } else { PREVIEW_SLIDE }, 0.0]);
        }
    }

    fn hover(&mut self, i: usize, inside: bool) {
        if inside {
            self.hovered = Some(i);
        } else if self.hovered == Some(i) {
            self.hovered = None;
        }
        self.open = if self.dragging {
            None
        } else {
            self.hovered.or(self.focused)
        };
        self.sync_look();
    }

    fn focus(&mut self, i: usize, focused: bool) {
        if focused {
            self.focused = Some(i);
            if !self.dragging {
                self.open = Some(i);
            }
        } else if self.focused == Some(i) {
            self.focused = None;
            self.open = self.hovered;
        }
        self.sync_look();
    }

    /// Closes the preview until the next hover or focus change.
    fn dismiss(&mut self) -> bool {
        let was_open = self.open.take().is_some();
        self.focused = None;
        self.sync_look();
        was_open
    }

    fn try_commit_spans(&mut self) -> bool {
        let Some(content_top) = self.content_top else {
            return false;
        };
        if self.measuring.len() == self.targets.len()
            && self.measuring.iter().all(Option::is_some)
        {
            self.spans = self
                .measuring
                .drain(..)
                .map(|raw| {
                    let (y, h) = raw.unwrap();
                    if y.is_finite() {
                        (y - content_top, h)
                    } else {
                        (f32::INFINITY, 0.0)
                    }
                })
                .collect();
            return self.sync_scroll();
        }
        false
    }
}

/// Live-backed handle shared by the page's scroll handler and [`SectionScrollRail`]. Cloning it
/// shares the same rail.
#[derive(Clone, Default)]
pub struct SectionRailState(Rc<RefCell<Inner>>);

impl fmt::Debug for SectionRailState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = self.0.borrow();
        f.debug_struct("SectionRailState")
            .field("sections", &s.targets.len())
            .field("active", &s.active)
            .field("overflow", &s.overflow)
            .finish()
    }
}

impl SectionRailState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a scroll event through `Live` values only. Call [`Tx::live_only`] afterwards unless
    /// [`RailScrollUpdate::needs_rebuild`] (or the page itself) needs a rebuild.
    pub fn update_scroll(&self, pos: ScrollPos, tx: &mut Tx) -> RailScrollUpdate {
        let mut s = self.0.borrow_mut();
        let old_h = s.content_h();
        s.offset = pos.offset[1];
        s.max = pos.max[1].max(0.0);
        s.viewport = pos.viewport[1];
        if (s.content_h() - old_h).abs() > 0.5 {
            s.needs_measure = true;
        }
        let overflow = s.viewport > 0.0 && s.max > 1.0;
        let overflow_changed = overflow != s.overflow;
        s.overflow = overflow;
        if !overflow {
            s.hovered = None;
            s.dragging = false;
            s.dismiss();
        }
        let active_changed = s.sync_scroll();
        let active = s.active;
        let measure = std::mem::take(&mut s.needs_measure) && !s.targets.is_empty();
        drop(s);
        if measure {
            self.measure(tx);
        }
        RailScrollUpdate {
            active,
            active_changed,
            overflow_changed,
        }
    }

    /// Measures the sections again on the next scroll event. Building [`SectionScrollRail`] already
    /// does this; call it only when sections change height without a view rebuild.
    pub fn invalidate_measurements(&self) {
        self.0.borrow_mut().needs_measure = true;
    }

    /// Requests a view rebuild after [`Self::measure`] commits section spans and the active
    /// section index changes (used by mobile pickers that display the current section title).
    pub fn set_notify_active_rebuild(&self, enabled: bool) {
        self.0.borrow_mut().notify_active_rebuild = enabled;
    }

    /// Position of the section being read in the rail's item list.
    pub fn active_index(&self) -> usize {
        self.0.borrow().active
    }

    /// Whether the page scrolls (the rail hides itself when it does not).
    pub fn overflows(&self) -> bool {
        self.0.borrow().overflow
    }

    /// `1.0` while the section at position `i` is being read, else `0.0`: bind it to a section
    /// pill's highlight so the pill follows scrolling without a rebuild.
    pub fn active_live(&self, i: usize) -> Live<f32> {
        let mut s = self.0.borrow_mut();
        s.ensure_segments(i + 1);
        s.segments[i].active.clone()
    }

    /// Glides (jumps under reduced motion) so the section at position `i` starts just below the
    /// viewport's top, and keeps it marked active until the reader scrolls away.
    pub fn jump_to(&self, i: usize, tx: &mut Tx) {
        let (target, content, measure_gen) = {
            let s = self.0.borrow();
            let Some(target) = s.targets.get(i).cloned() else {
                return;
            };
            (target, s.content_key.clone(), s.measure_gen)
        };
        let observed_content_top = Rc::new(Cell::new(None));
        let state = self.clone();
        let expected_content = content.clone();
        let content_top_out = Rc::clone(&observed_content_top);
        tx.read_layout_erased(content, move |_, rect, tx| {
            tx.live_only();
            if let Some([_, y, ..]) = rect {
                let mut s = state.0.borrow_mut();
                if s.measure_gen == measure_gen && s.content_key == expected_content {
                    s.content_top = Some(y);
                    content_top_out.set(Some(y));
                }
            }
        });
        let state = self.clone();
        let expected_target = target.clone();
        tx.read_layout_erased(target, move |_, rect, tx| {
            tx.live_only();
            let Some([_, y, ..]) = rect else { return };
            let Some(content_top) = observed_content_top.get() else {
                return;
            };
            let mut s = state.0.borrow_mut();
            if s.measure_gen != measure_gen
                || s.targets.get(i).map(String::as_str) != Some(expected_target.as_str())
            {
                return;
            }
            let y = (y - content_top - JUMP_GAP).clamp(0.0, s.max);
            s.jump = Some(Jump {
                segment: i,
                y,
                min_distance: (s.offset - y).abs(),
            });
            s.sync_scroll();
            tx.scroll_to(s.scroll_key.clone(), 0.0, y);
        });
    }

    /// Synchronizes the scroll container, content container, and section targets without requiring
    /// [`SectionScrollRail`] to be mounted (e.g., on phone layouts where top anchor pills and a
    /// section drawer still track the active section and jump via [`Self::jump_to`]).
    pub fn sync_items(&self, scroll_key: &str, content_key: &str, items: &[SectionRailItem]) {
        let mut s = self.0.borrow_mut();
        let same = s.scroll_key == scroll_key
            && s.content_key == content_key
            && s.targets.len() == items.len()
            && s.targets
                .iter()
                .zip(items)
                .all(|(k, it)| *k == it.target_key);
        s.weights = items.iter().map(|it| it.weight.max(0.01)).collect();
        // Sections can trade height at an unchanged total, so every build outdates the spans. The
        // old ones stay in use until the next scroll event measures again.
        s.needs_measure = true;
        if same {
            return;
        }
        s.measure_gen = s.measure_gen.wrapping_add(1);
        s.content_top = None;
        s.scroll_key = scroll_key.to_owned();
        s.content_key = content_key.to_owned();
        s.targets = items.iter().map(|it| it.target_key.clone()).collect();
        s.ensure_segments(items.len());
        s.spans.clear();
        s.measuring.clear();
        s.jump = None;
        s.hovered = None;
        s.active = s.active.min(items.len().saturating_sub(1));
        s.dismiss();
        s.sync_scroll();
    }

    /// Reads section positions once from the last layout; no per-frame layout handlers.
    fn measure(&self, tx: &mut Tx) {
        let (content, targets, measure_gen) = {
            let mut s = self.0.borrow_mut();
            s.measure_gen = s.measure_gen.wrapping_add(1);
            s.content_top = None;
            let measure_gen = s.measure_gen;
            let n = s.targets.len();
            s.measuring = vec![None; n];
            (s.content_key.clone(), s.targets.clone(), measure_gen)
        };
        let state = self.clone();
        let expected_content = content.clone();
        tx.read_layout_erased(content, move |_, rect, tx| {
            let mut s = state.0.borrow_mut();
            let mut rebuild = false;
            if s.measure_gen == measure_gen && s.content_key == expected_content {
                s.content_top = rect.map(|[_, y, ..]| y);
                let changed = s.try_commit_spans();
                rebuild = changed && s.notify_active_rebuild;
            }
            if !rebuild {
                tx.live_only();
            }
        });
        for (idx, target) in targets.into_iter().enumerate() {
            let state = self.clone();
            let expected_target = target.clone();
            tx.read_layout_erased(target, move |_, rect, tx| {
                let mut s = state.0.borrow_mut();
                if s.measure_gen != measure_gen
                    || s.targets.get(idx).map(String::as_str) != Some(expected_target.as_str())
                    || idx >= s.measuring.len()
                {
                    tx.live_only();
                    return;
                }
                // A section that is not mounted never becomes active.
                let raw = rect.map_or((f32::INFINITY, 0.0), |[_, y, _, h]| (y, h));
                s.measuring[idx] = Some(raw);
                let changed = s.try_commit_spans();
                let rebuild = changed && s.notify_active_rebuild;
                if !rebuild {
                    tx.live_only();
                }
            });
        }
    }

    fn drag(&self, phase: Phase, dy: f32, rail_h: f32, tx: &mut Tx) {
        let mut s = self.0.borrow_mut();
        match phase {
            Phase::Down => {
                s.dragging = true;
                s.drag_offset = s.offset;
                s.jump = None;
                s.dismiss();
            }
            Phase::Move if s.dragging => {
                let y = (s.drag_offset + dy / rail_h.max(1.0) * s.max).clamp(0.0, s.max);
                tx.scroll_to_y_f64(s.scroll_key.clone(), f64::from(y));
            }
            Phase::Move => {}
            Phase::Up => {
                s.dragging = false;
                s.sync_look();
            }
        }
    }
}

/// Right-edge section navigator. Overlay it as a sibling of the scroll pane it follows; it pins
/// itself to its parent's right edge and draws nothing while the page does not scroll.
pub struct SectionScrollRail<'a> {
    key: &'a str,
    scroll_key: &'a str,
    content_key: &'a str,
    items: &'a [SectionRailItem],
    state: &'a SectionRailState,
    theme: &'a Theme,
    locale: Locale,
    assets: Option<&'a AssetRegistry>,
    viewport_h: f32,
    right_inset: f32,
    bottom_clearance: f32,
    reduced_motion: bool,
}

impl<'a> SectionScrollRail<'a> {
    /// `scroll_key` names the scroll viewport and `content_key` its full-height content column.
    pub fn new(
        key: &'a str,
        scroll_key: &'a str,
        content_key: &'a str,
        items: &'a [SectionRailItem],
        state: &'a SectionRailState,
        theme: &'a Theme,
        locale: Locale,
    ) -> Self {
        Self {
            key,
            scroll_key,
            content_key,
            items,
            state,
            theme,
            locale,
            assets: None,
            viewport_h: 720.0,
            right_inset: 4.0,
            bottom_clearance: 80.0,
            reduced_motion: false,
        }
    }

    /// Supplies the preview cards' [`DeskIcon`] artwork; without it they show text only.
    pub fn assets(mut self, assets: Option<&'a AssetRegistry>) -> Self {
        self.assets = assets;
        self
    }

    /// Height of the rail's parent (the scroll pane), which sizes and centers the rail.
    pub fn viewport_height(mut self, h: f32) -> Self {
        self.viewport_h = h;
        self
    }

    pub fn right_inset(mut self, inset: f32) -> Self {
        self.right_inset = inset;
        self
    }

    /// Space kept free below the rail for a floating chat button.
    pub fn bottom_clearance(mut self, clearance: f32) -> Self {
        self.bottom_clearance = clearance;
        self
    }

    pub fn reduced_motion(mut self, reduced: bool) -> Self {
        self.reduced_motion = reduced;
        self
    }

    /// Segment heights: a clickable minimum each, the rest shared by weight.
    fn segment_heights(&self, rail_h: f32) -> Vec<f32> {
        let n = self.items.len() as f32;
        let min = SEGMENT_MIN_H.min(rail_h / n);
        let free = rail_h - min * n;
        let total: f32 = self.items.iter().map(|it| it.weight.max(0.01)).sum();
        self.items
            .iter()
            .map(|it| min + free * it.weight.max(0.01) / total)
            .collect()
    }

    /// Builds the rail. `on_jump` receives the pressed item's position in the list; call
    /// [`SectionRailState::jump_to`] from it.
    pub fn build<S: 'static>(
        self,
        on_jump: impl Fn(&mut S, usize, &mut Tx) + Clone + 'static,
    ) -> El {
        self.state
            .sync_items(self.scroll_key, self.content_key, self.items);
        let root = col().key(self.key);
        if self.items.is_empty() || !self.state.overflows() {
            return root.a11y_hidden().absolute(0.0, 0.0).size(0.0, 0.0);
        }
        let vh = self.viewport_h;
        let rail_h = (vh * 0.62)
            .clamp(280.0, 440.0)
            .min(vh - self.bottom_clearance - 32.0)
            .max(SEGMENT_MIN_H);
        let top = ((vh - rail_h) * 0.5)
            .min(vh - self.bottom_clearance - rail_h)
            .max(0.0);
        let segments = self.state.0.borrow().segments.clone();

        let drag_state = self.state.clone();
        let mut column = col()
            .key(format!("{}-track", self.key))
            .role("navigation")
            .label(self.locale.pick("Page sections", "页面栏目"))
            .w_full()
            .h(rail_h)
            .cursor(Cursor::Pointer)
            .wheel_scrolls(self.scroll_key)
            .focus_group()
            .focus_group_axis(FocusGroupAxis::Vertical)
            .claims_drag_axis(false)
            .on_drag_any(move |d, tx| {
                tx.live_only();
                drag_state.drag(d.phase, d.dy, rail_h, tx);
            });
        let mut previews = Vec::with_capacity(self.items.len());
        for (i, (item, h)) in self
            .items
            .iter()
            .zip(self.segment_heights(rail_h))
            .enumerate()
        {
            let seg_key = format!("{}-seg-{i}", self.key);
            column = column.child(self.segment(i, item, h, &seg_key, &segments[i], &on_jump));
            previews.push(self.preview(i, item, &seg_key, &segments[i], &on_jump));
        }
        // A quiet card-colored capsule keeps the bars legible over scenic backdrops.
        let capsule = el()
            .key(format!("{}-capsule", self.key))
            .a11y_hidden()
            .pin(
                None,
                Some(-CAPSULE_PAD),
                Some(BAR_RIGHT - CAPSULE_PAD),
                Some(-CAPSULE_PAD),
            )
            .w(BAR_W + 2.0 * CAPSULE_PAD);
        let t = self.theme;
        let capsule = if t.is_pixel() {
            attach_flat_notched_frame(capsule, t.surface, t.rail_edge(), t.pixel_unit)
        } else {
            capsule
                .fill(t.surface.alpha(0.90))
                .border(1.0, t.line_strong())
                .radius(999.0)
        };
        // Previews follow the track so they paint above it, and are its siblings so that hovering
        // a card never counts as hovering a segment.
        root.pin(None, Some(top), Some(self.right_inset), None)
            .w(RAIL_W)
            .h(rail_h)
            .child(capsule)
            .child(column)
            .children(previews)
    }

    fn segment<S: 'static>(
        &self,
        i: usize,
        item: &SectionRailItem,
        h: f32,
        seg_key: &str,
        live: &SegmentLive,
        on_jump: &(impl Fn(&mut S, usize, &mut Tx) + Clone + 'static),
    ) -> El {
        let t = self.theme;
        let pixel = t.is_pixel();
        let accent = t.accent;
        let bar_h = (h - 2.0 * BAR_V_INSET).max(2.0);
        let bar = |suffix: &str| {
            let bar = el()
                .key(format!("{seg_key}-{suffix}"))
                .a11y_hidden()
                .pin(None, Some(BAR_V_INSET), Some(BAR_RIGHT), None)
                .size(BAR_W, bar_h)
                .radius(if pixel { 0.0 } else { 999.0 })
                .origin(1.0, 0.0);
            if self.reduced_motion {
                bar.live_w_frac(&live.width)
            } else {
                bar.live_w_frac(live.width.smooth(motion::RAIL_WIDEN))
            }
        };
        let base = bar("bar").fill(t.control_idle());
        let glow = bar("active").fill(accent.alpha(0.38));
        let read = bar("read").fill(accent).live_h_frac(&live.progress);
        let has_number = !item.number_label.trim().is_empty();
        let seg_label = if has_number {
            format!("{} {}", item.number_label, item.title)
        } else {
            item.title.clone()
        };
        let glow = if self.reduced_motion {
            glow.live_opacity(&live.active)
        } else {
            glow.live_opacity(live.active.smooth(motion::RAIL_WIDEN))
        };
        let number = has_number.then(|| {
            // The chip brings its own card surface, so the number reads on any backdrop.
            let chip = el().size(CHIP_W, CHIP_H).center();
            let chip = if pixel {
                attach_flat_notched_frame(chip, t.surface, t.rail_edge(), t.pixel_unit)
            } else {
                chip.fill(t.surface)
                    .border(1.5, t.rail_edge())
                    .radius(CHIP_H * 0.5)
            };
            let number = el()
                .key(format!("{seg_key}-number"))
                .a11y_hidden()
                .pin(
                    None,
                    Some(0.0),
                    Some(BAR_RIGHT + (BAR_W - CHIP_W) * 0.5),
                    Some(0.0),
                )
                .items_center()
                .child(
                    chip.child(
                        text(item.number_label.as_str())
                            .font(t.font_badge(self.locale))
                            .color(t.ink),
                    ),
                );
            if self.reduced_motion {
                number.live_opacity(&live.number)
            } else {
                number.live_opacity(live.number.smooth(motion::RAIL_WIDEN))
            }
        });

        let (hover, focus, keys, press) = (
            self.state.clone(),
            self.state.clone(),
            self.state.clone(),
            self.state.clone(),
        );
        let on_jump = on_jump.clone();
        let mut seg = el()
            .key(seg_key)
            .role("button")
            .label(seg_label)
            .w_full()
            .h(h)
            .radius(if pixel { 0.0 } else { 8.0 })
            .focusable(true)
            .focus_ring(2.0, -1.0, t.focus_ring)
            .on_hover_change_any(move |inside, tx| {
                tx.live_only();
                hover.0.borrow_mut().hover(i, inside);
            })
            .on_focus_change_any(move |focused, tx| {
                tx.live_only();
                focus.0.borrow_mut().focus(i, focused);
            })
            .on_key_any(move |ev, tx| {
                let handled = ev.key == Key::Escape && keys.0.borrow_mut().dismiss();
                if handled {
                    tx.live_only();
                }
                handled
            })
            .on_press(move |s: &mut S, tx: &mut Tx| {
                press.0.borrow_mut().dismiss();
                on_jump(s, i, tx);
            })
            .child(base)
            .child(glow)
            .child(read);
        if let Some(number) = number {
            seg = seg.child(number);
        }
        seg
    }

    /// Floating card left of its segment. Always mounted (hidden at zero opacity, where it takes no
    /// pointer input) so opening it costs no rebuild.
    fn preview<S: 'static>(
        &self,
        i: usize,
        item: &SectionRailItem,
        seg_key: &str,
        live: &SegmentLive,
        on_jump: &(impl Fn(&mut S, usize, &mut Tx) + Clone + 'static),
    ) -> El {
        let t = self.theme;
        let l = self.locale;
        let accent = t.accent;
        let mut heading = row().w_full().items_center().gap(8.0);
        if let (Some(icon), Some(reg)) = (item.icon, self.assets) {
            heading = heading.child(assets::desk_icon_el(reg, icon, 22.0));
        }
        heading = heading.child(
            text(item.title.as_str())
                .font(t.font_display(l, if t.is_pixel() { 17.0 } else { 20.0 }))
                .color(t.ink)
                .max_lines(2)
                .grow(1.0)
                .min_w(0.0),
        );
        let mut copy = col().w_full().gap(6.0);
        if !item.edition_eyebrow.is_empty() {
            let mut font = t.font_eyebrow(l);
            font.size = 11.0;
            copy = copy.child(
                text(item.edition_eyebrow.as_str())
                    .font(font)
                    .color(accent)
                    .truncate(),
            );
        }
        copy = copy.child(heading);
        if !item.excerpt.is_empty() {
            copy = copy.child(
                text(item.excerpt.as_str())
                    .font(t.font_caption())
                    .color(t.muted)
                    .max_lines(2),
            );
        }
        let head = Path::new()
            .move_to([3.4, 2.0])
            .line_to([8.0, 2.0])
            .line_to([8.0, 6.6]);
        let arrow = canvas(
            Shape::with_capacity(3)
                .segment([2.0, 8.0], [8.0, 2.0], 1.5, LineCap::Round, accent)
                .stroke_path(&head, 1.5, LineCap::Round, accent),
        )
        .size(10.0, 10.0);
        let footer = row()
            .w_full()
            .items_center()
            .gap(6.0)
            .child(spacer())
            .child(
                text(l.pick("Jump", "跳转"))
                    .font(t.font_button(l, true))
                    .color(accent),
            )
            .child(arrow);
        let card = col()
            .key(format!("{seg_key}-card"))
            .w_full()
            .padding(14.0)
            .gap(8.0);
        let card = if t.is_pixel() {
            attach_notched_frame(
                card,
                t.surface_elevated,
                t.bevel_high,
                t.bevel_low,
                t.outline,
                t.drop_shadow,
                t.pixel_unit,
                true,
            )
        } else {
            let s = t.popover_shadow();
            card.fill(t.surface_elevated)
                .border(1.0, t.line_strong())
                .radius(16.0)
                .shadow(s.y, s.blur, s.color)
        };
        let card = card.child(copy).child(footer);

        let (hover, press) = (self.state.clone(), self.state.clone());
        let on_jump = on_jump.clone();
        let shell = col()
            .key(format!("{}-preview-{i}", self.key))
            .a11y_hidden()
            .anchored(seg_key, Side::Left, Align::Center, 0.0)
            .w(PREVIEW_W + PREVIEW_GAP)
            .pr(PREVIEW_GAP)
            .cursor(Cursor::Pointer)
            .wheel_scrolls(self.scroll_key)
            .on_hover_change_any(move |inside, tx| {
                tx.live_only();
                hover.0.borrow_mut().hover(i, inside);
            })
            .on_press(move |s: &mut S, tx: &mut Tx| {
                press.0.borrow_mut().dismiss();
                on_jump(s, i, tx);
            })
            .focusable(false)
            .child(card);
        if self.reduced_motion {
            shell.live_opacity(&live.preview)
        } else {
            shell
                .live_opacity(live.preview.smooth(motion::RAIL_PREVIEW))
                .live_offset(live.preview_shift.smooth(motion::RAIL_PREVIEW))
        }
    }
}

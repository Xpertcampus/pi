//! The fullscreen layout: `layout.ts` (`renderLayoutFrame`), `layout-node.ts`, `components/stack.ts`,
//! `components/v-stack.ts` and `components/scroll-view.ts`. The sizing and compositing helpers are shared with
//! alt-screen-rs (copied from rust/alt-screen-rs/src/port/stack.rs and layout.rs); the boxes hold components
//! instead of arena ids.
//!
//! shortcut: `HStack`, Kitty image cropping at clip edges and above a scrolled viewport, and the hit-testing
//! helpers (`getLayoutBoxesAt`, `getScrollViewsAt`) are left out; images are declined, and mouse comes later.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use crate::runtime::{self, Timer};
use crate::tui::{
    CURSOR_MARKER, Component, ComponentRef, SEGMENT_RESET, is_image_line, strip_osc133,
};
use crate::utils::{
    active_background_ansi, ansi_len, extract_segments, grapheme_cell_range, js_max as max,
    js_min as min, slice, spaces, width_of,
};

/// `Number.MAX_SAFE_INTEGER`.
const MAX_SAFE: f64 = ((1u64 << 53) - 1) as f64;

/// `StackLayoutEntry.basis`.
#[derive(Clone, Copy, PartialEq)]
pub enum Basis {
    Auto,
    Size(f64),
}

/// `StackLayoutEntry`.
#[derive(Clone)]
pub struct StackEntry {
    pub component: ComponentRef,
    pub basis: Option<Basis>,
    pub grow: Option<f64>,
    pub shrink: Option<f64>,
    pub min_size: Option<f64>,
    pub max_size: Option<f64>,
    pub visible: Option<Rc<dyn Fn(f64, f64) -> bool>>,
}

impl StackEntry {
    pub fn plain(component: ComponentRef) -> StackEntry {
        StackEntry {
            component,
            basis: None,
            grow: None,
            shrink: None,
            min_size: None,
            max_size: None,
            visible: None,
        }
    }

    fn number_basis(&self) -> Option<f64> {
        match self.basis {
            Some(Basis::Size(n)) => Some(n),
            _ => None,
        }
    }
}

/// `normalizeSize`.
fn normalize_size(value: Option<f64>, fallback: f64) -> Option<f64> {
    value.map(|v| {
        if v.is_finite() {
            v.floor().max(0.0)
        } else {
            fallback
        }
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Stretch,
    Start,
    Center,
    End,
}

/// `LayoutNode`.
pub enum LayoutNode {
    Stack {
        vertical: bool,
        entries: Vec<StackEntry>,
        gap: f64,
        align: Align,
    },
    Scroll {
        component: ComponentRef,
        state: Rc<ScrollView>,
    },
}

// ---- stacks: shared with alt-screen-rs (rust/alt-screen-rs/src/port/stack.rs) ----

/// `visibleStackEntries`.
fn visible_stack_entries(entries: &[StackEntry], width: f64, height: f64) -> Vec<&StackEntry> {
    entries
        .iter()
        .filter(|e| e.visible.as_ref().is_none_or(|v| v(width, height)))
        .collect()
}

fn clamp_size(size: f64, e: &StackEntry) -> f64 {
    let lo = max(0.0, e.min_size.unwrap_or(0.0).floor());
    let hi = max(lo, e.max_size.unwrap_or(MAX_SAFE).floor());
    max(lo, min(hi, max(0.0, size.floor())))
}

/// `distribute` (`components/stack.ts`).
fn distribute(sizes: &mut [f64], entries: &[&StackEntry], amount: f64, grow: bool) {
    let weight = |e: &StackEntry, size: f64| {
        if grow {
            e.grow.unwrap_or(0.0)
        } else {
            e.shrink.unwrap_or(1.0) * max(1.0, size)
        }
    };
    let mut remaining = amount;
    while remaining > 0.0 {
        let candidates: Vec<usize> = (0..entries.len())
            .filter(|&i| {
                let e = entries[i];
                if grow {
                    e.grow.unwrap_or(0.0) > 0.0 && sizes[i] < e.max_size.unwrap_or(MAX_SAFE)
                } else {
                    e.shrink.unwrap_or(1.0) > 0.0 && sizes[i] > e.min_size.unwrap_or(0.0)
                }
            })
            .collect();
        if candidates.is_empty() {
            return;
        }
        let total: f64 = candidates
            .iter()
            .map(|&i| weight(entries[i], sizes[i]))
            .sum();
        let mut distributed = 0.0;
        for &i in &candidates {
            if remaining <= 0.0 {
                break;
            }
            let e = entries[i];
            let proposed = max(1.0, (remaining * weight(e, sizes[i]) / total).floor());
            let capacity = if grow {
                e.max_size.unwrap_or(MAX_SAFE) - sizes[i]
            } else {
                sizes[i] - e.min_size.unwrap_or(0.0)
            };
            let delta = min(remaining, min(proposed, capacity));
            if delta <= 0.0 {
                continue;
            }
            sizes[i] += if grow { delta } else { -delta };
            remaining -= delta;
            distributed += delta;
        }
        if distributed == 0.0 {
            return;
        }
    }
}

/// Port of `allocateStackSizes` (`components/stack.ts`).
fn allocate_stack_sizes(
    entries: &[&StackEntry],
    intrinsic: &[f64],
    available: Option<f64>,
    gap: f64,
) -> Vec<f64> {
    let mut sizes: Vec<f64> = entries
        .iter()
        .zip(intrinsic)
        .map(|(e, &n)| clamp_size(e.number_basis().unwrap_or(n), e))
        .collect();
    let Some(available) = available else {
        return sizes;
    };
    let content = max(
        0.0,
        available.floor() - max(0.0, entries.len() as f64 - 1.0) * gap,
    );
    let total: f64 = sizes.iter().sum();
    if total < content {
        distribute(&mut sizes, entries, content - total, true);
    } else if total > content {
        distribute(&mut sizes, entries, total - content, false);
    }
    sizes
}

/// `VStack`.
pub struct VStack {
    entries: RefCell<Vec<StackEntry>>,
    gap: f64,
    align: Align,
}

impl VStack {
    /// `new VStack(children, { gap, align })`; each entry's sizes are normalized as `Stack.addChild` does.
    pub fn new(children: Vec<StackEntry>, gap: Option<f64>) -> Rc<VStack> {
        let entries = children
            .into_iter()
            .map(|mut e| {
                e.grow = normalize_size(e.grow, 0.0);
                e.shrink = normalize_size(e.shrink, 1.0);
                e.min_size = normalize_size(e.min_size, 0.0);
                e.max_size = normalize_size(e.max_size, MAX_SAFE);
                e
            })
            .collect();
        Rc::new(VStack {
            entries: RefCell::new(entries),
            gap: normalize_size(gap, 0.0).unwrap_or(0.0),
            align: Align::Stretch,
        })
    }
}

impl Component for VStack {
    fn render(&self, width: f64) -> Vec<String> {
        let width = max(1.0, width);
        let entries = self.entries.borrow().clone();
        let entries = visible_stack_entries(&entries, width, MAX_SAFE);
        let rendered: Vec<Vec<String>> =
            entries.iter().map(|e| e.component.render(width)).collect();
        let heights: Vec<f64> = rendered.iter().map(|l| l.len() as f64).collect();
        let sizes = allocate_stack_sizes(&entries, &heights, None, self.gap);
        let mut lines = Vec::new();
        for (index, child) in rendered.into_iter().enumerate() {
            if index > 0 {
                for _ in 0..self.gap as usize {
                    lines.push(String::new());
                }
            }
            let size = sizes[index] as usize;
            let n = child.len().min(size);
            lines.extend(child.into_iter().take(n));
            for _ in n..size {
                lines.push(String::new());
            }
        }
        lines
    }

    fn invalidate(&self) {
        for e in self.entries.borrow().clone() {
            e.component.invalidate();
        }
    }

    fn layout_node(&self) -> Option<LayoutNode> {
        Some(LayoutNode::Stack {
            vertical: true,
            entries: self.entries.borrow().clone(),
            gap: self.gap,
            align: self.align,
        })
    }

    fn children(&self) -> Vec<ComponentRef> {
        self.entries
            .borrow()
            .iter()
            .map(|e| e.component.clone())
            .collect()
    }
}

// ---- ScrollView ----

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scrollbar {
    Hidden,
    Auto,
    Always,
}

type Style = Rc<dyn Fn(&str) -> String>;

/// `ScrollView` (vertical only), the transcript of the fullscreen layout.
pub struct ScrollView {
    child: ComponentRef,
    this: Weak<ScrollView>,
    pub follow_end: bool,
    pub primary: bool,
    pub scrollbar_track_style: Style,
    pub scrollbar_thumb_style: Style,
    scrollbar: Cell<Scrollbar>,
    scrollbar_hide_delay_ms: f64,
    scroll_top: Cell<f64>,
    content_height: Cell<f64>,
    viewport_height: Cell<f64>,
    following_end: Cell<bool>,
    follow_suppressed_at_end: Cell<bool>,
    request_render: RefCell<Option<Rc<dyn Fn()>>>,
    transient_scrollbar_visible: Cell<bool>,
    scrollbar_active: Cell<bool>,
    scrollbar_hide_timer: Cell<Option<Timer>>,
}

/// `ScrollViewOptions` as `createChatViewport` and `TuiAltScreen` pass them.
pub struct ScrollViewOptions {
    pub follow_end: bool,
    pub primary: bool,
    pub scrollbar: Scrollbar,
    pub track_style: Option<Style>,
    pub thumb_style: Option<Style>,
}

impl ScrollView {
    pub fn new(child: ComponentRef, options: ScrollViewOptions) -> Rc<ScrollView> {
        Rc::new_cyclic(|this| ScrollView {
            child,
            this: this.clone(),
            follow_end: options.follow_end,
            primary: options.primary,
            scrollbar_track_style: options
                .track_style
                .unwrap_or_else(|| Rc::new(|t| format!("\x1b[90m{t}\x1b[39m"))),
            scrollbar_thumb_style: options
                .thumb_style
                .unwrap_or_else(|| Rc::new(|t| format!("\x1b[37m{t}\x1b[39m"))),
            scrollbar: Cell::new(options.scrollbar),
            scrollbar_hide_delay_ms: 1000.0,
            scroll_top: Cell::new(0.0),
            content_height: Cell::new(0.0),
            viewport_height: Cell::new(0.0),
            following_end: Cell::new(options.follow_end),
            follow_suppressed_at_end: Cell::new(false),
            request_render: RefCell::new(None),
            transient_scrollbar_visible: Cell::new(false),
            scrollbar_active: Cell::new(false),
            scrollbar_hide_timer: Cell::new(None),
        })
    }

    pub fn scroll_top(&self) -> f64 {
        self.scroll_top.get()
    }

    pub fn is_following_end(&self) -> bool {
        self.following_end.get()
    }

    pub fn viewport_height(&self) -> f64 {
        self.viewport_height.get()
    }

    pub fn scrollbar(&self) -> Scrollbar {
        self.scrollbar.get()
    }

    pub fn is_scrollbar_visible(&self) -> bool {
        match self.scrollbar.get() {
            Scrollbar::Always => self.viewport_height.get() > 0.0,
            Scrollbar::Auto => {
                self.content_height.get() > self.viewport_height.get()
                    && self.transient_scrollbar_visible.get()
            }
            Scrollbar::Hidden => false,
        }
    }

    pub fn is_scrollbar_active(&self) -> bool {
        self.scrollbar_active.get()
    }

    fn call_request_render(&self) {
        let f = self.request_render.borrow().clone();
        if let Some(f) = f {
            f();
        }
    }

    pub fn set_scrollbar(&self, scrollbar: Scrollbar) {
        if scrollbar == self.scrollbar.get() {
            return;
        }
        self.scrollbar.set(scrollbar);
        if scrollbar != Scrollbar::Auto {
            self.hide_transient_scrollbar();
        } else if self.scrollbar_active.get() {
            self.mark_scrollbar_activity();
        }
        self.call_request_render();
    }

    pub fn get_content_width(&self, width: f64) -> f64 {
        if self.scrollbar.get() == Scrollbar::Always && width > 1.0 {
            width - 1.0
        } else {
            width
        }
    }

    fn mark_scrollbar_activity(&self) {
        if self.scrollbar.get() != Scrollbar::Auto
            || self.content_height.get() <= self.viewport_height.get()
        {
            return;
        }
        self.transient_scrollbar_visible.set(true);
        if let Some(t) = self.scrollbar_hide_timer.take() {
            runtime::clear_timeout(t);
        }
        if self.scrollbar_active.get() {
            return;
        }
        let this = self.this.clone();
        let timer = runtime::set_timeout(self.scrollbar_hide_delay_ms, move || {
            if let Some(s) = this.upgrade() {
                s.scrollbar_hide_timer.set(None);
                s.transient_scrollbar_visible.set(false);
                s.call_request_render();
            }
        });
        self.scrollbar_hide_timer.set(Some(timer));
    }

    fn hide_transient_scrollbar(&self) {
        self.transient_scrollbar_visible.set(false);
        if let Some(t) = self.scrollbar_hide_timer.take() {
            runtime::clear_timeout(t);
        }
    }

    pub fn set_scrollbar_active(&self, active: bool) {
        if active == self.scrollbar_active.get() {
            return;
        }
        self.scrollbar_active.set(active);
        self.mark_scrollbar_activity();
        self.call_request_render();
    }

    /// `scrollBy(lines)`: the lines left over at either end.
    pub fn scroll_by(&self, lines: f64) -> f64 {
        let requested = if lines.is_finite() {
            lines.trunc()
        } else {
            0.0
        };
        if requested == 0.0 {
            return 0.0;
        }
        let max_top = max(0.0, self.content_height.get() - self.viewport_height.get());
        let start = if self.following_end.get() {
            max_top
        } else {
            self.scroll_top.get()
        };
        let next = max(0.0, min(max_top, start + requested));
        let moved = next - start;
        let was_following = self.following_end.get();
        self.scroll_top.set(next);
        self.following_end.set(self.follow_end && next == max_top);
        self.follow_suppressed_at_end.set(false);
        if moved != 0.0 {
            self.mark_scrollbar_activity();
        }
        if moved != 0.0 || self.following_end.get() != was_following {
            self.call_request_render();
        }
        requested - moved
    }

    /// `updateLayout(contentHeight, viewportHeight, requestRender)`.
    pub fn update_layout(
        &self,
        content_height: f64,
        viewport_height: f64,
        request_render: Rc<dyn Fn()>,
    ) {
        self.content_height.set(max(0.0, content_height.floor()));
        self.viewport_height.set(max(0.0, viewport_height.floor()));
        *self.request_render.borrow_mut() = Some(request_render);
        let max_top = max(0.0, self.content_height.get() - self.viewport_height.get());
        if self.following_end.get() {
            self.scroll_top.set(max_top);
        } else {
            self.scroll_top
                .set(max(0.0, min(self.scroll_top.get(), max_top)));
        }
        if self.scroll_top.get() < max_top {
            self.follow_suppressed_at_end.set(false);
        }
        if self.follow_end
            && self.scroll_top.get() == max_top
            && !self.follow_suppressed_at_end.get()
        {
            self.following_end.set(true);
        }
        if self.content_height.get() <= self.viewport_height.get() {
            self.hide_transient_scrollbar();
        }
    }
}

impl Component for ScrollView {
    fn render(&self, width: f64) -> Vec<String> {
        let content_width = self.get_content_width(width);
        let lines = self.child.render(content_width);
        if content_width == width {
            lines
        } else {
            lines.into_iter().map(|l| format!("{l} ")).collect()
        }
    }

    fn invalidate(&self) {
        self.child.invalidate();
    }

    fn layout_node(&self) -> Option<LayoutNode> {
        Some(LayoutNode::Scroll {
            component: self.child.clone(),
            state: self.this.upgrade()?,
        })
    }

    fn children(&self) -> Vec<ComponentRef> {
        vec![self.child.clone()]
    }
}

// ---- renderLayoutFrame ----

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

fn intersect(a: Rect, b: Rect) -> Rect {
    let x = max(a.x, b.x);
    let y = max(a.y, b.y);
    let right = min(a.x + a.width, b.x + b.width);
    let bottom = min(a.y + a.height, b.y + b.height);
    Rect {
        x,
        y,
        width: max(0.0, right - x),
        height: max(0.0, bottom - y),
    }
}

struct LayoutBox {
    rect: Rect,
    clip: Rect,
    children: Vec<LayoutBox>,
    lines: Option<Rc<Vec<String>>>,
    line_offset: f64,
    scroll_view: Option<Rc<ScrollView>>,
}

impl LayoutBox {
    fn translate(&mut self, dy: f64) {
        self.rect.y += dy;
        for c in &mut self.children {
            c.translate(dy);
        }
    }

    fn update_clips(&mut self, parent: Rect) {
        self.clip = intersect(parent, self.rect);
        let clip = self.clip;
        for c in &mut self.children {
            c.update_clips(clip);
        }
    }
}

/// `LayoutFrame`, as far as the renderer reads it.
pub struct LayoutFrame {
    pub lines: Vec<String>,
    pub primary_scroll_view: Option<Rc<ScrollView>>,
}

struct Ctx {
    width: f64,
    height: f64,
    cache: HashMap<(usize, u64), Rc<Vec<String>>>,
    request_render: Rc<dyn Fn()>,
    primary: Option<Rc<ScrollView>>,
}

fn key(component: &ComponentRef) -> usize {
    Rc::as_ptr(component).cast::<()>() as usize
}

fn render_cached(ctx: &mut Ctx, component: &ComponentRef, width: f64) -> Rc<Vec<String>> {
    let safe = max(1.0, width.floor());
    let k = (key(component), safe.to_bits());
    if let Some(lines) = ctx.cache.get(&k) {
        return lines.clone();
    }
    let lines = Rc::new(component.render(safe));
    ctx.cache.insert(k, lines.clone());
    lines
}

fn measure_height(ctx: &mut Ctx, component: &ComponentRef, width: f64) -> f64 {
    render_cached(ctx, component, width).len() as f64
}

#[expect(
    clippy::too_many_arguments,
    reason = "layoutComponent's parameters, one for one"
)]
fn layout_component(
    ctx: &mut Ctx,
    component: &ComponentRef,
    x: f64,
    y: f64,
    width: f64,
    height: Option<f64>,
    clip: Rect,
    _depth: usize,
) -> LayoutBox {
    let safe = max(1.0, width.floor());
    let Some(node) = component.layout_node() else {
        let lines = render_cached(ctx, component, safe);
        let allocated = height.map_or(lines.len() as f64, |h| max(0.0, h.floor()));
        let mut line_offset = 0.0;
        if lines.len() as f64 > allocated && allocated > 0.0 {
            let cursor_line = lines.iter().position(|l| l.contains(CURSOR_MARKER));
            if let Some(cl) = cursor_line
                && cl as f64 >= allocated
            {
                line_offset = cl as f64 - allocated + 1.0;
            }
        }
        let rect = Rect {
            x,
            y,
            width: safe,
            height: allocated,
        };
        return LayoutBox {
            rect,
            clip: intersect(clip, rect),
            children: Vec::new(),
            lines: Some(lines),
            line_offset,
            scroll_view: None,
        };
    };
    match node {
        LayoutNode::Scroll {
            component: child,
            state,
        } => {
            let previous_top = state.scroll_top();
            let content_width = state.get_content_width(safe);
            let mut child_box = layout_component(
                ctx,
                &child,
                x,
                y - previous_top,
                content_width,
                None,
                clip,
                _depth + 1,
            );
            let content_height = child_box.rect.height;
            let viewport = height.map_or(content_height, |h| max(0.0, h.floor()));
            state.update_layout(content_height, viewport, ctx.request_render.clone());
            child_box.translate(previous_top - state.scroll_top());
            if state.primary || ctx.primary.is_none() {
                ctx.primary = Some(state.clone());
            }
            let rect = Rect {
                x,
                y,
                width: safe,
                height: viewport,
            };
            let child_clip = intersect(clip, rect);
            child_box.update_clips(child_clip);
            LayoutBox {
                rect,
                clip: child_clip,
                children: vec![child_box],
                lines: None,
                line_offset: 0.0,
                scroll_view: Some(state),
            }
        }
        LayoutNode::Stack {
            vertical,
            entries,
            gap,
            align: _,
        } => {
            let entries = visible_stack_entries(&entries, ctx.width, ctx.height);
            let gap_total = max(0.0, entries.len() as f64 - 1.0) * gap;
            // shortcut: horizontal stacks are not ported; they lay out as vertical ones.
            let _ = vertical;
            let intrinsic: Vec<f64> = entries
                .iter()
                .map(|e| {
                    e.number_basis()
                        .unwrap_or_else(|| measure_height(ctx, &e.component, safe))
                })
                .collect();
            let sizes = allocate_stack_sizes(&entries, &intrinsic, height, gap);
            let natural: f64 = sizes.iter().sum::<f64>() + gap_total;
            let allocated = height.map_or(natural, |h| max(0.0, h.floor()));
            let rect = Rect {
                x,
                y,
                width: safe,
                height: allocated,
            };
            let mut b = LayoutBox {
                rect,
                clip: intersect(clip, rect),
                children: Vec::new(),
                lines: None,
                line_offset: 0.0,
                scroll_view: None,
            };
            let mut child_y = y;
            for (i, e) in entries.iter().enumerate() {
                let child = layout_component(
                    ctx,
                    &e.component,
                    x,
                    child_y,
                    safe,
                    Some(sizes[i]),
                    b.clip,
                    _depth + 1,
                );
                b.children.push(child);
                child_y += sizes[i] + gap;
            }
            b
        }
    }
}

/// Port of `compositeTuiLine` (`packages/tui/src/tui.ts:482`); shared with alt-screen-rs.
pub fn composite_tui_line(
    base: &str,
    overlay: &str,
    start: f64,
    overlay_width: f64,
    total: f64,
) -> String {
    if is_image_line(base) {
        return base.to_string();
    }
    let after_start = start + overlay_width;
    let (before, before_width, after, after_width) =
        extract_segments(base, start, after_start, total - after_start, true);
    let (text, width) = slice(overlay, 0.0, overlay_width, true);
    let before_pad = max(0.0, start - before_width);
    let overlay_pad = max(0.0, overlay_width - width);
    let actual_before = max(start, before_width);
    let actual_overlay = max(overlay_width, width);
    let after_pad = max(
        0.0,
        max(0.0, total - actual_before - actual_overlay) - after_width,
    );
    let pad = |n: f64| spaces(n).unwrap_or_default();
    let result = format!(
        "{before}{}{SEGMENT_RESET}{text}{}{SEGMENT_RESET}{after}{}",
        pad(before_pad),
        pad(overlay_pad),
        pad(after_pad)
    );
    if width_of(&result) <= total {
        result
    } else {
        slice(&result, 0.0, total, true).0
    }
}

/// `replaceScrollbarCell`; shared with alt-screen-rs.
fn replace_scrollbar_cell(
    line: &str,
    column: f64,
    total: f64,
    replacement: &str,
    keep_bg: bool,
) -> String {
    if is_image_line(line) {
        return line.to_string();
    }
    let (start, end) = grapheme_cell_range(line, column).unwrap_or((column, column + 1.0));
    let before = slice(line, 0.0, start, true).0;
    let target = slice(line, start, end - start, true).0;
    let after = slice(line, end, max(0.0, total - end), true).0;
    let mut prefix_end = 0;
    while let n @ 1.. = ansi_len(target.as_bytes(), prefix_end) {
        prefix_end += n;
    }
    let background = if keep_bg {
        active_background_ansi(&target[..prefix_end])
    } else {
        String::new()
    };
    let pad = |n: f64| spaces(n).unwrap_or_default();
    format!(
        "{before}{}{SEGMENT_RESET}{background}{}{replacement}{}{after}",
        pad(max(0.0, start - width_of(&before))),
        pad(max(0.0, column - start)),
        pad(max(0.0, end - column - 1.0))
    )
}

/// `getScrollbarGeometry` and `paintScrollbar`.
fn paint_scrollbar(b: &LayoutBox, screen: &mut [String], total: f64) {
    let Some(view) = &b.scroll_view else { return };
    if b.rect.width <= 0.0 || b.rect.height <= 0.0 || !view.is_scrollbar_visible() {
        return;
    }
    let content = b.children.first().map_or(0.0, |c| c.rect.height);
    let track = b.rect.height;
    let min_thumb = min(2.0, track);
    let thumb = max(min_thumb, min(track, (track * track / content).round()));
    let max_top = max(0.0, content - track);
    let max_thumb_top = track - thumb;
    let offset = if max_top == 0.0 {
        0.0
    } else {
        (view.scroll_top() / max_top * max_thumb_top).round()
    };
    let column = b.rect.x + b.rect.width - 1.0;
    if column < b.clip.x || column >= b.clip.x + b.clip.width {
        return;
    }
    let thumb_top = b.rect.y + offset;
    for o in 0..track as usize {
        let row = b.rect.y + o as f64;
        if row < b.clip.y
            || row >= b.clip.y + b.clip.height
            || row < 0.0
            || row >= screen.len() as f64
        {
            continue;
        }
        let is_thumb = row >= thumb_top && row < thumb_top + thumb;
        let replacement = if is_thumb {
            (view.scrollbar_thumb_style)(if view.is_scrollbar_active() {
                "█"
            } else {
                "┃"
            })
        } else {
            (view.scrollbar_track_style)("│")
        };
        let r = row as usize;
        screen[r] = replace_scrollbar_cell(
            &screen[r],
            column,
            total,
            &replacement,
            view.scrollbar() != Scrollbar::Always,
        );
    }
}

fn paint_box(b: &LayoutBox, screen: &mut [String], total: f64) {
    if let Some(lines) = &b.lines {
        let first = max(max(b.rect.y, b.clip.y), 0.0);
        let last = min(
            min(b.rect.y + b.rect.height, b.clip.y + b.clip.height),
            screen.len() as f64,
        );
        let mut row = first;
        while row < last {
            let index = b.line_offset + row - b.rect.y;
            if let Some(source) = (index >= 0.0).then(|| lines.get(index as usize)).flatten() {
                let line = strip_osc133(source);
                let r = row as usize;
                // A full-width box on an untouched row uses the line as it is (the final clamp still cuts it).
                if b.rect.x == 0.0
                    && b.rect.width >= total
                    && (is_image_line(line) || screen[r].is_empty())
                {
                    screen[r] = line.to_string();
                } else {
                    screen[r] = composite_tui_line(&screen[r], line, b.rect.x, b.rect.width, total);
                }
            }
            row += 1.0;
        }
    }
    for c in &b.children {
        paint_box(c, screen, total);
    }
    paint_scrollbar(b, screen, total);
}

/// `renderLayoutFrame(root, width, height, requestRender)`.
/// shortcut: no `reusableOutput`: frames after a pure scroll render every component again, with the same output.
pub fn render_layout_frame(
    root: &ComponentRef,
    width: f64,
    height: f64,
    request_render: Rc<dyn Fn()>,
) -> LayoutFrame {
    let safe_w = max(1.0, width.floor());
    let safe_h = max(1.0, height.floor());
    let mut ctx = Ctx {
        width: safe_w,
        height: safe_h,
        cache: HashMap::new(),
        request_render,
        primary: None,
    };
    let full = Rect {
        x: 0.0,
        y: 0.0,
        width: safe_w,
        height: safe_h,
    };
    let root_box = layout_component(&mut ctx, root, 0.0, 0.0, safe_w, Some(safe_h), full, 0);
    let mut lines = vec![String::new(); safe_h as usize];
    paint_box(&root_box, &mut lines, safe_w);
    LayoutFrame {
        lines,
        primary_scroll_view: ctx.primary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Lines(Vec<&'static str>);

    impl Component for Lines {
        fn render(&self, _width: f64) -> Vec<String> {
            self.0.iter().map(|s| s.to_string()).collect()
        }
    }

    fn entry(lines: Vec<&'static str>) -> StackEntry {
        StackEntry::plain(Rc::new(Lines(lines)))
    }

    #[test]
    fn transcript_grows_and_follows_the_end() {
        let doc: ComponentRef = Rc::new(Lines(vec!["a", "b", "c", "d"]));
        let transcript = ScrollView::new(
            doc,
            ScrollViewOptions {
                follow_end: true,
                primary: true,
                scrollbar: Scrollbar::Auto,
                track_style: None,
                thumb_style: None,
            },
        );
        let dock = VStack::new(vec![entry(vec!["edit"]), entry(vec!["foot"])], None);
        let root: ComponentRef = VStack::new(
            vec![
                StackEntry {
                    basis: Some(Basis::Size(0.0)),
                    grow: Some(1.0),
                    shrink: Some(1.0),
                    min_size: Some(1.0),
                    ..StackEntry::plain(transcript.clone())
                },
                StackEntry {
                    basis: Some(Basis::Auto),
                    grow: Some(0.0),
                    shrink: Some(1.0),
                    min_size: Some(1.0),
                    ..StackEntry::plain(dock)
                },
            ],
            None,
        );
        let frame = render_layout_frame(&root, 10.0, 5.0, Rc::new(|| {}));
        assert_eq!(frame.lines, ["b", "c", "d", "edit", "foot"]);
        assert_eq!(transcript.scroll_top(), 1.0);
        let frame = render_layout_frame(&root, 10.0, 8.0, Rc::new(|| {}));
        assert_eq!(frame.lines, ["a", "b", "c", "d", "", "", "edit", "foot"]);
    }

    #[test]
    fn stack_sizes_grow_and_shrink() {
        let a = entry(vec![]);
        let b = StackEntry {
            grow: Some(1.0),
            ..entry(vec![])
        };
        assert_eq!(
            allocate_stack_sizes(&[&a, &b], &[2.0, 1.0], Some(10.0), 0.0),
            [2.0, 8.0]
        );
        assert_eq!(
            allocate_stack_sizes(&[&a, &b], &[6.0, 6.0], Some(10.0), 0.0),
            [5.0, 5.0]
        );
    }
}

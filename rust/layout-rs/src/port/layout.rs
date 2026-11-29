//! Port of `layout.ts`: `renderLayoutFrame`, `getScrollbarGeometry`, `getLayoutBoxesAt`, `getScrollViewBox` and
//! `getScrollViewsAt`, with `compositeTuiLine` (`tui.ts`, shared with components-rs: copied from
//! rust/components-rs/src/port.rs). Every box sits on layer 0, so hit paths sort by depth only.

use std::rc::Rc;

use serde_json::{Value, json};

use super::image::is_image_line;
use super::scroll::{Mode, ScrollView};
use super::utils::{
    active_background_ansi, ansi_len, extract_segments, grapheme_cell_range, js_max as max,
    js_min as min, slice, spaces, width_of,
};
use super::{Kind, Lines, R, RenderCache, World, styled};
use crate::js;

const SEGMENT_RESET: &str = "\x1b[0m\x1b]8;;\x07";
const CURSOR_MARKER: &str = "\x1b_pi:c\x07";

#[derive(Clone, Copy)]
pub(crate) struct Rect {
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

fn contains(r: Rect, x: f64, y: f64) -> bool {
    x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
}

/// `LayoutBox`. `scroll` is the scroll view's node id (the box's own component).
pub(crate) struct LBox {
    component: usize,
    rect: Rect,
    clip: Rect,
    children: Vec<LBox>,
    lines: Option<Lines>,
    line_offset: Option<f64>,
    scroll: bool,
    scroll_content: Option<Lines>,
}

impl LBox {
    fn new(component: usize, rect: Rect, clip: Rect) -> LBox {
        LBox {
            component,
            rect,
            clip,
            children: Vec::new(),
            lines: None,
            line_offset: None,
            scroll: false,
            scroll_content: None,
        }
    }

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

/// `LayoutFrame`.
pub(crate) struct Frame {
    root: LBox,
    pub(crate) lines: Vec<String>,
    pub(crate) primary: Option<usize>,
    pub(crate) cache: RenderCache,
}

struct Ctx {
    width: f64,
    height: f64,
    cache: RenderCache,
    reusable: Option<RenderCache>,
    primary: Option<usize>,
}

/// `ScrollbarGeometry`.
pub(crate) struct Geometry {
    column: f64,
    track_top: f64,
    track_height: f64,
    thumb_top: f64,
    thumb_height: f64,
    max_scroll_top: f64,
}

impl Geometry {
    pub(crate) fn json(&self) -> Value {
        json!({
            "column": js::number(self.column),
            "trackTop": js::number(self.track_top),
            "trackHeight": js::number(self.track_height),
            "thumbTop": js::number(self.thumb_top),
            "thumbHeight": js::number(self.thumb_height),
            "maxScrollTop": js::number(self.max_scroll_top),
        })
    }
}

/// Port of `getScrollbarGeometry`.
pub(crate) fn scrollbar_geometry(
    b: &LBox,
    view: &ScrollView,
    hidden_auto: bool,
) -> Option<Geometry> {
    if !b.scroll || b.rect.width <= 0.0 || b.rect.height <= 0.0 {
        return None;
    }
    let content = b.children.first().map_or_else(
        || b.scroll_content.as_ref().map_or(0.0, |l| l.len() as f64),
        |c| c.rect.height,
    );
    let track = b.rect.height;
    let reveal = hidden_auto && view.scrollbar == Mode::Auto && content > track;
    if !view.is_scrollbar_visible() && !reveal {
        return None;
    }
    let thumb = max(
        min(2.0, track),
        min(track, js::math_round(track * track / content)),
    );
    let max_scroll_top = max(0.0, content - track);
    let offset = if max_scroll_top == 0.0 {
        0.0
    } else {
        js::math_round(view.scroll_top / max_scroll_top * (track - thumb))
    };
    let column = b.rect.x + b.rect.width - 1.0;
    if column < b.clip.x || column >= b.clip.x + b.clip.width {
        return None;
    }
    Some(Geometry {
        column,
        track_top: b.rect.y,
        track_height: track,
        thumb_top: b.rect.y + offset,
        thumb_height: thumb,
        max_scroll_top,
    })
}

/// Port of `compositeTuiLine` (`packages/tui/src/tui.ts:482`).
pub(crate) fn composite_tui_line(
    base: &str,
    overlay: &str,
    start: f64,
    overlay_width: f64,
    total: f64,
) -> R<String> {
    if is_image_line(base) {
        return Ok(base.to_string());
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
    let result = format!(
        "{before}{}{SEGMENT_RESET}{text}{}{SEGMENT_RESET}{after}{}",
        spaces(before_pad)?,
        spaces(overlay_pad)?,
        spaces(after_pad)?
    );
    Ok(if width_of(&result) <= total {
        result
    } else {
        slice(&result, 0.0, total, true).0
    })
}

/// `replaceScrollbarCell`.
fn replace_scrollbar_cell(
    line: &str,
    column: f64,
    total: f64,
    replacement: &str,
    keep_bg: bool,
) -> R<String> {
    if is_image_line(line) {
        return Ok(line.to_string());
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
    Ok(format!(
        "{before}{}{SEGMENT_RESET}{background}{}{replacement}{}{after}",
        spaces(max(0.0, start - width_of(&before)))?,
        spaces(max(0.0, column - start))?,
        spaces(max(0.0, end - column - 1.0))?
    ))
}

/// `line.replace(OSC133_ZONE_PREFIX, "")`: leading OSC 133 `A`/`B`/`C` markers.
fn strip_osc133(mut line: &str) -> &str {
    loop {
        let Some(rest) = line.strip_prefix("\x1b]133;") else {
            return line;
        };
        let Some(rest) = rest.strip_prefix(['A', 'B', 'C']) else {
            return line;
        };
        match rest
            .strip_prefix('\x07')
            .or_else(|| rest.strip_prefix("\x1b\\"))
        {
            Some(rest) => line = rest,
            None => return line,
        }
    }
}

impl World {
    fn render_cached(&mut self, ctx: &mut Ctx, component: usize, width: f64) -> R<Lines> {
        let safe = max(1.0, width.floor());
        let key = (component, safe.to_bits());
        if let Some(lines) = ctx.cache.get(&key) {
            return Ok(lines.clone());
        }
        let lines = match ctx.reusable.as_ref().and_then(|r| r.get(&key)) {
            Some(lines) => lines.clone(),
            None => self.render(component, safe)?,
        };
        ctx.cache.insert(key, lines.clone());
        Ok(lines)
    }

    fn measure_width(&mut self, ctx: &mut Ctx, component: usize, width: f64) -> R<f64> {
        Ok(self
            .render_cached(ctx, component, width)?
            .iter()
            .fold(0.0, |m, l| max(m, width_of(l))))
    }

    /// Port of `layoutComponent`.
    #[expect(clippy::too_many_arguments, reason = "the original's signature")]
    fn layout_component(
        &mut self,
        ctx: &mut Ctx,
        component: usize,
        x: f64,
        y: f64,
        width: f64,
        height: Option<f64>,
        clip: Rect,
    ) -> R<LBox> {
        let safe = max(1.0, width.floor());
        match &self.nodes[component] {
            Kind::Scroll(view) => {
                let (child, previous) = (view.child, view.scroll_top);
                let content_width = view.content_width(safe);
                let mut child_box =
                    self.layout_component(ctx, child, x, y - previous, content_width, None, clip)?;
                let content = child_box.rect.height;
                let viewport = height.map_or(content, |h| max(0.0, h.floor()));
                self.update_layout(component, content, viewport)?;
                let view = self.scroll_view(component)?;
                let (top, primary) = (view.scroll_top, view.primary);
                child_box.translate(previous - top);
                if primary || ctx.primary.is_none() {
                    ctx.primary = Some(component);
                }
                let rect = Rect {
                    x,
                    y,
                    width: safe,
                    height: viewport,
                };
                let child_clip = intersect(clip, rect);
                let mut b = LBox::new(component, rect, child_clip);
                b.scroll = true;
                b.scroll_content = Some(self.render_cached(ctx, child, content_width)?);
                child_box.update_clips(child_clip);
                b.children.push(child_box);
                Ok(b)
            }
            Kind::Stack {
                horizontal,
                gap,
                align,
                ..
            } => {
                let (horizontal, gap, align) = (*horizontal, *gap, align.clone());
                let visible = self.visible_entries(component, ctx.width, ctx.height);
                let entries: Vec<(usize, Option<f64>)> = visible
                    .iter()
                    .filter_map(|&i| self.stack_entry(component, i))
                    .map(|e| (e.component, e.number_basis()))
                    .collect();
                let gap_total = max(0.0, entries.len() as f64 - 1.0) * gap;
                if !horizontal {
                    let mut intrinsic = Vec::new();
                    for &(c, basis) in &entries {
                        intrinsic.push(match basis {
                            Some(b) => b,
                            None => self.render_cached(ctx, c, safe)?.len() as f64,
                        });
                    }
                    let sizes = self.allocate(component, &visible, &intrinsic, height, gap);
                    let natural = sizes.iter().sum::<f64>() + gap_total;
                    let allocated = height.map_or(natural, |h| max(0.0, h.floor()));
                    let rect = Rect {
                        x,
                        y,
                        width: safe,
                        height: allocated,
                    };
                    let mut b = LBox::new(component, rect, intersect(clip, rect));
                    let mut child_y = y;
                    for (&(c, _), &size) in entries.iter().zip(&sizes) {
                        let child =
                            self.layout_component(ctx, c, x, child_y, safe, Some(size), b.clip)?;
                        b.children.push(child);
                        child_y += size + gap;
                    }
                    return Ok(b);
                }
                let mut intrinsic = Vec::new();
                for &(c, basis) in &entries {
                    intrinsic.push(match basis {
                        Some(b) => b,
                        None => self.measure_width(ctx, c, safe)?,
                    });
                }
                let widths = self.allocate(component, &visible, &intrinsic, Some(safe), gap);
                let mut heights = Vec::new();
                for (&(c, _), &w) in entries.iter().zip(&widths) {
                    heights.push(self.render_cached(ctx, c, max(1.0, w))?.len() as f64);
                }
                let allocated = height.map_or_else(
                    || heights.iter().fold(0.0, |m, &h| max(m, h)),
                    |h| max(0.0, h),
                );
                let rect = Rect {
                    x,
                    y,
                    width: safe,
                    height: allocated,
                };
                let mut b = LBox::new(component, rect, intersect(clip, rect));
                let mut child_x = x;
                for ((&(c, _), &child_width), &natural) in entries.iter().zip(&widths).zip(&heights)
                {
                    let child_height = if align == "stretch" {
                        allocated
                    } else {
                        min(allocated, natural)
                    };
                    let child_y = y + match align.as_str() {
                        "center" => ((allocated - child_height) / 2.0).floor(),
                        "end" => allocated - child_height,
                        _ => 0.0,
                    };
                    let child = if child_width == 0.0 {
                        let r = Rect {
                            x: child_x,
                            y: child_y,
                            width: 0.0,
                            height: child_height,
                        };
                        LBox::new(c, r, Rect { height: 0.0, ..r })
                    } else {
                        self.layout_component(
                            ctx,
                            c,
                            child_x,
                            child_y,
                            child_width,
                            Some(child_height),
                            b.clip,
                        )?
                    };
                    b.children.push(child);
                    child_x += child_width + gap;
                }
                Ok(b)
            }
            Kind::Lines(_) | Kind::Container(_) => {
                let lines = self.render_cached(ctx, component, safe)?;
                let allocated = height.map_or(lines.len() as f64, |h| max(0.0, h.floor()));
                let mut offset = 0.0;
                if lines.len() as f64 > allocated && allocated > 0.0 {
                    let cursor = lines.iter().position(|l| l.contains(CURSOR_MARKER));
                    if let Some(row) = cursor.map(|r| r as f64).filter(|&r| r >= allocated) {
                        offset = row - allocated + 1.0;
                    }
                }
                let rect = Rect {
                    x,
                    y,
                    width: safe,
                    height: allocated,
                };
                let mut b = LBox::new(component, rect, intersect(clip, rect));
                b.lines = Some(lines);
                b.line_offset = Some(offset);
                Ok(b)
            }
        }
    }

    fn paint_box(&self, b: &LBox, screen: &mut [String], total: f64) -> R<()> {
        let len = screen.len() as f64;
        if let Some(lines) = &b.lines {
            let offset = b.line_offset.unwrap_or(0.0);
            let first = max(max(b.rect.y, b.clip.y), 0.0);
            let last = min(min(b.rect.y + b.rect.height, b.clip.y + b.clip.height), len);
            let mut row = first;
            while row < last {
                let at = offset + row - b.rect.y;
                let source = (at >= 0.0).then(|| lines.get(at as usize)).flatten();
                if let Some(source) = source {
                    let mut line = strip_osc133(source).to_string();
                    if let Some(meta) = self.images.metadata(&line) {
                        let clip_bottom = min(len, b.clip.y + b.clip.height);
                        let visible = min(meta.rows, clip_bottom - row);
                        if visible < meta.rows {
                            line = self.images.crop(&line, 0.0, visible);
                        }
                    }
                    let cell = &mut screen[row as usize];
                    *cell = if b.rect.x == 0.0
                        && b.rect.width >= total
                        && (is_image_line(&line) || cell.is_empty())
                    {
                        line
                    } else {
                        composite_tui_line(cell, &line, b.rect.x, b.rect.width, total)?
                    };
                }
                row += 1.0;
            }
        }
        for c in &b.children {
            self.paint_box(c, screen, total)?;
        }
        let view = match &self.nodes[b.component] {
            Kind::Scroll(view) if b.scroll => Some(view),
            _ => None,
        };
        if let (Some(view), Some(content)) = (view, &b.scroll_content)
            && view.scroll_top > 0.0
            && b.rect.height > 0.0
        {
            // Find the nearest image line above the viewport, within the tallest registered image.
            let top = view.scroll_top;
            let min_row = max(0.0, top - self.images.max_rows);
            let mut image_row = top - 1.0;
            while image_row >= min_row {
                let image_line = content.get(image_row as usize).map_or("", String::as_str);
                if is_image_line(image_line)
                    && let Some(meta) = self.images.metadata(image_line)
                {
                    let hidden = top - image_row;
                    if hidden < meta.rows {
                        let visible = min(b.rect.height, meta.rows - hidden);
                        let cropped = self.images.crop(image_line, hidden, visible);
                        // shortcut: a row outside the screen is skipped (JS would add an array hole or property);
                        // no recorded frame puts a full-width scroll view off screen.
                        if b.rect.x == 0.0
                            && b.rect.width >= total
                            && b.rect.y >= 0.0
                            && b.rect.y < len
                        {
                            screen[b.rect.y as usize] = cropped;
                        }
                    }
                    break;
                }
                image_row -= 1.0;
            }
        }
        if let Some(view) = view {
            self.paint_scrollbar(b, view, screen, total)?;
        }
        Ok(())
    }

    fn paint_scrollbar(
        &self,
        b: &LBox,
        view: &ScrollView,
        screen: &mut [String],
        total: f64,
    ) -> R<()> {
        let Some(g) = scrollbar_geometry(b, view, false) else {
            return Ok(());
        };
        let len = screen.len() as f64;
        let mut offset = 0.0;
        while offset < g.track_height {
            let row = g.track_top + offset;
            offset += 1.0;
            if row < b.clip.y || row >= b.clip.y + b.clip.height || row < 0.0 || row >= len {
                continue;
            }
            let thumb = row >= g.thumb_top && row < g.thumb_top + g.thumb_height;
            let replacement = if thumb {
                styled(&view.thumb, if view.active { "█" } else { "┃" })
            } else {
                styled(&view.track, "│")
            };
            let cell = &mut screen[row as usize];
            *cell = replace_scrollbar_cell(
                cell,
                g.column,
                total,
                &replacement,
                view.scrollbar != Mode::Always,
            )?;
        }
        Ok(())
    }

    /// Port of `renderLayoutFrame`.
    pub(crate) fn render_frame(
        &mut self,
        width: f64,
        height: f64,
        reusable: Option<RenderCache>,
    ) -> R<Frame> {
        let (width, height) = (max(1.0, width.floor()), max(1.0, height.floor()));
        let mut ctx = Ctx {
            width,
            height,
            cache: RenderCache::new(),
            reusable,
            primary: None,
        };
        let clip = Rect {
            x: 0.0,
            y: 0.0,
            width,
            height,
        };
        let root = self.layout_component(&mut ctx, 0, 0.0, 0.0, width, Some(height), clip)?;
        let mut lines = vec![String::new(); height as usize];
        self.paint_box(&root, &mut lines, width)?;
        Ok(Frame {
            root,
            lines,
            primary: ctx.primary,
            cache: ctx.cache,
        })
    }
}

impl Frame {
    /// `[id, depth, x, y, width, height, clipX, clipY, clipWidth, clipHeight, lineOffset | null]` in preorder.
    pub(crate) fn boxes_json(&self) -> Value {
        fn visit(b: &LBox, depth: usize, out: &mut Vec<Value>) {
            let (r, c) = (b.rect, b.clip);
            let mut row = vec![json!(b.component), json!(depth)];
            row.extend([r.x, r.y, r.width, r.height, c.x, c.y, c.width, c.height].map(js::number));
            row.push(b.line_offset.map_or(Value::Null, js::number));
            out.push(Value::Array(row));
            for child in &b.children {
                visit(child, depth + 1, out);
            }
        }
        let mut out = Vec::new();
        visit(&self.root, 0, &mut out);
        Value::Array(out)
    }

    /// The boxes whose clip holds the point, with their depth, in preorder.
    fn hits(&self, x: f64, y: f64) -> Vec<(&LBox, usize)> {
        fn visit<'a>(b: &'a LBox, depth: usize, x: f64, y: f64, out: &mut Vec<(&'a LBox, usize)>) {
            if !contains(b.clip, x, y) {
                return;
            }
            out.push((b, depth));
            for c in &b.children {
                visit(c, depth + 1, x, y, out);
            }
        }
        let mut out = Vec::new();
        visit(&self.root, 0, x, y, &mut out);
        out.sort_by_key(|a| std::cmp::Reverse(a.1));
        out
    }

    /// Port of `getLayoutBoxesAt`, as component ids.
    pub(crate) fn boxes_at(&self, x: f64, y: f64) -> Vec<usize> {
        self.hits(x, y).iter().map(|(b, _)| b.component).collect()
    }

    /// Port of `getScrollViewsAt`, as node ids.
    pub(crate) fn scroll_views_at(&self, x: f64, y: f64) -> Vec<usize> {
        self.hits(x, y)
            .iter()
            .filter(|(b, _)| b.scroll && contains(b.rect, x, y))
            .map(|(b, _)| b.component)
            .collect()
    }

    /// Port of `getScrollViewBox`.
    pub(crate) fn scroll_view_box(&self, id: usize) -> Option<&LBox> {
        fn visit(b: &LBox, id: usize) -> Option<&LBox> {
            if b.scroll && b.component == id {
                return Some(b);
            }
            b.children.iter().find_map(|c| visit(c, id))
        }
        visit(&self.root, id)
    }

    /// `getScrollViewBox(frame, view)?.scrollContentLines`.
    pub(crate) fn scroll_content(&self, id: usize) -> Option<Lines> {
        self.scroll_view_box(id)
            .and_then(|b| b.scroll_content.as_ref().map(Rc::clone))
    }
}

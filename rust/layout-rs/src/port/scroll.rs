//! Port of `ScrollView` (`packages/tui/src/components/scroll-view.ts`). Its state lives here; the methods that call
//! back (`requestRender`, the hide timer) are `World` methods.

use serde_json::Value;

use super::utils::js_max;
use super::{Kind, R, Style, World, num, string};

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Mode {
    Hidden,
    Auto,
    Always,
}

impl Mode {
    /// The wrapper passes one of the three names; anything else acts as none of them, like `hidden`.
    pub(crate) fn parse(s: &str) -> Mode {
        match s {
            "auto" => Mode::Auto,
            "always" => Mode::Always,
            _ => Mode::Hidden,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Mode::Hidden => "hidden",
            Mode::Auto => "auto",
            Mode::Always => "always",
        }
    }
}

pub(crate) struct ScrollView {
    pub(crate) child: usize,
    follow_end: bool,
    pub(crate) primary: bool,
    pub(crate) track: Style,
    pub(crate) thumb: Style,
    pub(crate) scrollbar: Mode,
    hide_delay: f64,
    pub(crate) scroll_top: f64,
    content_height: f64,
    pub(crate) viewport_height: f64,
    pub(crate) following_end: bool,
    suppressed_at_end: bool,
    /// `requestRenderCallback` is set (by the first `updateLayout`).
    has_callback: bool,
    transient_visible: bool,
    pub(crate) active: bool,
    hide_timer: Option<u64>,
}

impl ScrollView {
    pub(crate) fn new(child: usize, n: &Value, track: Style, thumb: Style) -> R<ScrollView> {
        if let Some(axis) = string(n.get("axis"))
            && axis != "vertical"
        {
            return Err(format!("Error: Unsupported ScrollView axis: {axis}"));
        }
        let follow_end = string(n.get("follow")).as_deref() == Some("end");
        let delay = num(n.get("hideDelay")).unwrap_or(1000.0).floor();
        Ok(ScrollView {
            child,
            follow_end,
            primary: n.get("primary").and_then(Value::as_bool) == Some(true),
            track: track.or_else(|| Some(("\x1b[90m".into(), "\x1b[39m".into()))),
            thumb: thumb.or_else(|| Some(("\x1b[37m".into(), "\x1b[39m".into()))),
            scrollbar: Mode::parse(&string(n.get("scrollbar")).unwrap_or_default()),
            hide_delay: js_max(0.0, delay),
            scroll_top: 0.0,
            content_height: 0.0,
            viewport_height: 0.0,
            following_end: follow_end,
            suppressed_at_end: false,
            has_callback: false,
            transient_visible: false,
            active: false,
            hide_timer: None,
        })
    }

    pub(crate) fn is_scrollbar_visible(&self) -> bool {
        match self.scrollbar {
            Mode::Always => self.viewport_height > 0.0,
            Mode::Auto => self.content_height > self.viewport_height && self.transient_visible,
            Mode::Hidden => false,
        }
    }

    pub(crate) fn content_width(&self, width: f64) -> f64 {
        if self.scrollbar == Mode::Always && width > 1.0 {
            width - 1.0
        } else {
            width
        }
    }

    fn max_scroll_top(&self) -> f64 {
        js_max(0.0, self.content_height - self.viewport_height)
    }
}

/// `Math.trunc` of a finite number, or `fallback`; `-0` becomes `0`.
fn trunc_or(n: f64, fallback: f64) -> f64 {
    if n.is_finite() {
        n.trunc() + 0.0
    } else {
        fallback
    }
}

impl World {
    fn view(&mut self, id: usize) -> R<&mut ScrollView> {
        self.scroll_view(id)
    }

    fn callback(&mut self, id: usize) -> R<()> {
        if self.view(id)?.has_callback {
            self.request_render();
        }
        Ok(())
    }

    /// `markScrollbarActivity`.
    fn mark_activity(&mut self, id: usize) -> R<()> {
        let v = self.view(id)?;
        if v.scrollbar != Mode::Auto || v.content_height <= v.viewport_height {
            return Ok(());
        }
        v.transient_visible = true;
        let (timer, active, delay) = (v.hide_timer.take(), v.active, v.hide_delay);
        if let Some(t) = timer {
            self.clear_timeout(t);
        }
        if active {
            return Ok(());
        }
        let t = self.set_timeout(delay, id);
        self.view(id)?.hide_timer = Some(t);
        Ok(())
    }

    /// The hide timer's callback.
    pub(crate) fn scrollbar_hide_timeout(&mut self, id: usize) {
        if let Some(Kind::Scroll(v)) = self.nodes.get_mut(id) {
            v.hide_timer = None;
            v.transient_visible = false;
            let call = v.has_callback;
            if call {
                self.request_render();
            }
        }
    }

    /// `hideTransientScrollbar`.
    pub(crate) fn hide_transient(&mut self, id: usize) -> R<()> {
        let v = self.view(id)?;
        v.transient_visible = false;
        if let Some(t) = v.hide_timer.take() {
            self.clear_timeout(t);
        }
        Ok(())
    }

    pub(crate) fn set_scrollbar(&mut self, id: usize, mode: Mode) -> R<()> {
        let v = self.view(id)?;
        if v.scrollbar == mode {
            return Ok(());
        }
        v.scrollbar = mode;
        let active = v.active;
        if mode != Mode::Auto {
            self.hide_transient(id)?;
        } else if active {
            self.mark_activity(id)?;
        }
        self.callback(id)
    }

    pub(crate) fn set_scrollbar_active(&mut self, id: usize, active: bool) -> R<()> {
        let v = self.view(id)?;
        if v.active == active {
            return Ok(());
        }
        v.active = active;
        self.mark_activity(id)?;
        self.callback(id)
    }

    pub(crate) fn scroll_to(&mut self, id: usize, top: f64, disable_follow: bool) -> R<()> {
        let v = self.view(id)?;
        let requested = trunc_or(top, v.scroll_top);
        let max = v.max_scroll_top();
        let next = js_max(0.0, max.min(requested));
        let suppressed = disable_follow && next == max;
        let following = !suppressed && v.follow_end && next == max;
        if next == v.scroll_top && following == v.following_end && suppressed == v.suppressed_at_end
        {
            return Ok(());
        }
        let moved = next != v.scroll_top;
        (v.scroll_top, v.following_end, v.suppressed_at_end) = (next, following, suppressed);
        if moved {
            self.mark_activity(id)?;
        }
        self.callback(id)
    }

    pub(crate) fn scroll_by(&mut self, id: usize, lines: f64) -> R<f64> {
        let v = self.view(id)?;
        let requested = trunc_or(lines, 0.0);
        if requested == 0.0 {
            return Ok(0.0);
        }
        let max = v.max_scroll_top();
        let start = if v.following_end { max } else { v.scroll_top };
        let next = js_max(0.0, max.min(start + requested));
        let moved = next - start;
        let was_following = v.following_end;
        v.scroll_top = next;
        v.following_end = v.follow_end && next == max;
        v.suppressed_at_end = false;
        let following = v.following_end;
        if moved != 0.0 {
            self.mark_activity(id)?;
        }
        if moved != 0.0 || following != was_following {
            self.callback(id)?;
        }
        Ok(requested - moved)
    }

    pub(crate) fn scroll_to_start(&mut self, id: usize) -> R<()> {
        let v = self.view(id)?;
        let following = v.follow_end && v.content_height <= v.viewport_height;
        let changed = v.scroll_top != 0.0 || v.following_end != following;
        (v.scroll_top, v.following_end, v.suppressed_at_end) = (0.0, following, false);
        if changed {
            self.mark_activity(id)?;
            self.callback(id)?;
        }
        Ok(())
    }

    pub(crate) fn scroll_to_end(&mut self, id: usize) -> R<()> {
        let v = self.view(id)?;
        let next = v.max_scroll_top();
        let changed = v.scroll_top != next || v.following_end != v.follow_end;
        (v.scroll_top, v.following_end, v.suppressed_at_end) = (next, v.follow_end, false);
        if changed {
            self.mark_activity(id)?;
            self.callback(id)?;
        }
        Ok(())
    }

    /// `updateLayout`.
    pub(crate) fn update_layout(&mut self, id: usize, content: f64, viewport: f64) -> R<()> {
        let v = self.view(id)?;
        v.content_height = js_max(0.0, content.floor());
        v.viewport_height = js_max(0.0, viewport.floor());
        v.has_callback = true;
        let max = v.max_scroll_top();
        v.scroll_top = if v.following_end {
            max
        } else {
            js_max(0.0, v.scroll_top.min(max))
        };
        if v.scroll_top < max {
            v.suppressed_at_end = false;
        }
        if v.follow_end && v.scroll_top == max && !v.suppressed_at_end {
            v.following_end = true;
        }
        if v.content_height <= v.viewport_height {
            self.hide_transient(id)?;
        }
        Ok(())
    }
}

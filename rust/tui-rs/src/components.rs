//! Leaf components (`packages/tui/src/components/text.ts`, `spacer.ts`, `loader.ts`). Shared with components-rs
//! (copied from rust/components-rs/src/port.rs, `text_render` and the loader): the arena nodes became components
//! with their caches inside, and the wrapper's fake clock the runtime's timers.
//!
//! `BgBox` is `box.ts`, without its mouse dispatch and render cache (the cache only saves work).
//!
//! shortcut: the custom background of `Text` and the other leaf components (stacks other than `VStack`) come with
//! the slices that show them.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use crate::runtime::{self, Interval};
use crate::tui::{Component, ComponentRef, Container, TuiRef};
use crate::utils::{
    is_js_space, js_max as max, js_min as min, spaces, truncate_to_width, width_of,
    wrap_text_with_ansi,
};

/// `Text`: multi-line text with word wrapping and padding.
pub struct Text {
    text: RefCell<String>,
    padding_x: f64,
    padding_y: f64,
    cache: RefCell<Option<(String, f64, Vec<String>)>>,
}

impl Text {
    pub fn new(text: &str, padding_x: f64, padding_y: f64) -> Text {
        Text {
            text: RefCell::new(text.to_string()),
            padding_x,
            padding_y,
            cache: RefCell::new(None),
        }
    }

    /// `setText`: the same text keeps the wrapped lines.
    pub fn set_text(&self, text: &str) {
        if *self.text.borrow() == text {
            return;
        }
        *self.text.borrow_mut() = text.to_string();
        *self.cache.borrow_mut() = None;
    }
}

/// `n` repetitions for a JS loop `for (let i = 0; i < n; i++)`.
fn times(n: f64) -> usize {
    if n > 0.0 { n.ceil() as usize } else { 0 }
}

impl Component for Text {
    fn render(&self, width: f64) -> Vec<String> {
        let text = self.text.borrow().clone();
        if let Some((cached, w, lines)) = &*self.cache.borrow()
            && *cached == text
            && *w == width
        {
            return lines.clone();
        }
        // Don't render anything if there's no actual text
        if text.trim_matches(is_js_space).is_empty() {
            *self.cache.borrow_mut() = Some((text, width, Vec::new()));
            return Vec::new();
        }
        let normalized = text.replace('\t', "   ");
        // Reduce margins when necessary so content and padding fit within the available width.
        let padding_x = min(self.padding_x, max(0.0, ((width - 1.0) / 2.0).floor()));
        let content_width = max(1.0, width - padding_x * 2.0);
        let margin = spaces(padding_x).unwrap_or_default();
        let mut result: Vec<String> = Vec::new();
        let empty = spaces(width).unwrap_or_default();
        let empties = vec![empty; times(self.padding_y)];
        result.extend(empties.iter().cloned());
        for line in wrap_text_with_ansi(normalized, content_width).unwrap_or_default() {
            let line = format!("{margin}{line}{margin}");
            let pad = spaces(max(0.0, width - width_of(&line))).unwrap_or_default();
            result.push(line + &pad);
        }
        result.extend(empties);
        *self.cache.borrow_mut() = Some((text, width, result.clone()));
        if result.is_empty() {
            vec![String::new()]
        } else {
            result
        }
    }

    fn invalidate(&self) {
        *self.cache.borrow_mut() = None;
    }
}

/// `TruncatedText`: the first line of a text, cut to the width.
pub struct TruncatedText {
    text: String,
    padding_x: f64,
    padding_y: f64,
}

impl TruncatedText {
    pub fn new(text: &str, padding_x: f64, padding_y: f64) -> TruncatedText {
        TruncatedText {
            text: text.to_string(),
            padding_x,
            padding_y,
        }
    }
}

impl Component for TruncatedText {
    fn render(&self, width: f64) -> Vec<String> {
        let empty = spaces(width).unwrap_or_default();
        let available = max(1.0, width - self.padding_x * 2.0);
        let line = self.text.split('\n').next().unwrap_or("");
        let shown = truncate_to_width(line.to_string(), available, None, None).unwrap_or_default();
        let margin = spaces(self.padding_x).unwrap_or_default();
        let line = format!("{margin}{shown}{margin}");
        let pad = spaces(max(0.0, width - width_of(&line))).unwrap_or_default();
        let mut result = vec![empty.clone(); times(self.padding_y)];
        result.push(line + &pad);
        result.extend(vec![empty; times(self.padding_y)]);
        result
    }
}

/// `Spacer`: empty lines.
pub struct Spacer {
    lines: Cell<f64>,
}

impl Spacer {
    pub fn new(lines: f64) -> Spacer {
        Spacer {
            lines: Cell::new(lines),
        }
    }
}

impl Component for Spacer {
    fn render(&self, _width: f64) -> Vec<String> {
        vec![String::new(); times(self.lines.get())]
    }
}

/// A background function (`(text) => string`).
pub type BgFn = Rc<dyn Fn(&str) -> String>;

/// `Box`: a container that applies padding and a background to all children.
pub struct BgBox {
    children: Rc<Container>,
    padding_x: Cell<f64>,
    padding_y: f64,
    bg: RefCell<Option<BgFn>>,
}

impl BgBox {
    pub fn new(padding_x: f64, padding_y: f64, bg: Option<BgFn>) -> BgBox {
        BgBox {
            children: Container::new(),
            padding_x: Cell::new(padding_x),
            padding_y,
            bg: RefCell::new(bg),
        }
    }

    pub fn add_child(&self, component: ComponentRef) {
        self.children.add_child(component);
    }

    pub fn clear(&self) {
        self.children.clear();
    }

    pub fn set_bg_fn(&self, bg: Option<BgFn>) {
        *self.bg.borrow_mut() = bg;
    }

    pub fn set_padding_x(&self, padding_x: f64) {
        self.padding_x.set(padding_x);
    }

    fn apply_bg(&self, line: &str, width: f64) -> String {
        let padded = format!(
            "{line}{}",
            spaces(max(0.0, width - width_of(line))).unwrap_or_default()
        );
        match &*self.bg.borrow() {
            Some(bg) => bg(&padded),
            None => padded,
        }
    }
}

impl Component for BgBox {
    fn render(&self, width: f64) -> Vec<String> {
        if self.children.is_empty() {
            return Vec::new();
        }
        let padding_x = self.padding_x.get();
        let content_width = max(1.0, width - padding_x * 2.0);
        let left_pad = spaces(padding_x).unwrap_or_default();
        let child_lines = self.children.render(content_width);
        if child_lines.is_empty() {
            return Vec::new();
        }
        let mut result = Vec::new();
        for _ in 0..times(self.padding_y) {
            result.push(self.apply_bg("", width));
        }
        for line in child_lines {
            result.push(self.apply_bg(&format!("{left_pad}{line}"), width));
        }
        for _ in 0..times(self.padding_y) {
            result.push(self.apply_bg("", width));
        }
        result
    }

    fn invalidate(&self) {
        self.children.invalidate();
    }
}

const DEFAULT_FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const DEFAULT_INTERVAL_MS: f64 = 80.0;

type Paint = Box<dyn Fn(&str) -> String>;

struct LoaderState {
    text: Text,
    frames: Vec<&'static str>,
    interval_ms: f64,
    current_frame: Cell<usize>,
    interval: RefCell<Option<Interval>>,
    ui: Option<TuiRef>,
    spinner_color: Paint,
    message_color: Paint,
    message: RefCell<String>,
}

/// `Loader`: a `Text` with a spinner frame before the message, a blank line above it, and a `setInterval` that
/// advances the frame and requests a render.
/// shortcut: only the default indicator (`setIndicator(undefined)`); extensions bring custom frames.
pub struct Loader(Rc<LoaderState>);

impl Loader {
    pub fn new(
        ui: Option<TuiRef>,
        spinner_color: impl Fn(&str) -> String + 'static,
        message_color: impl Fn(&str) -> String + 'static,
        message: &str,
    ) -> Loader {
        let loader = Loader(Rc::new(LoaderState {
            text: Text::new("", 1.0, 0.0),
            frames: DEFAULT_FRAMES.to_vec(),
            interval_ms: DEFAULT_INTERVAL_MS,
            current_frame: Cell::new(0),
            interval: RefCell::new(None),
            ui,
            spinner_color: Box::new(spinner_color),
            message_color: Box::new(message_color),
            message: RefCell::new(message.to_string()),
        }));
        // setIndicator(indicator) in the constructor.
        loader.0.current_frame.set(0);
        loader.start();
        loader
    }

    pub fn start(&self) {
        update_display(&self.0);
        self.restart_animation();
    }

    pub fn stop(&self) {
        if let Some(interval) = self.0.interval.borrow_mut().take() {
            runtime::clear_interval(&interval);
        }
    }

    pub fn set_message(&self, message: &str) {
        *self.0.message.borrow_mut() = message.to_string();
        update_display(&self.0);
    }

    fn restart_animation(&self) {
        self.stop();
        if self.0.frames.len() <= 1 {
            return;
        }
        let weak: Weak<LoaderState> = Rc::downgrade(&self.0);
        let interval = runtime::set_interval(self.0.interval_ms, move || {
            if let Some(s) = weak.upgrade() {
                s.current_frame
                    .set((s.current_frame.get() + 1) % s.frames.len());
                update_display(&s);
            }
        });
        *self.0.interval.borrow_mut() = Some(interval);
    }

    /// `getRenderedIndicator()`.
    pub fn rendered_indicator(&self) -> String {
        rendered_indicator(&self.0)
    }
}

fn rendered_indicator(s: &LoaderState) -> String {
    let frame = s.frames.get(s.current_frame.get()).copied().unwrap_or("");
    (s.spinner_color)(frame)
}

fn update_display(s: &LoaderState) {
    let rendered = rendered_indicator(s);
    let indicator = if rendered.is_empty() {
        String::new()
    } else {
        format!("{rendered} ")
    };
    let message = (s.message_color)(&s.message.borrow());
    s.text.set_text(&format!("{indicator}{message}"));
    if let Some(ui) = &s.ui {
        ui.get().request_render(false);
    }
}

impl Component for Loader {
    fn render(&self, width: f64) -> Vec<String> {
        let mut lines = vec![String::new()];
        lines.extend(self.0.text.render(width));
        lines
    }

    fn invalidate(&self) {
        self.0.text.invalidate();
        update_display(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_pads_and_wraps() {
        let t = Text::new("hello world", 1.0, 0.0);
        assert_eq!(t.render(8.0), [" hello  ", " world  "]);
        assert_eq!(Text::new("  ", 1.0, 1.0).render(4.0), Vec::<String>::new());
        assert_eq!(
            Text::new("a\n\nb", 1.0, 0.0).render(3.0),
            [" a ", "   ", " b "]
        );
        assert_eq!(Spacer::new(2.0).render(5.0), ["", ""]);
    }

    #[test]
    fn truncated_text_keeps_the_first_line() {
        let t = TruncatedText::new("Steering: a long message\nsecond", 1.0, 0.0);
        // The original's output: truncateToWidth resets styles around the ellipsis.
        assert_eq!(t.render(12.0), [" Steerin\x1b[0m...\x1b[0m "]);
        assert_eq!(t.render(30.0), [" Steering: a long message     "]);
        assert_eq!(
            TruncatedText::new("ab", 0.0, 1.0).render(3.0),
            ["   ", "ab ", "   "]
        );
    }

    #[test]
    fn loader_ticks_every_80ms_until_stopped() {
        let loader = Loader::new(None, |s| format!("<{s}>"), str::to_string, "Working");
        assert_eq!(loader.render(20.0), ["", " <⠋> Working        "]);
        runtime::run_for(130);
        assert_eq!(loader.rendered_indicator(), "<⠙>");
        runtime::run_for(80);
        assert_eq!(loader.rendered_indicator(), "<⠹>");
        loader.stop();
        runtime::run_for(100);
        assert_eq!(loader.rendered_indicator(), "<⠹>");
    }
}

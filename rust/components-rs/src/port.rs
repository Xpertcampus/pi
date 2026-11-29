//! The Rust port of pi-tui's leaf components (ADR-015), recorded through `rust/components-wrap/wrap.ts`:
//! `components/text.ts`, `truncated-text.ts`, `spacer.ts`, `box.ts`, `stack.ts`, `v-stack.ts`, `h-stack.ts`,
//! `loader.ts`, `cancellable-loader.ts`, `alt-screen-flash.ts`, `mouse-region.ts`, and from `tui.ts`
//! `Container`, `renderChildLines`, `dispatchMouseToChildLines`, `dispatchMouseEvent` and `compositeTuiLine`.
//! Components live in an arena indexed by the wrapper's node ids. Widths stay `f64`, as in JS. The wrapper's fake
//! clock is a field: time moves only on `advance`.

#![forbid(unsafe_code)]

mod keys;
mod utils;

use serde_json::{Map, Value, json};

use crate::js;
use utils::{
    apply_background_to_line, extract_segments, is_js_space, slice, spaces, truncate_to_width,
    width_of, wrap_text_with_ansi,
};

/// `Number.MAX_SAFE_INTEGER`.
const MAX_SAFE: f64 = ((1u64 << 53) - 1) as f64;
const SEGMENT_RESET: &str = "\x1b[0m\x1b]8;;\x07";
const DEFAULT_FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const DEFAULT_INTERVAL_MS: f64 = 80.0;
const DEFAULT_FLASH_MS: f64 = 1000.0;

/// `(s) => prefix + s + suffix`; `None` is the identity (`String`) or no function.
type Style = Option<(String, String)>;

fn styled(style: &Style, s: &str) -> String {
    match style {
        Some((a, b)) => format!("{a}{s}{b}"),
        None => s.to_string(),
    }
}

/// JS `Math.max` / `Math.min` of two numbers: NaN wins.
fn max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

fn min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

/// How often `for (let i = 0; i < n; i++)` runs.
fn times(n: f64) -> usize {
    if n > 0.0 { n.ceil() as usize } else { 0 }
}

fn defined(v: Option<&Value>) -> Option<&Value> {
    v.filter(|v| !js::is_undefined(v))
}

fn num(v: Option<&Value>) -> Option<f64> {
    defined(v).map(|v| js::as_number(v).unwrap_or(f64::NAN))
}

fn string(v: Option<&Value>) -> Option<String> {
    defined(v).and_then(Value::as_str).map(str::to_string)
}

fn style(v: Option<&Value>) -> Style {
    let a = defined(v)?.as_array()?;
    Some((a.first()?.as_str()?.into(), a.get(1)?.as_str()?.into()))
}

fn truthy(v: Option<&Value>) -> bool {
    match defined(v) {
        None | Some(Value::Null | Value::Bool(false)) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(v) => js::as_number(v).is_none_or(|n| n != 0.0 && !n.is_nan()),
    }
}

/// `ChildLines`: the children and their lines as last rendered. `id` stands for the object's identity.
struct ChildLines {
    id: u64,
    width: f64,
    children: Vec<usize>,
    parts: Vec<Vec<String>>,
}

struct TextState {
    text: String,
    padding_x: f64,
    padding_y: f64,
    bg: Style,
    cache: Option<(String, f64, Vec<String>)>,
}

struct BoxCache {
    child_lines: u64,
    width: f64,
    bg_sample: Option<String>,
    lines: Vec<String>,
}

/// A `StackLayoutEntry`, with `visible` as the smallest viewport width it shows at.
struct Entry {
    component: usize,
    basis: Option<Value>,
    grow: Option<f64>,
    shrink: Option<f64>,
    min_size: Option<f64>,
    max_size: Option<f64>,
    visible: Option<f64>,
}

struct LoaderState {
    text: TextState,
    frames: Vec<String>,
    interval_ms: f64,
    current: usize,
    interval: Option<u64>,
    verbatim: bool,
    spinner: Style,
    message_style: Style,
    message: String,
    cancellable: bool,
    aborted: bool,
}

enum Kind {
    Text(TextState),
    Truncated {
        text: String,
        padding_x: f64,
        padding_y: f64,
    },
    Spacer(f64),
    Box {
        children: Vec<usize>,
        padding_x: f64,
        padding_y: f64,
        bg: Style,
        child_lines: Option<ChildLines>,
        cache: Option<BoxCache>,
    },
    Container {
        children: Vec<usize>,
        child_lines: Option<ChildLines>,
    },
    Stack {
        horizontal: bool,
        children: Vec<usize>,
        entries: Vec<Entry>,
        gap: f64,
        align: String,
    },
    Loader(Box<LoaderState>),
    Flash {
        entries: Vec<(u64, String, u64)>,
        next_id: u64,
    },
    Region {
        child: usize,
        result: Option<Value>,
    },
}

#[derive(Clone, Copy)]
enum Action {
    Tick(usize),
    Expire(usize, u64),
}

struct Timer {
    key: u64,
    seq: u64,
    due: f64,
    every: Option<f64>,
    action: Action,
}

#[derive(Default)]
struct World {
    nodes: Vec<Kind>,
    events: Vec<Vec<Value>>,
    now: f64,
    seq: u64,
    timers: Vec<Timer>,
    child_lines_ids: u64,
}

type R<T> = Result<T, String>;

fn normalize_size(value: Option<f64>, fallback: f64) -> Option<f64> {
    value.map(|v| {
        if v.is_finite() {
            v.floor().max(0.0)
        } else {
            fallback
        }
    })
}

fn text_render(t: &mut TextState, width: f64) -> R<Vec<String>> {
    if let Some((text, w, lines)) = &t.cache
        && *text == t.text
        && *w == width
    {
        return Ok(lines.clone());
    }
    if t.text.trim_matches(is_js_space).is_empty() {
        t.cache = Some((t.text.clone(), width, Vec::new()));
        return Ok(Vec::new());
    }
    let normalized = t.text.replace('\t', "   ");
    let padding_x = min(t.padding_x, max(0.0, ((width - 1.0) / 2.0).floor()));
    let content_width = max(1.0, width - padding_x * 2.0);
    let margin = spaces(padding_x)?;
    let pad = |line: &str| -> R<String> {
        match &t.bg {
            Some(_) => apply_background_to_line(line, width, |s| styled(&t.bg, s)),
            None => Ok(line.to_string() + &spaces(max(0.0, width - width_of(line)))?),
        }
    };
    let mut content = Vec::new();
    for line in wrap_text_with_ansi(normalized, content_width)? {
        content.push(pad(&format!("{margin}{line}{margin}"))?);
    }
    let empty = spaces(width)?;
    let mut empties = Vec::new();
    for _ in 0..times(t.padding_y) {
        empties.push(if t.bg.is_some() {
            pad(&empty)?
        } else {
            empty.clone()
        });
    }
    let mut result = empties.clone();
    result.extend(content);
    result.extend(empties);
    t.cache = Some((t.text.clone(), width, result.clone()));
    Ok(if result.is_empty() {
        vec![String::new()]
    } else {
        result
    })
}

fn set_text(t: &mut TextState, text: String) {
    if text != t.text {
        t.text = text;
        t.cache = None;
    }
}

/// Port of `compositeTuiLine` (`packages/tui/src/tui.ts:482`).
fn composite_tui_line(
    base: &str,
    overlay: &str,
    start: f64,
    overlay_width: f64,
    total: f64,
) -> R<String> {
    // `isImageLine` (terminal-image.ts), shared with terminal-image-rs.
    if base.contains("\x1b_G") || base.contains("\x1b]1337;File=") {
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

fn clamp_size(size: f64, e: &Entry) -> f64 {
    let lo = max(0.0, e.min_size.unwrap_or(0.0).floor());
    let hi = max(lo, e.max_size.unwrap_or(MAX_SAFE).floor());
    max(lo, min(hi, max(0.0, size.floor())))
}

/// `distribute` (`components/stack.ts`).
fn distribute(sizes: &mut [f64], entries: &[&Entry], amount: f64, grow: bool) {
    let weight = |e: &Entry, size: f64| {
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
    entries: &[&Entry],
    intrinsic: &[f64],
    available: Option<f64>,
    gap: f64,
) -> Vec<f64> {
    let mut sizes: Vec<f64> = entries
        .iter()
        .zip(intrinsic)
        .map(|(e, &n)| {
            let basis = e
                .basis
                .as_ref()
                .filter(|b| b.as_str() != Some("auto"))
                .and_then(js::as_number);
            clamp_size(basis.unwrap_or(n), e)
        })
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

impl World {
    fn event(&mut self, e: Vec<Value>) {
        self.events.push(e);
    }

    fn request_render(&mut self) {
        self.event(vec![json!("requestRender")]);
    }

    fn schedule(&mut self, ms: f64, repeat: bool, action: Action) -> u64 {
        // Node's coercion: a delay outside [1, 2^31 - 1] (or NaN) becomes 1 ms.
        let delay = if (1.0..=2_147_483_647.0).contains(&ms) {
            ms
        } else {
            1.0
        };
        self.seq += 1;
        let key = self.seq;
        let every = repeat.then_some(delay);
        let due = self.now + delay;
        self.timers.push(Timer {
            key,
            seq: key,
            due,
            every,
            action,
        });
        key
    }

    fn cancel(&mut self, key: u64) {
        self.timers.retain(|t| t.key != key);
    }

    fn advance(&mut self, ms: f64) -> R<()> {
        let end = self.now + ms;
        loop {
            let next = self
                .timers
                .iter()
                .enumerate()
                .filter(|(_, t)| t.due <= end)
                .min_by(|(_, a), (_, b)| a.due.total_cmp(&b.due).then(a.seq.cmp(&b.seq)))
                .map(|(i, _)| i);
            let Some(i) = next else { break };
            self.now = self.timers[i].due;
            let action = match self.timers[i].every {
                None => self.timers.remove(i).action,
                Some(every) => {
                    self.seq += 1;
                    let t = &mut self.timers[i];
                    t.due = self.now + every;
                    t.seq = self.seq;
                    t.action
                }
            };
            match action {
                Action::Tick(n) => {
                    if let Kind::Loader(l) = &mut self.nodes[n] {
                        l.current = (l.current + 1) % l.frames.len();
                    }
                    self.update_display(n);
                }
                Action::Expire(n, id) => {
                    if let Kind::Flash { entries, .. } = &mut self.nodes[n]
                        && let Some(i) = entries.iter().position(|e| e.0 == id)
                    {
                        entries.remove(i);
                        self.request_render();
                    }
                }
            }
        }
        self.now = max(self.now, end);
        Ok(())
    }

    fn build(&mut self, n: &Value) -> R<usize> {
        let id = self.nodes.len();
        self.nodes.push(Kind::Spacer(0.0));
        let px = |d| num(n.get("paddingX")).unwrap_or(d);
        let py = |d| num(n.get("paddingY")).unwrap_or(d);
        let text = string(n.get("text"));
        let mut kids = Vec::new();
        for k in defined(n.get("children"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            kids.push(self.child(k)?);
        }
        let ty = n.get("type").and_then(Value::as_str).unwrap_or("");
        let kind = match ty {
            "text" => Kind::Text(TextState {
                text: text.unwrap_or_default(),
                padding_x: px(1.0),
                padding_y: py(1.0),
                bg: style(n.get("bg")),
                cache: None,
            }),
            "truncated" => Kind::Truncated {
                text: text.unwrap_or_default(),
                padding_x: px(0.0),
                padding_y: py(0.0),
            },
            "spacer" => Kind::Spacer(num(n.get("lines")).unwrap_or(1.0)),
            "box" => Kind::Box {
                children: kids.into_iter().map(|e| e.component).collect(),
                padding_x: px(1.0),
                padding_y: py(1.0),
                bg: style(n.get("bg")),
                child_lines: None,
                cache: None,
            },
            "container" => Kind::Container {
                children: kids.into_iter().map(|e| e.component).collect(),
                child_lines: None,
            },
            "vstack" | "hstack" => Kind::Stack {
                horizontal: ty == "hstack",
                children: kids.iter().map(|e| e.component).collect(),
                entries: kids,
                gap: normalize_size(num(n.get("gap")), 0.0).unwrap_or(0.0),
                align: string(n.get("align")).unwrap_or_else(|| "stretch".into()),
            },
            "loader" | "cancellable" => {
                let state = LoaderState {
                    text: TextState {
                        text: String::new(),
                        padding_x: 1.0,
                        padding_y: 0.0,
                        bg: None,
                        cache: None,
                    },
                    frames: Vec::new(),
                    interval_ms: DEFAULT_INTERVAL_MS,
                    current: 0,
                    interval: None,
                    verbatim: false,
                    spinner: style(n.get("spinner")),
                    message_style: style(n.get("message")),
                    message: text.unwrap_or_else(|| "Loading...".into()),
                    cancellable: ty == "cancellable",
                    aborted: false,
                };
                self.nodes[id] = Kind::Loader(Box::new(state));
                self.set_indicator(id, defined(n.get("indicator")));
                return Ok(id);
            }
            "flash" => Kind::Flash {
                entries: Vec::new(),
                next_id: 0,
            },
            _ => {
                let child = match defined(n.get("child")) {
                    Some(c) => self.build(c)?,
                    None => self.build(&json!({ "type": "spacer" }))?,
                };
                Kind::Region {
                    child,
                    result: defined(n.get("result")).filter(|r| !r.is_null()).cloned(),
                }
            }
        };
        self.nodes[id] = kind;
        Ok(id)
    }

    /// A stack child (`StackEntry` or a plain component), with `Stack.addChild`'s normalization.
    fn child(&mut self, k: &Value) -> R<Entry> {
        let Some(node) = k.get("entry") else {
            let component = self.build(k)?;
            return Ok(Entry {
                component,
                basis: None,
                grow: None,
                shrink: None,
                min_size: None,
                max_size: None,
                visible: None,
            });
        };
        let component = self.build(node)?;
        Ok(Entry {
            component,
            basis: defined(k.get("basis")).cloned(),
            grow: normalize_size(num(k.get("grow")), 0.0),
            shrink: normalize_size(num(k.get("shrink")), 1.0),
            min_size: normalize_size(num(k.get("minSize")), 0.0),
            max_size: normalize_size(num(k.get("maxSize")), MAX_SAFE),
            visible: num(k.get("visible")),
        })
    }

    fn set_indicator(&mut self, id: usize, indicator: Option<&Value>) {
        if let Kind::Loader(l) = &mut self.nodes[id] {
            l.verbatim = indicator.is_some();
            let frames = indicator
                .and_then(|i| defined(i.get("frames")))
                .and_then(Value::as_array);
            l.frames = match frames {
                Some(f) => f
                    .iter()
                    .map(|s| s.as_str().unwrap_or_default().to_string())
                    .collect(),
                None => DEFAULT_FRAMES.iter().map(|s| s.to_string()).collect(),
            };
            let ms = indicator
                .and_then(|i| num(i.get("intervalMs")))
                .unwrap_or(0.0);
            l.interval_ms = if ms > 0.0 { ms } else { DEFAULT_INTERVAL_MS };
            l.current = 0;
        }
        self.start(id);
    }

    fn start(&mut self, id: usize) {
        self.update_display(id);
        self.stop(id);
        if let Kind::Loader(l) = &self.nodes[id]
            && l.frames.len() > 1
        {
            let ms = l.interval_ms;
            let key = self.schedule(ms, true, Action::Tick(id));
            if let Kind::Loader(l) = &mut self.nodes[id] {
                l.interval = Some(key);
            }
        }
    }

    fn stop(&mut self, id: usize) {
        if let Kind::Loader(l) = &mut self.nodes[id]
            && let Some(key) = l.interval.take()
        {
            self.cancel(key);
        }
    }

    fn update_display(&mut self, id: usize) {
        if let Kind::Loader(l) = &mut self.nodes[id] {
            let frame = l.frames.get(l.current).map_or("", String::as_str);
            let rendered = if l.verbatim {
                frame.to_string()
            } else {
                styled(&l.spinner, frame)
            };
            let indicator = if rendered.is_empty() {
                rendered
            } else {
                rendered + " "
            };
            let text = indicator + &styled(&l.message_style, &l.message);
            set_text(&mut l.text, text);
            self.request_render();
        }
    }

    fn invalidate(&mut self, id: usize) {
        let children = match &mut self.nodes[id] {
            Kind::Text(t) => {
                t.cache = None;
                return;
            }
            Kind::Loader(l) => {
                l.text.cache = None;
                self.update_display(id);
                return;
            }
            Kind::Box {
                children,
                child_lines,
                cache,
                ..
            } => {
                *child_lines = None;
                *cache = None;
                children.clone()
            }
            Kind::Container { children, .. } | Kind::Stack { children, .. } => children.clone(),
            Kind::Region { child, .. } => vec![*child],
            Kind::Truncated { .. } | Kind::Spacer(_) | Kind::Flash { .. } => return,
        };
        for c in children {
            self.invalidate(c);
        }
    }

    /// Port of `renderChildLines` (`tui.ts:393`): `previous` back when nothing changed.
    fn render_child_lines(
        &mut self,
        children: &[usize],
        width: f64,
        previous: Option<ChildLines>,
    ) -> R<ChildLines> {
        let mut parts = Vec::with_capacity(children.len());
        for &c in children {
            parts.push(self.render(c, width)?);
        }
        if let Some(p) = previous
            && p.width == width
            && p.children == children
            && p.parts == parts
        {
            return Ok(p);
        }
        self.child_lines_ids += 1;
        Ok(ChildLines {
            id: self.child_lines_ids,
            width,
            children: children.to_vec(),
            parts,
        })
    }

    fn render(&mut self, id: usize, width: f64) -> R<Vec<String>> {
        match &mut self.nodes[id] {
            Kind::Text(t) => text_render(t, width),
            Kind::Loader(l) => {
                let mut lines = vec![String::new()];
                lines.extend(text_render(&mut l.text, width)?);
                Ok(lines)
            }
            Kind::Truncated {
                text,
                padding_x,
                padding_y,
            } => {
                let (padding_x, padding_y) = (*padding_x, *padding_y);
                let empty = spaces(width)?;
                let available = max(1.0, width - padding_x * 2.0);
                let single = text.split('\n').next().unwrap_or_default().to_string();
                let display = truncate_to_width(single, available, None, None)?;
                let pad = spaces(padding_x)?;
                let line = format!("{pad}{display}{pad}");
                let fill = spaces(max(0.0, width - width_of(&line)))?;
                let mut result = vec![empty.clone(); times(padding_y)];
                result.push(line + &fill);
                result.extend(vec![empty; times(padding_y)]);
                Ok(result)
            }
            Kind::Spacer(lines) => Ok(vec![String::new(); times(*lines)]),
            Kind::Flash { entries, .. } => entries
                .iter()
                .map(|(_, m, _)| {
                    Ok(format!(
                        "\x1b[7m{}\x1b[27m",
                        truncate_to_width(format!(" {m} "), width, Some(String::new()), None)?
                    ))
                })
                .collect(),
            Kind::Region { child, .. } => {
                let child = *child;
                self.render(child, width)
            }
            Kind::Container {
                children,
                child_lines,
            } => {
                let (children, previous) = (children.clone(), child_lines.take());
                let layout = self.render_child_lines(&children, width, previous)?;
                let lines = layout.parts.concat();
                if let Kind::Container { child_lines, .. } = &mut self.nodes[id] {
                    *child_lines = Some(layout);
                }
                Ok(lines)
            }
            Kind::Box {
                children,
                padding_x,
                padding_y,
                child_lines,
                ..
            } => {
                if children.is_empty() {
                    return Ok(Vec::new());
                }
                let (children, px, py, previous) =
                    (children.clone(), *padding_x, *padding_y, child_lines.take());
                let content_width = max(1.0, width - px * 2.0);
                let left = spaces(px)?;
                let layout = self.render_child_lines(&children, content_width, previous)?;
                let Kind::Box {
                    bg,
                    child_lines,
                    cache,
                    ..
                } = &mut self.nodes[id]
                else {
                    return Ok(Vec::new());
                };
                let (layout_id, lines) = (layout.id, layout.parts.concat());
                *child_lines = Some(layout);
                if lines.is_empty() {
                    return Ok(Vec::new());
                }
                let bg_sample = bg.as_ref().map(|_| styled(bg, "test"));
                if let Some(c) = cache
                    && c.child_lines == layout_id
                    && c.width == width
                    && c.bg_sample == bg_sample
                {
                    return Ok(c.lines.clone());
                }
                let apply = |line: &str| -> R<String> {
                    let padded = line.to_string() + &spaces(max(0.0, width - width_of(line)))?;
                    Ok(if bg.is_some() {
                        styled(bg, &padded)
                    } else {
                        padded
                    })
                };
                let mut result = Vec::new();
                for _ in 0..times(py) {
                    result.push(apply("")?);
                }
                for line in &lines {
                    result.push(apply(&format!("{left}{line}"))?);
                }
                for _ in 0..times(py) {
                    result.push(apply("")?);
                }
                *cache = Some(BoxCache {
                    child_lines: layout_id,
                    width,
                    bg_sample,
                    lines: result.clone(),
                });
                Ok(result)
            }
            Kind::Stack {
                horizontal,
                entries,
                gap,
                align,
                ..
            } => {
                let (horizontal, gap, align) = (*horizontal, *gap, align.clone());
                let safe = max(1.0, width);
                let visible: Vec<usize> = (0..entries.len())
                    .filter(|&i| entries[i].visible.is_none_or(|w| safe >= w))
                    .collect();
                let comps: Vec<usize> = visible.iter().map(|&i| entries[i].component).collect();
                if horizontal {
                    self.render_hstack(id, &visible, &comps, safe, gap, &align)
                } else {
                    let mut rendered = Vec::new();
                    for &c in &comps {
                        rendered.push(self.render(c, safe)?);
                    }
                    let lens: Vec<f64> = rendered.iter().map(|l| l.len() as f64).collect();
                    let sizes = self.allocate(id, &visible, &lens, None, gap);
                    let mut lines = Vec::new();
                    for (index, child) in rendered.into_iter().enumerate() {
                        if index > 0 {
                            lines.extend(vec![String::new(); times(gap)]);
                        }
                        let size = times(sizes[index]);
                        let n = child.len().min(size);
                        lines.extend(child.into_iter().take(size));
                        lines.extend(vec![String::new(); size.saturating_sub(n)]);
                    }
                    Ok(lines)
                }
            }
        }
    }

    fn allocate(
        &self,
        id: usize,
        visible: &[usize],
        intrinsic: &[f64],
        available: Option<f64>,
        gap: f64,
    ) -> Vec<f64> {
        let Kind::Stack { entries, .. } = &self.nodes[id] else {
            return Vec::new();
        };
        let entries: Vec<&Entry> = visible.iter().map(|&i| &entries[i]).collect();
        allocate_stack_sizes(&entries, intrinsic, available, gap)
    }

    fn render_hstack(
        &mut self,
        id: usize,
        visible: &[usize],
        comps: &[usize],
        safe: f64,
        gap: f64,
        align: &str,
    ) -> R<Vec<String>> {
        if comps.is_empty() {
            return Ok(Vec::new());
        }
        let mut intrinsic = Vec::new();
        for &c in comps {
            intrinsic.push(
                self.render(c, safe)?
                    .iter()
                    .fold(0.0, |m, l| max(m, width_of(l))),
            );
        }
        let widths = self.allocate(id, visible, &intrinsic, Some(safe), gap);
        let mut rendered = Vec::new();
        for (&c, &w) in comps.iter().zip(&widths) {
            rendered.push(if w == 0.0 {
                Vec::new()
            } else {
                self.render(c, w)?
            });
        }
        let height = rendered.iter().map(Vec::len).max().unwrap_or(0);
        let mut result = vec![String::new(); height];
        let mut x = 0.0;
        for (lines, &child_width) in rendered.iter().zip(&widths) {
            let offset = match align {
                "center" => (height - lines.len()) / 2,
                "end" => height - lines.len(),
                _ => 0,
            };
            for (row, line) in lines.iter().enumerate() {
                let target = row + offset;
                result[target] = composite_tui_line(&result[target], line, x, child_width, safe)?;
            }
            x += child_width + gap;
        }
        Ok(result)
    }

    /// Port of `dispatchMouseEvent` (`tui.ts:86`).
    fn dispatch(&mut self, id: usize, event: Map<String, Value>) -> R<Option<Map<String, Value>>> {
        let Some(result) = self.handle_mouse(id, event.clone())? else {
            return Ok(None);
        };
        // A forwarded result keeps its target: none of these components handles keys itself.
        if result.contains_key("target") {
            return Ok(Some(result));
        }
        let (handled, capture, focus) = (
            result.get("handled"),
            result.get("capture"),
            result.get("focus"),
        );
        if !truthy(handled) && !truthy(capture) && !truthy(focus) {
            return Ok(None);
        }
        let focus = truthy(focus);
        let mut out = result;
        out.insert("handled".into(), Value::Bool(true));
        if focus {
            out.insert("focusTarget".into(), json!(id));
        }
        let field = |k: &str| num(event.get(k)).unwrap_or(f64::NAN);
        let copy = |k: &str| defined(event.get(k)).cloned().unwrap_or_else(js::undefined);
        out.insert(
            "target".into(),
            json!({
                "component": id,
                "originX": js::number(field("screenX") - field("x")),
                "originY": js::number(field("screenY") - field("y")),
                "width": copy("width"),
                "height": copy("height"),
            }),
        );
        Ok(Some(out))
    }

    /// Port of `dispatchMouseToChildLines` (`tui.ts:416`).
    fn dispatch_to_child_lines(
        &mut self,
        layout: &ChildLines,
        event: Map<String, Value>,
    ) -> R<Option<Map<String, Value>>> {
        let y = num(event.get("y")).unwrap_or(f64::NAN);
        let mut child_y = 0.0;
        for (&child, part) in layout.children.iter().zip(&layout.parts) {
            let h = part.len() as f64;
            if y >= child_y && y < child_y + h {
                let mut e = event;
                e.insert("y".into(), js::number(y - child_y));
                e.insert("height".into(), js::number(h));
                return self.dispatch(child, e);
            }
            child_y += h;
        }
        Ok(None)
    }

    fn handle_mouse(
        &mut self,
        id: usize,
        mut event: Map<String, Value>,
    ) -> R<Option<Map<String, Value>>> {
        let field = |e: &Map<String, Value>, k: &str| num(e.get(k)).unwrap_or(f64::NAN);
        match &mut self.nodes[id] {
            Kind::Region { child, result } => {
                let (child, result) = (*child, result.clone());
                if let Some(r) = self.dispatch(child, event.clone())? {
                    return Ok(Some(r));
                }
                self.event(vec![json!("region"), json!(id), Value::Object(event)]);
                Ok(result.and_then(|r| r.as_object().cloned()))
            }
            Kind::Box {
                children,
                padding_x,
                padding_y,
                child_lines,
                ..
            } => {
                let content_width = max(1.0, field(&event, "width") - *padding_x * 2.0);
                let content_y = field(&event, "y") - *padding_y;
                let content_x = field(&event, "x") - *padding_x;
                if content_y < 0.0 || content_x < 0.0 || content_x >= content_width {
                    return Ok(None);
                }
                let layout = match child_lines.as_ref().filter(|l| l.width == content_width) {
                    Some(l) => ChildLines {
                        id: l.id,
                        width: l.width,
                        children: l.children.clone(),
                        parts: l.parts.clone(),
                    },
                    None => {
                        let children = children.clone();
                        self.render_child_lines(&children, content_width, None)?
                    }
                };
                event.insert("x".into(), js::number(content_x));
                event.insert("y".into(), js::number(content_y));
                event.insert("width".into(), js::number(content_width));
                self.dispatch_to_child_lines(&layout, event)
            }
            Kind::Container { .. } | Kind::Stack { .. } => {
                let (y, width) = (field(&event, "y"), field(&event, "width"));
                if y < 0.0 || y >= field(&event, "height") {
                    return Ok(None);
                }
                let (children, cached) = match &self.nodes[id] {
                    Kind::Container {
                        children,
                        child_lines,
                    } => (
                        children.clone(),
                        child_lines
                            .as_ref()
                            .filter(|l| l.width == width)
                            .map(|l| (l.children.clone(), l.parts.clone())),
                    ),
                    // Stacks override `render`, so `Container.childLines` is never set.
                    Kind::Stack { children, .. } => (children.clone(), None),
                    _ => return Ok(None),
                };
                let layout = match cached {
                    Some((children, parts)) => ChildLines {
                        id: 0,
                        width,
                        children,
                        parts,
                    },
                    None => self.render_child_lines(&children, width, None)?,
                };
                self.dispatch_to_child_lines(&layout, event)
            }
            _ => Ok(None),
        }
    }

    fn layout(&self, id: usize) -> Value {
        let Kind::Stack {
            horizontal,
            entries,
            gap,
            align,
            ..
        } = &self.nodes[id]
        else {
            return Value::Null;
        };
        let entries: Vec<Value> = entries
            .iter()
            .map(|e| {
                let mut m = Map::new();
                m.insert("component".into(), json!(e.component));
                if let Some(b) = &e.basis {
                    m.insert("basis".into(), b.clone());
                }
                for (k, v) in [
                    ("grow", e.grow),
                    ("shrink", e.shrink),
                    ("minSize", e.min_size),
                    ("maxSize", e.max_size),
                ] {
                    if let Some(v) = v {
                        m.insert(k.into(), js::number(v));
                    }
                }
                if e.visible.is_some() {
                    m.insert("visible".into(), Value::Bool(true));
                }
                Value::Object(m)
            })
            .collect();
        json!({
            "type": if *horizontal { "hstack" } else { "vstack" },
            "entries": entries,
            "gap": js::number(*gap),
            "align": align,
        })
    }

    fn op(&mut self, o: &Value) -> R<()> {
        let id = num(o.get("id")).map_or(0, |n| n as usize);
        if id >= self.nodes.len() {
            return Err("TypeError: Cannot read properties of undefined".into());
        }
        let n = num(o.get("n")).unwrap_or(f64::NAN);
        let text = || string(o.get("text")).unwrap_or_default();
        match o.get("op").and_then(Value::as_str).unwrap_or("") {
            "render" => {
                let lines = self.render(id, num(o.get("width")).unwrap_or(f64::NAN))?;
                self.event(vec![json!("render"), json!(lines)]);
            }
            "setText" => match &mut self.nodes[id] {
                Kind::Text(t) => set_text(t, text()),
                Kind::Loader(l) => set_text(&mut l.text, text()),
                _ => {}
            },
            "setBg" => match &mut self.nodes[id] {
                Kind::Box { bg, .. } => *bg = style(o.get("style")),
                Kind::Text(t) => {
                    t.bg = style(o.get("style"));
                    t.cache = None;
                }
                Kind::Loader(l) => {
                    l.text.bg = style(o.get("style"));
                    l.text.cache = None;
                }
                _ => {}
            },
            "setPaddingX" => match &mut self.nodes[id] {
                Kind::Text(t) => {
                    t.padding_x = n;
                    self.invalidate(id);
                }
                Kind::Loader(l) => {
                    l.text.padding_x = n;
                    self.invalidate(id);
                }
                Kind::Box {
                    padding_x,
                    child_lines,
                    cache,
                    ..
                } => {
                    *padding_x = n;
                    *child_lines = None;
                    *cache = None;
                }
                _ => {}
            },
            "setLines" => {
                if let Kind::Spacer(lines) = &mut self.nodes[id] {
                    *lines = n;
                }
            }
            "invalidate" => self.invalidate(id),
            "add" => {
                let k = o.get("child").cloned().unwrap_or(Value::Null);
                let entry = self.child(&k)?;
                match &mut self.nodes[id] {
                    Kind::Box {
                        children,
                        child_lines,
                        cache,
                        ..
                    } => {
                        children.push(entry.component);
                        *child_lines = None;
                        *cache = None;
                    }
                    Kind::Container { children, .. } => children.push(entry.component),
                    Kind::Stack {
                        children, entries, ..
                    } => {
                        children.push(entry.component);
                        entries.push(entry);
                    }
                    _ => {}
                }
            }
            "remove" => {
                let target = num(o.get("target")).map_or(usize::MAX, |n| n as usize);
                match &mut self.nodes[id] {
                    Kind::Box {
                        children,
                        child_lines,
                        cache,
                        ..
                    } => {
                        if let Some(i) = children.iter().position(|&c| c == target) {
                            children.remove(i);
                            *child_lines = None;
                            *cache = None;
                        }
                    }
                    Kind::Container { children, .. } => children.retain(|&c| c != target),
                    Kind::Stack {
                        children, entries, ..
                    } => {
                        children.retain(|&c| c != target);
                        entries.retain(|e| e.component != target);
                    }
                    _ => {}
                }
            }
            "clear" => match &mut self.nodes[id] {
                Kind::Box {
                    children,
                    child_lines,
                    cache,
                    ..
                } => {
                    children.clear();
                    *child_lines = None;
                    *cache = None;
                }
                Kind::Container { children, .. } => children.clear(),
                Kind::Stack {
                    children, entries, ..
                } => {
                    children.clear();
                    entries.clear();
                }
                _ => {}
            },
            "start" => self.start(id),
            "stop" | "dispose" if matches!(self.nodes[id], Kind::Loader(_)) => self.stop(id),
            "setMessage" => {
                if let Kind::Loader(l) = &mut self.nodes[id] {
                    l.message = text();
                }
                self.update_display(id);
            }
            "setIndicator" => {
                let indicator = defined(o.get("indicator"))
                    .filter(|i| !i.is_null())
                    .cloned();
                self.set_indicator(id, indicator.as_ref());
            }
            "input" => {
                let mut aborted = false;
                if let Kind::Loader(l) = &mut self.nodes[id] {
                    if l.cancellable && keys::is_cancel(&text()) {
                        l.aborted = true;
                        self.event(vec![json!("abort")]);
                    }
                    if let Kind::Loader(l) = &self.nodes[id] {
                        aborted = l.aborted;
                    }
                }
                self.event(vec![json!("aborted"), json!(aborted), json!(aborted)]);
            }
            "dispose" => {
                if let Kind::Flash { entries, .. } = &mut self.nodes[id] {
                    let keys: Vec<u64> = entries.drain(..).map(|e| e.2).collect();
                    for key in keys {
                        self.cancel(key);
                    }
                }
            }
            "flash" => {
                let ms = num(o.get("ms")).unwrap_or(DEFAULT_FLASH_MS);
                let Kind::Flash { next_id, .. } = &mut self.nodes[id] else {
                    return Ok(());
                };
                let flash_id = *next_id;
                *next_id += 1;
                let key = self.schedule(max(0.0, ms), false, Action::Expire(id, flash_id));
                if let Kind::Flash { entries, .. } = &mut self.nodes[id] {
                    entries.push((flash_id, text(), key));
                }
                self.request_render();
            }
            "mouse" => {
                let event = o
                    .get("event")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let result = self.dispatch(id, event)?;
                self.event(vec![
                    json!("mouse"),
                    result.map_or(Value::Null, Value::Object),
                ]);
            }
            "layout" => {
                let layout = self.layout(id);
                self.event(vec![json!("layout"), layout]);
            }
            "advance" => self.advance(num(o.get("ms")).unwrap_or(f64::NAN))?,
            _ => {}
        }
        Ok(())
    }
}

/// Port of `components` (`rust/components-wrap/wrap.ts:121`).
pub fn components(
    tree: serde_json::Value,
    ops: Vec<serde_json::Value>,
) -> Result<Vec<Vec<serde_json::Value>>, String> {
    let mut world = World::default();
    world.build(&tree)?;
    for o in &ops {
        world.op(o)?;
    }
    Ok(world.events)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(tree: Value, ops: Value) -> Vec<Vec<Value>> {
        let ops = ops.as_array().cloned().unwrap_or_default();
        components(tree, ops).unwrap_or_else(|e| unreachable!("{e}"))
    }

    #[test]
    fn text_pads_and_wraps() {
        let out = run(
            json!({"type": "text", "text": "hello world"}),
            json!([{"op": "render", "width": 8}]),
        );
        assert_eq!(
            out[0][1],
            json!(["        ", " hello  ", " world  ", "        "])
        );
        let blank = run(
            json!({"type": "text", "text": " \t"}),
            json!([{"op": "render", "width": 8}]),
        );
        assert_eq!(blank[0][1], json!([]));
    }

    #[test]
    fn stack_sizes_grow_and_shrink() {
        let e = |grow, shrink, min_size| Entry {
            component: 0,
            basis: None,
            grow: Some(grow),
            shrink: Some(shrink),
            min_size: Some(min_size),
            max_size: None,
            visible: None,
        };
        let (a, b) = (e(1.0, 1.0, 0.0), e(2.0, 3.0, 4.0));
        assert_eq!(
            allocate_stack_sizes(&[&a, &b], &[2.0, 2.0], Some(10.0), 1.0),
            vec![4.0, 5.0]
        );
        assert_eq!(
            allocate_stack_sizes(&[&a, &b], &[10.0, 10.0], Some(9.0), 1.0),
            vec![4.0, 4.0]
        );
        assert_eq!(
            allocate_stack_sizes(&[&a, &b], &[3.0, 1.0], None, 1.0),
            vec![3.0, 4.0]
        );
    }

    #[test]
    fn loader_ticks_and_cancel_keys() {
        let out = run(
            json!({"type": "cancellable", "text": "go"}),
            json!([{"op": "advance", "ms": 80}, {"op": "render", "width": 10}, {"op": "input", "text": "\u{1b}[99;5u"}]),
        );
        assert_eq!(out[2], vec![json!("render"), json!(["", " ⠙ go     "])]);
        assert_eq!(out[3], vec![json!("abort")]);
        assert!(keys::is_cancel("\x1b") && keys::is_cancel("\x03") && !keys::is_cancel("c"));
    }
}

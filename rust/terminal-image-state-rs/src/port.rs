//! The Rust port of the stateful parts of `packages/tui/src/terminal-image.ts` (capability detection, its cache
//! and overrides, cell dimensions, image ids, the Kitty image registry, `renderImage`, `imageFallback`) and of the
//! `Image` component (`packages/tui/src/components/image.ts`), recorded through `rust/terminal-image-wrap/wrap.ts`
//! (ADR-015). The modules' state is one `State` per call, as the wrapper loads both modules fresh per call; the
//! environment, platform, tmux probe answer and `Math.random` values come from the call's setup.
//!
//! Strings are walked by UTF-8 byte offsets: every byte looked at is ASCII, so they cut where the source's UTF-16
//! offsets do; only `transmissionBytes` is counted in UTF-16 units.

#![forbid(unsafe_code)]

use std::borrow::Cow;
use std::collections::VecDeque;

use icu_properties::props::{DefaultIgnorableCodePoint, GeneralCategory, GeneralCategoryGroup};
use icu_properties::{CodePointMapData, CodePointSetData};
use serde_json::{Map, Value, json};
use unicode_segmentation::UnicodeSegmentation;

use crate::{js, utf16};

const KITTY_PREFIX: &str = "\x1b_G";
// recorded-literal: the original spells it "\x1b]1337;File=" (terminal-image.ts:220); gate reads `\x1b` as text
const ITERM2_PREFIX: &str = "\x1b]1337;File=";
/// The `HOME` the wrapper gives `os.homedir()` when the env map has none.
const DEFAULT_HOME: &str = "/home/pi";
const KITTY_PLACEMENT_CONTROL_KEYS: [&str; 17] = [
    "i", "p", "x", "y", "w", "h", "X", "Y", "c", "r", "C", "U", "z", "P", "Q", "H", "V",
];

fn undefined_or(v: Option<&Value>) -> Value {
    v.cloned().unwrap_or_else(js::undefined)
}

/// JS `a ?? b` on a property read.
fn nullish(v: Option<&Value>) -> Option<&Value> {
    v.filter(|v| !v.is_null())
}

/// JS `===` (objects are never equal: each op carries its own).
fn strict_eq(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => match (js::as_number(a), js::as_number(b)) {
            (Some(x), Some(y)) => x == y,
            (None, None) => !a.is_object() && !a.is_array() && a == b,
            _ => false,
        },
        _ => false,
    }
}

fn is_str(v: Option<&Value>, s: &str) -> bool {
    v.and_then(Value::as_str) == Some(s)
}

fn str_or_undefined(v: Option<&Value>) -> String {
    to_js_string(v)
}

/// The first `,`-separated control `key=<digits>` (`/(?:^|,)key=(\d+)(?:,|$)/`), parsed.
fn control_number(controls: &str, key: &str) -> Option<f64> {
    controls.split(',').find_map(|c| {
        let digits = c.strip_prefix(key)?.strip_prefix('=')?;
        (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| digits.parse().ok())
            .flatten()
    })
}

/// `/\x1b_G([^;]*);/.exec(line)`: the byte offsets of the match and of its `;`.
fn kitty_controls(line: &str) -> Option<(usize, usize)> {
    let start = line.find(KITTY_PREFIX)?;
    let semi = line[start + 3..].find(';')? + start + 3;
    Some((start, semi))
}

fn explicit_rows(controls: &str) -> Option<f64> {
    control_number(controls, "r").filter(|&r| r > 0.0)
}

/// Node's `pathToFileURL(path).href` for an absolute POSIX path.
fn file_url(path: &str) -> String {
    let mut segments: Vec<&str> = Vec::new();
    for s in path.split('/') {
        match s {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            s => segments.push(s),
        }
    }
    let mut resolved = format!("/{}", segments.join("/"));
    if path.ends_with('/') && !resolved.ends_with('/') {
        resolved.push('/');
    }
    let mut out = String::from("file://");
    for b in resolved.bytes() {
        if b <= 0x20 || b >= 0x7f || b"\"#%<>?[\\]^`{|}~".contains(&b) {
            out += &format!("%{b:02X}");
        } else {
            out.push(char::from(b));
        }
    }
    out
}

/// What the tmux branch asks: the probe (`execSync`), a constant, or the wrapper's logged callback.
enum Forwards {
    Probe,
    Const(Value),
    Logged(Value),
}

struct Image {
    data: String,
    mime: Value,
    theme: (String, String),
    options: Value,
    dims: Value,
    image_id: Option<Value>,
    png: Option<String>,
    cache: Option<(Vec<Value>, f64)>,
}

struct Registered {
    key: Value,
    meta: Map<String, Value>,
}

struct State {
    env: Map<String, Value>,
    platform: Option<Value>,
    tmux: Option<String>,
    random: VecDeque<f64>,
    home: String,
    events: Vec<Value>,
    cached: Value,
    overrides: Map<String, Value>,
    cell: Value,
    registry: Vec<Registered>,
    generation: f64,
    max_rows: f64,
    transcoder: Option<Map<String, Value>>,
    png_cache: Vec<(String, Option<String>)>,
    images: Vec<Image>,
}

impl State {
    fn env(&self, key: &str) -> Option<&Value> {
        self.env.get(key).filter(|v| !js::is_undefined(v))
    }

    /// `process.env.KEY?.toLowerCase()`; `None` is `undefined`.
    fn env_lower(&self, key: &str) -> Result<Option<String>, String> {
        match nullish(self.env(key)) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.to_lowercase())),
            Some(_) => Err(format!(
                "TypeError: process.env.{key}?.toLowerCase is not a function"
            )),
        }
    }

    fn env_bool(&self, key: &str) -> Option<bool> {
        match self.env(key).and_then(Value::as_str) {
            Some("1") => Some(true),
            Some("0") => Some(false),
            _ => None,
        }
    }

    fn forwards(&mut self, cb: &Forwards) -> Value {
        match cb {
            Forwards::Probe => {
                self.events.push(json!(["probe"]));
                Value::Bool(self.tmux.as_deref().is_some_and(|s| {
                    s.split(',')
                        .any(|f| f.trim_matches(is_js_space) == "hyperlinks")
                }))
            }
            Forwards::Const(v) => v.clone(),
            Forwards::Logged(v) => {
                self.events.push(json!(["forwards"]));
                v.clone()
            }
        }
    }

    /// `detectCapabilitiesFromEnvironment`: `(images, trueColor, hyperlinks)`.
    fn detect_from_env(&mut self, cb: &Forwards) -> Result<(Value, bool, Value), String> {
        let tp = self.env_lower("TERM_PROGRAM")?.unwrap_or_default();
        let emulator = self.env_lower("TERMINAL_EMULATOR")?.unwrap_or_default();
        let term = self.env_lower("TERM")?.unwrap_or_default();
        let color_term = self.env_lower("COLORTERM")?.unwrap_or_default();
        let hint = color_term == "truecolor" || color_term == "24bit" || term.ends_with("-direct");
        if truthy(self.env("TMUX")) || term.starts_with("tmux") {
            return Ok((Value::Null, hint, self.forwards(cb)));
        }
        let on = |key: &str| truthy(self.env(key));
        let (kitty, iterm2) = (json!("kitty"), json!("iterm2"));
        let all = (kitty.clone(), true, Value::Bool(true));
        Ok(if term.starts_with("screen") {
            (Value::Null, hint, Value::Bool(false))
        } else if tp == "herdr" {
            (kitty, hint, Value::Bool(true))
        } else if tp == "rex"
            || (tp == "orca" && is_str(self.env("ORCA_IMAGE_PROTOCOL"), "kitty"))
            || on("KITTY_WINDOW_ID")
            || tp == "kitty"
            || tp == "ghostty"
            || term.contains("ghostty")
            || on("GHOSTTY_RESOURCES_DIR")
            || on("WEZTERM_PANE")
            || tp == "wezterm"
            || tp == "warpterminal"
            || on("WARP_SESSION_ID")
            || on("WARP_TERMINAL_SESSION_UUID")
        {
            all
        } else if on("ITERM_SESSION_ID") || tp == "iterm.app" {
            (iterm2, true, Value::Bool(true))
        } else if on("WT_SESSION")
            || tp == "alacritty"
            || term.starts_with("alacritty")
            || on("ALACRITTY_WINDOW_ID")
            || tp == "vscode"
            || tp == "zed"
        {
            (Value::Null, true, Value::Bool(true))
        } else if emulator == "jetbrains-jediterm" || is_str(self.platform.as_ref(), "win32") {
            (Value::Null, true, Value::Bool(false))
        } else {
            (Value::Null, hint, Value::Bool(false))
        })
    }

    /// Port of `detectCapabilities`.
    fn detect(&mut self, cb: Forwards) -> Result<Map<String, Value>, String> {
        let hyperlinks = self.env_bool("PI_HYPERLINKS");
        let cb = hyperlinks.map_or(cb, |h| Forwards::Const(Value::Bool(h)));
        let (images, true_color, detected_links) = self.detect_from_env(&cb)?;
        let mut caps = Map::new();
        caps.insert("images".into(), images);
        caps.insert("trueColor".into(), Value::Bool(true_color));
        caps.insert("hyperlinks".into(), detected_links);
        match self.env_lower("PI_IMAGE_PROTOCOL")?.as_deref() {
            Some(p @ ("kitty" | "iterm2")) => {
                caps.insert("images".into(), json!(p));
            }
            Some("none" | "0") => {
                caps.insert("images".into(), Value::Null);
            }
            _ => {}
        }
        if let Some(t) = self.env_bool("PI_TRUE_COLOR") {
            caps.insert("trueColor".into(), Value::Bool(t));
        }
        if let Some(h) = hyperlinks {
            caps.insert("hyperlinks".into(), Value::Bool(h));
        }
        Ok(caps)
    }

    /// Port of `getCapabilities`.
    fn capabilities(&mut self) -> Result<Value, String> {
        if !truthy(Some(&self.cached)) {
            let cb = match self
                .overrides
                .get("hyperlinks")
                .filter(|v| !js::is_undefined(v))
            {
                None => Forwards::Probe,
                Some(h) => Forwards::Const(h.clone()),
            };
            let mut caps = self.detect(cb)?;
            for (k, v) in &self.overrides {
                caps.insert(k.clone(), v.clone());
            }
            self.cached = Value::Object(caps);
        }
        Ok(self.cached.clone())
    }

    fn set_overrides(&mut self, overrides: &Value) -> Result<(), String> {
        let unchanged =
            ["images", "trueColor", "hyperlinks"]
                .iter()
                .try_fold(true, |same, k| {
                    let current = self.overrides.get(*k).filter(|v| !js::is_undefined(v));
                    Ok::<_, String>(same && strict_eq(current, prop(overrides, k)?))
                })?;
        if !unchanged {
            self.overrides = overrides.as_object().cloned().unwrap_or_default();
            self.cached = Value::Null;
        }
        Ok(())
    }

    fn allocate_image_id(&mut self) -> f64 {
        (self.random.pop_front().unwrap_or(0.0) * f64::from(0x7fff_ffff)).floor() + 1.0
    }

    /// Port of `registerKittyImageMetadata`.
    fn register(&mut self, metadata: &Value) -> Result<(), String> {
        self.generation += 1.0;
        self.max_rows = js_max(self.max_rows, to_number(prop(metadata, "rows")?));
        let key = undefined_or(prop(metadata, "imageId")?);
        self.registry.retain(|r| !same_value_zero(&r.key, &key));
        let mut meta = metadata.as_object().cloned().unwrap_or_default();
        meta.insert("transmissionGeneration".into(), js::number(self.generation));
        self.registry.push(Registered { key, meta });
        if self.registry.len() > 1000 {
            self.registry.remove(0);
        }
        Ok(())
    }

    fn lookup(&self, controls: &str) -> Option<&Map<String, Value>> {
        let id = control_number(controls, "i")?;
        self.registry
            .iter()
            .find(|r| js::as_number(&r.key) == Some(id))
            .map(|r| &r.meta)
    }

    fn lookup_line(&self, line: &str) -> Option<&Map<String, Value>> {
        let (start, semi) = kitty_controls(line)?;
        self.lookup(&line[start + 3..semi])
    }

    /// Port of `getKittyImageMetadata`.
    fn metadata(&self, line: &str) -> Value {
        self.lookup_line(line).map_or_else(js::undefined, |m| {
            let field = |k: &str| undefined_or(m.get(k).filter(|v| !js::is_undefined(v)));
            json!({
                "imageId": field("imageId"),
                "columns": field("columns"),
                "rows": field("rows"),
                "widthPx": field("widthPx"),
                "heightPx": field("heightPx"),
            })
        })
    }

    /// Port of `getKittyImagePlacementRows`.
    fn placement_rows(&self, line: &str) -> Value {
        let Some((start, semi)) = kitty_controls(line) else {
            return js::undefined();
        };
        let controls = &line[start + 3..semi];
        if let Some(rows) = explicit_rows(controls) {
            return js::number(rows);
        }
        undefined_or(self.lookup(controls).and_then(|m| field(m, "rows")))
    }

    /// Port of `getKittyImagePlacement`.
    fn placement(&self, line: &str) -> Value {
        let Some((start, semi)) = kitty_controls(line) else {
            return js::undefined();
        };
        let controls = &line[start + 3..semi];
        let Some(meta) = self.lookup(controls) else {
            return js::undefined();
        };
        let (mut command, mut command_controls) = (start, controls);
        let end = loop {
            let Some(t) = line[command + 3..].find("\x1b\\") else {
                return js::undefined();
            };
            let end = command + 3 + t + 2;
            if !command_controls.split(',').any(|c| c == "m=1") {
                break end;
            }
            command = end;
            if !line[command..].starts_with(KITTY_PREFIX) {
                return js::undefined();
            }
            let Some(c) = line[command + 3..].find(';') else {
                return js::undefined();
            };
            command_controls = &line[command + 3..command + 3 + c];
        };
        let kept: Vec<&str> = controls
            .split(',')
            .filter(|c| KITTY_PLACEMENT_CONTROL_KEYS.contains(&c.split('=').next().unwrap_or("")))
            .collect();
        let sequence = format!("\x1b_Ga=p,q=2,{}\x1b\\", kept.join(","));
        let replacement = format!("{}{sequence}{}", &line[..start], &line[end..]);
        let rows =
            explicit_rows(controls).map_or_else(|| undefined_or(field(meta, "rows")), js::number);
        json!({
            "imageId": undefined_or(field(meta, "imageId")),
            "transmissionGeneration": undefined_or(field(meta, "transmissionGeneration")),
            "transmissionBytes": js::number(utf16::utf16_offset(&line[start..], end - start) as f64),
            "estimatedDecodedBytes": js::number(to_number(field(meta, "widthPx")) * to_number(field(meta, "heightPx")) * 4.0),
            "rows": rows,
            "sequence": sequence,
            "replacementLine": replacement,
        })
    }

    /// Port of `cropKittyImageLine`.
    fn crop(&self, line: String, hidden: f64, visible: f64) -> String {
        let (Some(meta), Some((start, semi))) = (self.lookup_line(&line), kitty_controls(&line))
        else {
            return line;
        };
        let rows_value = field(meta, "rows");
        let rows = to_number(rows_value);
        if hidden < 0.0 || hidden >= rows || visible <= 0.0 {
            return line;
        }
        let cropped = js_min(visible, rows - hidden);
        if hidden == 0.0 && rows_value.and_then(js::as_number) == Some(cropped) {
            return line;
        }
        let height = to_number(field(meta, "heightPx"));
        let source_y = (height * hidden / rows).floor();
        let source_end = (height * (hidden + cropped) / rows).ceil();
        let source_height = js_max(1.0, js_min(height, source_end) - source_y);
        let mut controls: Vec<String> = line[start + 3..semi]
            .split(',')
            .filter(|c| !matches!(c.as_bytes(), [b'y' | b'h' | b'r', b'=', ..]))
            .map(String::from)
            .collect();
        for (k, n) in [("y", source_y), ("h", source_height), ("r", cropped)] {
            controls.push(format!("{k}={}", js::number_to_string(n)));
        }
        format!(
            "{}\x1b_G{};{}",
            &line[..start],
            controls.join(","),
            &line[semi + 1..]
        )
    }

    /// Port of `getImageLineExtent`.
    fn extent(&self, line: &str) -> Value {
        if let Some(kitty_start) = line.find(KITTY_PREFIX) {
            let controls = kitty_controls(line).map_or("", |(s, semi)| &line[s + 3..semi]);
            let columns = match control_number(controls, "c") {
                Some(c) => Some(js::number(c)),
                None => self
                    .lookup(controls)
                    .and_then(|m| field(m, "columns"))
                    .cloned(),
            };
            let start_col = width_of(&line[..kitty_start]);
            let rows = self.placement_rows(line);
            let rows = if js::is_undefined(&rows) || rows.is_null() {
                1.0
            } else {
                to_number(Some(&rows))
            };
            let end_col = match nullish(columns.as_ref()) {
                None => js::number(f64::INFINITY),
                Some(Value::String(s)) => {
                    Value::String(format!("{}{s}", js::number_to_string(start_col)))
                }
                Some(c) => js::number(start_col + to_number(Some(c))),
            };
            return json!({ "firstRow": 0, "lastRow": js::number(rows - 1.0), "startCol": js::number(start_col), "endCol": end_col });
        }
        let Some(iterm2_start) = line.find(ITERM2_PREFIX) else {
            return js::undefined();
        };
        let before = &line[..iterm2_start];
        let digits = before.strip_suffix('A').map_or(0, |b| {
            b.bytes().rev().take_while(u8::is_ascii_digit).count()
        });
        let move_up =
            (digits > 0 && before[..before.len() - 1 - digits].ends_with("\x1b[")).then(|| {
                (
                    before.len() - 3 - digits,
                    &before[before.len() - 1 - digits..before.len() - 1],
                )
            });
        let rest = &line[iterm2_start..];
        let width = rest.match_indices("width=").find_map(|(w, _)| {
            if w == 0 || !matches!(rest.as_bytes()[w - 1], b';' | b'=') {
                return None;
            }
            let tail = &rest[w + 6..];
            let n = tail.bytes().take_while(u8::is_ascii_digit).count();
            (n > 0 && matches!(tail.as_bytes().get(n), Some(b';' | b':')))
                .then(|| tail[..n].parse::<f64>().ok())
                .flatten()
        });
        let start_col = width_of(move_up.map_or(before, |(esc, _)| &before[..esc]));
        let first_row = move_up.map_or(0.0, |(_, d)| -d.parse::<f64>().unwrap_or(f64::NAN));
        json!({
            "firstRow": js::number(first_row),
            "lastRow": 0,
            "startCol": js::number(start_col),
            "endCol": js::number(start_col + width.unwrap_or(f64::INFINITY)),
        })
    }

    /// Port of `renderImage`.
    fn render_image(&mut self, data: &str, dims: &Value, options: &Value) -> Result<Value, String> {
        let caps = self.capabilities()?;
        let images = prop(&caps, "images")?.cloned();
        if !truthy(images.as_ref()) {
            return Ok(Value::Null);
        }
        let kitty = is_str(images.as_ref(), "kitty");
        let max_width =
            nullish(opt_prop(options, "maxWidthCells")?).map_or(80.0, |v| to_number(Some(v)));
        let max_height = opt_prop(options, "maxHeightCells")?.map(|v| to_number(Some(v)));
        let (columns, rows) = cell_size(dims, max_width, max_height, &self.cell, kitty)?;
        let (columns, rows) = (js::number(columns), js::number(rows));
        if kitty {
            let image_id = opt_prop(options, "imageId")?.cloned();
            if let Some(id) = &image_id {
                self.register(&json!({
                    "imageId": id,
                    "columns": columns,
                    "rows": rows,
                    "widthPx": undefined_or(prop(dims, "widthPx")?),
                    "heightPx": undefined_or(prop(dims, "heightPx")?),
                }))?;
            }
            let image_id = image_id.unwrap_or_else(js::undefined);
            let move_cursor = undefined_or(opt_prop(options, "moveCursor")?);
            let sequence = encode_kitty(
                data.into(),
                json!({ "columns": columns, "rows": rows, "imageId": image_id, "moveCursor": move_cursor }),
            )?;
            return Ok(
                json!({ "sequence": sequence, "columns": columns, "rows": rows, "imageId": image_id }),
            );
        }
        if is_str(images.as_ref(), "iterm2") {
            let preserve = nullish(opt_prop(options, "preserveAspectRatio")?)
                .cloned()
                .unwrap_or(Value::Bool(true));
            let sequence = encode_i_term2(
                data.into(),
                json!({ "width": columns, "height": "auto", "preserveAspectRatio": preserve }),
            )?;
            return Ok(json!({ "sequence": sequence, "columns": columns, "rows": rows }));
        }
        Ok(Value::Null)
    }

    /// Port of `imageFallback`.
    fn fallback(
        &mut self,
        mime: Option<&Value>,
        dims: Option<&Value>,
        filename: Option<&Value>,
    ) -> Result<String, String> {
        let mut parts = Vec::new();
        if truthy(filename) {
            let Some(Value::String(filename)) = filename else {
                return Err("TypeError: filename.startsWith is not a function".into());
            };
            let home = &self.home;
            let display = if !home.is_empty()
                && (filename == home
                    || filename.starts_with(&format!("{home}/"))
                    || filename.starts_with(&format!("{home}\\")))
            {
                format!("~{}", &filename[home.len()..])
            } else {
                filename.clone()
            };
            let caps = self.capabilities()?;
            if truthy(prop(&caps, "hyperlinks")?) && filename.starts_with('/') {
                parts.push(hyperlink(display, file_url(filename))?);
            } else {
                parts.push(display);
            }
        }
        parts.push(format!("[{}]", to_js_string(mime)));
        if let Some(d) = dims.filter(|d| truthy(Some(d))) {
            parts.push(format!(
                "{}x{}",
                to_js_string(prop(d, "widthPx")?),
                to_js_string(prop(d, "heightPx")?)
            ));
        }
        Ok(format!("[Image: {}]", parts.join(" ")))
    }

    fn set_transcoder(&mut self, pngs: Option<&Value>) {
        self.transcoder = match pngs {
            Some(Value::Object(m)) => Some(m.clone()),
            Some(v) if truthy(Some(v)) => Some(Map::new()),
            _ => None,
        };
        self.png_cache.clear();
    }

    /// `toPng` with the wrapper's table transcoder.
    fn transcode(&mut self, data: &str, mime: &Value) -> Option<String> {
        let pngs = self.transcoder.as_ref()?;
        let png = match self.png_cache.iter().position(|(k, _)| k == data) {
            Some(i) => self.png_cache.remove(i).1,
            None => {
                let png = pngs.get(data).and_then(Value::as_str).map(String::from);
                self.events.push(json!(["transcode", data, mime]));
                png
            }
        };
        self.png_cache.push((data.into(), png.clone()));
        if self.png_cache.len() > 32 {
            self.png_cache.remove(0);
        }
        png
    }

    fn new_image(&mut self, o: &Value) -> Result<(), String> {
        let data = str_or_undefined(prop(o, "data")?);
        let mime = undefined_or(prop(o, "mimeType")?);
        let Some(Value::Array(theme)) = prop(o, "theme")? else {
            return Err("TypeError: o.theme is not iterable".into());
        };
        let theme = (to_js_string(theme.first()), to_js_string(theme.get(1)));
        let options = prop(o, "options")?.cloned().unwrap_or_else(|| json!({}));
        let dims = match prop(o, "dims")? {
            Some(d) if truthy(Some(d)) => d.clone(),
            _ => get_image_dimensions(data.clone(), to_js_string(Some(&mime)))?
                .filter(|_| mime.is_string())
                .unwrap_or_else(|| json!({ "widthPx": 800, "heightPx": 600 })),
        };
        let image_id = prop(&options, "imageId")?.cloned();
        self.images.push(Image {
            data,
            mime,
            theme,
            options,
            dims,
            image_id,
            png: None,
            cache: None,
        });
        Ok(())
    }

    /// Port of `Image.render`.
    fn render(&mut self, index: usize, width: f64) -> Result<Vec<Value>, String> {
        let mut img = std::mem::replace(
            &mut self.images[index],
            Image {
                data: String::new(),
                mime: Value::Null,
                theme: Default::default(),
                options: Value::Null,
                dims: Value::Null,
                image_id: None,
                png: None,
                cache: None,
            },
        );
        let out = self.render_into(&mut img, width);
        self.images[index] = img;
        out
    }

    fn render_into(&mut self, img: &mut Image, width: f64) -> Result<Vec<Value>, String> {
        if let Some((lines, w)) = &img.cache
            && *w == width
        {
            return Ok(lines.clone());
        }
        let max_width = js_max(
            1.0,
            js_min(
                width - 2.0,
                nullish(prop(&img.options, "maxWidthCells")?).map_or(60.0, |v| to_number(Some(v))),
            ),
        );
        let cell = self.cell.clone();
        let default_height = js_max(
            1.0,
            (max_width * to_number(prop(&cell, "widthPx")?) / to_number(prop(&cell, "heightPx")?))
                .ceil(),
        );
        let max_height = nullish(prop(&img.options, "maxHeightCells")?)
            .cloned()
            .unwrap_or_else(|| js::number(default_height));
        let caps = self.capabilities()?;
        let images = prop(&caps, "images")?.cloned();
        let kitty = is_str(images.as_ref(), "kitty");
        let mut data = Some(img.data.clone());
        let mut dims = img.dims.clone();
        if kitty && !is_str(Some(&img.mime), "image/png") {
            if img.png.is_none() {
                img.png = self.transcode(&img.data, &img.mime);
            }
            data = img.png.clone();
            if let Some(d) = data.as_ref().filter(|d| !d.is_empty()) {
                dims = get_png_dimensions(d.clone())?.unwrap_or(dims);
            }
        }
        let mut lines = None;
        if let Some(data) = data.filter(|d| !d.is_empty() && truthy(images.as_ref())) {
            if kitty && img.image_id.is_none() {
                img.image_id = Some(js::number(self.allocate_image_id()));
            }
            let options = json!({
                "maxWidthCells": js::number(max_width),
                "maxHeightCells": max_height,
                "imageId": undefined_or(img.image_id.as_ref()),
                "moveCursor": false,
            });
            let result = self.render_image(&data, &dims, &options)?;
            if result.is_object() {
                if let Some(id) = prop(&result, "imageId")?.filter(|id| truthy(Some(id))) {
                    img.image_id = Some(id.clone());
                }
                let rows = to_number(prop(&result, "rows")?);
                let sequence = undefined_or(prop(&result, "sequence")?);
                let pad = (0..)
                    .take_while(|&i| f64::from(i) < rows - 1.0)
                    .map(|_| json!(""));
                lines = Some(if kitty {
                    std::iter::once(sequence).chain(pad).collect()
                } else {
                    let up = if rows - 1.0 > 0.0 {
                        format!("\x1b[{}A", js::number_to_string(rows - 1.0))
                    } else {
                        String::new()
                    };
                    pad.chain(std::iter::once(json!(format!(
                        "{up}{}",
                        to_js_string(Some(&sequence))
                    ))))
                    .collect()
                });
            }
        }
        let lines = match lines {
            Some(lines) => lines,
            None => {
                let filename = prop(&img.options, "filename")?.cloned();
                let text = self.fallback(Some(&img.mime), Some(&img.dims), filename.as_ref())?;
                vec![json!(truncate_to_width(
                    format!("{}{text}{}", img.theme.0, img.theme.1),
                    width,
                    None,
                    None
                )?)]
            }
        };
        img.cache = Some((lines.clone(), width));
        Ok(lines)
    }

    fn image_index(&self, o: &Value) -> Result<Option<usize>, String> {
        let n = prop(o, "image")?
            .and_then(js::as_number)
            .unwrap_or(f64::NAN);
        Ok((n >= 0.0 && n.fract() == 0.0 && n < self.images.len() as f64).then_some(n as usize))
    }

    fn op(&mut self, o: &Value) -> Result<(), String> {
        let name = prop(o, "op")?
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let line = || prop(o, "line").map(str_or_undefined);
        let result = match name.as_str() {
            "detectCapabilities" => {
                let cb =
                    prop(o, "forwards")?.map_or(Forwards::Probe, |f| Forwards::Logged(f.clone()));
                Value::Object(self.detect(cb)?)
            }
            "getCapabilities" => self.capabilities()?,
            "resetCapabilitiesCache" => {
                self.cached = Value::Null;
                return Ok(());
            }
            "getCellDimensions" => self.cell.clone(),
            "allocateImageId" => js::number(self.allocate_image_id()),
            "getMaxKittyImageRows" => js::number(self.max_rows),
            "getTerminalColorMode" => {
                let caps = match prop(o, "caps")? {
                    None => self.capabilities()?,
                    Some(c) => c.clone(),
                };
                json!(if truthy(prop(&caps, "trueColor")?) {
                    "truecolor"
                } else {
                    "256color"
                })
            }
            "setCapabilityOverrides" => {
                let overrides = undefined_or(prop(o, "overrides")?);
                return self.set_overrides(&overrides);
            }
            "setCapabilities" => {
                self.cached = undefined_or(prop(o, "caps")?);
                return Ok(());
            }
            "setCellDimensions" => {
                self.cell = undefined_or(prop(o, "dims")?);
                return Ok(());
            }
            "registerKittyImageMetadata" => {
                return self.register(&undefined_or(prop(o, "metadata")?));
            }
            "getKittyImageMetadata" => self.metadata(&line()?),
            "getKittyImagePlacementRows" => self.placement_rows(&line()?),
            "getKittyImagePlacement" => self.placement(&line()?),
            "getImageLineExtent" => self.extent(&line()?),
            "cropKittyImageLine" => {
                let (hidden, visible) = (
                    to_number(prop(o, "hiddenRows")?),
                    to_number(prop(o, "visibleRows")?),
                );
                json!(self.crop(line()?, hidden, visible))
            }
            "renderImage" => {
                let options = undefined_or(prop(o, "options")?);
                let data = str_or_undefined(prop(o, "data")?);
                self.render_image(&data, &undefined_or(prop(o, "dims")?), &options)?
            }
            "imageFallback" => json!(self.fallback(
                prop(o, "mimeType")?,
                prop(o, "dims")?,
                prop(o, "filename")?
            )?),
            "setImageTranscoder" => {
                self.set_transcoder(prop(o, "pngs")?);
                return Ok(());
            }
            "newImage" => return self.new_image(o),
            "render" | "invalidate" | "getImageId" => {
                let Some(i) = self.image_index(o)? else {
                    return Ok(());
                };
                match name.as_str() {
                    "render" => Value::Array(self.render(i, to_number(prop(o, "width")?))?),
                    "invalidate" => {
                        self.images[i].cache = None;
                        return Ok(());
                    }
                    _ => undefined_or(self.images[i].image_id.as_ref()),
                }
            }
            _ => return Ok(()),
        };
        self.events.push(json!([name, result]));
        Ok(())
    }
}

fn field<'a>(m: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    m.get(key).filter(|v| !js::is_undefined(v))
}

/// JS SameValueZero, as `Map` keys compare.
fn same_value_zero(a: &Value, b: &Value) -> bool {
    match (js::as_number(a), js::as_number(b)) {
        (Some(x), Some(y)) => x == y || (x.is_nan() && y.is_nan()),
        (None, None) => {
            (!a.is_object() && !a.is_array() && a == b)
                || (js::is_undefined(a) && js::is_undefined(b))
        }
        _ => false,
    }
}

/// Port of `terminalImage` (`rust/terminal-image-wrap/wrap.ts:77`).
pub fn terminal_image(setup: Value, ops: Vec<Value>) -> Result<Vec<Value>, String> {
    let random = match prop(&setup, "random")? {
        None | Some(Value::Null) => VecDeque::new(),
        // `random.shift() ?? 0`
        Some(Value::Array(r)) => r
            .iter()
            .map(|v| {
                if js::is_undefined(v) {
                    0.0
                } else {
                    to_number(Some(v))
                }
            })
            .collect(),
        Some(_) => return Err("TypeError: setup.random is not iterable".into()),
    };
    let env = match prop(&setup, "env")? {
        None | Some(Value::Null) => {
            return Err("TypeError: Cannot read properties of undefined (reading 'HOME')".into());
        }
        Some(e) => e.as_object().cloned().unwrap_or_default(),
    };
    let home = nullish(env.get("HOME").filter(|v| !js::is_undefined(v)))
        .map_or_else(|| DEFAULT_HOME.into(), |h| to_js_string(Some(h)));
    // The C environment ends at NUL, so `os.homedir()` sees only what precedes it.
    let home = home.split('\0').next().unwrap_or("").to_string();
    let mut state = State {
        platform: prop(&setup, "platform")?.cloned(),
        tmux: prop(&setup, "tmux")?
            .and_then(Value::as_str)
            .map(String::from),
        env,
        random,
        home,
        events: Vec::new(),
        cached: Value::Null,
        overrides: Map::new(),
        cell: json!({ "widthPx": 9, "heightPx": 18 }),
        registry: Vec::new(),
        generation: 0.0,
        max_rows: 0.0,
        transcoder: None,
        png_cache: Vec::new(),
        images: Vec::new(),
    };
    for o in &ops {
        state.op(o)?;
    }
    Ok(state.events)
}

// ---- shared with terminal-image-rs (copied from rust/terminal-image-rs/src/port.rs) ----

/// JS `obj.key`: `None` is `undefined`; reading from `null` or `undefined` throws.
fn prop<'a>(obj: &'a Value, key: &str) -> Result<Option<&'a Value>, String> {
    let of = if obj.is_null() {
        "null"
    } else if js::is_undefined(obj) {
        "undefined"
    } else {
        return Ok(obj.get(key).filter(|v| !js::is_undefined(v)));
    };
    Err(format!(
        "TypeError: Cannot read properties of {of} (reading '{key}')"
    ))
}

/// Options object with a `= {}` default: `undefined` reads as empty.
fn opt_prop<'a>(obj: &'a Value, key: &str) -> Result<Option<&'a Value>, String> {
    if js::is_undefined(obj) {
        Ok(None)
    } else {
        prop(obj, key)
    }
}

/// JS `ToNumber`. shortcut: objects and arrays read as NaN (`[5]` is 5 in JS), upgrade if callers pass them.
fn to_number(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() {
                0.0
            } else {
                t.parse().unwrap_or(f64::NAN)
            }
        }
        Some(v) => js::as_number(v).unwrap_or(f64::NAN),
    }
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => !s.is_empty(),
        Some(v) => js::as_number(v).is_none_or(|n| n != 0.0 && !n.is_nan()),
    }
}

/// JS template-literal `${v}`.
fn to_js_string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| match x {
                Value::Null => String::new(),
                x if js::is_undefined(x) => String::new(),
                x => to_js_string(Some(x)),
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(v) => js::as_number(v).map_or_else(|| "[object Object]".into(), js::number_to_string),
    }
}

fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a.is_sign_positive() { a } else { b }
    } else {
        a.max(b)
    }
}

fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a.is_sign_negative() { a } else { b }
    } else {
        a.min(b)
    }
}

/// Node's `Buffer.from(s, "base64")`: each UTF-16 unit is read by its low byte, `=` ends the
/// data, characters outside both base64 alphabets are skipped.
fn decode_base64(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3 + 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for unit in s.encode_utf16() {
        let c = unit.to_le_bytes()[0];
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ => continue,
        };
        acc = (acc << 6 | u32::from(v)) & 0xffff;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

/// Node's `Buffer.byteLength(s, "base64")`.
fn base64_byte_length(s: &str) -> usize {
    let u = utf16::units(s);
    let mut n = u.len();
    for _ in 0..2 {
        if n > 0 && u[n - 1] == u16::from(b'=') {
            n -= 1;
        }
    }
    n * 3 / 4
}

fn base64_encode(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                char::from(A[(n >> (18 - 6 * i) & 63) as usize])
            } else {
                '='
            });
        }
    }
    out
}

fn dims(width: f64, height: f64) -> Value {
    serde_json::json!({ "widthPx": js::number(width), "heightPx": js::number(height) })
}

/// Port of `encodeKitty` (`packages/tui/src/terminal-image.ts:291`).
fn encode_kitty(base64_data: String, options: Value) -> Result<Value, String> {
    const CHUNK_SIZE: usize = 4096;
    let mut params = vec!["a=T".to_string(), "f=100".into(), "q=2".into()];
    if opt_prop(&options, "moveCursor")? == Some(&Value::Bool(false)) {
        params.push("C=1".into());
    }
    for (key, name) in [("columns", "c"), ("rows", "r"), ("imageId", "i")] {
        let v = opt_prop(&options, key)?;
        if truthy(v) {
            params.push(format!("{name}={}", to_js_string(v)));
        }
    }
    let params = params.join(",");
    let data = utf16::units(&base64_data);
    if data.len() <= CHUNK_SIZE {
        return Ok(Value::String(format!("\x1b_G{params};{base64_data}\x1b\\")));
    }
    let mut out: Vec<u16> = Vec::with_capacity(data.len() + data.len() / CHUNK_SIZE * 16 + 64);
    for (i, chunk) in data.chunks(CHUNK_SIZE).enumerate() {
        let head = if i == 0 {
            format!("\x1b_G{params},m=1;")
        } else if (i + 1) * CHUNK_SIZE >= data.len() {
            "\x1b_Gm=0;".into()
        } else {
            "\x1b_Gm=1;".into()
        };
        out.extend(head.encode_utf16());
        out.extend_from_slice(chunk);
        out.extend("\x1b\\".encode_utf16());
    }
    Ok(js::utf16_string(&out))
}

/// Port of `encodeITerm2` (`packages/tui/src/terminal-image.ts:358`).
fn encode_i_term2(base64_data: String, options: Value) -> Result<String, String> {
    let inline = opt_prop(&options, "inline")? != Some(&Value::Bool(false));
    let mut params = vec![
        format!("inline={}", u8::from(inline)),
        format!("size={}", base64_byte_length(&base64_data)),
    ];
    for key in ["width", "height"] {
        if let Some(v) = opt_prop(&options, key)? {
            params.push(format!("{key}={}", to_js_string(Some(v))));
        }
    }
    let name = opt_prop(&options, "name")?;
    if truthy(name) {
        let Some(Value::String(name)) = name else {
            return Err("TypeError: The first argument must be of type string".into());
        };
        params.push(format!("name={}", base64_encode(name.as_bytes())));
    }
    if opt_prop(&options, "preserveAspectRatio")? == Some(&Value::Bool(false)) {
        params.push("preserveAspectRatio=0".into());
    }
    Ok(format!(
        "\x1b]1337;File={}:{base64_data}\x07",
        params.join(";")
    ))
}

fn choose_less_distorted_cell_count(upper: f64, ideal: f64) -> f64 {
    if upper <= 1.0 {
        return upper;
    }
    let lower = upper - 1.0;
    let upper_distortion = js_max(upper / ideal, ideal / upper);
    let lower_distortion = js_max(lower / ideal, ideal / lower);
    if lower_distortion < upper_distortion {
        lower
    } else {
        upper
    }
}

fn cell_size(
    image: &Value,
    max_width_cells: f64,
    max_height_cells: Option<f64>,
    cell: &Value,
    optimize: bool,
) -> Result<(f64, f64), String> {
    let max_width = js_max(1.0, max_width_cells.floor());
    let max_height = max_height_cells.map(|h| js_max(1.0, h.floor()));
    let image_width = js_max(1.0, to_number(prop(image, "widthPx")?));
    let image_height = js_max(1.0, to_number(prop(image, "heightPx")?));
    let default_cell = serde_json::json!({ "widthPx": 9, "heightPx": 18 });
    let cell = if js::is_undefined(cell) {
        &default_cell
    } else {
        cell
    };
    let cell_w = to_number(prop(cell, "widthPx")?);
    let cell_h = to_number(prop(cell, "heightPx")?);
    let width_scale = (max_width * cell_w) / image_width;
    let height_scale = max_height.map_or(width_scale, |h| (h * cell_h) / image_height);
    let scale = js_min(width_scale, height_scale);
    let mut columns = js_max(
        1.0,
        js_min(max_width, (image_width * scale / cell_w).ceil()),
    );
    let mut rows = js_max(1.0, (image_height * scale / cell_h).ceil());
    if let Some(h) = max_height {
        rows = js_min(h, rows);
    }
    if optimize {
        if width_scale <= height_scale {
            let ideal = (columns * cell_w * image_height) / (image_width * cell_h);
            rows = choose_less_distorted_cell_count(rows, ideal);
        } else {
            let ideal = (rows * cell_h * image_width) / (image_height * cell_w);
            columns = choose_less_distorted_cell_count(columns, ideal);
        }
    }
    Ok((columns, rows))
}

/// Port of `calculateImageCellSize` (`packages/tui/src/terminal-image.ts:555`).
/// Port of `getPngDimensions` (`packages/tui/src/terminal-image.ts:603`).
fn get_png_dimensions(base64_data: String) -> Result<Option<Value>, String> {
    let b = decode_base64(&base64_data);
    if b.len() < 24 || b[..4] != [0x89, 0x50, 0x4e, 0x47] {
        return Ok(None);
    }
    let be32 = |i: usize| f64::from(u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]));
    Ok(Some(dims(be32(16), be32(20))))
}

/// Port of `getJpegDimensions` (`packages/tui/src/terminal-image.ts:624`).
fn get_jpeg_dimensions(base64_data: String) -> Result<Option<Value>, String> {
    let b = decode_base64(&base64_data);
    if b.len() < 2 || b[0] != 0xff || b[1] != 0xd8 {
        return Ok(None);
    }
    let be16 = |i: usize| usize::from(u16::from_be_bytes([b[i], b[i + 1]]));
    let mut offset = 2;
    // offset < length - 9 on JS numbers
    while offset + 9 < b.len() {
        if b[offset] != 0xff {
            offset += 1;
            continue;
        }
        if (0xc0..=0xc2).contains(&b[offset + 1]) {
            return Ok(Some(dims(be16(offset + 7) as f64, be16(offset + 5) as f64)));
        }
        let length = be16(offset + 2);
        if length < 2 {
            return Ok(None);
        }
        offset += 2 + length;
    }
    Ok(None)
}

/// Port of `getGifDimensions` (`packages/tui/src/terminal-image.ts:667`).
fn get_gif_dimensions(base64_data: String) -> Result<Option<Value>, String> {
    let b = decode_base64(&base64_data);
    if b.len() < 10 || (&b[..6] != b"GIF87a" && &b[..6] != b"GIF89a") {
        return Ok(None);
    }
    let le16 = |i: usize| f64::from(u16::from_le_bytes([b[i], b[i + 1]]));
    Ok(Some(dims(le16(6), le16(8))))
}

/// Port of `getWebpDimensions` (`packages/tui/src/terminal-image.ts:689`).
fn get_webp_dimensions(base64_data: String) -> Result<Option<Value>, String> {
    let b = decode_base64(&base64_data);
    if b.len() < 30 || &b[..4] != b"RIFF" || &b[8..12] != b"WEBP" {
        return Ok(None);
    }
    let le16 = |i: usize| u32::from(u16::from_le_bytes([b[i], b[i + 1]]));
    let le24 = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], 0]);
    let (w, h) = match &b[12..16] {
        b"VP8 " => (le16(26) & 0x3fff, le16(28) & 0x3fff),
        b"VP8L" => {
            let bits = u32::from_le_bytes([b[21], b[22], b[23], b[24]]);
            ((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1)
        }
        b"VP8X" => (le24(24) + 1, le24(27) + 1),
        _ => return Ok(None),
    };
    Ok(Some(dims(f64::from(w), f64::from(h))))
}

/// Port of `getImageDimensions` (`packages/tui/src/terminal-image.ts:728`).
fn get_image_dimensions(base64_data: String, mime_type: String) -> Result<Option<Value>, String> {
    match mime_type.as_str() {
        "image/png" => get_png_dimensions(base64_data),
        "image/jpeg" => get_jpeg_dimensions(base64_data),
        "image/gif" => get_gif_dimensions(base64_data),
        "image/webp" => get_webp_dimensions(base64_data),
        _ => Ok(None),
    }
}

/// Port of `hyperlink` (`packages/tui/src/terminal-image.ts:812`).
fn hyperlink(text: String, url: String) -> Result<String, String> {
    if url.encode_utf16().count() > 8192 {
        return Ok(text);
    }
    Ok(format!("\x1b]8;;{url}\x1b\\{text}\x1b]8;;\x1b\\"))
}

// ---- shared with utils-rs (copied from rust/utils-rs/src/port.rs) ----

const ESC: u8 = 0x1b;
const RESET: &str = "\x1b[0m";
// get-east-asian-width 1.6.0 (`lookup-data.js`): its fullwidth and wide ranges, merged.
const WIDE: [(u32, u32); 125] = [
    (0x1100, 0x115F),
    (0x231A, 0x231B),
    (0x2329, 0x232A),
    (0x23E9, 0x23EC),
    (0x23F0, 0x23F0),
    (0x23F3, 0x23F3),
    (0x25FD, 0x25FE),
    (0x2614, 0x2615),
    (0x2630, 0x2637),
    (0x2648, 0x2653),
    (0x267F, 0x267F),
    (0x268A, 0x268F),
    (0x2693, 0x2693),
    (0x26A1, 0x26A1),
    (0x26AA, 0x26AB),
    (0x26BD, 0x26BE),
    (0x26C4, 0x26C5),
    (0x26CE, 0x26CE),
    (0x26D4, 0x26D4),
    (0x26EA, 0x26EA),
    (0x26F2, 0x26F3),
    (0x26F5, 0x26F5),
    (0x26FA, 0x26FA),
    (0x26FD, 0x26FD),
    (0x2705, 0x2705),
    (0x270A, 0x270B),
    (0x2728, 0x2728),
    (0x274C, 0x274C),
    (0x274E, 0x274E),
    (0x2753, 0x2755),
    (0x2757, 0x2757),
    (0x2795, 0x2797),
    (0x27B0, 0x27B0),
    (0x27BF, 0x27BF),
    (0x2B1B, 0x2B1C),
    (0x2B50, 0x2B50),
    (0x2B55, 0x2B55),
    (0x2E80, 0x2E99),
    (0x2E9B, 0x2EF3),
    (0x2F00, 0x2FD5),
    (0x2FF0, 0x2FFF),
    (0x3000, 0x3000),
    (0x3001, 0x303E),
    (0x3041, 0x3096),
    (0x3099, 0x30FF),
    (0x3105, 0x312F),
    (0x3131, 0x318E),
    (0x3190, 0x31E5),
    (0x31EF, 0x321E),
    (0x3220, 0x3247),
    (0x3250, 0xA48C),
    (0xA490, 0xA4C6),
    (0xA960, 0xA97C),
    (0xAC00, 0xD7A3),
    (0xF900, 0xFAFF),
    (0xFE10, 0xFE19),
    (0xFE30, 0xFE52),
    (0xFE54, 0xFE66),
    (0xFE68, 0xFE6B),
    (0xFF01, 0xFF60),
    (0xFFE0, 0xFFE6),
    (0x16FE0, 0x16FE4),
    (0x16FF0, 0x16FF6),
    (0x17000, 0x18CD5),
    (0x18CFF, 0x18D1E),
    (0x18D80, 0x18DF2),
    (0x1AFF0, 0x1AFF3),
    (0x1AFF5, 0x1AFFB),
    (0x1AFFD, 0x1AFFE),
    (0x1B000, 0x1B122),
    (0x1B132, 0x1B132),
    (0x1B150, 0x1B152),
    (0x1B155, 0x1B155),
    (0x1B164, 0x1B167),
    (0x1B170, 0x1B2FB),
    (0x1D300, 0x1D356),
    (0x1D360, 0x1D376),
    (0x1F004, 0x1F004),
    (0x1F0CF, 0x1F0CF),
    (0x1F18E, 0x1F18E),
    (0x1F191, 0x1F19A),
    (0x1F200, 0x1F202),
    (0x1F210, 0x1F23B),
    (0x1F240, 0x1F248),
    (0x1F250, 0x1F251),
    (0x1F260, 0x1F265),
    (0x1F300, 0x1F320),
    (0x1F32D, 0x1F335),
    (0x1F337, 0x1F37C),
    (0x1F37E, 0x1F393),
    (0x1F3A0, 0x1F3CA),
    (0x1F3CF, 0x1F3D3),
    (0x1F3E0, 0x1F3F0),
    (0x1F3F4, 0x1F3F4),
    (0x1F3F8, 0x1F43E),
    (0x1F440, 0x1F440),
    (0x1F442, 0x1F4FC),
    (0x1F4FF, 0x1F53D),
    (0x1F54B, 0x1F54E),
    (0x1F550, 0x1F567),
    (0x1F57A, 0x1F57A),
    (0x1F595, 0x1F596),
    (0x1F5A4, 0x1F5A4),
    (0x1F5FB, 0x1F64F),
    (0x1F680, 0x1F6C5),
    (0x1F6CC, 0x1F6CC),
    (0x1F6D0, 0x1F6D2),
    (0x1F6D5, 0x1F6D8),
    (0x1F6DC, 0x1F6DF),
    (0x1F6EB, 0x1F6EC),
    (0x1F6F4, 0x1F6FC),
    (0x1F7E0, 0x1F7EB),
    (0x1F7F0, 0x1F7F0),
    (0x1F90C, 0x1F93A),
    (0x1F93C, 0x1F945),
    (0x1F947, 0x1F9FF),
    (0x1FA70, 0x1FA7C),
    (0x1FA80, 0x1FA8A),
    (0x1FA8E, 0x1FAC6),
    (0x1FAC8, 0x1FAC8),
    (0x1FACD, 0x1FADC),
    (0x1FADF, 0x1FAEA),
    (0x1FAEF, 0x1FAF8),
    (0x20000, 0x2FFFD),
    (0x30000, 0x3FFFD),
];

/// `eastAsianWidth(cp)` with `ambiguousAsWide: false`.
fn east_asian_width(c: char) -> f64 {
    let cp = c as u32;
    let i = WIDE.partition_point(|&(_, end)| end < cp);
    if WIDE.get(i).is_some_and(|&(start, _)| start <= cp) {
        2.0
    } else {
        1.0
    }
}

fn gc(c: char) -> GeneralCategory {
    CodePointMapData::<GeneralCategory>::new().get(c)
}

fn is_mark(c: char) -> bool {
    GeneralCategoryGroup::Mark.contains(gc(c))
}

fn is_default_ignorable(c: char) -> bool {
    CodePointSetData::new::<DefaultIgnorableCodePoint>().contains(c)
}

/// `\p{Default_Ignorable_Code_Point}|\p{Control}|\p{Mark}` (a Rust string holds no surrogates).
fn is_zero_width(c: char) -> bool {
    is_default_ignorable(c) || gc(c) == GeneralCategory::Control || is_mark(c)
}

/// The zero-width set plus `\p{Format}`.
fn is_non_printing(c: char) -> bool {
    is_zero_width(c) || gc(c) == GeneralCategory::Format
}

fn is_terminal_spacing_mark(c: char) -> bool {
    (gc(c) == GeneralCategory::SpacingMark && !matches!(c, '\u{1734}' | '\u{302E}' | '\u{302F}'))
        || matches!(
            c,
            '\u{065F}' | '\u{0F7F}' | '\u{102B}' | '\u{102C}' | '\u{1031}' | '\u{1033}'..='\u{1035}'
                | '\u{1038}' | '\u{103A}'..='\u{103E}'
        )
}

/// `/^\p{RGI_Emoji}$/v`. The emojis crate lists the fully-qualified emoji of Emoji 18.0; RGI
/// also holds the skin tone and hair components on their own.
fn is_rgi_emoji(s: &str) -> bool {
    let mut chars = s.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && matches!(c, '\u{1F3FB}'..='\u{1F3FF}' | '\u{1F9B0}'..='\u{1F9B3}')
    {
        return true;
    }
    emojis::get(s).is_some_and(|e| e.as_str() == s)
}

fn could_be_emoji(segment: &str) -> bool {
    let cp = segment.chars().next().map_or(0, |c| c as u32);
    (0x1f000..=0x1fbff).contains(&cp)
        || (0x2300..=0x23ff).contains(&cp)
        || (0x2600..=0x27bf).contains(&cp)
        || (0x2b50..=0x2b55).contains(&cp)
        || segment.contains('\u{FE0F}')
        || utf16_len(segment) > 2
}

fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}
/// JS `\s` and the characters `trim()` removes.
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}
fn is_printable_ascii(s: &str) -> bool {
    s.bytes().all(|b| (0x20..=0x7e).contains(&b))
}

/// `" ".repeat(n)`, with its RangeErrors.
fn spaces(n: f64) -> Result<String, String> {
    let count = if n.is_nan() { 0.0 } else { n.trunc() };
    if count < 0.0 || count.is_infinite() {
        return Err(format!(
            "RangeError: Invalid count value: {}",
            js::number_to_string(n)
        ));
    }
    if count > 536_870_888.0 {
        return Err("RangeError: Invalid string length".into());
    }
    Ok(" ".repeat(count as usize))
}

/// JS `Math.max(a, b)` / `Math.min(a, b)`: NaN wins.
/// The end index `str.slice(0, end)` uses on a string of `len` units.
fn slice_end(end: f64, len: usize) -> usize {
    let end = if end.is_nan() { 0.0 } else { end.trunc() };
    let end = if end < 0.0 {
        (len as f64 + end).max(0.0)
    } else {
        end
    };
    end.min(len as f64) as usize
}

/// Length in bytes of the ANSI/OSC/APC escape sequence starting at `pos`, or 0.
fn ansi_len(s: &[u8], pos: usize) -> usize {
    if s.get(pos) != Some(&ESC) {
        return 0;
    }
    match s.get(pos + 1) {
        Some(b'[') => s[pos + 2..]
            .iter()
            .position(|c| b"mGKHJ".contains(c))
            .map_or(0, |j| j + 3),
        Some(b']' | b'_') => {
            let body = &s[pos + 2..];
            for (j, &c) in body.iter().enumerate() {
                if c == 0x07 {
                    return j + 3;
                }
                if c == ESC && body.get(j + 1) == Some(&b'\\') {
                    return j + 4;
                }
            }
            0
        }
        _ => 0,
    }
}

/// A piece of terminal text: an escape sequence, or the visible text up to the next one.
enum Part<'a> {
    Ansi(&'a str),
    Text(&'a str),
}

fn parts(s: &str) -> impl Iterator<Item = Part<'_>> {
    let bytes = s.as_bytes();
    let mut i = 0;
    std::iter::from_fn(move || {
        if i >= s.len() {
            return None;
        }
        let start = i;
        let n = ansi_len(bytes, i);
        if n > 0 {
            i += n;
            return Some(Part::Ansi(&s[start..i]));
        }
        i += 1;
        while i < s.len() && !(bytes[i] == ESC && ansi_len(bytes, i) > 0) {
            i += 1;
        }
        Some(Part::Text(&s[start..i]))
    })
}

fn graphemes(s: &str) -> impl Iterator<Item = &str> {
    s.graphemes(true)
}

fn grapheme_width(segment: &str) -> f64 {
    let mut chars = segment.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && c <= '\u{FFFF}'
    {
        if (' '..='~').contains(&c) {
            return 1.0;
        }
        if c == '\t' {
            return 3.0;
        }
    }
    cluster_width(segment)
}

fn cluster_width(segment: &str) -> f64 {
    if segment.chars().all(is_terminal_spacing_mark) {
        return segment.chars().count() as f64;
    }
    if segment.chars().all(is_zero_width) {
        return 0.0;
    }
    if could_be_emoji(segment) && is_rgi_emoji(segment) {
        return 2.0;
    }
    let mut chars = segment.trim_start_matches(is_non_printing).chars();
    let Some(base) = chars.next() else {
        return 0.0;
    };
    if ('\u{1F1E6}'..='\u{1F1FF}').contains(&base) {
        return 2.0;
    }
    let mut width = east_asian_width(base);
    let mut follows_mark = false;
    for c in chars {
        if is_terminal_spacing_mark(c) {
            width += 1.0;
            follows_mark = false;
        } else if is_mark(c) {
            follows_mark = true;
        } else if !is_non_printing(c) {
            if follows_mark || ('\u{FF00}'..='\u{FFEF}').contains(&c) {
                width += east_asian_width(c);
            } else if c == '\u{0E33}' || c == '\u{0EB3}' {
                width += 1.0;
            }
            follows_mark = false;
        }
    }
    width
}

fn ascii_visible_width(s: &str) -> Option<f64> {
    let bytes = s.as_bytes();
    let (mut width, mut i) = (0.0, 0);
    while i < bytes.len() {
        match bytes[i] {
            0x20..=0x7e => (width, i) = (width + 1.0, i + 1),
            0x09 => (width, i) = (width + 3.0, i + 1),
            ESC => match ansi_len(bytes, i) {
                0 => return None,
                n => i += n,
            },
            _ => return None,
        }
    }
    Some(width)
}

fn strip_ansi(s: &str) -> String {
    parts(s)
        .filter_map(|p| match p {
            Part::Text(t) => Some(t),
            Part::Ansi(_) => None,
        })
        .collect()
}

fn width_of(s: &str) -> f64 {
    if s.is_empty() {
        return 0.0;
    }
    if let Some(w) = ascii_visible_width(s) {
        return w;
    }
    let mut clean = Cow::Borrowed(s);
    if s.contains('\t') {
        clean = Cow::Owned(s.replace('\t', "   "));
    }
    if clean.contains('\x1b') {
        clean = Cow::Owned(strip_ansi(&clean));
    }
    graphemes(&clean).map(grapheme_width).sum()
}

/// Only the terminator is read here (utils-rs also keeps the params and URL).
struct Hyperlink {
    bel: bool,
}

impl Hyperlink {
    fn terminator(&self) -> &'static str {
        if self.bel { "\x07" } else { "\x1b\\" }
    }
}

/// `parseOsc8Hyperlink`: `None` for no OSC 8 code, `Some(None)` for a close, else the link.
fn parse_osc8(code: &str) -> Option<Option<Hyperlink>> {
    if !code.starts_with("\x1b]8;") {
        return None;
    }
    let bel = code.ends_with('\x07');
    let body = code
        .get(4..code.len() - if bel { 1 } else { 2 })
        .unwrap_or("");
    let sep = body.find(';')?;
    let url = &body[sep + 1..];
    Some((!url.is_empty()).then_some(Hyperlink { bel }))
}

fn osc8_close(link: &Hyperlink) -> String {
    format!("\x1b]8;;{}", link.terminator())
}

fn active_osc8_close(prefix: &str) -> String {
    if !prefix.contains("\x1b]8;") {
        return String::new();
    }
    let mut active = None;
    for part in parts(prefix) {
        if let Part::Ansi(code) = part
            && let Some(link) = parse_osc8(code)
        {
            active = link;
        }
    }
    active.as_ref().map(osc8_close).unwrap_or_default()
}
fn padded(text: String, pad: bool, n: f64) -> Result<String, String> {
    Ok(if pad { text + &spaces(n)? } else { text })
}

fn finalize(
    prefix: &str,
    prefix_width: f64,
    ellipsis: &str,
    ellipsis_width: f64,
    max_width: f64,
    pad: bool,
) -> Result<String, String> {
    let mut out = format!("{prefix}{}{RESET}", active_osc8_close(prefix));
    if !ellipsis.is_empty() {
        out += ellipsis;
        out += RESET;
    }
    padded(
        out,
        pad,
        (max_width - (prefix_width + ellipsis_width)).max(0.0),
    )
}

/// `truncateFragmentToWidth`.
fn truncate_fragment(text: &str, max_width: f64) -> (String, f64) {
    if max_width <= 0.0 || text.is_empty() {
        return (String::new(), 0.0);
    }
    if is_printable_ascii(text) {
        let n = slice_end(max_width, text.len());
        return (text[..n].to_string(), n as f64);
    }
    let (mut out, mut width, mut pending) = (String::new(), 0.0, String::new());
    for part in parts(text) {
        let text = match part {
            Part::Ansi(code) => {
                pending += code;
                continue;
            }
            Part::Text(text) => text,
        };
        for (k, piece) in text.split('\t').enumerate() {
            if k > 0 {
                if width + 3.0 > max_width {
                    return (out, width);
                }
                out += &std::mem::take(&mut pending);
                out.push('\t');
                width += 3.0;
            }
            for segment in graphemes(piece) {
                let w = grapheme_width(segment);
                if width + w > max_width {
                    return (out, width);
                }
                out += &std::mem::take(&mut pending);
                out += segment;
                width += w;
            }
        }
    }
    (out, width)
}

/// Port of `truncateToWidth` (`packages/tui/src/utils.ts:1270`).
fn truncate_to_width(
    text: String,
    max_width: f64,
    ellipsis: Option<String>,
    pad: Option<bool>,
) -> Result<String, String> {
    let ellipsis = ellipsis.unwrap_or_else(|| "...".into());
    let pad = pad.unwrap_or(false);
    if max_width <= 0.0 {
        return Ok(String::new());
    }
    if text.is_empty() {
        return if pad {
            spaces(max_width)
        } else {
            Ok(String::new())
        };
    }
    let ellipsis_width = width_of(&ellipsis);
    if ellipsis_width >= max_width {
        let text_width = width_of(&text);
        if text_width <= max_width {
            return padded(text, pad, max_width - text_width);
        }
        let (clipped, clipped_width) = truncate_fragment(&ellipsis, max_width);
        if clipped_width == 0.0 {
            return if pad {
                spaces(max_width)
            } else {
                Ok(String::new())
            };
        }
        return finalize("", 0.0, &clipped, clipped_width, max_width, pad);
    }
    let target = max_width - ellipsis_width;
    if is_printable_ascii(&text) {
        let len = text.len() as f64;
        if len <= max_width {
            return padded(text, pad, max_width - len);
        }
        return finalize(
            &text[..slice_end(target, text.len())],
            target,
            &ellipsis,
            ellipsis_width,
            max_width,
            pad,
        );
    }

    let mut result = String::new();
    let mut pending = String::new();
    let (mut visible, mut kept) = (0.0, 0.0);
    let mut keep = true;
    let mut overflowed = false;
    // One visible cell run (a grapheme or a tab); returns whether the input overflowed.
    let mut take = |segment: &str, w: f64, pending: &mut String| {
        if keep && kept + w <= target {
            result += &std::mem::take(pending);
            result += segment;
            kept += w;
        } else {
            keep = false;
            pending.clear();
        }
        visible += w;
        visible > max_width
    };
    'outer: for part in parts(&text) {
        let run = match part {
            Part::Ansi(code) => {
                pending += code;
                continue;
            }
            Part::Text(run) => run,
        };
        for (k, piece) in run.split('\t').enumerate() {
            if k > 0 && take("\t", 3.0, &mut pending) {
                overflowed = true;
                break 'outer;
            }
            for segment in graphemes(piece) {
                if take(segment, grapheme_width(segment), &mut pending) {
                    overflowed = true;
                    break 'outer;
                }
            }
        }
    }
    if !overflowed {
        return padded(text, pad, (max_width - visible).max(0.0));
    }
    finalize(&result, kept, &ellipsis, ellipsis_width, max_width, pad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_urls_match_node() {
        assert_eq!(file_url("/a/./b/../c//d/"), "file:///a/c/d/");
        assert_eq!(file_url("/../a/.."), "file:///");
        assert_eq!(file_url("/a b#?~\u{0}"), "file:///a%20b%23%3F%7E%00");
        assert_eq!(file_url("/ü"), "file:///%C3%BC");
    }

    #[test]
    fn crops_a_registered_placement() {
        let line = "\x1b_Ga=T,f=100,q=2,C=1,c=3,r=3,i=42;AAAA\x1b\\";
        let out = terminal_image(
            json!({ "env": {} }),
            vec![
                json!({ "op": "registerKittyImageMetadata", "metadata": { "imageId": 42, "columns": 3, "rows": 3, "widthPx": 100, "heightPx": 100 } }),
                json!({ "op": "cropKittyImageLine", "line": line, "hiddenRows": 2, "visibleRows": 1 }),
            ],
        );
        assert_eq!(
            out,
            Ok(vec![json!([
                "cropKittyImageLine",
                "\x1b_Ga=T,f=100,q=2,C=1,c=3,i=42,y=66,h=34,r=1;AAAA\x1b\\"
            ])])
        );
    }

    #[test]
    fn tmux_probe_reads_client_features() {
        let out = terminal_image(
            json!({ "env": { "TMUX": "1" }, "tmux": "RGB, hyperlinks\n" }),
            vec![
                json!({ "op": "getCapabilities" }),
                json!({ "op": "getCapabilities" }),
            ],
        );
        let caps = json!({ "images": null, "trueColor": false, "hyperlinks": true });
        assert_eq!(
            out,
            Ok(vec![
                json!(["probe"]),
                json!(["getCapabilities", caps]),
                json!(["getCapabilities", caps])
            ])
        );
    }
}

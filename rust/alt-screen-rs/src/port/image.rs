//! The Kitty image registry and the image-line helpers `layout.ts` uses from `terminal-image.ts`:
//! `registerKittyImageMetadata`, `getMaxKittyImageRows`, `getKittyImageMetadata`, `cropKittyImageLine` and
//! `isImageLine`. Shared with terminal-image-state-rs: copied from rust/terminal-image-state-rs/src/port.rs, with
//! metadata as numbers (the wrapper registers numbers only). Copied from rust/layout-rs/src/port/image.rs, plus
//! `getKittyImagePlacement`, `getKittyImagePlacementRows`, `getImageLineExtent` and `stripImageSequences`.

use serde_json::Value;

use std::sync::LazyLock;

use regex::Regex;

use super::utils::{js_max, js_min, width_of};
use crate::js;

const KITTY_PREFIX: &str = "\x1b_G";
const ITERM2_PREFIX: &str = "\x1b]1337;File=";

/// `KittyImageMetadata` (only what layout reads).
#[derive(Clone, Copy)]
pub(crate) struct Meta {
    id: f64,
    pub(crate) rows: f64,
    height_px: f64,
    width_px: f64,
    columns: Option<f64>,
    generation: f64,
}

#[derive(Default)]
pub(crate) struct Registry {
    images: Vec<Meta>,
    pub(crate) max_rows: f64,
    generation: f64,
}

/// `isImageLine`.
pub(crate) fn is_image_line(line: &str) -> bool {
    line.contains(KITTY_PREFIX) || line.contains(ITERM2_PREFIX)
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

impl Registry {
    /// Port of `registerKittyImageMetadata`.
    pub(crate) fn register(&mut self, metadata: &Value) {
        let field = |k| metadata.get(k).and_then(js::as_number).unwrap_or(f64::NAN);
        self.generation += 1.0;
        let meta = Meta {
            id: field("imageId"),
            rows: field("rows"),
            height_px: field("heightPx"),
            width_px: field("widthPx"),
            columns: metadata.get("columns").and_then(js::as_number),
            generation: self.generation,
        };
        self.max_rows = js_max(self.max_rows, meta.rows);
        self.images.retain(|m| m.id != meta.id);
        self.images.push(meta);
        if self.images.len() > 1000 {
            self.images.remove(0);
        }
    }

    /// Port of `getKittyImageMetadata`.
    pub(crate) fn metadata(&self, line: &str) -> Option<Meta> {
        let (start, semi) = kitty_controls(line)?;
        let id = control_number(&line[start + 3..semi], "i")?;
        self.images.iter().find(|m| m.id == id).copied()
    }

    /// Port of `cropKittyImageLine`.
    pub(crate) fn crop(&self, line: &str, hidden: f64, visible: f64) -> String {
        let (Some(meta), Some((start, semi))) = (self.metadata(line), kitty_controls(line)) else {
            return line.to_string();
        };
        let rows = meta.rows;
        if hidden < 0.0 || hidden >= rows || visible <= 0.0 {
            return line.to_string();
        }
        let cropped = js_min(visible, rows - hidden);
        if hidden == 0.0 && cropped == rows {
            return line.to_string();
        }
        let height = meta.height_px;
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
}

/// `getKittyImagePlacement`, as far as the alternate screen reads it.
pub(crate) struct Placement {
    pub(crate) image_id: f64,
    pub(crate) generation: f64,
    pub(crate) bytes: f64,
    pub(crate) decoded: f64,
    pub(crate) replacement: String,
}

const KITTY_PLACEMENT_CONTROL_KEYS: [&str; 17] = [
    "i", "p", "x", "y", "w", "h", "X", "Y", "c", "r", "C", "U", "z", "P", "Q", "H", "V",
];

/// `/(?:^|,)r=(\d+)(?:,|$)/`, when positive.
fn explicit_rows(controls: &str) -> Option<f64> {
    control_number(controls, "r").filter(|&r| r > 0.0)
}

impl Registry {
    fn lookup(&self, controls: &str) -> Option<&Meta> {
        let id = control_number(controls, "i")?;
        self.images.iter().find(|m| m.id == id)
    }
}

/// Port of `getKittyImagePlacementRows`.
pub(crate) fn placement_rows(reg: &Registry, line: &str) -> Option<f64> {
    let (start, semi) = kitty_controls(line)?;
    let controls = &line[start + 3..semi];
    explicit_rows(controls).or_else(|| reg.lookup(controls).map(|m| m.rows))
}

/// Port of `getKittyImagePlacement`.
pub(crate) fn kitty_placement(reg: &Registry, line: &str) -> Option<Placement> {
    let (start, semi) = kitty_controls(line)?;
    let controls = &line[start + 3..semi];
    let meta = reg.lookup(controls)?;
    let (mut command, mut command_controls) = (start, controls);
    let end = loop {
        let end = command + 3 + line[command + 3..].find("\x1b\\")? + 2;
        if !command_controls.split(',').any(|c| c == "m=1") {
            break end;
        }
        command = end;
        if !line[command..].starts_with(KITTY_PREFIX) {
            return None;
        }
        let c = line[command + 3..].find(';')?;
        command_controls = &line[command + 3..command + 3 + c];
    };
    let kept: Vec<&str> = controls
        .split(',')
        .filter(|c| KITTY_PLACEMENT_CONTROL_KEYS.contains(&c.split('=').next().unwrap_or("")))
        .collect();
    let sequence = format!("\x1b_Ga=p,q=2,{}\x1b\\", kept.join(","));
    Some(Placement {
        image_id: meta.id,
        generation: meta.generation,
        bytes: line[start..end].encode_utf16().count() as f64,
        decoded: meta.width_px * meta.height_px * 4.0,
        replacement: format!("{}{sequence}{}", &line[..start], &line[end..]),
    })
}

/// Port of `getImageLineExtent`: `(firstRow, lastRow, startCol, endCol)`.
pub(crate) fn image_extent(reg: &Registry, line: &str) -> Option<(f64, f64, f64, f64)> {
    if let Some(kitty_start) = line.find(KITTY_PREFIX) {
        let controls = kitty_controls(line).map_or("", |(s, semi)| &line[s + 3..semi]);
        let columns =
            control_number(controls, "c").or_else(|| reg.lookup(controls).and_then(|m| m.columns));
        let start_col = width_of(&line[..kitty_start]);
        let rows = placement_rows(reg, line).unwrap_or(1.0);
        return Some((
            0.0,
            rows - 1.0,
            start_col,
            start_col + columns.unwrap_or(f64::INFINITY),
        ));
    }
    let iterm2_start = line.find(ITERM2_PREFIX)?;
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
    Some((
        first_row,
        0.0,
        start_col,
        start_col + width.unwrap_or(f64::INFINITY),
    ))
}

static KITTY_SEQUENCE: LazyLock<Regex> = LazyLock::new(|| {
    // INFALLIBLE: a constant pattern.
    Regex::new(r"\x1b_G[^\x1b]*\x1b\\").unwrap()
});
static ITERM2_SEQUENCE: LazyLock<Regex> = LazyLock::new(|| {
    // INFALLIBLE: a constant pattern; JS `\d` without `u` is ASCII.
    Regex::new(r"(?:\x1b\[[0-9]+A)?\x1b\]1337;File=[^\x07]*\x07").unwrap()
});

/// `stripImageSequences`.
pub(crate) fn strip_image_sequences(line: &str) -> String {
    let kitty = KITTY_SEQUENCE.replace_all(line, "");
    ITERM2_SEQUENCE.replace_all(&kitty, "").into_owned()
}

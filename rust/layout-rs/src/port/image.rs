//! The Kitty image registry and the image-line helpers `layout.ts` uses from `terminal-image.ts`:
//! `registerKittyImageMetadata`, `getMaxKittyImageRows`, `getKittyImageMetadata`, `cropKittyImageLine` and
//! `isImageLine`. Shared with terminal-image-state-rs: copied from rust/terminal-image-state-rs/src/port.rs, with
//! metadata as numbers (the wrapper registers numbers only).

use serde_json::Value;

use super::utils::{js_max, js_min};
use crate::js;

const KITTY_PREFIX: &str = "\x1b_G";
const ITERM2_PREFIX: &str = "\x1b]1337;File=";

/// `KittyImageMetadata` (only what layout reads).
#[derive(Clone, Copy)]
pub(crate) struct Meta {
    id: f64,
    pub(crate) rows: f64,
    height_px: f64,
}

#[derive(Default)]
pub(crate) struct Registry {
    images: Vec<Meta>,
    pub(crate) max_rows: f64,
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
        let meta = Meta {
            id: field("imageId"),
            rows: field("rows"),
            height_px: field("heightPx"),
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

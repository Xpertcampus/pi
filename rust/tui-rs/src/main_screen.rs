//! `TuiMainScreen` (`packages/tui/src/tui-main-screen.ts`, research/tui.md section 1): the differential renderer of
//! the main screen and its scrollback. Shared with main-screen-rs (copied from rust/main-screen-rs/src/port.rs, gated
//! byte for byte there): `doRender` with its full and partial redraws, Kitty image blocks, hardware cursor placement,
//! the crash of a line wider than the terminal, `beforeTerminalStop` and `captureRenderState`/`restoreRenderState`
//! (a clone of the state); the recording terminal became the real one.
//!
//! shortcut: the 1 MiB `BoundedTerminalWriter` writes each frame in one piece (chunks mean nothing, trap 30), and the
//! `PI_TUI_DEBUG_REDRAW` log is left out; the Kitty image registry is
//! empty (images are declined), so blocks are one row.

use std::path::Path;

use crate::js;
use crate::runtime;
use crate::terminal::ProcessTerminal;
use crate::tui::{
    Renderer, StopOptions, Tui, apply_line_resets, extract_cursor_position, is_image_line,
    strip_osc133,
};
use crate::utils::width_of;

/// `TuiMainScreenRenderState` and the Kitty ids of `previousLines`.
#[derive(Clone, Default)]
pub struct MainScreen {
    previous_lines: Vec<String>,
    previous_kitty_ids: Vec<f64>,
    previous_width: i64,
    previous_height: i64,
    cursor_row: i64,
    hardware_cursor_row: i64,
    max_lines_rendered: i64,
    previous_viewport_top: i64,
}

impl MainScreen {
    /// `resetRenderState()`.
    pub fn reset_render_state(&mut self) {
        self.previous_lines.clear();
        self.previous_width = -1;
        self.previous_height = -1;
        self.cursor_row = 0;
        self.hardware_cursor_row = 0;
        self.max_lines_rendered = 0;
        self.previous_viewport_top = 0;
    }

    /// `restoreRenderState(state)`: image lines come back empty, with no Kitty ids.
    pub fn restore_render_state(&mut self, state: &MainScreen) {
        *self = state.clone();
        for line in &mut self.previous_lines {
            if is_image_line(line) {
                line.clear();
            }
        }
        self.previous_kitty_ids.clear();
    }

    /// `beforeTerminalStop`: leave the cursor on a fresh line below the content.
    pub fn before_terminal_stop(&self, terminal: &ProcessTerminal, options: StopOptions) {
        if options.preserve_screen || self.previous_lines.is_empty() {
            return;
        }
        terminal.write(" ");
        let moves = move_by(self.previous_lines.len() as i64 - self.hardware_cursor_row);
        if !moves.is_empty() {
            terminal.write(&moves);
        }
        terminal.write("\r\n");
    }
}

// ---- Kitty image blocks (terminal-image.ts), shared with main-screen-rs ----

/// `/\x1b_G([^;]*);/`'s group.
fn kitty_controls(line: &str) -> Option<&str> {
    let start = line.find("\x1b_G")? + 3;
    line[start..]
        .find(';')
        .map(|semi| &line[start..start + semi])
}

/// `parseKittyImageHeader`: `(ids, rows)`.
fn parse_kitty_image_header(line: &str) -> Option<(Vec<f64>, f64)> {
    let params = kitty_controls(line)?;
    let mut ids = Vec::new();
    let mut rows = 1.0;
    for param in params.split(',') {
        let mut kv = param.splitn(3, '=');
        let key = kv.next().unwrap_or("");
        let Some(value) = kv.next() else { continue };
        let v: f64 = value.trim().parse().unwrap_or(f64::NAN);
        if v.fract() != 0.0 || !v.is_finite() || v <= 0.0 || v > f64::from(u32::MAX) {
            continue;
        }
        match key {
            "i" => ids.push(v),
            "r" => rows = v,
            _ => {}
        }
    }
    Some((ids, rows))
}

fn kitty_ids(line: &str) -> Vec<f64> {
    parse_kitty_image_header(line).map_or_else(Vec::new, |(ids, _)| ids)
}

/// `getKittyImageReservedRows`.
fn reserved_rows(lines: &[String], index: usize, max_index: i64) -> i64 {
    let rows = lines
        .get(index)
        .and_then(|l| parse_kitty_image_header(l))
        .map_or(1.0, |(_, r)| r);
    if rows <= 1.0 {
        return 1;
    }
    let max_rows = (rows as i64)
        .min(max_index - index as i64 + 1)
        .min((lines.len() - index) as i64);
    let mut reserved = 1;
    while reserved < max_rows {
        let line = &lines[index + reserved as usize];
        if is_image_line(line) || width_of(line) > 0.0 {
            break;
        }
        reserved += 1;
    }
    reserved
}

/// `collectKittyImageIds`: a `Set`, in insertion order.
fn collect_kitty_ids(lines: &[String]) -> Vec<f64> {
    let mut ids = Vec::new();
    for id in lines.iter().flat_map(|l| kitty_ids(l)) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}

/// `deleteKittyImage`.
fn delete_kitty_images(ids: &[f64]) -> String {
    ids.iter()
        .map(|&id| format!("\x1b_Ga=d,d=I,i={},q=2\x1b\\", js::number_to_string(id)))
        .collect()
}

/// `computeLineDiff`.
fn line_diff(target: i64, hardware_row: i64, prev_viewport_top: i64, viewport_top: i64) -> i64 {
    (target - viewport_top) - (hardware_row - prev_viewport_top)
}

fn move_by(diff: i64) -> String {
    match diff {
        d if d > 0 => format!("\x1b[{d}B"),
        d if d < 0 => format!("\x1b[{}A", -d),
        _ => String::new(),
    }
}

/// The frame being built, then written in one piece.
struct Out<'a> {
    terminal: &'a ProcessTerminal,
    buffer: String,
}

impl Out<'_> {
    fn append(&mut self, s: &str) {
        self.buffer.push_str(s);
    }

    fn flush(&mut self) {
        if !self.buffer.is_empty() {
            self.terminal.write(&std::mem::take(&mut self.buffer));
        }
    }
}

/// `positionHardwareCursor`.
fn position_hardware_cursor(
    tui: &Tui,
    s: &mut MainScreen,
    cursor: Option<(usize, f64)>,
    total: usize,
) {
    let Some((row, col)) = cursor.filter(|_| total > 0) else {
        tui.terminal.hide_cursor();
        return;
    };
    let target_row = (row as i64).min(total as i64 - 1).max(0);
    let target_col = col.max(0.0);
    let buffer = format!(
        "{}\x1b[{}G",
        move_by(target_row - s.hardware_cursor_row),
        js::number_to_string(target_col + 1.0)
    );
    tui.terminal.write(&buffer);
    s.hardware_cursor_row = target_row;
    if tui.get_show_hardware_cursor() {
        tui.terminal.show_cursor();
    } else {
        tui.terminal.hide_cursor();
    }
}

/// `expandChangedRangeForKittyImages`.
fn expand_for_kitty_images(
    s: &MainScreen,
    first: i64,
    last: i64,
    new_lines: &[String],
) -> (i64, i64) {
    let (mut ef, mut el) = (first, last);
    for lines in [&s.previous_lines[..], new_lines] {
        for i in 0..lines.len() {
            if kitty_ids(&lines[i]).is_empty() {
                continue;
            }
            let ii = i as i64;
            let block_end = ii + reserved_rows(lines, i, lines.len() as i64 - 1) - 1;
            if ii >= first || (ii <= last && block_end >= first) {
                ef = ef.min(ii);
                el = el.max(block_end);
            }
        }
    }
    (ef, el)
}

/// `deleteChangedKittyImages`.
fn delete_changed_kitty_images(s: &MainScreen, first: i64, last: i64) -> String {
    if first < 0 || last < first {
        return String::new();
    }
    let prev = &s.previous_lines;
    let max_line = last.min(prev.len() as i64 - 1);
    let mut ids = Vec::new();
    for i in first..=max_line {
        for id in kitty_ids(&prev[i as usize]) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    delete_kitty_images(&ids)
}

/// `fullRender(clear)`.
fn full_render(
    tui: &Tui,
    s: &mut MainScreen,
    clear: bool,
    new_lines: Vec<String>,
    height: i64,
    width: i64,
    cursor: Option<(usize, f64)>,
) {
    tui.full_redraw_count.set(tui.full_redraw_count.get() + 1);
    let mut out = Out {
        terminal: &tui.terminal,
        buffer: String::new(),
    };
    out.append("\x1b[?2026h");
    if clear {
        out.append(&delete_kitty_images(&s.previous_kitty_ids));
        out.append("\x1b[2J\x1b[H\x1b[3J");
    }
    let mut i = 0;
    while i < new_lines.len() {
        if i > 0 {
            out.append("\r\n");
        }
        let line = &new_lines[i];
        let reserved = if is_image_line(line) {
            reserved_rows(&new_lines, i, new_lines.len() as i64 - 1)
        } else {
            1
        };
        if reserved > 1 && reserved <= height {
            out.append(&"\r\n".repeat(reserved as usize - 1));
            out.append(&format!("\x1b[{}A", reserved - 1));
            out.append(line);
            out.append(&format!("\x1b[{}B", reserved - 1));
            i += reserved as usize;
            continue;
        }
        out.append(line);
        i += 1;
    }
    out.append("\x1b[?2026l");
    out.flush();
    let len = new_lines.len() as i64;
    s.cursor_row = (len - 1).max(0);
    s.hardware_cursor_row = s.cursor_row;
    s.max_lines_rendered = if clear {
        len
    } else {
        s.max_lines_rendered.max(len)
    };
    s.previous_viewport_top = (height.max(len) - height).max(0);
    position_hardware_cursor(tui, s, cursor, new_lines.len());
    s.previous_kitty_ids = collect_kitty_ids(&new_lines);
    s.previous_lines = new_lines;
    s.previous_width = width;
    s.previous_height = height;
}

/// The crash of a line wider than the terminal: the crash log, `stop()`, then the error, which ends the process as
/// an uncaught throw from a render does.
fn crash(tui: &Tui, i: usize, new_lines: &[String], width: i64) -> ! {
    let dir = tui.log_directory.clone().unwrap_or_else(std::env::temp_dir);
    let path = dir.join("pi-tui-crash.log");
    let line_width = js::number_to_string(width_of(&new_lines[i]));
    let mut data = vec![
        format!("Crash at {}", iso_now()),
        format!("Terminal width: {width}"),
        format!("Line {i} visible width: {line_width}"),
        String::new(),
        "=== All rendered lines ===".to_string(),
    ];
    for (idx, l) in new_lines.iter().enumerate() {
        data.push(format!(
            "[{idx}] (w={}) {l}",
            js::number_to_string(width_of(l))
        ));
    }
    data.push(String::new());
    let written =
        std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, data.join("\n")));
    let status = match written {
        Ok(()) => format!("Debug log written to: {}", path.display()),
        Err(e) => format!("Could not write debug log to {}: {e}", display_dir(&path)),
    };
    tui.stop(StopOptions::default());
    let message = [
        format!("Rendered line {i} exceeds terminal width ({line_width} > {width})."),
        String::new(),
        "This is likely caused by a custom TUI component not truncating its output.".into(),
        "Use visibleWidth() to measure and truncateToWidth() to truncate lines.".into(),
        String::new(),
        status,
    ]
    .join("\n");
    // shortcut: Node prints an uncaught Error with its stack; this prints the message the same way without one.
    eprintln!("Error: {message}");
    runtime::exit(1)
}

fn display_dir(path: &Path) -> String {
    path.display().to_string()
}

/// `new Date().toISOString()`.
fn iso_now() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs() as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        now.subsec_millis()
    )
}

/// `doRender()`.
pub(crate) fn do_render(tui: &Tui) {
    if tui.stopped.get() {
        return;
    }
    let cols = tui.terminal.columns();
    let rows = tui.terminal.rows();
    let rendered: Vec<String> = tui
        .render_children(cols)
        .iter()
        .map(|l| strip_osc133(l).to_string())
        .collect();
    let mut lines = tui.resolve_fake_cursors(rendered);
    let cursor = extract_cursor_position(&mut lines, rows);
    let new_lines = apply_line_resets(lines);
    let mut renderer = tui.renderer.borrow_mut();
    let Renderer::Main(s) = &mut *renderer else {
        return;
    };
    let result = render_lines(tui, s, new_lines, cols as i64, rows as i64, cursor);
    drop(renderer);
    if let Err((i, lines, width)) = result {
        crash(tui, i, &lines, width);
    }
}

type Crash = (usize, Vec<String>, i64);

fn render_lines(
    tui: &Tui,
    s: &mut MainScreen,
    new_lines: Vec<String>,
    width: i64,
    height: i64,
    cursor: Option<(usize, f64)>,
) -> Result<(), Crash> {
    let width_changed = s.previous_width != 0 && s.previous_width != width;
    let height_changed = s.previous_height != 0 && s.previous_height != height;
    let previous_buffer_length = if s.previous_height > 0 {
        s.previous_viewport_top + s.previous_height
    } else {
        height
    };
    let mut prev_viewport_top = if height_changed {
        (previous_buffer_length - height).max(0)
    } else {
        s.previous_viewport_top
    };
    let mut viewport_top = prev_viewport_top;
    let mut hardware_row = s.hardware_cursor_row;
    let new_len = new_lines.len() as i64;
    let prev_len = s.previous_lines.len() as i64;

    if prev_len == 0 && !width_changed && !height_changed {
        full_render(tui, s, false, new_lines, height, width, cursor);
        return Ok(());
    }
    if width_changed {
        full_render(tui, s, true, new_lines, height, width, cursor);
        return Ok(());
    }
    if height_changed && (tui.env)("TERMUX_VERSION").is_none_or(|v| v.is_empty()) {
        full_render(tui, s, true, new_lines, height, width, cursor);
        return Ok(());
    }
    if tui.clear_on_shrink.get() && new_len < s.max_lines_rendered {
        full_render(tui, s, true, new_lines, height, width, cursor);
        return Ok(());
    }

    let (mut first, mut last) = (-1_i64, -1_i64);
    for i in 0..new_lines.len().max(s.previous_lines.len()) {
        let old = s.previous_lines.get(i).map_or("", String::as_str);
        let new = new_lines.get(i).map_or("", String::as_str);
        if old != new {
            if first == -1 {
                first = i as i64;
            }
            last = i as i64;
        }
    }
    let appended = new_len > prev_len;
    if appended {
        if first == -1 {
            first = prev_len;
        }
        last = new_len - 1;
    }
    if first != -1 {
        (first, last) = expand_for_kitty_images(s, first, last, &new_lines);
    }
    let append_start = appended && first == prev_len && first > 0;

    if first == -1 {
        position_hardware_cursor(tui, s, cursor, new_lines.len());
        s.previous_viewport_top = prev_viewport_top;
        s.previous_height = height;
        return Ok(());
    }

    let mut out = Out {
        terminal: &tui.terminal,
        buffer: String::new(),
    };
    if first >= new_len {
        if prev_len > new_len {
            out.append("\x1b[?2026h");
            out.append(&delete_changed_kitty_images(s, first, last));
            let target_row = (new_len - 1).max(0);
            if target_row < prev_viewport_top {
                full_render(tui, s, true, new_lines, height, width, cursor);
                return Ok(());
            }
            let diff = line_diff(target_row, hardware_row, prev_viewport_top, viewport_top);
            out.append(&move_by(diff));
            out.append("\r");
            let extra = prev_len - new_len;
            if extra > height {
                full_render(tui, s, true, new_lines, height, width, cursor);
                return Ok(());
            }
            let clear_start = i64::from(new_len != 0);
            if extra > 0 && clear_start > 0 {
                out.append(&format!("\x1b[{clear_start}B"));
            }
            for i in 0..extra {
                out.append("\r\x1b[2K");
                if i < extra - 1 {
                    out.append("\x1b[1B");
                }
            }
            let move_back = (extra - 1 + clear_start).max(0);
            if move_back > 0 {
                out.append(&format!("\x1b[{move_back}A"));
            }
            out.append("\x1b[?2026l");
            out.flush();
            s.cursor_row = target_row;
            s.hardware_cursor_row = target_row;
        }
        position_hardware_cursor(tui, s, cursor, new_lines.len());
        s.previous_kitty_ids = collect_kitty_ids(&new_lines);
        s.previous_lines = new_lines;
        s.previous_width = width;
        s.previous_height = height;
        s.previous_viewport_top = prev_viewport_top;
        return Ok(());
    }

    if first < prev_viewport_top {
        full_render(tui, s, true, new_lines, height, width, cursor);
        return Ok(());
    }

    out.append("\x1b[?2026h");
    out.append(&delete_changed_kitty_images(s, first, last));
    let prev_viewport_bottom = prev_viewport_top + height - 1;
    let move_target = if append_start { first - 1 } else { first };
    if move_target > prev_viewport_bottom {
        let current_screen_row = (hardware_row - prev_viewport_top).min(height - 1).max(0);
        let move_to_bottom = height - 1 - current_screen_row;
        if move_to_bottom > 0 {
            out.append(&format!("\x1b[{move_to_bottom}B"));
        }
        let scroll = move_target - prev_viewport_bottom;
        out.append(&"\r\n".repeat(scroll as usize));
        prev_viewport_top += scroll;
        viewport_top += scroll;
        hardware_row = move_target;
    }
    let diff = line_diff(move_target, hardware_row, prev_viewport_top, viewport_top);
    out.append(&move_by(diff));
    out.append(if append_start { "\r\n" } else { "\r" });

    let render_end = last.min(new_len - 1);
    let mut i = first;
    while i <= render_end {
        if i > first {
            out.append("\r\n");
        }
        let line = &new_lines[i as usize];
        let is_image = is_image_line(line);
        let reserved = if is_image {
            reserved_rows(&new_lines, i as usize, render_end)
        } else {
            1
        };
        if reserved > 1 {
            if reserved > height {
                full_render(tui, s, true, new_lines, height, width, cursor);
                return Ok(());
            }
            out.append("\x1b[2K");
            out.append(&"\r\n\x1b[2K".repeat(reserved as usize - 1));
            out.append(&format!("\x1b[{}A", reserved - 1));
            out.append(line);
            out.append(&format!("\x1b[{}B", reserved - 1));
            i += reserved;
            continue;
        }
        out.append("\x1b[2K");
        if !is_image && width_of(line) > width as f64 {
            // The frame so far is dropped, as the original throws before writing it.
            return Err((i as usize, new_lines, width));
        }
        out.append(line);
        i += 1;
    }

    let mut final_row = render_end;
    if prev_len > new_len {
        if render_end < new_len - 1 {
            let move_down = new_len - 1 - render_end;
            out.append(&format!("\x1b[{move_down}B"));
            final_row = new_len - 1;
        }
        let extra = prev_len - new_len;
        out.append(&"\r\n\x1b[2K".repeat(extra as usize));
        out.append(&format!("\x1b[{extra}A"));
    }
    out.append("\x1b[?2026l");
    out.flush();

    s.cursor_row = (new_len - 1).max(0);
    s.hardware_cursor_row = final_row;
    s.max_lines_rendered = s.max_lines_rendered.max(new_len);
    s.previous_viewport_top = prev_viewport_top.max(final_row - height + 1);
    position_hardware_cursor(tui, s, cursor, new_lines.len());
    s.previous_kitty_ids = collect_kitty_ids(&new_lines);
    s.previous_lines = new_lines;
    s.previous_width = width;
    s.previous_height = height;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_moves() {
        assert_eq!(move_by(3), "\x1b[3B");
        assert_eq!(move_by(-2), "\x1b[2A");
        assert_eq!(move_by(0), "");
        assert_eq!(line_diff(5, 2, 0, 0), 3);
        assert!(iso_now().ends_with('Z'));
    }
}

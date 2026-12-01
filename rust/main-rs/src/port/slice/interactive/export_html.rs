//! `exportSessionToHtml` (`core/export-html/index.ts`): the session as a self-contained HTML page, the package's
//! template with the theme's colours as CSS variables and the session data embedded as base64 JSON.
//! shortcut: no custom tool renderers (`renderedTools`: only the built-in tools run here) and no theme other than the
//! system theme (startup declines the `theme` setting), so the theme's own export colours never apply.

use std::path::Path;

use base64::Engine;
use serde_json::Value;

/// `parseColor(color)` for `#rrggbb` and `rgb(r, g, b)`.
fn parse_color(color: &str) -> Option<(f64, f64, f64)> {
    if let Some(hex) = color
        .strip_prefix('#')
        .filter(|h| h.len() == 6 && h.chars().all(|c| c.is_ascii_hexdigit()))
    {
        let ch = |i: usize| f64::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0));
        return Some((ch(0), ch(2), ch(4)));
    }
    let inner = color
        .strip_prefix("rgb")?
        .trim_start()
        .strip_prefix('(')?
        .strip_suffix(')')?;
    let parts: Vec<f64> = inner
        .split(',')
        .map(|p| p.trim().parse::<u32>().ok().map(f64::from))
        .collect::<Option<_>>()?;
    (parts.len() == 3).then(|| (parts[0], parts[1], parts[2]))
}

/// `getLuminance(r, g, b)`.
fn luminance((r, g, b): (f64, f64, f64)) -> f64 {
    let linear = |c: f64| {
        let s = c / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

/// `adjustBrightness(color, factor)`.
fn adjust_brightness((r, g, b): (f64, f64, f64), factor: f64) -> String {
    let adjust = |c: f64| tui_rs::js::math_round(c * factor).clamp(0.0, 255.0);
    format!("rgb({}, {}, {})", adjust(r), adjust(g), adjust(b))
}

/// `deriveExportColors(baseColor)`: the page, card and info backgrounds.
fn derive_export_colors(base: &str) -> [String; 3] {
    let Some(rgb) = parse_color(base) else {
        return ["rgb(24, 24, 30)", "rgb(30, 30, 36)", "rgb(60, 55, 40)"].map(String::from);
    };
    let (r, g, b) = rgb;
    if luminance(rgb) > 0.5 {
        let info = format!(
            "rgb({}, {}, {})",
            (r + 10.0).min(255.0),
            (g + 5.0).min(255.0),
            (b - 20.0).max(0.0)
        );
        [adjust_brightness(rgb, 0.96), base.to_string(), info]
    } else {
        let info = format!(
            "rgb({}, {}, {})",
            (r + 20.0).min(255.0),
            (g + 15.0).min(255.0),
            b
        );
        [
            adjust_brightness(rgb, 0.7),
            adjust_brightness(rgb, 0.85),
            info,
        ]
    }
}

/// `text.replace(pattern, replacement)` with a string pattern and a string replacement: the first occurrence, with
/// `$$`, `$&`, `` $` `` and `$'` in the replacement expanded (GetSubstitution).
fn js_replace(text: &str, pattern: &str, replacement: &str) -> String {
    let Some(at) = text.find(pattern) else {
        return text.to_string();
    };
    let (before, after) = (&text[..at], &text[at + pattern.len()..]);
    let mut expanded = String::with_capacity(replacement.len());
    let mut chars = replacement.char_indices().peekable();
    while let Some((_, c)) = chars.next() {
        let next = chars.peek().map(|&(_, n)| n);
        match (c, next) {
            ('$', Some('$')) => expanded.push('$'),
            ('$', Some('&')) => expanded.push_str(pattern),
            ('$', Some('`')) => expanded.push_str(before),
            ('$', Some('\'')) => expanded.push_str(after),
            _ => {
                expanded.push(c);
                continue;
            }
        }
        chars.next();
    }
    format!("{before}{expanded}{after}")
}

/// `generateHtml(sessionData, themeName)`: each placeholder's first occurrence replaced, in the original's order.
/// The recorded build passes the values as replacement strings, so `$$` and `$&` in the scripts are expanded (the
/// source has since passed functions instead); rebuild, record again and replace literally when that ships.
pub fn generate_html(
    template_dir: &Path,
    colors: &[(String, String)],
    session_data: &Value,
) -> Result<String, String> {
    let read = |name: &str| {
        let path = template_dir.join(name);
        std::fs::read_to_string(&path)
            .map_err(|e| super::super::tools::path_utils::fs_error(&e, "open", path.to_str()))
    };
    let (template, css, js) = (
        read("template.html")?,
        read("template.css")?,
        read("template.js")?,
    );
    let (marked, cjk, hljs) = (
        read("vendor/marked.min.js")?,
        read("vendor/marked-cjk-friendly.min.js")?,
        read("vendor/highlight.min.js")?,
    );
    let user_bg = colors
        .iter()
        .find(|(k, _)| k == "userMessageBg")
        .map_or("#343541", |(_, v)| v.as_str());
    let [page, card, info] = derive_export_colors(user_bg);
    let mut vars: Vec<String> = colors.iter().map(|(k, v)| format!("--{k}: {v};")).collect();
    vars.extend([
        format!("--exportPageBg: {page};"),
        format!("--exportCardBg: {card};"),
        format!("--exportInfoBg: {info};"),
    ]);
    let mut css = css;
    for (pattern, value) in [
        ("{{THEME_VARS}}", vars.join("\n      ")),
        ("{{BODY_BG}}", page),
        ("{{CONTAINER_BG}}", card),
        ("{{INFO_BG}}", info),
    ] {
        css = js_replace(&css, pattern, &value);
    }
    let data =
        base64::engine::general_purpose::STANDARD.encode(super::super::ai::stringify(session_data));
    let mut html = template;
    for (pattern, value) in [
        ("{{CSS}}", &css),
        ("{{JS}}", &js),
        ("{{SESSION_DATA}}", &data),
        ("{{MARKED_JS}}", &marked),
        ("{{MARKED_CJK_FRIENDLY_JS}}", &cjk),
        ("{{HIGHLIGHT_JS}}", &hljs),
    ] {
        html = js_replace(&html, pattern, value);
    }
    Ok(html)
}

/// `getExportTemplateDir()`: the package's `src` (or `dist`) `core/export-html`.
pub fn template_dir(package_dir: &Path) -> std::path::PathBuf {
    let src_or_dist = if package_dir.join("src").exists() {
        "src"
    } else {
        "dist"
    };
    package_dir
        .join(src_or_dist)
        .join("core")
        .join("export-html")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_backgrounds_follow_the_user_message_colour() {
        assert_eq!(
            derive_export_colors("#343541"),
            ["rgb(36, 37, 46)", "rgb(44, 45, 55)", "rgb(72, 68, 65)"].map(String::from)
        );
        assert_eq!(derive_export_colors("#f0f0f0")[0], "rgb(230, 230, 230)");
        assert_eq!(derive_export_colors("oklch(1 0 0)")[0], "rgb(24, 24, 30)");
        assert_eq!(parse_color("rgb(1, 2,3)"), Some((1.0, 2.0, 3.0)));
    }

    #[test]
    fn replacement_strings_expand_dollar_patterns_as_javascript_does() {
        assert_eq!(
            js_replace("a{{X}}b", "{{X}}", "[$$|$&|$`|$'|$1|$]"),
            "a[$|{{X}}|a|b|$1|$]b"
        );
        assert_eq!(js_replace("none", "{{X}}", "$$"), "none");
    }
}

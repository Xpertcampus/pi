//! The interactive theme: `modes/interactive/theme/system-theme.ts` (the generated `system` theme, all of it),
//! `theme-tokens.ts`, and the parts of `theme.ts` the slice draws with: `Theme` (`fg`, `bg`, `getFgAnsi`, the dim
//! tokens, the colour mode), the terminal colour state (`setTerminalColors`, `markTerminalColorsPending`,
//! `getTerminalTheme`) and `createSystemTheme`.
//!
//! shortcut: only the `system` theme is ported (no `dark`/`light` files, custom or extension themes, no watcher);
//! `interactive::prepare` declines a `theme` setting and `--theme`; add the files with the `/settings` slice.

use std::collections::HashMap;

use serde_json::{Value, json};
use tui_rs::colors;
use tui_rs::tui::{Rgb, TerminalColors};

pub const SYSTEM_THEME_NAME: &str = "system";

/// `THEME_TOKENS` in their order, with `true` for the background slot.
pub const THEME_TOKENS: [(&str, bool); 51] = [
    ("accent", false),
    ("border", false),
    ("borderAccent", false),
    ("borderMuted", false),
    ("success", false),
    ("error", false),
    ("warning", false),
    ("muted", false),
    ("dim", false),
    ("text", false),
    ("thinkingText", false),
    ("scrollbarTrack", false),
    ("scrollbarThumb", false),
    ("selectedBg", true),
    ("searchMatchBg", true),
    ("searchMatchText", false),
    ("userMessageBg", true),
    ("userMessageText", false),
    ("customMessageBg", true),
    ("customMessageText", false),
    ("customMessageLabel", false),
    ("toolPendingBg", true),
    ("toolSuccessBg", true),
    ("toolErrorBg", true),
    ("toolTitle", false),
    ("toolOutput", false),
    ("mdHeading", false),
    ("mdLink", false),
    ("mdLinkUrl", false),
    ("mdCode", false),
    ("mdCodeBlock", false),
    ("mdCodeBlockBorder", false),
    ("mdQuote", false),
    ("mdQuoteBorder", false),
    ("mdHr", false),
    ("mdListBullet", false),
    ("toolDiffAdded", false),
    ("toolDiffRemoved", false),
    ("toolDiffContext", false),
    ("syntaxComment", false),
    ("syntaxKeyword", false),
    ("syntaxFunction", false),
    ("syntaxVariable", false),
    ("syntaxString", false),
    ("syntaxNumber", false),
    ("syntaxType", false),
    ("syntaxOperator", false),
    ("syntaxPunctuation", false),
    ("thinkingOff", false),
    ("thinkingMinimal", false),
    ("thinkingLow", false),
];

/// The tokens after `thinkingLow` (`THEME_TOKENS` continued; split for the array length).
const MORE_TOKENS: [(&str, bool); 5] = [
    ("thinkingMedium", false),
    ("thinkingHigh", false),
    ("thinkingXhigh", false),
    ("thinkingMax", false),
    ("bashMode", false),
];

fn all_tokens() -> impl Iterator<Item = (&'static str, bool)> {
    THEME_TOKENS.into_iter().chain(MORE_TOKENS)
}

fn is_background(token: &str) -> bool {
    all_tokens().any(|(t, bg)| t == token && bg)
}

// ============================================================================
// system-theme.ts: recipe
// ============================================================================

struct Family {
    hue: f64,
    min: f64,
    max: f64,
    slot: usize,
}

fn family(name: &str) -> Family {
    let f = |hue, min, max, slot| Family {
        hue,
        min,
        max,
        slot,
    };
    match name {
        "neutral" => f(231.49, 0.02, 0.08, 8),
        "blue" => f(231.49, 0.1, 0.68, 4),
        "green" => f(158.68, 0.1, 0.76, 2),
        "red" => f(20.0, 0.1, 0.92, 1),
        "yellow" => f(82.36, 0.5, 1.0, 3),
        "orange" => f(52.0, 0.12, 0.85, 3),
        "violet" => f(295.0, 0.2, 0.6, 5),
        "calamine" => f(202.43, 0.1, 0.74, 6),
        "thinkingSlate" => f(231.49, 0.08, 0.2, 4),
        "thinkingBlue" => f(231.49, 0.2, 0.45, 4),
        "thinkingPeriwinkle" => f(263.25, 0.3, 0.6, 6),
        "thinkingViolet" => f(295.0, 0.4, 0.75, 5),
        "thinkingMagenta" => f(337.5, 0.5, 0.85, 13),
        _ => f(20.0, 0.95, 1.0, 1), // thinkingRed
    }
}

/// `TOKEN_FAMILIES`, in its key order (the order of the generated result).
const TOKEN_FAMILIES: [(&str, &str); 56] = [
    ("selectedBg", "blue"),
    ("searchMatchBg", "orange"),
    ("userMessageBg", "blue"),
    ("customMessageBg", "violet"),
    ("toolPendingBg", "neutral"),
    ("toolSuccessBg", "green"),
    ("toolErrorBg", "red"),
    ("text", "neutral"),
    ("userMessageText", "neutral"),
    ("customMessageText", "neutral"),
    ("toolTitle", "neutral"),
    ("syntaxOperator", "neutral"),
    ("syntaxPunctuation", "neutral"),
    ("muted", "neutral"),
    ("dim", "neutral"),
    ("thinkingText", "neutral"),
    ("toolOutput", "neutral"),
    ("mdLinkUrl", "neutral"),
    ("mdQuote", "neutral"),
    ("mdQuoteBorder", "neutral"),
    ("mdHr", "neutral"),
    ("mdCodeBlockBorder", "neutral"),
    ("toolDiffContext", "neutral"),
    ("syntaxComment", "neutral"),
    ("scrollbarTrack", "neutral"),
    ("scrollbarThumb", "neutral"),
    ("searchMatchText", "neutral"),
    ("borderMuted", "neutral"),
    ("accent", "violet"),
    ("borderAccent", "violet"),
    ("customMessageLabel", "violet"),
    ("mdCode", "violet"),
    ("mdListBullet", "violet"),
    ("syntaxType", "violet"),
    ("border", "blue"),
    ("mdLink", "blue"),
    ("syntaxKeyword", "blue"),
    ("syntaxVariable", "calamine"),
    ("success", "green"),
    ("mdCodeBlock", "green"),
    ("toolDiffAdded", "green"),
    ("bashMode", "green"),
    ("syntaxNumber", "green"),
    ("error", "red"),
    ("toolDiffRemoved", "red"),
    ("warning", "yellow"),
    ("mdHeading", "yellow"),
    ("syntaxFunction", "yellow"),
    ("syntaxString", "orange"),
    ("thinkingOff", "neutral"),
    ("thinkingMinimal", "thinkingSlate"),
    ("thinkingLow", "thinkingBlue"),
    ("thinkingMedium", "thinkingPeriwinkle"),
    ("thinkingHigh", "thinkingViolet"),
    ("thinkingXhigh", "thinkingMagenta"),
    ("thinkingMax", "thinkingRed"),
];

fn token_family(token: &str) -> Family {
    family(
        TOKEN_FAMILIES
            .iter()
            .find(|(t, _)| *t == token)
            .map_or("neutral", |(_, f)| f),
    )
}

/// `TOKEN_SLOTS`.
fn token_slot(token: &str) -> Option<usize> {
    match token {
        "syntaxString" => Some(2),
        "syntaxNumber" => Some(5),
        "searchMatchBg" => Some(3),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Appearance {
    Dark,
    Light,
}

impl Appearance {
    pub fn name(self) -> &'static str {
        match self {
            Appearance::Dark => "dark",
            Appearance::Light => "light",
        }
    }
}

struct Curve {
    coefficients: [f64; 6],
    reachable: (f64, f64),
}

const fn curve(coefficients: [f64; 6], lo: f64, hi: f64) -> Curve {
    Curve {
        coefficients,
        reachable: (lo, hi),
    }
}

/// `LEVELS[level][appearance]`.
fn level_curve(level: &str, appearance: Appearance) -> Curve {
    let dark = appearance == Appearance::Dark;
    match (level, dark) {
        ("panel", true) => curve(
            [0.29131, -0.39746, 2.33185, -0.85524, -1.2076, 0.86276],
            0.0,
            0.979,
        ),
        ("panel", false) => curve(
            [-3.74073, 27.94549, -78.44258, 112.6798, -79.60015, 22.11277],
            0.348,
            1.0,
        ),
        ("track", true) => curve(
            [0.39028, -0.23015, 0.83573, 2.43829, -4.38292, 2.01582],
            0.0,
            0.946,
        ),
        ("track", false) => curve(
            [
                -5.24921, 38.37322, -107.28833, 152.10005, -106.17127, 29.18061,
            ],
            0.368,
            1.0,
        ),
        ("thinking0", true) => curve(
            [0.52988, -0.05809, -0.30924, 4.63567, -6.52933, 2.89108],
            0.0,
            0.873,
        ),
        ("thinking0", false) => curve(
            [
                -28.27749, 182.85284, -469.62416, 603.15916, -384.59976, 97.35147,
            ],
            0.51,
            1.0,
        ),
        ("thinking1", true) => curve(
            [0.55278, -0.03667, -0.45659, 4.95347, -6.90265, 3.0706],
            0.0,
            0.858,
        ),
        ("thinking1", false) => curve(
            [
                -37.10484, 235.86282, -596.62344, 754.3633, -474.00763, 118.3551,
            ],
            0.535,
            1.0,
        ),
        ("thinking2", true) => curve(
            [0.57486, -0.01765, -0.58987, 5.25227, -7.27175, 3.25532],
            0.0,
            0.842,
        ),
        ("thinking2", false) => curve(
            [
                -59.89653, 377.05024, -945.07843, 1182.03145, -734.96375, 181.68658,
            ],
            0.556,
            1.0,
        ),
        ("thinking3", true) => curve(
            [0.59621, -0.00062, -0.71148, 5.53588, -7.6392, 3.44606],
            0.0,
            0.827,
        ),
        ("thinking3", false) => curve(
            [
                -72.07122,
                445.84082,
                -1099.57352,
                1353.88793,
                -829.53392,
                202.26164,
            ],
            0.58,
            1.0,
        ),
        ("thinking4", true) => curve(
            [0.61691, 0.01462, -0.82288, 5.80651, -8.00641, 3.64333],
            0.0,
            0.811,
        ),
        ("thinking4", false) => curve(
            [
                -110.14338,
                674.21488,
                -1645.75941,
                2004.32367,
                -1215.15899,
                293.3183,
            ],
            0.6,
            1.0,
        ),
        ("thinking5", true) => curve(
            [0.63702, 0.02826, -0.92498, 6.06465, -8.37246, 3.84651],
            0.0,
            0.795,
        ),
        ("thinking5", false) => curve(
            [
                -175.47701,
                1063.54495,
                -2570.70594,
                3098.80776,
                -1860.15527,
                444.76392,
            ],
            0.62,
            1.0,
        ),
        ("thinking6", true) => curve(
            [0.65658, 0.04044, -1.01835, 6.30989, -8.73529, 4.05439],
            0.0,
            0.779,
        ),
        ("thinking6", false) => curve(
            [
                -183.81712,
                1094.70055,
                -2602.68539,
                3088.71276,
                -1826.91131,
                430.75931,
            ],
            0.643,
            1.0,
        ),
        ("subtle", true) => curve(
            [0.56762, -0.02475, -0.5383, 5.12628, -7.10931, 3.17324],
            0.0,
            0.848,
        ),
        ("subtle", false) => curve(
            [
                -232.85459,
                1376.54473,
                -3249.11801,
                3827.91186,
                -2248.29472,
                526.55751,
            ],
            0.657,
            1.0,
        ),
        ("thumb", true) => curve(
            [0.60323, 0.00278, -0.73328, 5.57157, -7.68067, 3.46933],
            0.0,
            0.823,
        ),
        ("thumb", false) => curve(
            [
                -82.89897,
                511.01355,
                -1255.98095,
                1540.76821,
                -940.68087,
                228.58523,
            ],
            0.586,
            1.0,
        ),
        ("readable", true) => curve(
            [0.66937, 0.04704, -1.06871, 6.43941, -8.9332, 4.17229],
            0.0,
            0.77,
        ),
        ("readable", false) => curve(
            [
                -1554.52576,
                8733.56817,
                -19604.93507,
                21977.72696,
                -12300.99599,
                2749.81288,
            ],
            0.751,
            1.0,
        ),
        ("emphasis", true) => curve(
            [0.7303, 0.07695, -1.31626, 7.1681, -10.14436, 4.92846],
            0.0,
            0.712,
        ),
        ("emphasis", false) => curve(
            [
                -4948.31942,
                26870.91986,
                -58334.48399,
                63280.17197,
                -34298.01053,
                7430.30146,
            ],
            0.811,
            1.0,
        ),
        ("textOnPanel", true) => curve(
            [0.86713, 0.05232, -0.89428, 4.79014, -5.5432, 1.75023],
            0.0,
            0.542,
        ),
        ("textOnPanel", false) => curve(
            [
                -8570.89457,
                43954.60805,
                -90084.00702,
                92220.6791,
                -47152.15802,
                9632.27113,
            ],
            0.867,
            1.0,
        ),
        ("text", true) => curve(
            [0.89242, 0.02311, -0.44862, 2.34417, -0.06084, -2.63844],
            0.0,
            0.5,
        ),
        _ => curve(
            [
                -2004.67048,
                6664.47299,
                -6060.70202,
                -1792.61209,
                5133.82359,
                -1939.85583,
            ],
            0.894,
            1.0,
        ),
    }
}

/// A rule: `token` must reach `level` on each surface in `on`.
struct Rule {
    token: &'static str,
    on: Vec<&'static str>,
    level: &'static str,
}

const TOOL_PANELS: [&str; 3] = ["toolPendingBg", "toolSuccessBg", "toolErrorBg"];
const MESSAGE_PANELS: [&str; 2] = ["userMessageBg", "customMessageBg"];
const PANELS: [&str; 7] = [
    "userMessageBg",
    "toolPendingBg",
    "toolSuccessBg",
    "toolErrorBg",
    "selectedBg",
    "searchMatchBg",
    "customMessageBg",
];
const THINKING: [&str; 7] = [
    "thinkingOff",
    "thinkingMinimal",
    "thinkingLow",
    "thinkingMedium",
    "thinkingHigh",
    "thinkingXhigh",
    "thinkingMax",
];
const THINKING_LEVELS: [&str; 7] = [
    "thinking0",
    "thinking1",
    "thinking2",
    "thinking3",
    "thinking4",
    "thinking5",
    "thinking6",
];
/// Text-level tokens that take the terminal's foreground.
const FOREGROUND_TOKENS: [&str; 3] = ["text", "userMessageText", "toolTitle"];
/// WCAG 2 contrast ratio that body text must reach on the surfaces it is drawn on.
const TEXT_MINIMUM_WCAG_CONTRAST: f64 = 4.5;

fn surfaces(groups: &[&[&'static str]]) -> Vec<&'static str> {
    groups.iter().flat_map(|g| g.iter().copied()).collect()
}

/// `RULES`.
fn rules() -> Vec<Rule> {
    let mut rules = Vec::new();
    let mut each = |tokens: &[&'static str], on: Vec<&'static str>, level: &'static str| {
        for t in tokens {
            rules.push(Rule {
                token: t,
                on: on.clone(),
                level,
            });
        }
    };
    let bg = "background";
    each(&PANELS, vec![bg], "panel");
    each(&["text"], vec![bg], "text");
    each(&["text"], vec!["selectedBg"], "textOnPanel");
    each(&["userMessageText"], vec!["userMessageBg"], "textOnPanel");
    each(&["toolTitle"], TOOL_PANELS.to_vec(), "textOnPanel");
    each(
        &["accent", "success", "error", "warning"],
        surfaces(&[&[bg, "selectedBg"], &TOOL_PANELS]),
        "readable",
    );
    each(
        &["muted"],
        surfaces(&[&[bg, "selectedBg", "customMessageBg"], &TOOL_PANELS]),
        "readable",
    );
    each(
        &["dim"],
        surfaces(&[&[bg, "selectedBg", "customMessageBg"], &TOOL_PANELS]),
        "subtle",
    );
    each(&["thinkingText"], vec![bg], "readable");
    each(
        &["customMessageText"],
        surfaces(&[&["customMessageBg"], &TOOL_PANELS]),
        "readable",
    );
    each(
        &["customMessageLabel"],
        surfaces(&[&[bg, "customMessageBg", "selectedBg"], &TOOL_PANELS]),
        "readable",
    );
    each(
        &["toolOutput"],
        surfaces(&[&[bg], &TOOL_PANELS]),
        "readable",
    );
    each(
        &[
            "mdHeading",
            "mdLink",
            "mdLinkUrl",
            "mdCode",
            "mdQuote",
            "mdCodeBlockBorder",
            "mdListBullet",
        ],
        surfaces(&[&[bg], &MESSAGE_PANELS]),
        "readable",
    );
    each(
        &["mdCodeBlock"],
        surfaces(&[&[bg], &MESSAGE_PANELS, &TOOL_PANELS]),
        "readable",
    );
    each(
        &["toolDiffAdded", "toolDiffRemoved", "toolDiffContext"],
        surfaces(&[&[bg], &TOOL_PANELS]),
        "readable",
    );
    each(
        &[
            "syntaxComment",
            "syntaxKeyword",
            "syntaxFunction",
            "syntaxVariable",
            "syntaxString",
            "syntaxNumber",
            "syntaxType",
            "syntaxOperator",
            "syntaxPunctuation",
        ],
        surfaces(&[&[bg], &MESSAGE_PANELS, &TOOL_PANELS]),
        "readable",
    );
    each(&["searchMatchText"], vec!["searchMatchBg"], "readable");
    each(
        &["bashMode", "border", "borderAccent"],
        vec![bg],
        "readable",
    );
    each(&["borderMuted"], vec![bg], "subtle");
    each(
        &["mdQuoteBorder", "mdHr"],
        surfaces(&[&[bg], &MESSAGE_PANELS, &TOOL_PANELS]),
        "readable",
    );
    each(&["scrollbarTrack"], vec![bg], "track");
    each(&["scrollbarThumb"], vec!["scrollbarTrack"], "thumb");
    for (i, t) in THINKING.iter().enumerate() {
        each(&[t], vec![bg], THINKING_LEVELS[i]);
    }
    rules
}

/// `SOLVE_ORDER`: every surface before the tokens drawn on it.
fn solve_order(rules: &[Rule]) -> Vec<&'static str> {
    fn visit(token: &'static str, rules: &[Rule], order: &mut Vec<&'static str>) {
        if order.contains(&token) {
            return;
        }
        for rule in rules.iter().filter(|r| r.token == token) {
            for surface in &rule.on {
                if *surface != "background" {
                    visit(surface, rules, order);
                }
            }
        }
        order.push(token);
    }
    let mut order = Vec::new();
    for rule in rules {
        visit(rule.token, rules, &mut order);
    }
    order
}

// ============================================================================
// system-theme.ts: colour helpers over tui-rs's colors.ts port
// ============================================================================

type R<T> = Result<T, String>;

fn rgb_value(c: Rgb) -> Value {
    json!({ "kind": "rgb", "r": c.r, "g": c.g, "b": c.b })
}

fn read_rgb(v: &Value) -> Rgb {
    let f = |k: &str| v[k].as_f64().unwrap_or(f64::NAN);
    Rgb {
        r: f("r"),
        g: f("g"),
        b: f("b"),
    }
}

/// `colorToOklch(rgbColor(...))` as `(l, c, h)`.
fn oklch_of(c: Rgb) -> R<(f64, f64, f64)> {
    let v = colors::color_to_oklch(rgb_value(c))?;
    let f = |k: &str| v[k].as_f64().unwrap_or(f64::NAN);
    Ok((f("l"), f("c"), f("h")))
}

/// `colorToOkhsl(rgbColor(...))` as `(h, s, l)`.
fn okhsl_of(c: Rgb) -> R<(f64, f64, f64)> {
    let v = colors::color_to_okhsl(rgb_value(c))?;
    let f = |k: &str| v[k].as_f64().unwrap_or(f64::NAN);
    Ok((f("h"), f("s"), f("l")))
}

fn okhsl_color(h: f64, s: f64, l: f64) -> R<Rgb> {
    Ok(read_rgb(&colors::okhsl_color(h, s, l)?))
}

/// `colorToRgb(oklchColor(l, c, h))`.
fn oklch_to_rgb(l: f64, c: f64, h: f64) -> R<Rgb> {
    Ok(read_rgb(&colors::color_to_rgb(colors::oklch_color(
        l, c, h,
    )?)?))
}

/// OKLab lightness of an sRGB color, 0-1.
fn oklab_lightness(c: Rgb) -> R<f64> {
    Ok(oklch_of(c)?.0)
}

/// WCAG 2 relative luminance.
fn relative_luminance(c: Rgb) -> f64 {
    let linear = |channel: f64| {
        let value = channel / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}

/// WCAG 2 contrast ratio, 1-21.
fn wcag_contrast(first: Rgb, second: Rgb) -> f64 {
    let a = relative_luminance(first);
    let b = relative_luminance(second);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

const WHITE: Rgb = Rgb {
    r: 255.0,
    g: 255.0,
    b: 255.0,
};
const BLACK: Rgb = Rgb {
    r: 0.0,
    g: 0.0,
    b: 0.0,
};

/// `terminalAppearance(background, foreground)`.
fn terminal_appearance(background: Rgb, foreground: Option<Rgb>) -> R<Appearance> {
    let white = wcag_contrast(WHITE, background);
    let black = wcag_contrast(BLACK, background);
    if let Some(fg) = foreground {
        let fg_l = oklab_lightness(fg)?;
        let bg_l = oklab_lightness(background)?;
        if (fg_l - bg_l).abs() > 0.05 {
            let appearance = if fg_l > bg_l {
                Appearance::Dark
            } else {
                Appearance::Light
            };
            let best = if appearance == Appearance::Dark {
                white
            } else {
                black
            };
            if best >= TEXT_MINIMUM_WCAG_CONTRAST {
                return Ok(appearance);
            }
        }
    }
    Ok(if white >= black {
        Appearance::Dark
    } else {
        Appearance::Light
    })
}

/// `hexOf`.
fn hex_of(c: Rgb) -> String {
    let ch = |v: f64| format!("{:02x}", tui_rs::js::math_round(v) as i64);
    format!("#{}{}{}", ch(c.r), ch(c.g), ch(c.b))
}

/// `bellWeight`: a Gaussian (center 0.5, sigma 0.25), 0 at black and white, 1 in the middle.
fn bell_weight(lightness: f64) -> f64 {
    let gaussian = |x: f64| (-((x - 0.5).powi(2)) / (2.0 * 0.25f64.powi(2))).exp();
    (gaussian(lightness) - gaussian(0.0)) / (1.0 - gaussian(0.0))
}

/// `saturationCurve`.
fn saturation_curve(f: &Family, lightness: f64) -> f64 {
    let floor = if f.max > 0.0 { f.min / f.max } else { 1.0 };
    floor + (1.0 - floor) * bell_weight(lightness)
}

/// `levelTarget`: the target lightness, or `None` where the level cannot be reached.
fn level_target(level: &str, appearance: Appearance, surface_l: f64) -> Option<f64> {
    let c = level_curve(level, appearance);
    if surface_l < c.reachable.0 || surface_l > c.reachable.1 {
        return None;
    }
    Some(
        c.coefficients
            .iter()
            .enumerate()
            .fold(0.0, |sum, (power, k)| {
                sum + k * surface_l.powi(power as i32)
            }),
    )
}

/// `SourceColor`: OKHSL channels and the OKLCH chroma.
#[derive(Clone, Copy)]
struct Source {
    h: f64,
    s: f64,
    l: f64,
    chroma: f64,
}

fn source_of(c: Rgb) -> R<Source> {
    let (h, s, l) = okhsl_of(c)?;
    Ok(Source {
        h,
        s,
        l,
        chroma: oklch_of(c)?.1,
    })
}

/// `anchored`: a source colour's hue at another OKHSL lightness, its saturation and chroma falling off.
fn anchored(source: Source, f: &Family, lightness: f64, saturation: f64) -> R<Rgb> {
    let anchor = saturation_curve(f, source.l);
    let falloff = if anchor > 0.0 {
        (saturation_curve(f, lightness) / anchor).min(1.0)
    } else {
        1.0
    };
    let color = okhsl_color(source.h, source.s * falloff * saturation, lightness)?;
    let cap = source.chroma * falloff * saturation;
    let (l, c, _) = oklch_of(color)?;
    if c <= cap {
        Ok(color)
    } else {
        oklch_to_rgb(l, cap, source.h)
    }
}

/// `withTextContrast`.
fn with_text_contrast(color: Rgb, surfaces: &[Rgb], lighter: bool) -> R<Rgb> {
    let meets = |c: Rgb| {
        surfaces
            .iter()
            .all(|s| wcag_contrast(c, *s) >= TEXT_MINIMUM_WCAG_CONTRAST)
    };
    if meets(color) {
        return Ok(color);
    }
    let (h, s, l) = okhsl_of(color)?;
    let at = |lightness: f64| okhsl_color(h, s, lightness);
    let extreme = if lighter { 1.0 } else { 0.0 };
    if !meets(at(extreme)?) {
        return at(extreme);
    }
    let (mut low, mut high) = (l, extreme);
    for _ in 0..20 {
        let middle = (low + high) / 2.0;
        if meets(at(middle)?) {
            high = middle;
        } else {
            low = middle;
        }
    }
    at(high)
}

/// A token value of a generated theme: a hex colour, a palette index, or `""` (the terminal default).
#[derive(Clone, Debug, PartialEq)]
pub enum ColorValue {
    Hex(String),
    Index(usize),
    Default,
}

/// `SystemThemeColors`.
pub struct SystemThemeColors {
    pub colors: Vec<(&'static str, ColorValue)>,
    pub dim: Vec<&'static str>,
}

/// `indexedColors`: ANSI indices and the default colours, for terminals that reported nothing.
fn indexed_colors(saturation: f64) -> SystemThemeColors {
    let mut colors = Vec::new();
    let mut dim = Vec::new();
    for (token, family_name) in TOKEN_FAMILIES {
        if PANELS.contains(&token) {
            colors.push((token, ColorValue::Default));
            continue;
        }
        let neutral = family_name == "neutral";
        colors.push((
            token,
            if !neutral && saturation > 0.0 {
                ColorValue::Index(token_slot(token).unwrap_or(family(family_name).slot))
            } else {
                ColorValue::Default
            },
        ));
        if neutral && !FOREGROUND_TOKENS.contains(&token) {
            dim.push(token);
        }
    }
    SystemThemeColors { colors, dim }
}

/// `generateSystemThemeColors`.
pub fn generate_system_theme_colors(
    terminal: &TerminalColors,
    saturation: f64,
) -> R<SystemThemeColors> {
    let saturation = saturation.clamp(0.0, 1.0);
    let Some(background) = terminal.background else {
        return Ok(indexed_colors(saturation));
    };
    let foreground = terminal.foreground;
    let palette = match &terminal.palette {
        Some(p) if p.len() == 16 => Some(
            p.iter()
                .map(|c| source_of(*c))
                .collect::<R<Vec<Source>>>()?,
        ),
        _ => None,
    };
    let appearance = terminal_appearance(background, foreground)?;
    let lighter = appearance == Appearance::Dark;
    let extreme = if lighter { 1.0 } else { 0.0 };
    let background_l = oklab_lightness(background)?;
    let readable_floor = if lighter { "readable" } else { "subtle" };

    let paint = |token: &str, oklab_l: f64| -> R<Rgb> {
        let lightness = colors::oklab_to_okhsl_lightness(oklab_l);
        let f = token_family(token);
        match &palette {
            None => okhsl_color(
                f.hue,
                (f.min + (f.max - f.min) * bell_weight(lightness)) * saturation,
                lightness,
            ),
            Some(p) => anchored(
                p[token_slot(token).unwrap_or(f.slot)],
                &f,
                lightness,
                saturation,
            ),
        }
    };
    let target = |level: &str, surface_l: f64, t: f64| -> Option<f64> {
        let reached = level_target(level, appearance, surface_l);
        if reached.is_none() && t == 0.0 {
            return None;
        }
        let distance = reached.unwrap_or(extreme) - surface_l;
        let floor =
            level_target(readable_floor, appearance, surface_l).unwrap_or(extreme) - surface_l;
        let compressed = if distance.abs() > floor.abs() {
            distance - (distance - floor) * t.min(1.0)
        } else {
            distance
        };
        Some(surface_l + compressed * (1.0 - (t - 1.0).max(0.0)))
    };
    let extreme_text = if lighter { WHITE } else { BLACK };
    let readable = |c: Rgb| wcag_contrast(extreme_text, c) >= TEXT_MINIMUM_WCAG_CONTRAST;
    let limit_panel = |token: &str, l: f64| -> R<Rgb> {
        let color = paint(token, l)?;
        if readable(color) {
            return Ok(color);
        }
        let (mut low, mut high) = (background_l, l);
        for _ in 0..20 {
            let middle = (low + high) / 2.0;
            if readable(paint(token, middle)?) {
                low = middle;
            } else {
                high = middle;
            }
        }
        paint(token, low)
    };
    let rules = rules();
    let order = solve_order(&rules);
    let solve = |t: f64| -> R<Option<HashMap<&'static str, Rgb>>> {
        let mut colors: HashMap<&'static str, Rgb> = HashMap::from([("background", background)]);
        for token in &order {
            let mut targets = Vec::new();
            for rule in rules.iter().filter(|r| r.token == *token) {
                for surface in &rule.on {
                    let surface_l = oklab_lightness(*colors.get(surface).unwrap_or(&background))?;
                    match target(rule.level, surface_l, t) {
                        Some(v) if (0.0..=1.0).contains(&v) => targets.push(v),
                        _ => return Ok(None),
                    }
                }
            }
            let l = if lighter {
                targets.iter().copied().fold(f64::NEG_INFINITY, f64::max)
            } else {
                targets.iter().copied().fold(f64::INFINITY, f64::min)
            };
            let color = if PANELS.contains(token) {
                limit_panel(token, l)?
            } else {
                paint(token, l)?
            };
            colors.insert(token, color);
        }
        Ok(Some(colors))
    };

    let mut relaxation = 0.0;
    let mut solved = solve(0.0)?;
    if solved.is_none() {
        // Mid-gray backgrounds cannot fit every level: relax as little as possible. Full relaxation always fits.
        let (mut low, mut high) = (0.0, 2.0);
        solved = solve(high)?;
        for _ in 0..20 {
            let middle = (low + high) / 2.0;
            match solve(middle)? {
                Some(attempt) => {
                    high = middle;
                    solved = Some(attempt);
                }
                None => low = middle,
            }
        }
        relaxation = high;
    }
    let solved = solved.unwrap_or_default();
    let surfaces_of = |token: &str| -> Vec<Rgb> {
        rules
            .iter()
            .filter(|r| r.token == token)
            .flat_map(|r| r.on.iter().map(|s| *solved.get(s).unwrap_or(&background)))
            .collect()
    };

    let mut result: Vec<(&'static str, ColorValue)> = TOKEN_FAMILIES
        .iter()
        .map(|(token, _)| {
            (
                *token,
                solved
                    .get(token)
                    .map_or(ColorValue::Default, |c| ColorValue::Hex(hex_of(*c))),
            )
        })
        .collect();
    let set = |result: &mut Vec<(&'static str, ColorValue)>, token: &str, value: ColorValue| {
        if let Some(entry) = result.iter_mut().find(|(t, _)| *t == token) {
            entry.1 = value;
        }
    };
    for token in FOREGROUND_TOKENS {
        let on = surfaces_of(token);
        // Body text uses the terminal's own foreground where it is clearly stronger than muted text; otherwise
        // the foreground's hue at just enough lightness.
        let mut text = solved.get(token).copied();
        if let Some(fg) = foreground {
            let targets: Vec<Option<f64>> = on
                .iter()
                .map(|s| Ok(target("emphasis", oklab_lightness(*s)?, relaxation)))
                .collect::<R<_>>()?;
            if targets
                .iter()
                .all(|v| v.is_some_and(|v| (0.0..=1.0).contains(&v)))
            {
                let values = targets.iter().flatten().copied();
                let needed = if lighter {
                    values.fold(f64::NEG_INFINITY, f64::max)
                } else {
                    values.fold(f64::INFINITY, f64::min)
                };
                let fg_l = oklab_lightness(fg)?;
                if if lighter {
                    fg_l >= needed
                } else {
                    fg_l <= needed
                } {
                    set(&mut result, token, ColorValue::Default);
                    continue;
                }
                text = Some(anchored(
                    source_of(fg)?,
                    &family("neutral"),
                    colors::oklab_to_okhsl_lightness(needed),
                    saturation,
                )?);
            }
        }
        // Body text keeps at least 4.5:1 on the surfaces it is drawn on, even on relaxed mid-gray backgrounds.
        if let Some(text) = text {
            set(
                &mut result,
                token,
                ColorValue::Hex(hex_of(with_text_contrast(text, &on, lighter)?)),
            );
        }
    }
    Ok(SystemThemeColors {
        colors: result,
        dim: Vec::new(),
    })
}

// ============================================================================
// theme.ts: Theme and the terminal colour state
// ============================================================================

/// `TerminalColorMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorMode {
    TrueColor,
    Color256,
}

impl ColorMode {
    fn name(self) -> &'static str {
        match self {
            ColorMode::TrueColor => "truecolor",
            ColorMode::Color256 => "256color",
        }
    }
}

/// `Theme`: the escape sequence of every token, and the tokens rendered faint.
pub struct Theme {
    mode: ColorMode,
    fg: HashMap<&'static str, String>,
    bg: HashMap<&'static str, String>,
    dim: Vec<&'static str>,
}

/// `foregroundAnsi`/`backgroundAnsi` of a colour value.
fn ansi_of(value: &ColorValue, background: bool, mode: ColorMode) -> R<String> {
    let color = match value {
        ColorValue::Default => return Ok(if background { "\x1b[49m" } else { "\x1b[39m" }.into()),
        ColorValue::Hex(h) => colors::parse_color(json!(h))?,
        ColorValue::Index(i) => colors::parse_color(json!(i))?,
    };
    if background {
        colors::background_ansi(color, mode.name().into())
    } else {
        colors::foreground_ansi(color, mode.name().into())
    }
}

impl Theme {
    /// `createSystemTheme(mode)`.
    pub fn system(terminal: &TerminalColors, pending: bool, mode: ColorMode) -> R<Theme> {
        let generated = generate_system_theme_colors(terminal, if pending { 0.0 } else { 1.0 })?;
        let mut theme = Theme {
            mode,
            fg: HashMap::new(),
            bg: HashMap::new(),
            dim: generated.dim,
        };
        for (token, value) in &generated.colors {
            if is_background(token) {
                theme.bg.insert(token, ansi_of(value, true, mode)?);
            } else {
                theme.fg.insert(token, ansi_of(value, false, mode)?);
            }
        }
        Ok(theme)
    }

    pub fn color_mode(&self) -> ColorMode {
        self.mode
    }

    fn fg_ansi(&self, token: &str) -> &str {
        // INFALLIBLE: callers name tokens of THEME_TOKENS, which the generator always fills.
        self.fg.get(token).map_or("", String::as_str)
    }

    /// `fg(color, text)`.
    pub fn fg(&self, token: &str, text: &str) -> String {
        let ansi = self.fg_ansi(token);
        if self.dim.contains(&token) {
            format!("{ansi}\x1b[2m{text}\x1b[22;39m")
        } else {
            format!("{ansi}{text}\x1b[39m")
        }
    }

    /// `bg(color, text)`.
    pub fn bg(&self, token: &str, text: &str) -> String {
        format!(
            "{}{text}\x1b[49m",
            self.bg.get(token).map_or("", String::as_str)
        )
    }

    /// `getFgAnsi(color)` and its closing sequence, as `fg` wraps text.
    pub fn fg_wrap(&self, token: &str) -> (String, String) {
        let ansi = self.fg_ansi(token);
        if self.dim.contains(&token) {
            (format!("{ansi}\x1b[2m"), "\x1b[22;39m".into())
        } else {
            (ansi.to_string(), "\x1b[39m".into())
        }
    }

    /// `bold(text)`: chalk's modifier (level > 0, which `interactive::prepare` requires).
    pub fn bold(&self, text: &str) -> String {
        chalk("\x1b[1m", "\x1b[22m", text)
    }

    pub fn italic(&self, text: &str) -> String {
        chalk("\x1b[3m", "\x1b[23m", text)
    }

    pub fn underline(&self, text: &str) -> String {
        chalk("\x1b[4m", "\x1b[24m", text)
    }

    pub fn strikethrough(&self, text: &str) -> String {
        chalk("\x1b[9m", "\x1b[29m", text)
    }

    /// `inverse(text)`.
    pub fn inverse(&self, text: &str) -> String {
        chalk("\x1b[7m", "\x1b[27m", text)
    }

    /// The token `getThinkingBorderColor(level)` draws with.
    pub fn thinking_border_token(level: &str) -> &'static str {
        match level {
            "minimal" => "thinkingMinimal",
            "low" => "thinkingLow",
            "medium" => "thinkingMedium",
            "high" => "thinkingHigh",
            "xhigh" => "thinkingXhigh",
            "max" => "thinkingMax",
            _ => "thinkingOff",
        }
    }
}

/// chalk 5's `applyStyle` for one modifier: a close code inside the text reopens the style, and each line break is
/// closed before and reopened after; an empty string stays empty.
pub fn chalk(open: &str, close: &str, text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut string = text.to_string();
    if string.contains('\x1b') {
        string = string.replace(close, &format!("{close}{open}"));
    }
    if string.contains('\n') {
        let parts: Vec<&str> = string.split('\n').collect();
        let last = parts.len() - 1;
        let mut out = String::new();
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                out.push_str(open);
            }
            if i == last {
                out.push_str(part);
                break;
            }
            match part.strip_suffix('\r') {
                Some(body) => out.push_str(&format!("{body}{close}\r\n")),
                None => out.push_str(&format!("{part}{close}\n")),
            }
        }
        string = out;
    }
    format!("{open}{string}{close}")
}

/// supports-color's level for stdout is above 0 (a TTY): what makes chalk draw at all.
pub fn chalk_enabled(env: &HashMap<String, String>) -> bool {
    if ["FORCE_COLOR", "CI", "TEAMCITY_VERSION"]
        .iter()
        .any(|k| env.contains_key(*k))
    {
        return false;
    }
    let term = env.get("TERM").map_or("", String::as_str);
    if term == "dumb" {
        return false;
    }
    let lower = term.to_ascii_lowercase();
    lower.ends_with("-256")
        || lower.ends_with("-256color")
        || ["screen", "xterm", "vt100", "vt220", "rxvt"]
            .iter()
            .any(|p| lower.starts_with(p))
        || ["color", "ansi", "cygwin", "linux"]
            .iter()
            .any(|p| lower.contains(p))
        || env.contains_key("COLORTERM")
}

/// `detectTerminalTheme(colors, reportedScheme, env)`: the background decides, then the scheme report, then
/// `COLORFGBG`, then dark.
pub fn detect_terminal_theme(
    terminal: &TerminalColors,
    reported_scheme: Option<&str>,
    colorfgbg: Option<&str>,
) -> R<&'static str> {
    if let Some(bg) = terminal.background {
        return Ok(terminal_appearance(bg, terminal.foreground)?.name());
    }
    if let Some(s) = reported_scheme {
        return Ok(if s == "light" { "light" } else { "dark" });
    }
    // `detectColorFgBgTheme`: the last field, an index 0-15.
    let bg = colorfgbg
        .and_then(|v| v.split(';').next_back())
        .map(str::trim)
        .filter(|b| (1..=2).contains(&b.len()) && b.bytes().all(|c| c.is_ascii_digit()))
        .and_then(|b| b.parse::<u32>().ok())
        .filter(|i| *i <= 15);
    Ok(match bg {
        Some(i) if i <= 6 || i == 8 => "dark",
        Some(_) => "light",
        None => "dark",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chalk_reopens_and_encases_line_breaks() {
        assert_eq!(chalk("<", ">", ""), "");
        assert_eq!(chalk("\x1b[1m", "\x1b[22m", "a"), "\x1b[1ma\x1b[22m");
        assert_eq!(
            chalk("\x1b[1m", "\x1b[22m", "a\x1b[22mb"),
            "\x1b[1ma\x1b[22m\x1b[1mb\x1b[22m"
        );
        assert_eq!(chalk("<", ">", "a\nb\r\nc"), "<a>\n<b>\r\n<c>");
        let env = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        assert!(chalk_enabled(&env(&[("TERM", "xterm-256color")])));
        assert!(!chalk_enabled(&env(&[("TERM", "dumb")])));
        assert!(!chalk_enabled(&env(&[("TERM", "xterm"), ("CI", "1")])));
        assert!(!chalk_enabled(&env(&[])));
    }

    fn rgb(hex: &str) -> Rgb {
        let ch = |i: usize| f64::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0));
        Rgb {
            r: ch(0),
            g: ch(2),
            b: ch(4),
        }
    }

    /// The harness's kitty/legacy terminal: d0d0d0 on 1c1c1c with xterm's palette.
    fn harness_terminal() -> TerminalColors {
        let palette = [
            "000000", "cd0000", "00cd00", "cdcd00", "0000ee", "cd00cd", "00cdcd", "e5e5e5",
            "7f7f7f", "ff0000", "00ff00", "ffff00", "5c5cff", "ff00ff", "00ffff", "ffffff",
        ];
        TerminalColors {
            foreground: Some(rgb("d0d0d0")),
            background: Some(rgb("1c1c1c")),
            palette: Some(palette.iter().map(|h| rgb(h)).collect()),
        }
    }

    #[test]
    fn harness_colours_give_the_recorded_256_colour_codes() -> R<()> {
        // tui-cases/startup.screens: dim and footer p244, hints p247, warning p142, editor border p242.
        let theme = Theme::system(&harness_terminal(), false, ColorMode::Color256)?;
        assert_eq!(theme.fg("dim", "x"), "\x1b[38;5;244mx\x1b[39m");
        assert_eq!(theme.fg("muted", "x"), "\x1b[38;5;247mx\x1b[39m");
        assert_eq!(theme.fg("warning", "x"), "\x1b[38;5;142mx\x1b[39m");
        assert_eq!(theme.fg("thinkingOff", "x"), "\x1b[38;5;242mx\x1b[39m");
        Ok(())
    }

    #[test]
    fn pending_and_silent_terminals() -> R<()> {
        // Grayscale while pending: everything is the default colour, neutral tokens faint.
        let theme = Theme::system(&TerminalColors::default(), true, ColorMode::Color256)?;
        assert_eq!(theme.fg("dim", "x"), "\x1b[39m\x1b[2mx\x1b[22;39m");
        assert_eq!(theme.fg("warning", "x"), "\x1b[39mx\x1b[39m");
        // After the timeout with no replies: palette indices.
        let theme = Theme::system(&TerminalColors::default(), false, ColorMode::Color256)?;
        assert_eq!(theme.fg("warning", "x"), "\x1b[38;5;3mx\x1b[39m");
        assert_eq!(theme.fg("text", "x"), "\x1b[39mx\x1b[39m");
        Ok(())
    }

    #[test]
    fn terminal_theme_detection() -> R<()> {
        assert_eq!(
            detect_terminal_theme(&harness_terminal(), None, None)?,
            "dark"
        );
        assert_eq!(
            detect_terminal_theme(&TerminalColors::default(), None, Some("0;15"))?,
            "light"
        );
        assert_eq!(
            detect_terminal_theme(&TerminalColors::default(), Some("light"), None)?,
            "light"
        );
        assert_eq!(
            detect_terminal_theme(&TerminalColors::default(), None, Some("default"))?,
            "dark"
        );
        Ok(())
    }
}

// ============================================================================
// theme.ts: the global theme and the terminal's colours
// ============================================================================

struct State {
    theme: std::rc::Rc<Theme>,
    terminal_colors: TerminalColors,
    pending: bool,
    scheme: Option<String>,
    mode: ColorMode,
    colorfgbg: Option<String>,
}

thread_local! {
    static STATE: std::cell::RefCell<Option<State>> = const { std::cell::RefCell::new(None) };
}

/// The theme every component draws with (`theme`, the global proxy).
pub fn theme() -> std::rc::Rc<Theme> {
    STATE.with(|s| {
        s.borrow().as_ref().map_or_else(
            // INFALLIBLE: `init` runs before any component renders; an empty theme draws plain text.
            || {
                std::rc::Rc::new(Theme {
                    mode: ColorMode::Color256,
                    fg: HashMap::new(),
                    bg: HashMap::new(),
                    dim: Vec::new(),
                })
            },
            |st| st.theme.clone(),
        )
    })
}

/// Sets up the state with the terminal's colour mode and `COLORFGBG`, and no theme yet.
pub fn init_state(mode: ColorMode, colorfgbg: Option<String>) {
    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            theme: std::rc::Rc::new(Theme {
                mode,
                fg: HashMap::new(),
                bg: HashMap::new(),
                dim: Vec::new(),
            }),
            terminal_colors: TerminalColors::default(),
            pending: false,
            scheme: None,
            mode,
            colorfgbg,
        })
    });
}

fn with_state<T>(f: impl FnOnce(&mut State) -> T) -> Option<T> {
    STATE.with(|s| s.borrow_mut().as_mut().map(f))
}

/// `setTerminalColors(colors)`: records them and ends the pending state.
pub fn set_terminal_colors(colors: TerminalColors) {
    with_state(|s| {
        s.terminal_colors = colors;
        s.pending = false;
    });
}

/// `markTerminalColorsPending()`.
pub fn mark_terminal_colors_pending() {
    with_state(|s| s.pending = true);
}

/// `setTerminalColorScheme(scheme)`.
pub fn set_terminal_color_scheme(scheme: Option<String>) {
    with_state(|s| s.scheme = scheme);
}

/// `getTerminalTheme()`.
pub fn get_terminal_theme() -> R<&'static str> {
    with_state(|s| {
        detect_terminal_theme(
            &s.terminal_colors,
            s.scheme.as_deref(),
            s.colorfgbg.as_deref(),
        )
    })
    .unwrap_or(Ok("dark"))
}

/// `getResolvedThemeColors()` of the system theme: every token as hex, the concrete colours first, then the tokens
/// that use the terminal's default colours (reported, else guessed from the appearance), faint tokens mixed 40% toward
/// the background.
pub fn export_colors() -> R<Vec<(&'static str, String)>> {
    let (terminal, pending) =
        with_state(|s| (s.terminal_colors.clone(), s.pending)).unwrap_or_default();
    let generated = generate_system_theme_colors(&terminal, if pending { 0.0 } else { 1.0 })?;
    let dark = match terminal.background {
        Some(bg) => terminal_appearance(bg, terminal.foreground)? == Appearance::Dark,
        None => get_terminal_theme()? == "dark",
    };
    let (guess_fg, guess_bg) = if dark {
        ("#e5e5e7", "#000000")
    } else {
        ("#000000", "#ffffff")
    };
    let rgb = |c: Option<Rgb>, guess: &str| -> R<Value> {
        match c {
            Some(c) => colors::rgb_color(c.r, c.g, c.b),
            None => colors::parse_color(json!(guess)),
        }
    };
    let (foreground, background) = (
        rgb(terminal.foreground, guess_fg)?,
        rgb(terminal.background, guess_bg)?,
    );
    let mut resolved: Vec<(&'static str, Value)> = Vec::new();
    let mut defaults: Vec<(&'static str, Value)> = Vec::new();
    // Foreground tokens, then background tokens, as `splitThemeColors` orders them.
    for wanted_bg in [false, true] {
        for (token, value) in generated
            .colors
            .iter()
            .filter(|(t, _)| is_background(t) == wanted_bg)
        {
            match value {
                ColorValue::Default => defaults.push((
                    token,
                    if wanted_bg {
                        background.clone()
                    } else {
                        foreground.clone()
                    },
                )),
                ColorValue::Hex(h) => resolved.push((token, colors::parse_color(json!(h))?)),
                ColorValue::Index(i) => resolved.push((token, colors::parse_color(json!(i))?)),
            }
        }
    }
    resolved.extend(defaults);
    (resolved.into_iter())
        .map(|(token, color)| {
            let color = if generated.dim.contains(&token) {
                colors::mix_colors(color, background.clone(), 0.4, None)?
            } else {
                color
            };
            Ok((token, colors::color_to_hex(color)?))
        })
        .collect()
}

/// `setTheme("system")`/`initTheme("system")`: the system theme from the colours reported so far.
pub fn set_system_theme() -> R<()> {
    let built = with_state(|s| Theme::system(&s.terminal_colors, s.pending, s.mode))
        .unwrap_or_else(|| Theme::system(&TerminalColors::default(), true, ColorMode::Color256))?;
    with_state(|s| s.theme = std::rc::Rc::new(built));
    Ok(())
}

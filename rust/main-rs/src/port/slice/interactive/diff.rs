//! `components/diff.ts`: an edit's diff text coloured line by line, with the changed words of a one-line change
//! inverted.

use std::sync::LazyLock;

use regex::Regex;

use super::super::tools::jsdiff::{JS_SPACE, diff_words};
use super::theme;

static DIFF_LINE: LazyLock<Regex> = LazyLock::new(|| {
    // `/^([+-\s])(\s*\d*)\s(.*)$/`: JS `.` stops at line terminators, `\d` is ASCII.
    // INFALLIBLE: a fixed pattern.
    Regex::new(&format!(
        r"^([+\-{JS_SPACE}])([{JS_SPACE}]*[0-9]*)[{JS_SPACE}]([^\n\r\x{{2028}}\x{{2029}}]*)$"
    ))
    .expect("diff line pattern")
});

struct DiffLine {
    prefix: String,
    line_num: String,
    content: String,
}

/// `parseDiffLine(line)`.
fn parse_diff_line(line: &str) -> Option<DiffLine> {
    let c = DIFF_LINE.captures(line)?;
    Some(DiffLine {
        prefix: c[1].to_string(),
        line_num: c[2].to_string(),
        content: c[3].to_string(),
    })
}

fn replace_tabs(text: &str) -> String {
    text.replace('\t', "   ")
}

/// `renderIntraLineDiff(oldContent, newContent)`: the common indentation first, then the word diff with changed
/// parts inverted (each side's first changed part keeps its leading whitespace plain).
fn render_intra_line_diff(old: &str, new: &str) -> (String, String) {
    let t = theme::theme();
    let indent: String = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b && tui_rs::utils::is_js_space(*a))
        .map(|(a, _)| a)
        .collect();
    let (mut removed_line, mut added_line) = (indent.clone(), indent.clone());
    let (mut first_removed, mut first_added) = (true, true);
    let changed = |line: &mut String, first: &mut bool, value: &str| {
        let mut value = value;
        if *first {
            let rest = value.trim_start_matches(tui_rs::utils::is_js_space);
            line.push_str(&value[..value.len() - rest.len()]);
            value = rest;
            *first = false;
        }
        if !value.is_empty() {
            line.push_str(&t.inverse(value));
        }
    };
    for part in diff_words(&old[indent.len()..], &new[indent.len()..]) {
        if part.removed {
            changed(&mut removed_line, &mut first_removed, &part.value);
        } else if part.added {
            changed(&mut added_line, &mut first_added, &part.value);
        } else {
            removed_line.push_str(&part.value);
            added_line.push_str(&part.value);
        }
    }
    (removed_line, added_line)
}

/// `renderDiff(diffText)`: context lines dim, removed red, added green; one removed line followed by one added line
/// is a modification and gets the word diff.
pub fn render_diff(diff_text: &str) -> String {
    let t = theme::theme();
    let lines: Vec<&str> = diff_text.split('\n').collect();
    let mut result = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let Some(parsed) = parse_diff_line(lines[i]) else {
            result.push(t.fg("toolDiffContext", lines[i]));
            i += 1;
            continue;
        };
        match parsed.prefix.as_str() {
            "-" => {
                let mut run = |prefix: &str| {
                    let mut taken = Vec::new();
                    while let Some(p) = lines
                        .get(i)
                        .and_then(|l| parse_diff_line(l))
                        .filter(|p| p.prefix == prefix)
                    {
                        taken.push(p);
                        i += 1;
                    }
                    taken
                };
                let removed = run("-");
                let added = run("+");
                if let ([r], [a]) = (removed.as_slice(), added.as_slice()) {
                    let (removed_line, added_line) = render_intra_line_diff(
                        &replace_tabs(&r.content),
                        &replace_tabs(&a.content),
                    );
                    result.push(t.fg(
                        "toolDiffRemoved",
                        &format!("-{} {removed_line}", r.line_num),
                    ));
                    result.push(t.fg("toolDiffAdded", &format!("+{} {added_line}", a.line_num)));
                } else {
                    for r in &removed {
                        let line = format!("-{} {}", r.line_num, replace_tabs(&r.content));
                        result.push(t.fg("toolDiffRemoved", &line));
                    }
                    for a in &added {
                        let line = format!("+{} {}", a.line_num, replace_tabs(&a.content));
                        result.push(t.fg("toolDiffAdded", &line));
                    }
                }
            }
            "+" => {
                let line = format!("+{} {}", parsed.line_num, replace_tabs(&parsed.content));
                result.push(t.fg("toolDiffAdded", &line));
                i += 1;
            }
            _ => {
                let line = format!(" {} {}", parsed.line_num, replace_tabs(&parsed.content));
                result.push(t.fg("toolDiffContext", &line));
                i += 1;
            }
        }
    }
    result.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_lines_and_word_changes() {
        theme::init_state(theme::ColorMode::Color256, None);
        let strip = |s: String| s.replace('\x1b', "\u{241b}");
        let out =
            render_diff("  1 fn main() {\n-2     let x = 1;\n+2     let y = 1;\n   ...\n+9 tail");
        let lines: Vec<String> = out.split('\n').map(|l| strip(l.to_string())).collect();
        assert_eq!(lines.len(), 5);
        // The changed word is inverted on both sides; the indentation and the rest stay plain.
        let inverse = theme::theme().inverse("x");
        assert!(out.contains(&format!("-2     let {inverse} = 1;")));
        assert!(out.contains(&format!("+2     let {} = 1;", theme::theme().inverse("y"))));
        assert!(out.contains("   ..."));
        assert_eq!(
            parse_diff_line("+12 a").map(|p| (p.prefix, p.line_num, p.content)),
            Some(("+".into(), "12".into(), "a".into()))
        );
        assert!(parse_diff_line("x").is_none());
    }
}

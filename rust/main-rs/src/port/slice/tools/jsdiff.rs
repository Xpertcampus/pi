//! Port of the parts of jsdiff 8.0.4 (`node_modules/diff/libesm`) the edit tool and its row use:
//! `diffLines` (`diff/base.js`, `diff/line.js`), `diffWords` (`diff/word.js`, `util/string.js`),
//! `structuredPatch` and `formatPatch` (`patch/create.js`), without options.

pub struct Change {
    pub value: String,
    pub added: bool,
    pub removed: bool,
}

/// `tokenize` of `diff/line.js`: lines with their `\n` or `\r\n`.
fn tokenize(value: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let bytes = value.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            tokens.push(&value[start..=i]);
            start = i + 1;
        } else if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
            tokens.push(&value[start..i + 2]);
            i += 1;
            start = i + 1;
        }
        i += 1;
    }
    if start < value.len() {
        tokens.push(&value[start..]);
    }
    tokens
}

struct Component {
    count: usize,
    added: bool,
    removed: bool,
    previous: Option<usize>,
}

#[derive(Clone, Copy)]
struct PathState {
    old_pos: isize,
    last: Option<usize>,
}

/// `diffLines(old, new)`.
pub fn diff_lines(old: &str, new: &str) -> Vec<Change> {
    diff_tokens(
        &tokenize(old),
        &tokenize(new),
        |a, b| a == b,
        |t| t.concat(),
    )
}

/// `Diff.diff` (`diff/base.js`) over tokens, with the subclass's `equals` and `join`.
fn diff_tokens(
    old_tokens: &[&str],
    new_tokens: &[&str],
    equals: impl Fn(&str, &str) -> bool,
    join: impl Fn(&[&str]) -> String,
) -> Vec<Change> {
    let (old_len, new_len) = (old_tokens.len() as isize, new_tokens.len() as isize);
    let mut arena: Vec<Component> = Vec::new();
    let max_edit_length = new_len + old_len;
    let offset = (max_edit_length + 1) as usize;
    let mut best: Vec<Option<PathState>> = vec![None; 2 * offset + 1];
    let idx = |d: isize| (d + offset as isize) as usize;

    let extract_common =
        |arena: &mut Vec<Component>, base: &mut PathState, diagonal: isize| -> isize {
            let mut old_pos = base.old_pos;
            let mut new_pos = old_pos - diagonal;
            let mut common = 0;
            while new_pos + 1 < new_len
                && old_pos + 1 < old_len
                && equals(
                    new_tokens[(new_pos + 1) as usize],
                    old_tokens[(old_pos + 1) as usize],
                )
            {
                new_pos += 1;
                old_pos += 1;
                common += 1;
            }
            if common > 0 {
                arena.push(Component {
                    count: common,
                    added: false,
                    removed: false,
                    previous: base.last,
                });
                base.last = Some(arena.len() - 1);
            }
            base.old_pos = old_pos;
            new_pos
        };
    let add_to_path =
        |arena: &mut Vec<Component>, path: PathState, added: bool, removed: bool, inc: isize| {
            let component = match path.last.map(|i| &arena[i]) {
                Some(last) if last.added == added && last.removed == removed => Component {
                    count: last.count + 1,
                    added,
                    removed,
                    previous: last.previous,
                },
                _ => Component {
                    count: 1,
                    added,
                    removed,
                    previous: path.last,
                },
            };
            arena.push(component);
            PathState {
                old_pos: path.old_pos + inc,
                last: Some(arena.len() - 1),
            }
        };

    let mut first = PathState {
        old_pos: -1,
        last: None,
    };
    let new_pos = extract_common(&mut arena, &mut first, 0);
    if first.old_pos + 1 >= old_len && new_pos + 1 >= new_len {
        return build_values(&arena, first.last, new_tokens, old_tokens, &join);
    }
    best[idx(0)] = Some(first);
    let mut min_diagonal = isize::MIN;
    let mut max_diagonal = isize::MAX;
    let mut edit_length: isize = 1;
    while edit_length <= max_edit_length {
        let mut diagonal = min_diagonal.max(-edit_length);
        while diagonal <= max_diagonal.min(edit_length) {
            let remove_path = best[idx(diagonal - 1)].take();
            let add_path = best[idx(diagonal + 1)];
            let can_add = add_path.is_some_and(|p| {
                let add_new_pos = p.old_pos - diagonal;
                0 <= add_new_pos && add_new_pos < new_len
            });
            let can_remove = remove_path.is_some_and(|p| p.old_pos + 1 < old_len);
            if !can_add && !can_remove {
                best[idx(diagonal)] = None;
                diagonal += 2;
                continue;
            }
            let use_add = !can_remove
                || (can_add && remove_path.map(|r| r.old_pos) < add_path.map(|a| a.old_pos));
            let mut base = match (use_add, add_path, remove_path) {
                (true, Some(a), _) => add_to_path(&mut arena, a, true, false, 0),
                (_, _, Some(r)) => add_to_path(&mut arena, r, false, true, 1),
                _ => unreachable!("a path can be extended"),
            };
            let new_pos = extract_common(&mut arena, &mut base, diagonal);
            if base.old_pos + 1 >= old_len && new_pos + 1 >= new_len {
                return build_values(&arena, base.last, new_tokens, old_tokens, &join);
            }
            best[idx(diagonal)] = Some(base);
            if base.old_pos + 1 >= old_len {
                max_diagonal = max_diagonal.min(diagonal - 1);
            }
            if new_pos + 1 >= new_len {
                min_diagonal = min_diagonal.max(diagonal + 1);
            }
            diagonal += 2;
        }
        edit_length += 1;
    }
    Vec::new()
}

fn build_values(
    arena: &[Component],
    last: Option<usize>,
    new_tokens: &[&str],
    old_tokens: &[&str],
    join: &impl Fn(&[&str]) -> String,
) -> Vec<Change> {
    let mut chain = Vec::new();
    let mut next = last;
    while let Some(i) = next {
        chain.push(i);
        next = arena[i].previous;
    }
    chain.reverse();
    let (mut new_pos, mut old_pos) = (0, 0);
    chain
        .into_iter()
        .map(|i| {
            let c = &arena[i];
            let value = if !c.removed {
                let v = join(&new_tokens[new_pos..new_pos + c.count]);
                new_pos += c.count;
                if !c.added {
                    old_pos += c.count;
                }
                v
            } else {
                let v = join(&old_tokens[old_pos..old_pos + c.count]);
                old_pos += c.count;
                v
            };
            Change {
                value,
                added: c.added,
                removed: c.removed,
            }
        })
        .collect()
}

pub struct Hunk {
    pub old_start: i64,
    pub old_lines: i64,
    pub new_start: i64,
    pub new_lines: i64,
    pub lines: Vec<String>,
}

/// `splitLines` of `patch/create.js`: lines with their trailing newline.
fn split_lines(text: &str) -> Vec<String> {
    let mut result: Vec<String> = text.split('\n').map(|l| format!("{l}\n")).collect();
    if text.ends_with('\n') {
        result.pop();
    } else if let Some(last) = result.last_mut() {
        last.pop();
    }
    result
}

/// The hunks of `structuredPatch(_, _, old, new, undefined, undefined, {context})`.
pub fn structured_patch_hunks(old: &str, new: &str, context: usize) -> Vec<Hunk> {
    let diff = diff_lines(old, new);
    let mut entries: Vec<(bool, bool, Vec<String>)> = diff
        .iter()
        .map(|c| (c.added, c.removed, split_lines(&c.value)))
        .collect();
    entries.push((false, false, Vec::new()));
    let context_lines =
        |lines: &[String]| lines.iter().map(|l| format!(" {l}")).collect::<Vec<_>>();
    let mut hunks = Vec::new();
    let (mut old_range_start, mut new_range_start) = (0i64, 0i64);
    let mut cur: Vec<String> = Vec::new();
    let (mut old_line, mut new_line) = (1i64, 1i64);
    for i in 0..entries.len() {
        let (added, removed, lines) = (entries[i].0, entries[i].1, &entries[i].2);
        if added || removed {
            if old_range_start == 0 {
                old_range_start = old_line;
                new_range_start = new_line;
                if i > 0 {
                    let prev = &entries[i - 1].2;
                    cur = if context > 0 {
                        context_lines(&prev[prev.len().saturating_sub(context)..])
                    } else {
                        Vec::new()
                    };
                    old_range_start -= cur.len() as i64;
                    new_range_start -= cur.len() as i64;
                }
            }
            for line in lines {
                cur.push(format!("{}{line}", if added { '+' } else { '-' }));
            }
            if added {
                new_line += lines.len() as i64;
            } else {
                old_line += lines.len() as i64;
            }
        } else {
            if old_range_start != 0 {
                if lines.len() <= context * 2 && i + 2 < entries.len() {
                    cur.extend(context_lines(lines));
                } else {
                    let size = lines.len().min(context);
                    cur.extend(context_lines(&lines[..size]));
                    hunks.push(Hunk {
                        old_start: old_range_start,
                        old_lines: old_line - old_range_start + size as i64,
                        new_start: new_range_start,
                        new_lines: new_line - new_range_start + size as i64,
                        lines: std::mem::take(&mut cur),
                    });
                    old_range_start = 0;
                    new_range_start = 0;
                }
            }
            old_line += lines.len() as i64;
            new_line += lines.len() as i64;
        }
    }
    for hunk in &mut hunks {
        let mut out = Vec::with_capacity(hunk.lines.len());
        for line in hunk.lines.drain(..) {
            match line.strip_suffix('\n') {
                Some(stripped) => out.push(stripped.to_string()),
                None => {
                    out.push(line);
                    out.push("\\ No newline at end of file".into());
                }
            }
        }
        hunk.lines = out;
    }
    hunks
}

/// `formatPatch(patch, FILE_HEADERS_ONLY)` of one file without headers after the names.
pub fn format_patch(path: &str, hunks: &mut [Hunk]) -> String {
    let mut ret = vec![format!("--- {path}"), format!("+++ {path}")];
    for hunk in hunks.iter_mut() {
        if hunk.old_lines == 0 {
            hunk.old_start -= 1;
        }
        if hunk.new_lines == 0 {
            hunk.new_start -= 1;
        }
        ret.push(format!(
            "@@ -{},{} +{},{} @@",
            hunk.old_start, hunk.old_lines, hunk.new_start, hunk.new_lines
        ));
        ret.extend(hunk.lines.iter().cloned());
    }
    ret.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diffs_lines_like_jsdiff() {
        let parts = diff_lines("a\nb\nc\n", "a\nx\nc\n");
        let shown: Vec<(String, bool, bool)> = parts
            .into_iter()
            .map(|c| (c.value, c.added, c.removed))
            .collect();
        assert_eq!(
            shown,
            vec![
                ("a\n".into(), false, false),
                ("b\n".into(), false, true),
                ("x\n".into(), true, false),
                ("c\n".into(), false, false),
            ]
        );
        let mut hunks = structured_patch_hunks("a\nb", "a\nc", 4);
        assert_eq!(
            format_patch("f", &mut hunks),
            "--- f\n+++ f\n@@ -1,2 +1,2 @@\n a\n-b\n\\ No newline at end of file\n+c\n\\ No newline at end of file\n"
        );
    }
}

// ---- diff/word.js ----

/// JS `\s`: the regex crate's `\s` adds U+0085 and lacks U+FEFF.
pub const JS_SPACE: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";
/// `extendedWordChars`: ASCII word characters and the Latin letters of Latin-1 to Latin Extended Additional.
const EXTENDED_WORD_CHARS: &str = r"a-zA-Z0-9_\x{AD}\x{C0}-\x{D6}\x{D8}-\x{F6}\x{F8}-\x{2C6}\x{2C8}-\x{2D7}\x{2DE}-\x{2FF}\x{1E00}-\x{1EFF}";

static WORD_TOKEN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    let w = EXTENDED_WORD_CHARS;
    // INFALLIBLE: a fixed pattern.
    regex::Regex::new(&format!("[{w}]+|[{JS_SPACE}]+|[^{w}]")).expect("word token pattern")
});

fn is_space(c: char) -> bool {
    tui_rs::utils::is_js_space(c)
}

fn has_space(s: &str) -> bool {
    s.chars().any(is_space)
}

/// `WordDiff.tokenize`: words and punctuation marks, with the whitespace around them attached.
fn word_tokenize(value: &str) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    let mut prev: Option<&str> = None;
    for part in WORD_TOKEN.find_iter(value).map(|m| m.as_str()) {
        if has_space(part) {
            match (prev, tokens.pop()) {
                (Some(_), Some(last)) => tokens.push(last + part),
                _ => tokens.push(part.to_string()),
            }
        } else if let Some(p) = prev.filter(|p| has_space(p)) {
            match tokens.pop() {
                Some(last) if last == p => tokens.push(last + part),
                last => {
                    tokens.extend(last);
                    tokens.push(format!("{p}{part}"));
                }
            }
        } else {
            tokens.push(part.to_string());
        }
        prev = Some(part);
    }
    tokens
}

/// `WordDiff.join`: tokens after the first lose their leading whitespace.
fn word_join(tokens: &[&str]) -> String {
    tokens
        .iter()
        .enumerate()
        .map(|(i, t)| {
            if i == 0 {
                t
            } else {
                t.trim_start_matches(is_space)
            }
        })
        .collect()
}

/// `diffWords(old, new)`.
pub fn diff_words(old: &str, new: &str) -> Vec<Change> {
    let (old_tokens, new_tokens) = (word_tokenize(old), word_tokenize(new));
    let old_refs: Vec<&str> = old_tokens.iter().map(String::as_str).collect();
    let new_refs: Vec<&str> = new_tokens.iter().map(String::as_str).collect();
    let trim = super::super::config::json::js_trim;
    let mut changes = diff_tokens(&old_refs, &new_refs, |a, b| trim(a) == trim(b), word_join);
    // postProcess
    let (mut last_keep, mut insertion, mut deletion) = (None, None, None);
    for i in 0..changes.len() {
        if changes[i].added {
            insertion = Some(i);
        } else if changes[i].removed {
            deletion = Some(i);
        } else {
            if insertion.is_some() || deletion.is_some() {
                dedupe_whitespace(&mut changes, last_keep, deletion, insertion, Some(i));
            }
            last_keep = Some(i);
            (insertion, deletion) = (None, None);
        }
    }
    if insertion.is_some() || deletion.is_some() {
        dedupe_whitespace(&mut changes, last_keep, deletion, insertion, None);
    }
    changes
}

fn leading_ws(s: &str) -> String {
    s.chars().take_while(|c| is_space(*c)).collect()
}

fn trailing_ws(s: &str) -> String {
    s[s.trim_end_matches(is_space).len()..].to_string()
}

fn longest_common_prefix(a: &str, b: &str) -> String {
    a.chars()
        .zip(b.chars())
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x)
        .collect()
}

fn longest_common_suffix(a: &str, b: &str) -> String {
    let common: Vec<char> = a
        .chars()
        .rev()
        .zip(b.chars().rev())
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x)
        .collect();
    common.into_iter().rev().collect()
}

/// `replacePrefix(string, oldPrefix, newPrefix)`; jsdiff throws on a missing prefix ("this is a bug"), which its own
/// callers never pass, so the string is left as it is.
fn replace_prefix(s: &str, old: &str, new: &str) -> String {
    s.strip_prefix(old)
        .map_or_else(|| s.to_string(), |rest| format!("{new}{rest}"))
}

/// `replaceSuffix(string, oldSuffix, newSuffix)`: an empty suffix appends.
fn replace_suffix(s: &str, old: &str, new: &str) -> String {
    if old.is_empty() {
        return format!("{s}{new}");
    }
    s.strip_suffix(old)
        .map_or_else(|| s.to_string(), |rest| format!("{rest}{new}"))
}

/// `maximumOverlap(a, b)`: the longest prefix of b that is a suffix of a (KMP, `overlapCount`).
fn maximum_overlap(a: &str, b: &str) -> String {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let start_a = a.len().saturating_sub(b.len());
    let end_b = b.len().min(a.len());
    let mut map = vec![0usize; end_b.max(1)];
    let mut k = 0;
    for j in 1..end_b {
        map[j] = if b[j] == b[k] { map[k] } else { k };
        while k > 0 && b[j] != b[k] {
            k = map[k];
        }
        if b[j] == b[k] {
            k += 1;
        }
    }
    k = 0;
    for &c in &a[start_a..] {
        while k > 0 && c != b[k] {
            k = map[k];
        }
        if k < b.len() && c == b[k] {
            k += 1;
        }
    }
    b[..k].iter().collect()
}

/// `dedupeWhitespaceInChangeObjects(startKeep, deletion, insertion, endKeep)`: whitespace repeated across the
/// boundary of two change objects is kept on one side only.
fn dedupe_whitespace(
    changes: &mut [Change],
    start_keep: Option<usize>,
    deletion: Option<usize>,
    insertion: Option<usize>,
    end_keep: Option<usize>,
) {
    let value = |changes: &[Change], i: usize| changes[i].value.clone();
    match (deletion, insertion) {
        (Some(d), Some(n)) => {
            let (old_prefix, old_suffix) = (
                leading_ws(&changes[d].value),
                trailing_ws(&changes[d].value),
            );
            let (new_prefix, new_suffix) = (
                leading_ws(&changes[n].value),
                trailing_ws(&changes[n].value),
            );
            if let Some(s) = start_keep {
                let common = longest_common_prefix(&old_prefix, &new_prefix);
                changes[s].value = replace_suffix(&value(changes, s), &new_prefix, &common);
                changes[d].value = replace_prefix(&value(changes, d), &common, "");
                changes[n].value = replace_prefix(&value(changes, n), &common, "");
            }
            if let Some(e) = end_keep {
                let common = longest_common_suffix(&old_suffix, &new_suffix);
                changes[e].value = replace_prefix(&value(changes, e), &new_suffix, &common);
                changes[d].value = replace_suffix(&value(changes, d), &common, "");
                changes[n].value = replace_suffix(&value(changes, n), &common, "");
            }
        }
        (None, Some(n)) => {
            if start_keep.is_some() {
                let ws = leading_ws(&changes[n].value);
                changes[n].value = changes[n].value[ws.len()..].to_string();
            }
            if let Some(e) = end_keep {
                let ws = leading_ws(&changes[e].value);
                changes[e].value = changes[e].value[ws.len()..].to_string();
            }
        }
        (Some(d), None) => match (start_keep, end_keep) {
            (Some(s), Some(e)) => {
                let new_ws_full = leading_ws(&changes[e].value);
                let (del_start, del_end) = (
                    leading_ws(&changes[d].value),
                    trailing_ws(&changes[d].value),
                );
                let new_ws_start = longest_common_prefix(&new_ws_full, &del_start);
                changes[d].value = replace_prefix(&value(changes, d), &new_ws_start, "");
                let rest = replace_prefix(&new_ws_full, &new_ws_start, "");
                let new_ws_end = longest_common_suffix(&rest, &del_end);
                changes[d].value = replace_suffix(&value(changes, d), &new_ws_end, "");
                changes[e].value = replace_prefix(&value(changes, e), &new_ws_full, &new_ws_end);
                let kept = &new_ws_full[..new_ws_full.len() - new_ws_end.len()];
                changes[s].value = replace_suffix(&value(changes, s), &new_ws_full, kept);
            }
            (None, Some(e)) => {
                let overlap = maximum_overlap(
                    &trailing_ws(&changes[d].value),
                    &leading_ws(&changes[e].value),
                );
                changes[d].value = replace_suffix(&value(changes, d), &overlap, "");
            }
            (Some(s), None) => {
                let overlap = maximum_overlap(
                    &trailing_ws(&changes[s].value),
                    &leading_ws(&changes[d].value),
                );
                changes[d].value = replace_prefix(&value(changes, d), &overlap, "");
            }
            (None, None) => {}
        },
        (None, None) => {}
    }
}

#[cfg(test)]
mod word_tests {
    use super::*;

    #[test]
    fn diff_words_matches_jsdiff() {
        // Pairs and jsdiff 8.0.4's diffWords output, from node (testdata/diff_words.json).
        type Case = (String, String, Vec<(String, bool, bool)>);
        let cases: Vec<Case> =
            serde_json::from_str(include_str!("testdata/diff_words.json")).unwrap_or_default();
        assert!(!cases.is_empty());
        for (old, new, expected) in cases {
            let got: Vec<(String, bool, bool)> = diff_words(&old, &new)
                .into_iter()
                .map(|c| (c.value, c.added, c.removed))
                .collect();
            assert_eq!(got, expected, "diffWords({old:?}, {new:?})");
        }
    }
}

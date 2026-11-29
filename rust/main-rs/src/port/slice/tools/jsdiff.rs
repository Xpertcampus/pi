//! Port of the parts of jsdiff 8.0.4 (`node_modules/diff/libesm`) the edit tool uses:
//! `diffLines` (`diff/base.js`, `diff/line.js`), `structuredPatch` and `formatPatch`
//! (`patch/create.js`), without options.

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
    let old_tokens = tokenize(old);
    let new_tokens = tokenize(new);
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
                && old_tokens[(old_pos + 1) as usize] == new_tokens[(new_pos + 1) as usize]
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
        return build_values(&arena, first.last, &new_tokens, &old_tokens);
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
                return build_values(&arena, base.last, &new_tokens, &old_tokens);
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
                let v = new_tokens[new_pos..new_pos + c.count].concat();
                new_pos += c.count;
                if !c.added {
                    old_pos += c.count;
                }
                v
            } else {
                let v = old_tokens[old_pos..old_pos + c.count].concat();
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

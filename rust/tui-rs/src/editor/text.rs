//! The text helpers of `components/editor.ts` on UTF-16 code units: paste markers (`PASTE_MARKER_REGEX`), the
//! marker-aware segmenter (`segmentWithMarkers`), `wordWrapLine`, and the autocomplete trigger patterns.

use icu_properties::props::GeneralCategoryGroup;
use unicode_segmentation::UnicodeSegmentation;

use super::words::{self, Segment};
use super::{decode, len16, utils, vw};

/// One `Intl.SegmentData`: where it starts, its code units, and `isWordLike` (word granularity only).
#[derive(Clone)]
pub struct Seg {
    pub index: usize,
    pub len: usize,
    pub word_like: bool,
}

/// JS `\s` (and what `trim` removes), all in the BMP.
pub fn is_space(u: u16) -> bool {
    matches!(
        u,
        0x09..=0x0d | 0x20 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff
    )
}

/// `isWhitespaceChar`: `/\s/.test(s)`.
pub fn is_ws(s: &[u16]) -> bool {
    s.iter().any(|&u| is_space(u))
}

/// `s.trim()` / `s.trimStart()`.
pub fn trim(s: &[u16]) -> &[u16] {
    let s = trim_start(s);
    let end = s.iter().rposition(|&u| !is_space(u)).map_or(0, |i| i + 1);
    &s[..end]
}

pub fn trim_start(s: &[u16]) -> &[u16] {
    let start = s.iter().position(|&u| !is_space(u)).unwrap_or(s.len());
    &s[start..]
}

pub fn has_cjk(s: &[u16]) -> bool {
    utils::has_cjk(&decode(s))
}

const MARKER_HEAD: &[u16] = &[0x5b, 0x70, 0x61, 0x73, 0x74, 0x65, 0x20, 0x23]; // "[paste #"

fn digits(t: &[u16], from: usize) -> usize {
    t[from..]
        .iter()
        .take_while(|u| (0x30..=0x39).contains(*u))
        .count()
}

fn starts(t: &[u16], at: usize, s: &str) -> bool {
    s.encode_utf16()
        .enumerate()
        .all(|(i, u)| t.get(at + i) == Some(&u))
}

/// A marker match: its end, the id digits' range and the suffix's range.
pub type Marker = (usize, (usize, usize), (usize, usize));

/// A paste marker match at `at`: `[paste #<id>( (+<n> lines|<n> chars))?]`. Returns the end, the id digits'
/// range and the suffix's range.
pub fn marker_at(t: &[u16], at: usize) -> Option<Marker> {
    if !t[at..].starts_with(MARKER_HEAD) {
        return None;
    }
    let id = at + MARKER_HEAD.len();
    let n = digits(t, id);
    if n == 0 {
        return None;
    }
    let k = id + n;
    if t.get(k) == Some(&0x20) {
        let plus = usize::from(t.get(k + 1) == Some(&0x2b));
        let m = digits(t, k + 1 + plus);
        let word = if plus == 1 { " lines" } else { " chars" };
        let end = k + 1 + plus + m;
        if m > 0 && starts(t, end, word) && t.get(end + 6) == Some(&0x5d) {
            return Some((end + 7, (id, k), (k, end + 6)));
        }
    }
    (t.get(k) == Some(&0x5d)).then_some((k + 1, (id, k), (k, k)))
}

/// `text.matchAll(PASTE_MARKER_REGEX)`.
pub fn markers(t: &[u16]) -> Vec<(usize, Marker)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < t.len() {
        if let Some((end, id, suffix)) = marker_at(t, i) {
            out.push((i, (end, id, suffix)));
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

/// `Number(digits)` / `Number.parseInt(digits, 10)` of ASCII digits.
pub fn number(t: &[u16]) -> f64 {
    String::from_utf16_lossy(t).parse().unwrap_or(f64::NAN)
}

/// `isPasteMarker`: the whole segment is one marker.
pub fn is_marker(s: &[u16]) -> bool {
    s.len() >= 10 && marker_at(s, 0).is_some_and(|(end, ..)| end == s.len())
}

/// `Intl.Segmenter` with grapheme granularity.
pub fn graphemes(t: &[u16]) -> Vec<Seg> {
    let mut index = 0;
    decode(t)
        .graphemes(true)
        .map(|g| {
            let len = len16(g);
            index += len;
            Seg {
                index: index - len,
                len,
                word_like: false,
            }
        })
        .collect()
}

/// `segmentWithMarkers`: `base` with the segments inside each marker whose id is valid merged into one.
pub fn with_markers(t: &[u16], base: Vec<Seg>, valid: &[f64]) -> Vec<Seg> {
    if valid.is_empty() || !t.windows(MARKER_HEAD.len()).any(|w| w == MARKER_HEAD) {
        return base;
    }
    let spans: Vec<(usize, usize)> = markers(t)
        .into_iter()
        .filter(|(_, (_, (a, b), _))| valid.contains(&number(&t[*a..*b])))
        .map(|(s, (e, ..))| (s, e))
        .collect();
    if spans.is_empty() {
        return base;
    }
    let mut out = Vec::with_capacity(base.len());
    let mut m = 0;
    for seg in base {
        while m < spans.len() && spans[m].1 <= seg.index {
            m += 1;
        }
        match spans.get(m) {
            Some(&(start, end)) if seg.index >= start && seg.index < end => {
                if seg.index == start {
                    out.push(Seg {
                        index: start,
                        len: end - start,
                        word_like: false,
                    });
                }
            }
            _ => out.push(seg),
        }
    }
    out
}

/// `Intl.Segmenter` with word granularity, as `Seg`s.
pub fn word_segs(t: &[u16]) -> Vec<Seg> {
    let mut index = 0;
    words::intl_words(t)
        .into_iter()
        .map(|s| {
            index += s.units.len();
            Seg {
                index: index - s.units.len(),
                len: s.units.len(),
                word_like: s.word_like,
            }
        })
        .collect()
}

/// The `Segment`s word navigation reads.
pub fn word_segments(t: &[u16], segs: Vec<Seg>) -> Vec<Segment> {
    segs.into_iter()
        .map(|s| Segment {
            len: s.len as f64,
            units: t[s.index..s.index + s.len].to_vec(),
            word_like: s.word_like,
        })
        .collect()
}

/// `wordWrapLine(line, maxWidth, segments)`: the chunks as `(startIndex, endIndex)`; each chunk's text is
/// `line[start..end]`.
pub fn word_wrap_line(
    line: &[u16],
    max_width: f64,
    segments: &[Seg],
) -> Result<Vec<(usize, usize)>, String> {
    if line.is_empty() || max_width <= 0.0 {
        return Ok(vec![(0, 0)]);
    }
    if vw(line)? <= max_width {
        return Ok(vec![(0, line.len())]);
    }
    let mut chunks = Vec::new();
    let (mut current, mut chunk_start) = (0.0, 0);
    let (mut opp_index, mut opp_width): (Option<usize>, f64) = (None, 0.0);
    for (i, seg) in segments.iter().enumerate() {
        let g = &line[seg.index..seg.index + seg.len];
        let gw = vw(g)?;
        let at = seg.index;
        let ws = !is_marker(g) && is_ws(g);
        if current + gw > max_width {
            match opp_index {
                Some(opp) if current - opp_width + gw <= max_width => {
                    chunks.push((chunk_start, opp));
                    chunk_start = opp;
                    current -= opp_width;
                }
                _ if chunk_start < at => {
                    chunks.push((chunk_start, at));
                    chunk_start = at;
                    current = 0.0;
                }
                _ => {}
            }
            opp_index = None;
        }
        if gw > max_width {
            let plain = graphemes(g);
            if plain.len() == 1 {
                // The original recurses on the same grapheme forever.
                return Err("RangeError: Maximum call stack size exceeded".into());
            }
            let sub = word_wrap_line(g, max_width, &plain)?;
            let (&(last_start, last_end), rest) = sub.split_last().ok_or("empty wrap")?;
            chunks.extend(rest.iter().map(|&(s, e)| (at + s, at + e)));
            chunk_start = at + last_start;
            current = vw(&g[last_start..last_end])?;
            opp_index = None;
            continue;
        }
        current += gw;
        if let Some(next) = segments.get(i + 1) {
            let n = &line[next.index..next.index + next.len];
            let after_space = ws && (is_marker(n) || !is_ws(n));
            let cjk = !ws
                && !is_ws(n)
                && ((!is_marker(g) && has_cjk(g)) || (!is_marker(n) && has_cjk(n)));
            if after_space || cjk {
                (opp_index, opp_width) = (Some(next.index), current);
            }
        }
    }
    chunks.push((chunk_start, line.len()));
    Ok(chunks)
}

/// `autocompleteSeparatorRegex`: `\s`, or CJK punctuation.
fn is_sep(c: char) -> bool {
    let cjk_punct = (GeneralCategoryGroup::Punctuation.contains(utils::gc(c))
        && utils::has_cjk(c.encode_utf8(&mut [0; 4])))
        || "，．：；！？（）［］｛｝“”‘’…—".contains(c);
    utils::is_js_space(c) || cjk_punct
}

/// `autocompleteTriggerPattern.test(before)` (the debounce pattern is the same set, since `@` is always a
/// trigger): a token start (`^` or a separator, then `([{<` and backticks), then `@"` with no closing quote, or
/// a trigger character followed by no separator, up to the end.
pub fn trigger_test(before: &[u16], triggers: &[u16]) -> bool {
    let s: Vec<char> = decode(before).chars().collect();
    let triggers: Vec<char> = triggers
        .iter()
        .filter_map(|&u| decode(&[u]).chars().next())
        .collect();
    let boundary = |j: usize| {
        let run = s[..j]
            .iter()
            .rev()
            .take_while(|c| "([{<`".contains(**c))
            .count();
        j == run || is_sep(s[j - run - 1])
    };
    let lo = s.iter().rposition(|&c| is_sep(c)).unwrap_or(0);
    if (lo..s.len()).any(|j| triggers.contains(&s[j]) && boundary(j)) {
        return true;
    }
    s.iter()
        .rposition(|&c| c == '"')
        .is_some_and(|q| q >= 1 && s[q - 1] == '@' && boundary(q - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn markers_match_like_the_regex() {
        assert!(is_marker(&u("[paste #1 +12 lines]")));
        assert!(is_marker(&u("[paste #12 1500 chars]")));
        assert!(is_marker(&u("[paste #3]")));
        assert!(!is_marker(&u("[paste #3 lines]")));
        let found = markers(&u("a[paste #1 2 chars]b[paste #x][paste #22]"));
        assert_eq!(found.len(), 2);
        assert_eq!((found[1].0, found[1].1.0), (30, 41));
    }

    #[test]
    fn triggers_need_a_token_start() {
        let t = u("@#");
        assert!(trigger_test(&u("see @sr"), &t));
        assert!(trigger_test(&u("(@src"), &t));
        assert!(trigger_test(&u("查看，@x"), &t));
        assert!(trigger_test(&u("@\"my fi"), &t));
        assert!(!trigger_test(&u("user@example.com"), &t));
        assert!(!trigger_test(&u("@src x"), &t));
        assert!(!trigger_test(&u("查看@src"), &t));
    }

    #[test]
    fn wraps_at_spaces_and_cjk() -> Result<(), String> {
        let line = u("hello world foo");
        assert_eq!(
            word_wrap_line(&line, 8.0, &graphemes(&line))?,
            vec![(0, 6), (6, 12), (12, 15)]
        );
        let cjk = u("中文字符");
        assert_eq!(
            word_wrap_line(&cjk, 4.0, &graphemes(&cjk))?,
            vec![(0, 2), (2, 4)]
        );
        assert!(word_wrap_line(&cjk, 1.0, &graphemes(&cjk)).is_err());
        Ok(())
    }
}

//! The Rust port of pi-tui's editor helpers (ADR-015), recorded through `rust/editor-helpers-wrap/wrap.ts`:
//! `KillRing` (`kill-ring.ts`), `UndoStack` (`undo-stack.ts`) and `findWordBackward`/`findWordForward`
//! (`word-navigation.ts`). Word segments follow V8's `Intl.Segmenter` on ICU 79.1: ICU's compiled
//! word rules, with ICU4C's dictionary engines (Thai, Lao, Burmese, Khmer, Chinese/Japanese) ported.

#![forbid(unsafe_code)]

use crate::js;
use icu_collections::char16trie::Char16TrieCursor;
use icu_collections::codepointinvlist::CodePointInversionList;
use icu_collections::codepointtrie::{CodePointTrie, CodePointTrieHeader, TrieType};
use icu_normalizer::{ComposingNormalizerBorrowed, DecomposingNormalizerBorrowed};
use icu_properties::CodePointMapData;
use icu_properties::props::{
    CanonicalCombiningClass, GeneralCategory, GeneralCategoryGroup, LineBreak, Script,
};
use icu_provider::prelude::*;
use icu_segmenter::provider::{
    Baked, DictionaryBreakData, SegmenterDictionaryAutoV2, SegmenterDictionaryExtendedV2,
};
use serde_json::Value;
use std::sync::LazyLock;
use zerotrie::cursor::ZeroTrieSimpleAsciiCursor;
use zerovec::ZeroVec;

/// JS truthiness of a structured value.
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => !s.is_empty(),
        Some(v @ Value::Number(_)) => js::as_number(v).is_some_and(|n| n != 0.0 && !n.is_nan()),
        Some(v) => !js::is_undefined(v) && js::as_number(v).is_none_or(|n| n != 0.0 && !n.is_nan()),
    }
}

/// Ring buffer for Emacs-style kill/yank (`kill-ring.ts`), on UTF-16 code units.
#[derive(Default)]
pub struct KillRing {
    ring: Vec<Vec<u16>>,
}

impl KillRing {
    pub fn push(&mut self, text: &[u16], prepend: bool, accumulate: bool) {
        if text.is_empty() {
            return;
        }
        match self.ring.pop() {
            Some(last) if accumulate => self.ring.push(if prepend {
                [text, &last].concat()
            } else {
                [&last, text].concat()
            }),
            last => {
                self.ring.extend(last);
                self.ring.push(text.to_vec());
            }
        }
    }

    pub fn peek(&self) -> Option<&[u16]> {
        self.ring.last().map(Vec::as_slice)
    }

    pub fn rotate(&mut self) {
        if self.ring.len() > 1 {
            self.ring.rotate_right(1);
        }
    }

    pub fn length(&self) -> usize {
        self.ring.len()
    }
}

/// Port of `killRing` (`rust/editor-helpers-wrap/wrap.ts:17`).
pub fn kill_ring(ops: Vec<serde_json::Value>) -> Result<Vec<serde_json::Value>, String> {
    let mut ring = KillRing::default();
    Ok(ops
        .iter()
        .map(|o| {
            if o.get("op").and_then(Value::as_str) == Some("push") {
                // `if (!text) return;`: only a non-empty string is kept.
                let text = o.get("text").and_then(js::string_units).unwrap_or_default();
                ring.push(&text, truthy(o.get("prepend")), truthy(o.get("accumulate")));
            } else {
                ring.rotate();
            }
            let top = ring.peek().map_or(Value::Null, js::utf16_string);
            serde_json::json!([top, ring.length()])
        })
        .collect())
}

/// Port of `undoStack` (`rust/editor-helpers-wrap/wrap.ts:33`). Snapshots are JSON data, so
/// `structuredClone` is a copy.
pub fn undo_stack(ops: Vec<serde_json::Value>) -> Result<Vec<Vec<serde_json::Value>>, String> {
    let mut stack: Vec<Value> = Vec::new();
    Ok(ops
        .iter()
        .map(|o| {
            let mut popped = None;
            match o.get("op").and_then(Value::as_str) {
                Some("push") => stack.push(o.get("state").cloned().unwrap_or_else(js::undefined)),
                Some("pop") => popped = stack.pop().filter(|s| !js::is_undefined(s)),
                _ => stack.clear(),
            }
            std::iter::once(Value::from(stack.len()))
                .chain(popped)
                .collect()
        })
        .collect())
}

/// One `Intl.SegmentData`, as far as word navigation reads it.
struct Segment {
    len: f64,
    units: Vec<u16>,
    word_like: bool,
}

/// `WordNavigationOptions` as `wrap.ts` builds them from its data.
struct Nav {
    segments: Option<serde_json::Map<String, Value>>,
    atomic: Option<Vec<Vec<u16>>>,
}

impl Nav {
    fn read(opts: Option<&Value>) -> Nav {
        let o = opts.filter(|o| truthy(Some(o)));
        let get = |k| o.and_then(|o| o.get(k)).filter(|v| truthy(Some(v)));
        Nav {
            segments: get("segments").map(|s| s.as_object().cloned().unwrap_or_default()),
            atomic: get("atomic").map(|a| {
                let items = a.as_array().map(Vec::as_slice).unwrap_or_default();
                items.iter().filter_map(js::string_units).collect()
            }),
        }
    }

    fn is_atomic(&self, s: &[u16]) -> bool {
        self.atomic
            .as_ref()
            .is_some_and(|a| a.iter().any(|x| x == s))
    }

    /// `segment(text)`: the data map (own keys only), or `Intl.Segmenter` with word granularity.
    fn segment(&self, text: &[u16]) -> Vec<Segment> {
        let Some(map) = &self.segments else {
            return intl_words(text);
        };
        let key = String::from_utf16(text).ok();
        let list = key.and_then(|k| map.get(&k)).and_then(Value::as_array);
        let pairs = list.map(Vec::as_slice).unwrap_or_default();
        pairs
            .iter()
            .map(|p| {
                let units = p.get(0).and_then(js::string_units).unwrap_or_default();
                Segment {
                    len: units.len() as f64,
                    units,
                    word_like: truthy(p.get(1)),
                }
            })
            .collect()
    }
}

/// `Intl.Segmenter` with word granularity as V8 runs it on ICU 79.1: ICU's compiled word rules
/// (`Rules`), and each rule segment that holds dictionary characters split by ICU4C's dictionary
/// engines (`dictionary_breaks`). Every piece of a split segment keeps the segment's rule status.
fn intl_words(text: &[u16]) -> Vec<Segment> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some((end, status, dictionary)) = RULES.next(text, pos) {
        let mut cuts = if dictionary {
            dictionary_breaks(text, pos, end)
        } else {
            Vec::new()
        };
        if cuts.is_empty() {
            cuts = vec![pos, end];
        }
        for w in cuts.windows(2) {
            out.push(Segment {
                len: (w[1] - w[0]) as f64,
                units: text[w[0]..w[1]].to_vec(),
                // V8's isWordLike: UBRK_WORD_NUMBER up to UBRK_WORD_IDEO_LIMIT.
                word_like: (100..500).contains(&status),
            });
        }
        pos = end;
    }
    out
}

/// ICU 79.1's compiled word break rules: `brkitr/word.brk` from `icudt79l.dat`, the data Node 26 ships.
static WORD_BRK: &[u8] = include_bytes!("../data/word.brk");

// INFALLIBLE: the embedded word.brk is fixed at build time, and the unit tests parse it.
static RULES: LazyLock<Rules> = LazyLock::new(|| Rules::parse(WORD_BRK).expect("valid word.brk"));

/// The forward state table of an ICU `.brk` file (`rbbidata.h`) and its character categories.
struct Rules {
    categories: CodePointTrie<'static, u8>,
    rows: &'static [u8],
    row_len: usize,
    dictionary_start: u8,
    status: Vec<i32>,
}

fn le16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn le32(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}

impl Rules {
    /// Reads the `RBBIDataHeader` after the file's `UDataInfo` header.
    fn parse(file: &'static [u8]) -> Option<Rules> {
        let b = file.get(usize::from(le16(file, 0)?)..)?;
        let f = le32(b, 16)?;
        let (states, row_len, dictionary_start) = (le32(b, f)?, le32(b, f + 4)?, le32(b, f + 8)?);
        // shortcut: 8-bit rows and no look-ahead rules, as in ICU 79's word rules; other .brk files
        // need 16-bit rows and `fLookAheadMatches`.
        if le32(b, f + 12)? != 0 || le32(b, f + 16)? & 4 == 0 {
            return None;
        }
        let rows = b.get(f + 20..f + 20 + states * row_len)?;
        // The category trie (`UCPTrieHeader`), which must be a fast trie of 8-bit values.
        let t = le32(b, 32)?;
        let h = |i: usize| le16(b, t + 4 + 2 * i);
        let (options, index_len, data_len) = (h(0)?, usize::from(h(1)?), h(2)?);
        if le32(b, t)? != 0x5472_6933 || options & 0xff != 2 {
            return None;
        }
        let data_len = usize::from(data_len) | (usize::from(options & 0xf000) << 4);
        let data_null = u32::from(h(4)?) | (u32::from(options & 0x0f00) << 8);
        let index = ZeroVec::parse_bytes(b.get(t + 16..t + 16 + 2 * index_len)?).ok()?;
        let data_at = t + 16 + 2 * index_len;
        let data: ZeroVec<u8> = ZeroVec::parse_bytes(b.get(data_at..data_at + data_len)?).ok()?;
        let null_at = (data_null as usize).min(data_len.checked_sub(2)?);
        let high_start = u32::from(h(5)?) << 9;
        let header = CodePointTrieHeader {
            high_start,
            shifted12_high_start: u16::try_from((high_start + 0xfff) >> 12).ok()?,
            index3_null_offset: h(3)?,
            data_null_offset: data_null,
            null_value: u32::from(data.get(null_at)?),
            trie_type: TrieType::Fast,
        };
        let (s, n) = (le32(b, 48)?, le32(b, 52)?);
        let (status, _) = b.get(s..s + n)?.as_chunks::<4>();
        Some(Rules {
            categories: CodePointTrie::try_new(header, index, data).ok()?,
            rows,
            row_len,
            dictionary_start: u8::try_from(dictionary_start).ok()?,
            status: status.iter().map(|&c| i32::from_le_bytes(c)).collect(),
        })
    }

    fn row(&self, state: usize) -> Option<&[u8]> {
        self.rows
            .get(state * self.row_len..(state + 1) * self.row_len)
    }

    fn is_dictionary(&self, c: u32) -> bool {
        self.categories.get32(c) >= self.dictionary_start
    }

    /// `handleNext` from the boundary `pos`: the next boundary, its rule status (`getRuleStatus`) and
    /// whether the state machine read dictionary characters (`fDictionaryCharCount > 0`).
    fn next(&self, text: &[u16], pos: usize) -> Option<(usize, i32, bool)> {
        let (first, first_len) = code_point(text, pos)?;
        let (mut c, mut at) = (Some(first), pos + first_len);
        let (mut state, mut result, mut tag, mut dictionary, mut eof) = (1, pos, 0, false, false);
        loop {
            let category = match c {
                Some(c) => {
                    dictionary |= self.is_dictionary(c);
                    self.categories.get32(c)
                }
                None if eof => break,
                None => {
                    eof = true;
                    1
                }
            };
            state = usize::from(*self.row(state)?.get(3 + usize::from(category))?);
            let row = self.row(state)?;
            if row[0] == 1 {
                (result, tag) = (at, usize::from(row[2]));
            }
            if state == 0 {
                break;
            }
            if !eof {
                c = code_point(text, at).map(|(c, n)| {
                    at += n;
                    c
                });
            }
        }
        if result == pos {
            (result, tag) = (pos + first_len, 0);
        }
        let largest = tag + usize::try_from(*self.status.get(tag)?).ok()?;
        Some((result, *self.status.get(largest)?, dictionary))
    }
}

/// The code point at `i` and its length, a lone surrogate as itself (as `utext_next32` reads it).
fn code_point(t: &[u16], i: usize) -> Option<(u32, usize)> {
    let u = u32::from(*t.get(i)?);
    match t.get(i + 1).map(|&l| u32::from(l)) {
        Some(l) if (0xd800..0xdc00).contains(&u) && (0xdc00..0xe000).contains(&l) => {
            Some((0x10000 + ((u - 0xd800) << 10) + (l - 0xdc00), 2))
        }
        _ => Some((u, 1)),
    }
}

/// `DictionaryCache::populateDictionary`: the breaks the engines put in the rule segment
/// `start..end`, with both ends, or none when they put none.
fn dictionary_breaks(text: &[u16], start: usize, end: usize) -> Vec<usize> {
    let mut breaks = Vec::new();
    if end - start <= 1 {
        return breaks;
    }
    let mut i = start;
    while let Some((c, n)) = code_point(text, i).filter(|_| i < end) {
        i = match Engine::ALL.into_iter().find(|e| e.handles(c)) {
            Some(e) if RULES.is_dictionary(c) => e.find_breaks(text, i, end, &mut breaks),
            // Other characters, and scripts without a dictionary (`UnhandledEngine`), break nothing.
            _ => i + n,
        };
    }
    if let (Some(&first), Some(&last)) = (breaks.first(), breaks.last()) {
        if start < first {
            breaks.insert(0, start);
        }
        if end > last {
            breaks.push(end);
        }
    }
    breaks
}

/// ICU4C's dictionary break engines (`dictbe.cpp`).
#[derive(Clone, Copy, PartialEq)]
enum Engine {
    Thai,
    Lao,
    Burmese,
    Khmer,
    Cj,
}

impl Engine {
    const ALL: [Engine; 5] = [
        Engine::Thai,
        Engine::Lao,
        Engine::Burmese,
        Engine::Khmer,
        Engine::Cj,
    ];

    /// `fSet`: the characters the engine takes.
    fn handles(self, c: u32) -> bool {
        let script = CodePointMapData::<Script>::new().get32(c);
        let sa = || CodePointMapData::<LineBreak>::new().get32(c) == LineBreak::ComplexContext;
        match self {
            Engine::Thai => script == Script::Thai && sa(),
            Engine::Lao => script == Script::Lao && sa(),
            Engine::Burmese => script == Script::Myanmar && sa(),
            Engine::Khmer => script == Script::Khmer && sa(),
            Engine::Cj => {
                matches!(script, Script::Han | Script::Hiragana | Script::Katakana)
                    || matches!(c, 0x30fc | 0xff70 | 0xff9e | 0xff9f)
            }
        }
    }

    /// `fMarkSet` (within `fSet`): a word never ends before one.
    fn is_mark(self, c: u32) -> bool {
        GeneralCategoryGroup::Mark.contains(CodePointMapData::<GeneralCategory>::new().get32(c))
    }

    /// `fEndWordSet` (within `fSet`).
    fn ends_word(self, c: u32) -> bool {
        match self {
            Engine::Thai => !matches!(c, 0x0e31 | 0x0e40..=0x0e44),
            Engine::Lao => !matches!(c, 0x0ec0..=0x0ec4),
            Engine::Khmer => c != 0x17d2,
            _ => true,
        }
    }

    /// `fBeginWordSet`.
    fn begins_word(self, c: u32) -> bool {
        match self {
            Engine::Thai => matches!(c, 0x0e01..=0x0e2e | 0x0e40..=0x0e44),
            Engine::Lao => matches!(c, 0x0e81..=0x0eae | 0x0edc..=0x0edd | 0x0ec0..=0x0ec4),
            Engine::Burmese => matches!(c, 0x1000..=0x102a),
            _ => matches!(c, 0x1780..=0x17b3),
        }
    }

    /// The engine's dictionary, from ICU4X's baked data (the same words and costs as ICU 79's).
    fn dictionary(self) -> Option<DataPayload<SegmenterDictionaryExtendedV2>> {
        let name = match self {
            Engine::Thai => "thaidict",
            Engine::Lao => "laodict",
            Engine::Burmese => "burmesedict",
            Engine::Khmer => "khmerdict",
            Engine::Cj => "cjdict",
        };
        let id = DataIdentifierBorrowed::for_marker_attributes(
            DataMarkerAttributes::try_from_str(name).ok()?,
        );
        let req = DataRequest {
            id,
            ..Default::default()
        };
        if self == Engine::Cj {
            let r = DataProvider::<SegmenterDictionaryAutoV2>::load(&Baked, req);
            r.ok().map(|r| r.payload.cast())
        } else {
            let r = DataProvider::<SegmenterDictionaryExtendedV2>::load(&Baked, req);
            r.ok().map(|r| r.payload)
        }
    }

    /// `DictionaryBreakEngine::findBreaks`: divides the run of the engine's characters at `start`
    /// and returns where it ends.
    fn find_breaks(self, text: &[u16], start: usize, end: usize, breaks: &mut Vec<usize>) -> usize {
        let mut i = start;
        while let Some((_, n)) = code_point(text, i).filter(|&(c, _)| i < end && self.handles(c)) {
            i += n;
        }
        if let Some(dict) = self.dictionary() {
            let m = Matcher {
                dict: dict.get(),
                text,
                end: i,
            };
            match self {
                Engine::Cj => divide_cj(&m, start, breaks),
                _ => self.divide(&m, start, breaks),
            }
        }
        i
    }

    /// `divideUpDictionaryRange` of the Thai, Lao, Burmese and Khmer engines, which differ only in
    /// their character sets and Thai's suffixes: dictionary words, preferring the one that the most
    /// following words (up to three) continue, with unknown text attached to a short word before it.
    fn divide(self, m: &Matcher, start: usize, breaks: &mut Vec<usize>) {
        let (text, end) = (m.text, m.end);
        // Not enough characters for two words: Thai counts 4 code points, the others 4 code units.
        let four = (0..4).fold(start, |i, _| i + code_point(text, i).map_or(0, |c| c.1));
        if end - start < 4 || (self == Engine::Thai && four >= end) {
            return;
        }
        let mut words: [PossibleWord; 3] = Default::default();
        let mut found = 0;
        let mut pos = start;
        while pos < end {
            let current = pos;
            let (mut cu, mut cp) = (0, 0);
            let w = found % 3;
            let n = words[w].candidates(&mut pos, m);
            if n == 1 {
                (cu, cp) = words[w].accept_marked(&mut pos);
                found += 1;
            } else if n > 1 {
                'best: {
                    if pos >= end {
                        break 'best;
                    }
                    loop {
                        if words[(found + 1) % 3].candidates(&mut pos, m) > 0 {
                            words[w].mark = words[w].current;
                            if pos >= end {
                                break 'best;
                            }
                            loop {
                                if words[(found + 2) % 3].candidates(&mut pos, m) > 0 {
                                    words[w].mark = words[w].current;
                                    break 'best;
                                }
                                if !words[(found + 1) % 3].back_up(&mut pos) {
                                    break;
                                }
                            }
                        }
                        if !words[w].back_up(&mut pos) {
                            break;
                        }
                    }
                }
                (cu, cp) = words[w].accept_marked(&mut pos);
                found += 1;
            }
            // Not followed by a dictionary word: skip to a plausible word start and attach the
            // skipped characters to this word.
            if pos < end && cp < 3 {
                let w = found % 3;
                if words[w].candidates(&mut pos, m) == 0 && (cu == 0 || words[w].prefix < 3) {
                    let mut remaining = end - (current + cu);
                    let mut chars = 0;
                    loop {
                        let (pc, n) = code_point(text, pos).unwrap_or((0, 0));
                        (pos, chars) = (pos + n, chars + n);
                        if remaining <= n {
                            break;
                        }
                        remaining -= n;
                        let uc = code_point(text, pos).map_or(0, |c| c.0);
                        if self.ends_word(pc) && self.begins_word(uc) {
                            let k = words[(found + 1) % 3].candidates(&mut pos, m);
                            pos = current + cu + chars;
                            if k > 0 {
                                break;
                            }
                        }
                    }
                    if cu == 0 {
                        found += 1;
                    }
                    cu += chars;
                } else {
                    pos = current + cu;
                }
            }
            // Never stop before a combining mark.
            while let Some((_, n)) =
                code_point(text, pos).filter(|&(c, _)| pos < end && self.is_mark(c))
            {
                (pos, cu) = (pos + n, cu + n);
            }
            // Thai: PAIYANNOI and MAIYAMOK join the word when no dictionary word follows.
            if self == Engine::Thai && pos < end && cu > 0 {
                let at = |i: usize| code_point(text, i).map(|c| c.0);
                if words[found % 3].candidates(&mut pos, m) == 0
                    && matches!(at(pos), Some(0x0e2f | 0x0e46))
                {
                    if at(pos) == Some(0x0e2f) && !matches!(at(pos - 1), Some(0x0e2f | 0x0e46)) {
                        (pos, cu) = (pos + 1, cu + 1);
                    }
                    if at(pos) == Some(0x0e46) && at(pos - 1) != Some(0x0e46) {
                        (pos, cu) = (pos + 1, cu + 1);
                    }
                } else {
                    pos = current + cu;
                }
            }
            if cu > 0 {
                breaks.push(current + cu);
            }
        }
        // No break at the end of the range.
        if breaks.last().is_some_and(|&b| b >= end) {
            breaks.pop();
        }
    }
}

/// `DictionaryMatcher` over a text whose dictionary range ends at `end`.
struct Matcher<'a> {
    dict: &'a DictionaryBreakData<'a>,
    text: &'a [u16],
    end: usize,
}

/// `DictionaryMatcher::matches`: the dictionary words that start at `at` (code units, code points,
/// value), at most `limit` of them and `max` code units long, and how many code points it read.
fn matches(
    dict: &DictionaryBreakData,
    text: &[u16],
    at: usize,
    max: usize,
    limit: usize,
) -> (Vec<(usize, usize, i32)>, usize) {
    enum Cursor<'a> {
        Units(Char16TrieCursor<'a>),
        Bytes(
            &'a CodePointInversionList<'a>,
            ZeroTrieSimpleAsciiCursor<'a>,
        ),
    }
    let mut cursor = match dict {
        DictionaryBreakData::Char16Trie(t) => Cursor::Units(t.cursor()),
        DictionaryBreakData::ZeroTrie { alphabet, trie } => Cursor::Bytes(alphabet, trie.cursor()),
    };
    let (mut words, mut i, mut read) = (Vec::new(), at, 0);
    while let Some((c, n)) = code_point(text, i) {
        (i, read) = (i + n, read + 1);
        // (the value of the word read so far, whether no longer word can match)
        let (value, last) = match &mut cursor {
            Cursor::Units(k) => {
                k.step32(c);
                (k.value(), k.is_empty())
            }
            // Byte tries index characters by their place in the alphabet; others match nothing.
            Cursor::Bytes(alphabet, k) => {
                k.step(alphabet.position32(c).map_or(0xff, |p| p as u8));
                (k.take_value().map(|v| v as i32), k.is_empty())
            }
        };
        if let Some(v) = value.filter(|_| words.len() < limit) {
            words.push((i - at, read, v));
        }
        if last || i - at >= max {
            break;
        }
    }
    (words, read)
}

/// `PossibleWord`: the dictionary words at one position, tried longest first.
#[derive(Default)]
struct PossibleWord {
    offset: Option<usize>,
    words: Vec<(usize, usize, i32)>,
    prefix: usize,
    current: usize,
    mark: usize,
}

impl PossibleWord {
    /// `candidates`: the words at `*pos` (looked up once per position); moves past the longest.
    fn candidates(&mut self, pos: &mut usize, m: &Matcher) -> usize {
        if self.offset != Some(*pos) {
            self.offset = Some(*pos);
            let max = m.end.saturating_sub(*pos);
            (self.words, self.prefix) = matches(m.dict, m.text, *pos, max, 20);
        }
        *pos += self.words.last().map_or(0, |w| w.0);
        self.current = self.words.len().saturating_sub(1);
        self.mark = self.current;
        self.words.len()
    }

    /// `acceptMarked`: moves past the marked word; its length in code units and code points.
    fn accept_marked(&self, pos: &mut usize) -> (usize, usize) {
        let (cu, cp, _) = self.words.get(self.mark).copied().unwrap_or_default();
        *pos = self.offset.unwrap_or(*pos) + cu;
        (cu, cp)
    }

    /// `backUp`: moves to the next shorter word, if there is one.
    fn back_up(&mut self, pos: &mut usize) -> bool {
        if self.current == 0 {
            return false;
        }
        self.current -= 1;
        *pos = self.offset.unwrap_or(*pos) + self.words.get(self.current).map_or(0, |w| w.0);
        true
    }
}

/// `CjkBreakEngine::divideUpDictionaryRange` for Chinese and Japanese without phrase breaking: the
/// cheapest split of the NFKC-normalized range by the dictionary's costs, with each run of katakana
/// also costed as one word by its length.
fn divide_cj(m: &Matcher, start: usize, breaks: &mut Vec<usize>) {
    let end = m.end;
    if start >= end {
        return;
    }
    // CJ characters are never surrogates, so the range decodes losslessly.
    let src = String::from_utf16_lossy(&m.text[start..end]);
    let nfkc = ComposingNormalizerBorrowed::new_nfkc();
    // The characters, and for each the text position of its normalization chunk.
    let (mut chars, mut map) = (Vec::new(), Vec::new());
    let (mut at, normalized) = (start, nfkc.is_normalized(&src));
    let mut it = src.chars().peekable();
    while let Some(c) = it.next() {
        let mut chunk = String::from(c);
        while let Some(d) = it.next_if(|&d| !normalized && !has_boundary_before(d)) {
            chunk.push(d);
        }
        let out = if normalized {
            chunk.as_str().into()
        } else {
            nfkc.normalize(&chunk)
        };
        for d in out.chars() {
            chars.push(d);
            map.push(at);
        }
        at += chunk.encode_utf16().count();
    }
    map.push(end);
    let n = chars.len();
    let units: Vec<u16> = chars.iter().collect::<String>().encode_utf16().collect();
    let (mut best, mut prev) = (vec![u32::MAX; n + 1], vec![0; n + 1]);
    best[0] = 0;
    let (mut ix, mut prev_katakana) = (0, false);
    for i in 0..n {
        let here = ix;
        ix += chars[i].len_utf16();
        if best[i] == u32::MAX {
            continue;
        }
        let (mut words, _) = matches(m.dict, &units, here, 20, n);
        // A character that starts no one-character word is one, at the highest cost.
        if words.first().is_none_or(|w| w.1 != 1) {
            words.push((1, 1, 255));
        }
        let mut relax = |len: usize, cost: u32| {
            let s = best[i].wrapping_add(cost);
            if s < best[i + len] {
                (best[i + len], prev[i + len]) = (s, i);
            }
        };
        for &(_, len, value) in &words {
            relax(len, value as u32);
        }
        let katakana = is_katakana(chars[i]);
        if !prev_katakana && katakana {
            let run = 1 + chars[i + 1..]
                .iter()
                .take(19)
                .take_while(|&&c| is_katakana(c))
                .count();
            if run < 20 {
                const COST: [u32; 9] = [8192, 984, 408, 240, 204, 252, 300, 372, 480];
                relax(run, COST.get(run).copied().unwrap_or(8192));
            }
        }
        prev_katakana = katakana;
    }
    let mut cuts = Vec::new();
    let mut i = n;
    while i > 0 {
        cuts.push(i);
        i = prev[i];
    }
    // Back to text positions; a break inside a normalization chunk goes to its start, once.
    let mut last = None;
    for &cp in cuts.iter().rev() {
        let at = map[cp];
        if last.is_none_or(|l| at > l) && at != start {
            breaks.push(at);
        }
        last = Some(at);
    }
    if breaks.last() == Some(&end) {
        breaks.pop();
    }
}

fn is_katakana(c: char) -> bool {
    matches!(c, '\u{30a1}'..='\u{30fe}' | '\u{ff66}'..='\u{ff9f}') && c != '\u{30fb}'
}

/// `Normalizer2::hasBoundaryBefore` for NFKC.
// shortcut: a starter decomposition is taken as a boundary, exact for the CJ engine's characters
// (none combines backwards); use the normalizer's own data if other scripts need it.
fn has_boundary_before(c: char) -> bool {
    let mut buf = [0; 4];
    let d = DecomposingNormalizerBorrowed::new_nfkd().normalize(c.encode_utf8(&mut buf));
    d.chars().next().is_none_or(|d| {
        CodePointMapData::<CanonicalCombiningClass>::new().get(d)
            == CanonicalCombiningClass::NotReordered
    })
}

// shared with utils-rs (`is_js_space`): JS `\s`, all in the BMP.
fn is_js_space(u: u16) -> bool {
    matches!(
        u,
        0x09..=0x0d | 0x20 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff
    )
}

/// `isWhitespaceChar`: `/\s/.test(segment)`, true when any code unit is whitespace.
fn is_ws(s: &[u16]) -> bool {
    s.iter().any(|&u| is_js_space(u))
}

/// `PUNCTUATION_REGEX` (no `u` flag: ASCII only).
fn is_punct(u: u16) -> bool {
    u < 0x80 && b"(){}[]<>.,;:'\"!?+-=*/\\|&%^$#@~`".contains(&(u as u8))
}

/// `ToIntegerOrInfinity`, then clamped as `String.prototype.slice` does.
fn slice_index(x: f64, len: usize) -> usize {
    let n = if x.is_nan() { 0.0 } else { x.trunc() };
    let n = if n < 0.0 {
        (len as f64 + n).max(0.0)
    } else {
        n.min(len as f64)
    };
    n as usize
}

/// Port of `findWordBackward` (`packages/tui/src/word-navigation.ts:22`).
pub fn find_word_backward(
    text: String,
    cursor: f64,
    opts: Option<serde_json::Value>,
) -> Result<f64, String> {
    if cursor <= 0.0 {
        return Ok(0.0);
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    let nav = Nav::read(opts.as_ref());
    let mut segments = nav.segment(&units[..slice_index(cursor, units.len())]);
    let mut new_cursor = cursor;
    let plain = |s: &Segment| !nav.is_atomic(&s.units);
    while let Some(s) = segments.pop_if(|s| plain(s) && is_ws(&s.units)) {
        new_cursor -= s.len;
    }
    let Some(last) = segments.last() else {
        return Ok(new_cursor);
    };
    if !plain(last) {
        new_cursor -= last.len;
    } else if last.word_like {
        // Skip inside one word-like segment, preserving ASCII punctuation boundaries.
        let after = last
            .units
            .iter()
            .rposition(|&u| is_punct(u))
            .map_or(0.0, |i| (i + 1) as f64);
        new_cursor -= last.len - after;
    } else {
        while let Some(s) = segments.pop_if(|s| plain(s) && !s.word_like && !is_ws(&s.units)) {
            new_cursor -= s.len;
        }
    }
    Ok(new_cursor)
}

/// Port of `findWordForward` (`packages/tui/src/word-navigation.ts:79`).
pub fn find_word_forward(
    text: String,
    cursor: f64,
    opts: Option<serde_json::Value>,
) -> Result<f64, String> {
    let units: Vec<u16> = text.encode_utf16().collect();
    if cursor >= units.len() as f64 {
        return Ok(units.len() as f64);
    }
    let nav = Nav::read(opts.as_ref());
    let segments = nav.segment(&units[slice_index(cursor, units.len())..]);
    let mut it = segments.iter().peekable();
    let mut new_cursor = cursor;
    let plain = |s: &Segment| !nav.is_atomic(&s.units);
    while let Some(s) = it.next_if(|s| plain(s) && is_ws(&s.units)) {
        new_cursor += s.len;
    }
    let Some(next) = it.peek() else {
        return Ok(new_cursor);
    };
    if !plain(next) {
        new_cursor += next.len;
    } else if next.word_like {
        new_cursor += next
            .units
            .iter()
            .position(|&u| is_punct(u))
            .map_or(next.len, |i| i as f64);
    } else {
        while let Some(s) = it.next_if(|s| plain(s) && !s.word_like && !is_ws(&s.units)) {
            new_cursor += s.len;
        }
    }
    Ok(new_cursor)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn back(t: &str, c: f64) -> f64 {
        find_word_backward(t.into(), c, None).unwrap_or(-1.0)
    }
    fn fwd(t: &str, c: f64) -> f64 {
        find_word_forward(t.into(), c, None).unwrap_or(-1.0)
    }

    #[test]
    fn words_and_punctuation() {
        assert_eq!(back("hello world", 11.0), 6.0);
        assert_eq!(back("path/to/file", 7.0), 5.0);
        assert_eq!(fwd("foo...bar", 3.0), 6.0);
        assert_eq!(fwd("  hello  ", 0.0), 7.0);
        assert_eq!(back("你好世界 test", 5.0), 2.0);
    }

    /// The word segments of `t`, `|`-separated, `~` after a segment that is not word-like.
    fn words(t: &str) -> String {
        let units: Vec<u16> = t.encode_utf16().collect();
        let segs = intl_words(&units)
            .into_iter()
            .map(|s| String::from_utf16_lossy(&s.units) + if s.word_like { "" } else { "~" });
        segs.collect::<Vec<_>>().join("|")
    }

    #[test]
    fn word_rules_parse_and_run() {
        assert!(Rules::parse(WORD_BRK).is_some());
        assert_eq!(words("hello, world"), "hello|,~| ~|world");
        assert_eq!(words("abcสวัสดี 1"), "abcสวัสดี| ~|1");
        assert_eq!(words(""), "");
    }

    #[test]
    fn southeast_asian_engines() {
        assert_eq!(words("สวัสดีครับ"), "สวัสดี|ครับ");
        // Too short for two words (4 code points): the rule segment stays whole.
        assert_eq!(words("สวัส"), "สวัส");
        assert_eq!(words("สวัสด"), "ส|วัส|ด");
        assert_eq!(words("เด็กๆ ฯลฯ"), "เด็กๆ| ~|ฯลฯ");
        // No break where one engine's range meets another's.
        assert_eq!(words("สวัสดีສະບາຍດີ"), "สวัสดีສະບາຍດີ");
        assert_eq!(words("ພາສາລາວເປັນພາສາທາງການ"), "ພາສາ|ລາວ|ເປັນ|ພາສາ|ທາງການ");
        assert_eq!(words("ភាសាខ្មែរ សួស្តី"), "ភាសាខ្មែរ| ~|សួស្តី");
        assert_eq!(words("မြန်မာနိုင်ငံသည်အရှေ့တောင်အာရှ"), "မြန်မာနိုင်ငံ|သည်|အရှေ့တောင်|အာ|ရှ");
    }

    #[test]
    fn chinese_japanese_engine() {
        assert_eq!(words("カタカナとひらがな"), "カタカナ|と|ひ|ら|が|な");
        // Half-width katakana is costed after NFKC, with breaks mapped back.
        assert_eq!(words("ｺﾝﾋﾟｭｰﾀｰとﾊﾟｿｺﾝ"), "ｺﾝﾋﾟｭｰﾀｰ|と|ﾊﾟｿｺﾝ");
        assert_eq!(
            words("ガッカリしたけどﾊﾞｶﾊﾞｶしい"),
            "ガッカリ|した|けど|ﾊﾞｶﾊﾞｶしい"
        );
        assert_eq!(
            words("我爱北京天安门，你好！"),
            "我|爱|北京|天安门|，~|你好|！~"
        );
        assert_eq!(words("hello世界test"), "hello|世界|test");
        assert!(has_boundary_before('ｶ') && !has_boundary_before('ﾞ'));
    }

    #[test]
    fn dictionary_matches() {
        let dict = Engine::Thai.dictionary();
        let dict = dict.as_ref().map(|d| d.get());
        let text: Vec<u16> = "สวัสดีครับ".encode_utf16().collect();
        let (found, read) = dict
            .map(|d| matches(d, &text, 0, text.len(), 20))
            .unwrap_or_default();
        assert_eq!(found.last().map(|w| (w.0, w.1)), Some((6, 6)));
        assert!(read >= 6);
    }

    #[test]
    fn kill_ring_accumulates_and_rotates() {
        let mut r = KillRing::default();
        let u = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        r.push(&u("a"), false, false);
        r.push(&u("b"), true, true);
        r.push(&u("c"), false, false);
        r.rotate();
        assert_eq!(r.peek(), Some(u("ba").as_slice()));
        assert_eq!(r.length(), 2);
    }
}

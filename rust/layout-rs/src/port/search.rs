//! Port of `alt-screen-search.ts`: the search corpus and its matches (`AltScreenSearchIndex`,
//! `findAltScreenSearchMatches`, `getAltScreenSearchMatchKey`) and the search box (`AltScreenSearchComponent`).
//! Corpus offsets are UTF-8 bytes where the original counts UTF-16 units: they only index the corpus, and column
//! arithmetic on them happens in printable-ASCII spans only, where both agree.

use regex::RegexBuilder;
use serde_json::{Value, json};
use unicode_segmentation::UnicodeSegmentation;

use super::input::Input;
use super::utils::{
    is_js_space, js_max as max, spaces, strip_terminal_sequences, truncate_to_width, width_of,
};
use super::{Lines, R, Style, World, defined, num, string, style, styled};
use crate::js;

struct Span {
    text_start: usize,
    text_end: usize,
    row: f64,
    start_col: f64,
    end_col: f64,
    linear: bool,
}

struct Corpus {
    text: String,
    spans: Vec<Span>,
}

#[derive(Clone, PartialEq)]
pub(crate) struct Segment {
    row: f64,
    start_col: f64,
    end_col: f64,
}

/// `AltScreenSearchMatch`.
pub(crate) type Match = Vec<Segment>;

/// `buildSearchCorpus`.
fn build_corpus(lines: &[String]) -> Corpus {
    let mut text = String::new();
    let mut spans = Vec::new();
    let mut pending = false;
    let mut push = |text: &mut String,
                    pending: &mut bool,
                    chunk: &str,
                    row: usize,
                    col: f64,
                    width: f64,
                    linear| {
        if *pending {
            text.push(' ');
            *pending = false;
        }
        let start = text.len();
        text.push_str(chunk);
        spans.push(Span {
            text_start: start,
            text_end: text.len(),
            row: row as f64,
            start_col: col,
            end_col: col + width,
            linear,
        });
    };
    for (row, line) in lines.iter().enumerate() {
        let line = strip_terminal_sequences(line);
        let mut column = 0.0;
        if line.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
            // Printable ASCII: index whole non-space runs.
            for (i, run) in line.split(' ').enumerate() {
                if i > 0 {
                    if !text.is_empty() {
                        pending = true;
                    }
                    column += 1.0;
                }
                if !run.is_empty() {
                    push(
                        &mut text,
                        &mut pending,
                        run,
                        row,
                        column,
                        run.len() as f64,
                        true,
                    );
                    column += run.len() as f64;
                }
            }
        } else {
            for grapheme in line.graphemes(true) {
                let width = width_of(grapheme);
                if grapheme.chars().all(is_js_space) {
                    if !text.is_empty() {
                        pending = true;
                    }
                    column += width;
                    continue;
                }
                push(&mut text, &mut pending, grapheme, row, column, width, false);
                column += width;
            }
        }
        if !text.is_empty() {
            pending = true;
        }
    }
    Corpus { text, spans }
}

/// `normalizeQuery`: whitespace runs become one space, then trimmed.
fn normalize_query(query: &str) -> String {
    query
        .split(is_js_space)
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `findSearchCorpusMatches`: the query as a case-insensitive Unicode literal (`giu`).
fn find_matches(corpus: &Corpus, query: &str) -> R<Vec<Match>> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let expression = RegexBuilder::new(&regex::escape(query))
        .case_insensitive(true)
        .build()
        .map_err(|e| format!("SyntaxError: {e}"))?;
    let spans = &corpus.spans;
    let mut matches = Vec::new();
    let mut span_index = 0;
    for m in expression.find_iter(&corpus.text) {
        let (start, end) = (m.start(), m.end());
        while span_index < spans.len() && spans[span_index].text_end <= start {
            span_index += 1;
        }
        let mut segments: Vec<Segment> = Vec::new();
        for span in &spans[span_index..] {
            if span.text_start >= end {
                break;
            }
            if span.text_end <= start {
                continue;
            }
            let (start_col, end_col) = if span.linear {
                let at = |offset: usize| span.start_col + (offset - span.text_start) as f64;
                (at(start.max(span.text_start)), at(end.min(span.text_end)))
            } else {
                (span.start_col, span.end_col)
            };
            match segments.last_mut() {
                Some(p) if p.row == span.row && start_col <= p.end_col => {
                    p.end_col = max(p.end_col, end_col)
                }
                _ => segments.push(Segment {
                    row: span.row,
                    start_col,
                    end_col,
                }),
            }
        }
        while span_index < spans.len() && spans[span_index].text_end <= end {
            span_index += 1;
        }
        if !segments.is_empty() {
            matches.push(segments);
        }
    }
    Ok(matches)
}

/// `getAltScreenSearchMatchKey`.
fn match_key(m: &Match) -> String {
    let n = js::number_to_string;
    match (m.first(), m.last()) {
        (Some(f), Some(l)) => format!(
            "{}:{}:{}:{}",
            n(f.row),
            n(f.start_col),
            n(l.row),
            n(l.end_col)
        ),
        _ => String::new(),
    }
}

fn matches_json(matches: &[Match]) -> Value {
    let segment = |s: &Segment| json!({ "row": js::number(s.row), "startCol": js::number(s.start_col), "endCol": js::number(s.end_col) });
    Value::Array(
        matches
            .iter()
            .map(|m| json!({ "segments": m.iter().map(segment).collect::<Vec<_>>() }))
            .collect(),
    )
}

/// `AltScreenSearchIndex`.
#[derive(Default)]
pub(crate) struct SearchIndex {
    source: Option<Lines>,
    corpus: Option<Corpus>,
    query: Option<String>,
    matches: Vec<Match>,
}

impl SearchIndex {
    /// `search(lines, query)`: the matches and whether they changed.
    fn search(&mut self, lines: &Lines, query: &str) -> R<bool> {
        let source_changed = self.source.as_ref().is_none_or(|s| **s != **lines);
        if source_changed || self.corpus.is_none() {
            self.source = Some(lines.clone());
            self.corpus = Some(build_corpus(lines));
        }
        let normalized = normalize_query(query);
        let changed = source_changed || self.query.as_deref() != Some(normalized.as_str());
        if changed {
            if let Some(corpus) = &self.corpus {
                self.matches = find_matches(corpus, &normalized)?;
            }
            self.query = Some(normalized);
        }
        Ok(changed)
    }
}

/// `formatKey` of the first default key of a binding (`getKeybindings().getKeys(id)[0]`).
fn format_key(key: &str) -> String {
    key.split('+')
        .map(|part| {
            if cfg!(target_os = "macos") && part.eq_ignore_ascii_case("alt") {
                return "Option".to_string();
            }
            let mut chars = part.chars();
            chars
                .next()
                .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// `AltScreenSearchComponent`, with its navigation button style as data (`hovered` for the hovered button).
pub(crate) struct SearchBox {
    input: Input,
    button: Style,
    hovered_style: Style,
    query: String,
    count: f64,
    index: f64,
    previous: (f64, f64),
    next: (f64, f64),
    hovered: Option<f64>,
}

impl SearchBox {
    fn new(button: Style, hovered_style: Style) -> SearchBox {
        let dim = Some(("\x1b[2m".to_string(), "\x1b[22m".to_string()));
        SearchBox {
            input: Input::new(" ", "Find in transcript", dim),
            button,
            hovered_style,
            query: String::new(),
            count: 0.0,
            index: -1.0,
            previous: (-1.0, -1.0),
            next: (-1.0, -1.0),
            hovered: None,
        }
    }

    fn navigation_style(&self, text: &str, hovered: bool) -> String {
        styled(
            if hovered {
                &self.hovered_style
            } else {
                &self.button
            },
            text,
        )
    }

    /// `getNavigationDirectionAt`.
    fn direction_at(&self, row: f64, column: f64) -> Option<f64> {
        let inside = |(start, end): (f64, f64)| column >= start && column < end;
        if row != 2.0 {
            None
        } else if inside(self.previous) {
            Some(-1.0)
        } else if inside(self.next) {
            Some(1.0)
        } else {
            None
        }
    }

    /// `render(width)`.
    fn render(&mut self, width: f64) -> R<Vec<String>> {
        let safe = max(1.0, width);
        let inner = max(0.0, safe - 2.0);
        let previous_key = format_key("shift+enter");
        let next_key = format_key("enter");
        let query = self.input.value();
        let result = if query.is_empty() {
            String::new()
        } else if self.count == 0.0 {
            "No matches".into()
        } else {
            format!(
                "{}/{}",
                js::number_to_string(self.index + 1.0),
                js::number_to_string(self.count)
            )
        };
        let visible_result =
            truncate_to_width(result, max(0.0, inner - 3.0), Some(String::new()), None)?;
        let result_text = if visible_result.is_empty() {
            String::new()
        } else {
            format!("\x1b[2m {visible_result} \x1b[22m")
        };
        let input_width = max(0.0, inner - width_of(&result_text));
        let rendered = self.input.render(max(1.0, input_width))?;
        let input_line = truncate_to_width(rendered, input_width, Some(String::new()), None)?;
        let input_padding = spaces(max(0.0, input_width - width_of(&input_line)))?;
        let content = format!("{input_line}{input_padding}{result_text}");

        let (mut previous_button, mut next_button, mut separator) =
            (format!("↑ {previous_key}"), format!("↓ {next_key}"), " · ");
        let available = max(0.0, inner - 2.0 - 1.0);
        let controls = |p: &str, s: &str, n: &str| width_of(p) + width_of(s) + width_of(n);
        let mut controls_width = controls(&previous_button, separator, &next_button);
        if controls_width > available {
            (previous_button, next_button, separator) = ("↑".into(), "↓".into(), " ");
            controls_width = controls(&previous_button, separator, &next_button);
        }
        let show = controls_width <= available;
        let buttons = if show {
            format!(
                "{}{separator}{}",
                self.navigation_style(&previous_button, self.hovered == Some(-1.0)),
                self.navigation_style(&next_button, self.hovered == Some(1.0))
            )
        } else {
            String::new()
        };
        let gaps = if show { 2.0 } else { 0.0 };
        let right = if !buttons.is_empty() && inner > controls_width + gaps {
            1.0
        } else {
            0.0
        };
        let left = max(
            0.0,
            inner - if show { controls_width } else { 0.0 } - gaps - right,
        );
        let previous_start = 1.0 + left + 1.0;
        if show {
            let previous_end = previous_start + width_of(&previous_button);
            let next_start = previous_end + width_of(separator);
            self.previous = (previous_start, previous_end);
            self.next = (next_start, next_start + width_of(&next_button));
        } else {
            (self.previous, self.next) = ((-1.0, -1.0), (-1.0, -1.0));
        }

        if safe == 1.0 {
            return Ok(vec!["┌".into(), "│".into(), "└".into()]);
        }
        let rule = |n: f64| "─".repeat(n as usize);
        let gap = if buttons.is_empty() { "" } else { " " };
        Ok(vec![
            format!("┌{}┐", rule(inner)),
            format!("│{content}│"),
            format!("└{}{gap}{buttons}{gap}{}┘", rule(left), rule(right)),
        ])
    }
}

impl World {
    /// `getScrollViewBox(frame, view)?.scrollContentLines` for node `id`, or for the frame's primary scroll view.
    fn content_lines(&self, id: Option<usize>) -> Option<Lines> {
        let frame = self.frame.as_ref()?;
        frame.scroll_content(id.or(frame.primary)?)
    }

    pub(crate) fn search_op(&mut self, o: &Value) -> R<()> {
        let at = |k| num(o.get(k)).unwrap_or(f64::NAN);
        let op = o.get("op").and_then(Value::as_str).unwrap_or_default();
        match op {
            "searchOpen" => {
                let b = SearchBox::new(style(o.get("button")), style(o.get("hovered")));
                self.search = Some((b, SearchIndex::default()));
            }
            "searchClose" => self.search = None,
            "searchInput" => {
                let data = defined(o.get("text"))
                    .and_then(js::string_units)
                    .unwrap_or_default();
                if let Some((b, _)) = &mut self.search {
                    let previous = b.input.value();
                    b.input.handle_input(&data)?;
                    let query = b.input.value();
                    if query != previous {
                        b.query.clone_from(&query);
                        self.event(vec![json!("query"), json!(query)]);
                    }
                }
            }
            "searchFocus" => {
                if let Some((b, _)) = &mut self.search {
                    b.input
                        .set_focused(o.get("focused").and_then(Value::as_bool) == Some(true));
                }
            }
            "searchResult" => {
                if let Some((b, _)) = &mut self.search {
                    (b.index, b.count) = (at("index"), at("count"));
                }
            }
            "searchRender" => {
                let lines = match &mut self.search {
                    Some((b, _)) => json!(b.render(at("width"))?),
                    None => Value::Null,
                };
                self.event(vec![json!("searchRender"), lines]);
            }
            "searchAt" => {
                let direction = self
                    .search
                    .as_ref()
                    .and_then(|(b, _)| b.direction_at(at("row"), at("col")));
                self.event(vec![
                    json!("searchAt"),
                    direction.map_or(Value::Null, js::number),
                ]);
            }
            "searchHover" => {
                let direction = num(o.get("direction"));
                let changed = self.search.as_mut().map(|(b, _)| {
                    let changed = b.hovered != direction;
                    b.hovered = direction;
                    changed
                });
                self.event(vec![
                    json!("searchHover"),
                    changed.map_or(Value::Null, Value::Bool),
                ]);
            }
            "search" => {
                let lines = self.content_lines(num(o.get("id")).map(|n| n as usize));
                let event = match (&mut self.search, lines) {
                    (Some((b, index)), Some(lines)) => {
                        let query = string(o.get("query")).unwrap_or_else(|| b.query.clone());
                        let changed = index.search(&lines, &query)?;
                        let keys: Vec<String> = index.matches.iter().map(match_key).collect();
                        vec![
                            json!("search"),
                            matches_json(&index.matches),
                            json!(changed),
                            json!(keys),
                        ]
                    }
                    _ => vec![json!("search"), Value::Null],
                };
                self.event(event);
            }
            "find" => {
                let lines = match defined(o.get("lines")) {
                    Some(v) => super::strings(Some(v)),
                    None => self
                        .content_lines(None)
                        .map(|l| (*l).clone())
                        .unwrap_or_default(),
                };
                let query = normalize_query(&string(o.get("query")).unwrap_or_default());
                let matches = if query.is_empty() {
                    Vec::new()
                } else {
                    find_matches(&build_corpus(&lines), &query)?
                };
                self.event(vec![json!("find"), matches_json(&matches)]);
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(lines: &[&str], query: &str) -> Vec<Match> {
        let lines: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        find_matches(&build_corpus(&lines), &normalize_query(query)).unwrap_or_default()
    }

    #[test]
    fn matches_span_rows_and_wide_cells() {
        let m = find(&["the \x1b[1mquick\x1b[22m fox", "jumps"], "  FOX\tjumps ");
        assert_eq!(m.len(), 1);
        assert_eq!(match_key(&m[0]), "0:10:1:5");
        let cjk = find(&["ab世界cd"], "界c");
        assert_eq!((cjk[0][0].start_col, cjk[0][0].end_col), (4.0, 7.0));
        assert!(find(&["Kelvin \u{212a}"], "k").len() == 2);
        assert!(find(&["nothing"], "zzz").is_empty());
    }

    #[test]
    fn box_buttons_shrink_then_hide() {
        let mut b = SearchBox::new(None, None);
        let wide = b.render(40.0).unwrap_or_default();
        assert!(wide[2].contains("↑ Shift+Enter · ↓ Enter"));
        assert_eq!(b.direction_at(2.0, b.next.0), Some(1.0));
        let narrow = b.render(8.0).unwrap_or_default();
        assert_eq!(narrow[2], "└ ↑ ↓ ─┘");
        assert_eq!(b.render(4.0).unwrap_or_default()[2], "└──┘");
        assert_eq!(b.direction_at(2.0, 1.0), None);
    }
}

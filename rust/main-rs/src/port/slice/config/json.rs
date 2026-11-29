//! `JSON.parse` with V8's error messages, and `stripJsonComments`
//! (`packages/coding-agent/src/utils/json.ts`), for reading `models.json` as the original does.
//!
//! V8's "Unexpected token 'x', "<source excerpt>" is not valid JSON" messages quote the source, or
//! from 21 UTF-16 units on 10 units on each side of the token with `...` marks
//! (`JsonParser::ReportUnexpectedToken`); one that would quote a lone surrogate is `Unsupported`.

use serde_json::{Map, Number, Value};

#[derive(Debug, PartialEq)]
pub enum ParseError {
    /// The exact `error.message` V8 throws.
    Message(String),
    /// An error, or a value (lone surrogate, out-of-range number), this port does not reproduce.
    Unsupported,
}

/// JS `\s`: WhiteSpace and LineTerminator.
pub fn is_js_space(u: u16) -> bool {
    matches!(
        u,
        0x09..=0x0d
            | 0x20
            | 0xa0
            | 0x1680
            | 0x2000..=0x200a
            | 0x2028
            | 0x2029
            | 0x202f
            | 0x205f
            | 0x3000
            | 0xfeff
    )
}

/// JS `String.prototype.trim`.
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.len_utf16() == 1 && is_js_space(c as u32 as u16))
}

/// `stripBom`: drops one leading U+FEFF.
pub fn strip_bom(s: &str) -> &str {
    s.strip_prefix('\u{feff}').unwrap_or(s)
}

/// End (exclusive) of the string literal `/"(?:\\.|[^"\\])*"/` starting at `at`, if it matches.
fn string_literal_end(s: &[u16], at: usize) -> Option<usize> {
    let mut i = at + 1;
    while i < s.len() {
        match s[i] {
            0x22 => return Some(i + 1),
            // `.` does not match line terminators.
            0x5c => match s.get(i + 1) {
                Some(&c) if !matches!(c, 0x0a | 0x0d | 0x2028 | 0x2029) => i += 2,
                _ => return None,
            },
            _ => i += 1,
        }
    }
    None
}

/// Port of `stripJsonComments`: drops `//` line comments, then commas before `}` or `]`,
/// leaving string literals untouched.
pub fn strip_json_comments(input: &str) -> String {
    let s: Vec<u16> = input.encode_utf16().collect();
    // .replace(/"(?:\\.|[^"\\])*"|\/\/[^\n]*/g, ...)
    let mut first = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == 0x22
            && let Some(end) = string_literal_end(&s, i)
        {
            first.extend_from_slice(&s[i..end]);
            i = end;
        } else if s[i] == 0x2f && s.get(i + 1) == Some(&0x2f) {
            while i < s.len() && s[i] != 0x0a {
                i += 1;
            }
        } else {
            first.push(s[i]);
            i += 1;
        }
    }
    // .replace(/"(?:\\.|[^"\\])*"|,(\s*[}\]])/g, ...)
    let s = first;
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == 0x22
            && let Some(end) = string_literal_end(&s, i)
        {
            out.extend_from_slice(&s[i..end]);
            i = end;
            continue;
        }
        if s[i] == 0x2c {
            let mut j = i + 1;
            while j < s.len() && is_js_space(s[j]) {
                j += 1;
            }
            if j < s.len() && matches!(s[j], 0x7d | 0x5d) {
                out.extend_from_slice(&s[i + 1..=j]);
                i = j + 1;
                continue;
            }
        }
        out.push(s[i]);
        i += 1;
    }
    String::from_utf16_lossy(&out)
}

struct Parser<'a> {
    s: &'a [u16],
    pos: usize,
}

const END: &str = "Unexpected end of JSON input";

impl Parser<'_> {
    fn at(&self, message: &str, pos: usize) -> ParseError {
        // V8 counts \r\n, \r and \n as one line break each.
        let (mut line, mut start, mut i) = (1, 0, 0);
        while i < pos.min(self.s.len()) {
            match self.s[i] {
                0x0d if self.s.get(i + 1) == Some(&0x0a) => {
                    i += 1;
                    line += 1;
                    start = i + 1;
                }
                0x0a | 0x0d => {
                    line += 1;
                    start = i + 1;
                }
                // Not verified against V8.
                0x2028 | 0x2029 => return ParseError::Unsupported,
                _ => {}
            }
            i += 1;
        }
        let column = pos - start + 1;
        ParseError::Message(format!(
            "{message} at position {pos} (line {line} column {column})"
        ))
    }

    /// V8's message for the unexpected code unit at `pos`.
    fn unexpected(&self, pos: usize) -> ParseError {
        const CONTEXT: usize = 10;
        match self.s[pos] {
            0x22 => return self.at("Unexpected string in JSON", pos),
            c if c == 0x2d || c.is_ascii_digit_u16() => {
                return self.at("Unexpected number in JSON", pos);
            }
            _ => {}
        }
        let len = self.s.len();
        let (before, from, to, after) = if len < 2 * CONTEXT + 1 {
            ("", 0, len, "")
        } else if pos < CONTEXT {
            ("", 0, pos + CONTEXT, "...")
        } else if pos < len - CONTEXT {
            ("...", pos - CONTEXT, pos + CONTEXT, "...")
        } else {
            ("...", pos - CONTEXT, len, "")
        };
        let text = |a: usize, b: usize| String::from_utf16(&self.s[a..b]).ok();
        match (text(pos, pos + 1), text(from, to)) {
            (Some(token), Some(source)) => ParseError::Message(format!(
                "Unexpected token '{token}', {before}\"{source}\"{after} is not valid JSON"
            )),
            _ => ParseError::Unsupported,
        }
    }

    fn peek(&self) -> Option<u16> {
        self.s.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(0x20 | 0x09 | 0x0a | 0x0d)) {
            self.pos += 1;
        }
    }

    fn value(&mut self) -> Result<Value, ParseError> {
        self.skip_ws();
        match self.peek() {
            None => Err(ParseError::Message(END.into())),
            Some(0x22) => self.string().map(Value::String),
            Some(0x7b) => self.object(),
            Some(0x5b) => self.array(),
            Some(c) if c == 0x2d || c.is_ascii_digit_u16() => self.number(),
            Some(0x74) => self.literal("true", Value::Bool(true)),
            Some(0x66) => self.literal("false", Value::Bool(false)),
            Some(0x6e) => self.literal("null", Value::Null),
            Some(_) => Err(self.unexpected(self.pos)),
        }
    }

    fn literal(&mut self, word: &str, value: Value) -> Result<Value, ParseError> {
        for b in word.bytes() {
            match self.peek() {
                None => return Err(ParseError::Message(END.into())),
                Some(c) if c == u16::from(b) => self.pos += 1,
                Some(_) => return Err(self.unexpected(self.pos)),
            }
        }
        Ok(value)
    }

    fn digits(&mut self) -> usize {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit_u16()) {
            self.pos += 1;
        }
        self.pos - start
    }

    fn number(&mut self) -> Result<Value, ParseError> {
        let start = self.pos;
        if self.peek() == Some(0x2d) {
            self.pos += 1;
            if !self.peek().is_some_and(|c| c.is_ascii_digit_u16()) {
                return Err(self.at("No number after minus sign in JSON", self.pos));
            }
        }
        if self.peek() == Some(0x30) {
            self.pos += 1;
            if self.peek().is_some_and(|c| c.is_ascii_digit_u16()) {
                return Err(self.at("Unexpected number in JSON", self.pos));
            }
        } else {
            self.digits();
        }
        if self.peek() == Some(0x2e) {
            self.pos += 1;
            if self.digits() == 0 {
                return Err(self.at("Unterminated fractional number in JSON", self.pos));
            }
        }
        if matches!(self.peek(), Some(0x65 | 0x45)) {
            self.pos += 1;
            if matches!(self.peek(), Some(0x2b | 0x2d)) {
                self.pos += 1;
            }
            if self.digits() == 0 {
                return Err(self.at("Exponent part is missing a number in JSON", self.pos));
            }
        }
        let text = String::from_utf16_lossy(&self.s[start..self.pos]);
        let n: f64 = text.parse().map_err(|_| ParseError::Unsupported)?;
        // Integral values print without a fraction, as JS numbers do.
        if n.fract() == 0.0
            && n.abs() < 9_007_199_254_740_992.0
            && !(n == 0.0 && n.is_sign_negative())
        {
            return Ok(Value::from(n as i64));
        }
        Number::from_f64(n)
            .map(Value::Number)
            .ok_or(ParseError::Unsupported)
    }

    fn string(&mut self) -> Result<String, ParseError> {
        self.pos += 1;
        let mut units = Vec::new();
        loop {
            let Some(c) = self.peek() else {
                return Err(self.at("Unterminated string in JSON", self.pos));
            };
            match c {
                0x22 => {
                    self.pos += 1;
                    return String::from_utf16(&units).map_err(|_| ParseError::Unsupported);
                }
                0x5c => {
                    self.pos += 1;
                    let Some(e) = self.peek() else {
                        return Err(ParseError::Message(END.into()));
                    };
                    let unit = match e {
                        0x22 | 0x5c | 0x2f => e,
                        0x62 => 0x08,
                        0x66 => 0x0c,
                        0x6e => 0x0a,
                        0x72 => 0x0d,
                        0x74 => 0x09,
                        0x75 => {
                            let mut v = 0u16;
                            for _ in 0..4 {
                                self.pos += 1;
                                let d = self
                                    .peek()
                                    .and_then(|h| char::from_u32(u32::from(h)))
                                    .and_then(|h| h.to_digit(16));
                                match d {
                                    Some(d) => v = v * 16 + d as u16,
                                    None => {
                                        return Err(self.at("Bad Unicode escape in JSON", self.pos));
                                    }
                                }
                            }
                            v
                        }
                        _ => return Err(self.at("Bad escaped character in JSON", self.pos)),
                    };
                    units.push(unit);
                    self.pos += 1;
                }
                c if c < 0x20 => {
                    return Err(
                        self.at("Bad control character in string literal in JSON", self.pos)
                    );
                }
                c => {
                    units.push(c);
                    self.pos += 1;
                }
            }
        }
    }

    fn object(&mut self) -> Result<Value, ParseError> {
        self.pos += 1;
        let mut map = Map::new();
        self.skip_ws();
        if self.peek() == Some(0x7d) {
            self.pos += 1;
            return Ok(Value::Object(map));
        }
        if self.peek() != Some(0x22) {
            return Err(self.at("Expected property name or '}' in JSON", self.pos));
        }
        loop {
            let key = self.string()?;
            self.skip_ws();
            if self.peek() != Some(0x3a) {
                return Err(self.at("Expected ':' after property name in JSON", self.pos));
            }
            self.pos += 1;
            let value = self.value()?;
            // Last value wins, at the first key's position, as in JS.
            map.insert(key, value);
            self.skip_ws();
            match self.peek() {
                Some(0x2c) => {
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() != Some(0x22) {
                        return Err(
                            self.at("Expected double-quoted property name in JSON", self.pos)
                        );
                    }
                }
                Some(0x7d) => {
                    self.pos += 1;
                    return Ok(Value::Object(map));
                }
                _ => {
                    return Err(
                        self.at("Expected ',' or '}' after property value in JSON", self.pos)
                    );
                }
            }
        }
    }

    fn array(&mut self) -> Result<Value, ParseError> {
        self.pos += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(0x5d) {
            self.pos += 1;
            return Ok(Value::Array(items));
        }
        loop {
            items.push(self.value()?);
            self.skip_ws();
            match self.peek() {
                Some(0x2c) => self.pos += 1,
                Some(0x5d) => {
                    self.pos += 1;
                    return Ok(Value::Array(items));
                }
                _ => {
                    return Err(
                        self.at("Expected ',' or ']' after array element in JSON", self.pos)
                    );
                }
            }
        }
    }
}

trait AsciiDigit {
    fn is_ascii_digit_u16(&self) -> bool;
}

impl AsciiDigit for u16 {
    fn is_ascii_digit_u16(&self) -> bool {
        (0x30..=0x39).contains(self)
    }
}

/// `JSON.parse(text)`. Object keys keep JS insertion order, except that JS moves array-index
/// keys first: callers that care check for them.
pub fn parse(text: &str) -> Result<Value, ParseError> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut p = Parser { s: &units, pos: 0 };
    let value = p.value()?;
    p.skip_ws();
    if p.pos < units.len() {
        return Err(p.at("Unexpected non-whitespace character after JSON", p.pos));
    }
    Ok(value)
}

/// Whether JS orders `key` as an array index (before the other keys of an object).
pub fn is_array_index(key: &str) -> bool {
    key == "0"
        || (!key.starts_with('0')
            && !key.is_empty()
            && key.bytes().all(|b| b.is_ascii_digit())
            && key.parse::<u64>().is_ok_and(|n| n < u64::from(u32::MAX)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(text: &str) -> String {
        match parse(text) {
            Err(ParseError::Message(m)) => m,
            other => panic!("{text:?}: {other:?}"),
        }
    }

    #[test]
    fn errors_match_v8() {
        // Messages recorded from `JSON.parse` in node 26.
        let cases = [
            (
                "{not json",
                "Expected property name or '}' in JSON at position 1 (line 1 column 2)",
            ),
            ("", "Unexpected end of JSON input"),
            ("{\"a\":", "Unexpected end of JSON input"),
            (
                "{\"a\"",
                "Expected ':' after property name in JSON at position 4 (line 1 column 5)",
            ),
            (
                "{\"a\":1",
                "Expected ',' or '}' after property value in JSON at position 6 (line 1 column 7)",
            ),
            (
                "{\"a\":1,}",
                "Expected double-quoted property name in JSON at position 7 (line 1 column 8)",
            ),
            (
                "[1 2]",
                "Expected ',' or ']' after array element in JSON at position 3 (line 1 column 4)",
            ),
            ("[1,", "Unexpected end of JSON input"),
            (
                "\"abc",
                "Unterminated string in JSON at position 4 (line 1 column 5)",
            ),
            (
                "\"a\\x\"",
                "Bad escaped character in JSON at position 3 (line 1 column 4)",
            ),
            (
                "\"a\u{1}\"",
                "Bad control character in string literal in JSON at position 2 (line 1 column 3)",
            ),
            ("tru", "Unexpected end of JSON input"),
            ("\"\\", "Unexpected end of JSON input"),
            (
                "{} x",
                "Unexpected non-whitespace character after JSON at position 3 (line 1 column 4)",
            ),
            (
                "-",
                "No number after minus sign in JSON at position 1 (line 1 column 2)",
            ),
            (
                "1.",
                "Unterminated fractional number in JSON at position 2 (line 1 column 3)",
            ),
            (
                "1e",
                "Exponent part is missing a number in JSON at position 2 (line 1 column 3)",
            ),
            (
                "-01",
                "Unexpected number in JSON at position 2 (line 1 column 3)",
            ),
            (
                "\"\\u12\"",
                "Bad Unicode escape in JSON at position 5 (line 1 column 6)",
            ),
            (
                "\n\n  {x",
                "Expected property name or '}' in JSON at position 5 (line 3 column 4)",
            ),
            (
                "{\r\n\"a\"\r\n1}",
                "Expected ':' after property name in JSON at position 8 (line 3 column 1)",
            ),
            (
                "{\"😀\":1 x}",
                "Expected ',' or '}' after property value in JSON at position 8 (line 1 column 9)",
            ),
            (
                "{\"a\":{\"b\":1]}",
                "Expected ',' or '}' after property value in JSON at position 11 (line 1 column 12)",
            ),
            (
                "0x1",
                "Unexpected non-whitespace character after JSON at position 1 (line 1 column 2)",
            ),
        ];
        for (text, want) in cases {
            assert_eq!(msg(text), want, "{text:?}");
        }
        // Expected messages from node's JSON.parse.
        let unexpected = [
            ("x", "Unexpected token 'x', \"x\" is not valid JSON"),
            ("[1,]", "Unexpected token ']', \"[1,]\" is not valid JSON"),
            (
                "\u{a0}{}",
                "Unexpected token '\u{a0}', \"\u{a0}{}\" is not valid JSON",
            ),
            (
                "{\"path\": }",
                "Unexpected token '}', \"{\"path\": }\" is not valid JSON",
            ),
            ("trux", "Unexpected token 'x', \"trux\" is not valid JSON"),
            (
                "t1",
                "Unexpected number in JSON at position 1 (line 1 column 2)",
            ),
            (
                "t\"",
                "Unexpected string in JSON at position 1 (line 1 column 2)",
            ),
            (
                "[1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,x]",
                "Unexpected token 'x', ...\",13,14,15,x]\" is not valid JSON",
            ),
            (
                "[1,2,3,4,5,6,7,8,9,x,0,1,2,3,4,5,6,7,8,9,0,1,2]",
                "Unexpected token 'x', ...\"5,6,7,8,9,x,0,1,2,3,\"... is not valid JSON",
            ),
            (
                "[x,1,2,3,4,5,6,7,8,9,0,1,2,3,4,5,6,7,8,9,0,1,2]",
                "Unexpected token 'x', \"[x,1,2,3,4,\"... is not valid JSON",
            ),
            (
                "[\"é\",x,1,2,3,4,5,6,7,8,9,0,1,2,3,4]",
                "Unexpected token 'x', \"[\"é\",x,1,2,3,4,\"... is not valid JSON",
            ),
            (
                "[1,2,3,4,5,6,7,8,9,10,1,]",
                "Unexpected token ']', ...\",8,9,10,1,]\" is not valid JSON",
            ),
            (
                "{\"a\":nulL,\"bbbbbbbbbbbbbbbb\":1}",
                "Unexpected token 'L', \"{\"a\":nulL,\"bbbbbbb\"... is not valid JSON",
            ),
        ];
        for (text, want) in unexpected {
            assert_eq!(msg(text), want, "{text:?}");
        }
        // The token is half of a surrogate pair: not a Rust string.
        assert_eq!(parse("t\u{1f600}"), Err(ParseError::Unsupported));
    }

    #[test]
    fn parses_values() {
        let v = parse(" {\"a\":1,\"b\":[true,null,\"x\\n\"],\"a\":2.5e1} ").unwrap();
        assert_eq!(v.to_string(), r#"{"a":25,"b":[true,null,"x\n"]}"#);
    }

    #[test]
    fn strips_comments_and_trailing_commas() {
        assert_eq!(
            strip_json_comments("{\"u\": \"http://x\", // c\n \"a\": [1,],\n}"),
            "{\"u\": \"http://x\", \n \"a\": [1]\n}"
        );
        assert_eq!(strip_json_comments("{\"a\":1 ,\n }"), "{\"a\":1 \n }");
    }

    #[test]
    fn array_index_keys() {
        assert!(is_array_index("0") && is_array_index("12"));
        assert!(!is_array_index("01") && !is_array_index("fake") && !is_array_index(""));
    }
}

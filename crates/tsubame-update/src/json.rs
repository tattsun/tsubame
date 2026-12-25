//! A strict reader of the JSON the manifest is written in.
//!
//! Read only after the manifest's signature has been checked, so the
//! bytes are the project's; it is still strict and small, and fuzzed
//! (fuzz/fuzz_targets/update_manifest.rs): UTF-8, at most 16 levels deep,
//! no duplicate member names, and numbers only as non-negative integers
//! (all the manifest has).

#![forbid(unsafe_code)]

use std::fmt;

/// A JSON value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Null,
    Bool(bool),
    Integer(u64),
    String(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

impl Value {
    /// The member `name` of an object.
    pub fn get(&self, name: &str) -> Option<&Value> {
        match self {
            Value::Object(members) => members
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value),
            _ => None,
        }
    }
}

/// Where and why the text is not JSON the manifest may be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub offset: usize,
    pub why: &'static str,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at byte {}", self.why, self.offset)
    }
}

const DEPTH: usize = 16;

/// Reads one JSON value, with nothing but white space around it.
pub fn parse(bytes: &[u8]) -> Result<Value, Error> {
    if std::str::from_utf8(bytes).is_err() {
        return Err(Error {
            offset: 0,
            why: "not UTF-8",
        });
    }
    let mut parser = Parser { bytes, at: 0 };
    let value = parser.value(0)?;
    parser.space();
    if parser.at != bytes.len() {
        return parser.fail("text after the value");
    }
    Ok(value)
}

struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn fail<T>(&self, why: &'static str) -> Result<T, Error> {
        Err(Error {
            offset: self.at,
            why,
        })
    }

    fn space(&mut self) {
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.bytes.get(self.at) {
            self.at += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn literal(&mut self, word: &[u8], value: Value) -> Result<Value, Error> {
        if self.bytes[self.at..].starts_with(word) {
            self.at += word.len();
            Ok(value)
        } else {
            self.fail("not a value")
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, Error> {
        self.space();
        // Containers at depths 0 to 15: at most 16 inside each other.
        if depth >= DEPTH && matches!(self.peek(), Some(b'{' | b'[')) {
            return self.fail("nested too deep");
        }
        match self.peek() {
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'"') => Ok(Value::String(self.string()?)),
            Some(b't') => self.literal(b"true", Value::Bool(true)),
            Some(b'f') => self.literal(b"false", Value::Bool(false)),
            Some(b'n') => self.literal(b"null", Value::Null),
            Some(b'0'..=b'9') => self.integer(),
            Some(b'-') => self.fail("a negative number"),
            None => self.fail("ends where a value should be"),
            _ => self.fail("not a value"),
        }
    }

    fn integer(&mut self) -> Result<Value, Error> {
        let start = self.at;
        while let Some(b'0'..=b'9') = self.peek() {
            self.at += 1;
        }
        if let Some(b'.' | b'e' | b'E') = self.peek() {
            return self.fail("a number that is not a whole number");
        }
        let digits = &self.bytes[start..self.at];
        if digits.len() > 1 && digits[0] == b'0' {
            return Err(Error {
                offset: start,
                why: "a number with a leading zero",
            });
        }
        let mut value: u64 = 0;
        for &digit in digits {
            value = value
                .checked_mul(10)
                .and_then(|v| v.checked_add(u64::from(digit - b'0')))
                .ok_or(Error {
                    offset: start,
                    why: "a number too large",
                })?;
        }
        Ok(Value::Integer(value))
    }

    fn hex4(&mut self) -> Result<u32, Error> {
        let Some(digits) = self.bytes.get(self.at..self.at + 4) else {
            return self.fail("a \\u escape ends too early");
        };
        let mut value = 0;
        for &d in digits {
            let v = char::from(d).to_digit(16).ok_or(Error {
                offset: self.at,
                why: "a \\u escape is not hexadecimal",
            })?;
            value = value * 16 + v;
        }
        self.at += 4;
        Ok(value)
    }

    fn string(&mut self) -> Result<String, Error> {
        // At the opening quote.
        self.at += 1;
        let mut out = String::new();
        loop {
            let Some(b) = self.peek() else {
                return self.fail("a string does not end");
            };
            match b {
                b'"' => {
                    self.at += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.at += 1;
                    let Some(escape) = self.peek() else {
                        return self.fail("a string does not end");
                    };
                    self.at += 1;
                    match escape {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let first = self.hex4()?;
                            let code = if (0xD800..0xDC00).contains(&first) {
                                if self.bytes.get(self.at..self.at + 2) != Some(b"\\u") {
                                    return self.fail("half of a surrogate pair");
                                }
                                self.at += 2;
                                let second = self.hex4()?;
                                if !(0xDC00..0xE000).contains(&second) {
                                    return self.fail("half of a surrogate pair");
                                }
                                0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00)
                            } else {
                                first
                            };
                            match char::from_u32(code) {
                                Some(c) => out.push(c),
                                None => return self.fail("half of a surrogate pair"),
                            }
                        }
                        _ => return self.fail("an unknown escape"),
                    }
                }
                0x00..=0x1F => return self.fail("a control character in a string"),
                _ => {
                    // The text is UTF-8 (checked first): copy one character.
                    let rest = &self.bytes[self.at..];
                    let length = match b {
                        0x00..=0x7F => 1,
                        0xC0..=0xDF => 2,
                        0xE0..=0xEF => 3,
                        _ => 4,
                    };
                    let text =
                        std::str::from_utf8(&rest[..length.min(rest.len())]).map_err(|_| {
                            Error {
                                offset: self.at,
                                why: "not UTF-8",
                            }
                        })?;
                    out.push_str(text);
                    self.at += length;
                }
            }
        }
    }

    fn array(&mut self, depth: usize) -> Result<Value, Error> {
        self.at += 1;
        let mut items = Vec::new();
        self.space();
        if self.peek() == Some(b']') {
            self.at += 1;
            return Ok(Value::Array(items));
        }
        loop {
            items.push(self.value(depth + 1)?);
            self.space();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b']') => {
                    self.at += 1;
                    return Ok(Value::Array(items));
                }
                _ => return self.fail("an array goes on without a comma"),
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Value, Error> {
        self.at += 1;
        let mut members: Vec<(String, Value)> = Vec::new();
        self.space();
        if self.peek() == Some(b'}') {
            self.at += 1;
            return Ok(Value::Object(members));
        }
        loop {
            self.space();
            if self.peek() != Some(b'"') {
                return self.fail("a member without a name");
            }
            let start = self.at;
            let name = self.string()?;
            if members.iter().any(|(key, _)| *key == name) {
                return Err(Error {
                    offset: start,
                    why: "a member named twice",
                });
            }
            self.space();
            if self.peek() != Some(b':') {
                return self.fail("a member without a colon");
            }
            self.at += 1;
            let value = self.value(depth + 1)?;
            members.push((name, value));
            self.space();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b'}') => {
                    self.at += 1;
                    return Ok(Value::Object(members));
                }
                _ => return self.fail("an object goes on without a comma"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_manifest_uses() {
        let value =
            parse(br#" {"a": [1, true, false, null, "x\u00e9\ud83d\ude00\n"], "b": {}, "c": []} "#)
                .unwrap();
        assert_eq!(
            value.get("a"),
            Some(&Value::Array(vec![
                Value::Integer(1),
                Value::Bool(true),
                Value::Bool(false),
                Value::Null,
                Value::String("x\u{e9}\u{1f600}\n".into())
            ]))
        );
        assert_eq!(value.get("b"), Some(&Value::Object(vec![])));
        assert_eq!(parse(b"18446744073709551615"), Ok(Value::Integer(u64::MAX)));
        assert_eq!(
            parse("\"日本\"".as_bytes()),
            Ok(Value::String("日本".into()))
        );
    }

    #[test]
    fn nests_sixteen_levels_and_no_more() {
        let nested = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
        assert!(parse(nested(16).as_bytes()).is_ok());
        assert!(parse(nested(17).as_bytes()).is_err());
        let objects = |n: usize| format!("{}1{}", "{\"a\":".repeat(n), "}".repeat(n));
        assert!(parse(objects(16).as_bytes()).is_ok());
        assert!(parse(objects(17).as_bytes()).is_err());
    }

    #[test]
    fn refuses_the_rest() {
        let deep = format!("{}{}", "[".repeat(18), "]".repeat(18));
        for bad in [
            &b""[..],
            b"{",
            b"{\"a\":1,\"a\":2}",
            b"[1,]",
            b"{\"a\" 1}",
            b"-1",
            b"1.5",
            b"1e3",
            b"01",
            b"18446744073709551616",
            b"\"a",
            b"\"\x01\"",
            b"\"\\x\"",
            b"\"\\ud800\"",
            b"\"\\udc00\"",
            b"\xff",
            b"tru",
            b"{} {}",
            b"[1 2]",
            deep.as_bytes(),
        ] {
            assert!(parse(bad).is_err(), "{:?}", String::from_utf8_lossy(bad));
        }
    }
}

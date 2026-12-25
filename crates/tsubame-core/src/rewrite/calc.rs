//! The calculator: `1+1=` offers `2` and `1+1=2`.
//!
//! An expression is digits, `+ - * / ^`, parentheses and a decimal point,
//! and ends with `=`. Typed in Japanese input, some of those keys arrive as
//! other characters (`-` as `ー`, `/` as `・`, `.` as `。`), and all of them
//! may be full-width; those are read as the keys they came from.

/// Longest expression that is evaluated, in characters.
pub(crate) const MAX_CHARS: usize = 64;
/// Deepest nesting of parentheses and signs.
const MAX_DEPTH: usize = 16;

/// The ASCII character a typed character stands for in an expression.
fn key_of(c: char) -> Option<char> {
    Some(match c {
        '0'..='9' | '+' | '-' | '*' | '/' | '^' | '(' | ')' | '.' | '=' => c,
        '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32)?,
        '＋' => '+',
        'ー' | '－' | '−' | '‐' => '-',
        '＊' | '×' => '*',
        '／' | '÷' | '・' => '/',
        '＾' => '^',
        '（' => '(',
        '）' => ')',
        '．' | '。' => '.',
        '＝' => '=',
        _ => return None,
    })
}

/// Whether `reading` could be an expression at all: cheap enough to ask
/// about every reading.
pub fn looks_like_expression(reading: &str) -> bool {
    reading.ends_with(['=', '＝']) && reading.chars().next().is_some_and(|c| key_of(c).is_some())
}

/// The expression as the keys it was typed with: `3ー1=` is `3-1=`. Empty
/// if `reading` has a character that is no part of an expression.
pub fn normalized(reading: &str) -> String {
    reading
        .chars()
        .map(key_of)
        .collect::<Option<String>>()
        .unwrap_or_default()
}

/// The value of the expression `reading`, formatted, if it is one.
///
/// `None` for anything that is not a complete expression with at least one
/// operator, and for results that are not finite (division by zero), that
/// are 10^15 or more, or that are not zero but closer to it than 10^-9.
pub fn evaluate(reading: &str) -> Option<String> {
    if reading.chars().count() > MAX_CHARS {
        return None;
    }
    let keys: Vec<char> = reading.chars().map(key_of).collect::<Option<_>>()?;
    let (&last, body) = keys.split_last()?;
    if last != '=' || !body.iter().any(|c| "+-*/^".contains(*c)) {
        return None;
    }
    let mut parser = Parser { keys: body, at: 0 };
    let value = parser.sum(0)?;
    if parser.at != body.len() {
        return None;
    }
    format(value)
}

struct Parser<'a> {
    keys: &'a [char],
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.keys.get(self.at).copied()
    }

    fn sum(&mut self, depth: usize) -> Option<f64> {
        let mut value = self.product(depth)?;
        while let Some(op @ ('+' | '-')) = self.peek() {
            self.at += 1;
            let right = self.product(depth)?;
            value = if op == '+' {
                value + right
            } else {
                value - right
            };
        }
        Some(value)
    }

    fn product(&mut self, depth: usize) -> Option<f64> {
        let mut value = self.power(depth)?;
        while let Some(op @ ('*' | '/')) = self.peek() {
            self.at += 1;
            let right = self.power(depth)?;
            value = if op == '*' {
                value * right
            } else {
                value / right
            };
        }
        Some(value)
    }

    /// `2^3^2` is `2^(3^2)`, and `-2^2` is `-(2^2)`.
    fn power(&mut self, depth: usize) -> Option<f64> {
        if depth > MAX_DEPTH {
            return None;
        }
        if self.peek() == Some('-') {
            self.at += 1;
            return self.power(depth + 1).map(|value| -value);
        }
        let base = self.atom(depth)?;
        if self.peek() == Some('^') {
            self.at += 1;
            let exponent = self.power(depth + 1)?;
            return Some(base.powf(exponent));
        }
        Some(base)
    }

    fn atom(&mut self, depth: usize) -> Option<f64> {
        if self.peek() == Some('(') {
            self.at += 1;
            let value = self.sum(depth + 1)?;
            if self.peek() != Some(')') {
                return None;
            }
            self.at += 1;
            return Some(value);
        }
        let start = self.at;
        let mut points = 0;
        while let Some(c) = self.peek() {
            match c {
                '0'..='9' => {}
                '.' => points += 1,
                _ => break,
            }
            self.at += 1;
        }
        let text: String = self.keys[start..self.at].iter().collect();
        let has_digit = text.bytes().any(|b| b.is_ascii_digit());
        if !has_digit || points > 1 {
            return None;
        }
        text.parse().ok()
    }
}

/// A result as a person writes it: an integer where it is one, otherwise at
/// most twelve significant digits without trailing zeros.
fn format(value: f64) -> Option<String> {
    if !value.is_finite() {
        return None;
    }
    if value == value.trunc() && value.abs() < 1e15 {
        // `-0` is 0.
        return Some(format!("{}", value as i64));
    }
    if value.abs() >= 1e15 || value.abs() < 1e-9 {
        return None;
    }
    let digits_before = (value.abs().log10().floor() as i32 + 1).max(0);
    let decimals = (12 - digits_before).clamp(0, 12) as usize;
    let text = format!("{value:.decimals$}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    Some(if text == "-0" { "0" } else { text }.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates() {
        for (expression, value) in [
            ("1+1=", "2"),
            ("2*3+4=", "10"),
            ("2+3*4=", "14"),
            ("(2+3)*4=", "20"),
            ("10/4=", "2.5"),
            ("1/3=", "0.333333333333"),
            ("0.1+0.2=", "0.3"),
            ("2^10=", "1024"),
            ("2^3^2=", "512"),
            ("-2^2=", "-4"),
            ("3-5=", "-2"),
            ("--3+0=", "3"),
            ("1.5*2=", "3"),
            ("100*1.08=", "108"),
            ("1000000*1000000=", "1000000000000"),
            ("1-1=", "0"),
            ("0*-1=", "0"),
        ] {
            assert_eq!(evaluate(expression).as_deref(), Some(value), "{expression}");
        }
    }

    #[test]
    fn reads_the_keys_as_japanese_input_delivers_them() {
        assert_eq!(evaluate("３＋４＝").as_deref(), Some("7"));
        assert_eq!(evaluate("3ー1=").as_deref(), Some("2"));
        assert_eq!(evaluate("6・2=").as_deref(), Some("3"));
        assert_eq!(evaluate("1。5×2=").as_deref(), Some("3"));
        assert_eq!(evaluate("（1＋2）÷3＝").as_deref(), Some("1"));
    }

    #[test]
    fn refuses_what_is_not_an_expression() {
        for text in [
            "",
            "=",
            "1=",
            "1+1",
            "1+=",
            "+1=",
            "1++1=",
            "(1+1=",
            "1+1)=",
            "1..2+1=",
            ".+1=",
            "1/0=",
            "0/0=",
            "あ+1=",
            "1+1==",
            "9^9^9=",
            "((((((((((((((((((1))))))))))))))))))+1=",
        ] {
            assert_eq!(evaluate(text), None, "{text}");
        }
        let long = format!("{}=", "1+".repeat(40));
        assert_eq!(evaluate(&long), None);
    }

    #[test]
    fn the_cheap_test_lets_expressions_through() {
        assert!(looks_like_expression("1+1="));
        assert!(looks_like_expression("（1＋2）＝"));
        assert!(!looks_like_expression("きょう"));
        assert!(!looks_like_expression("1+1"));
        assert!(!looks_like_expression("あ="));
    }
}

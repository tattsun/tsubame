//! Writing JSON for the Swift layer, which decodes it with `JSONDecoder`.
//! Only what the app's views need: objects are written field by field.

use std::fmt::Write as _;

/// A JSON object being written into a string.
#[derive(Debug)]
pub struct Object<'a> {
    out: &'a mut String,
    first: bool,
}

impl<'a> Object<'a> {
    /// Starts an object at the end of `out`.
    pub fn new(out: &'a mut String) -> Object<'a> {
        out.push('{');
        Object { out, first: true }
    }

    fn key(&mut self, name: &str) -> &mut String {
        if !self.first {
            self.out.push(',');
        }
        self.first = false;
        string(self.out, name);
        self.out.push(':');
        self.out
    }

    pub fn string(&mut self, name: &str, value: &str) -> &mut Self {
        let out = self.key(name);
        string(out, value);
        self
    }

    pub fn optional_string(&mut self, name: &str, value: Option<&str>) -> &mut Self {
        let out = self.key(name);
        match value {
            Some(value) => string(out, value),
            None => out.push_str("null"),
        }
        self
    }

    pub fn bool(&mut self, name: &str, value: bool) -> &mut Self {
        let out = self.key(name);
        out.push_str(if value { "true" } else { "false" });
        self
    }

    pub fn optional_bool(&mut self, name: &str, value: Option<bool>) -> &mut Self {
        let out = self.key(name);
        match value {
            Some(true) => out.push_str("true"),
            Some(false) => out.push_str("false"),
            None => out.push_str("null"),
        }
        self
    }

    pub fn optional_number(&mut self, name: &str, value: Option<usize>) -> &mut Self {
        let out = self.key(name);
        match value {
            Some(value) => {
                let _ = write!(out, "{value}");
            }
            None => out.push_str("null"),
        }
        self
    }

    pub fn strings<S: AsRef<str>>(&mut self, name: &str, values: &[S]) -> &mut Self {
        let out = self.key(name);
        out.push('[');
        for (i, value) in values.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            string(out, value.as_ref());
        }
        out.push(']');
        self
    }

    /// An array of objects, each written by `each`.
    pub fn objects<T>(
        &mut self,
        name: &str,
        values: impl IntoIterator<Item = T>,
        mut each: impl FnMut(&mut Object<'_>, T),
    ) -> &mut Self {
        let out = self.key(name);
        out.push('[');
        for (i, value) in values.into_iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let mut object = Object::new(out);
            each(&mut object, value);
            object.end();
        }
        out.push(']');
        self
    }

    /// An object, written by `fill`.
    pub fn object(&mut self, name: &str, fill: impl FnOnce(&mut Object<'_>)) -> &mut Self {
        let out = self.key(name);
        let mut object = Object::new(out);
        fill(&mut object);
        object.end();
        self
    }

    /// Closes the object.
    pub fn end(&mut self) {
        self.out.push('}');
    }
}

/// A JSON string: quotes, backslashes and control characters escaped,
/// everything else as it is (the text is UTF-8).
pub fn string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\u{2028}' || c == '\u{2029}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn objects_nest_and_strings_are_escaped() {
        let mut out = String::new();
        let mut object = Object::new(&mut out);
        object
            .string("a", "引用\"と\\と\n\u{1}")
            .optional_string("b", None)
            .bool("c", true)
            .optional_bool("d", None)
            .optional_number("e", Some(3))
            .strings("f", &["x", "y"])
            .objects("g", [1, 2], |o, n| {
                o.optional_number("n", Some(n));
            })
            .object("h", |o| {
                o.bool("i", false);
            });
        object.end();
        assert_eq!(
            out,
            "{\"a\":\"引用\\\"と\\\\と\\n\\u0001\",\"b\":null,\"c\":true,\"d\":null,\"e\":3,\
             \"f\":[\"x\",\"y\"],\"g\":[{\"n\":1},{\"n\":2}],\"h\":{\"i\":false}}"
        );
    }
}

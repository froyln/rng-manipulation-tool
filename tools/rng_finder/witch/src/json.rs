use serde_json::{Number, Value};
use std::fmt::Write;

/// Format a JSON value using Python's default separators and ASCII escaping.
pub fn dumps(value: &Value, sorted: bool, pretty: bool) -> String {
    let mut writer = Writer {
        output: String::new(),
        sorted,
        pretty,
    };
    writer.value(value, 0);
    writer.output
}

struct Writer {
    output: String,
    sorted: bool,
    pretty: bool,
}

impl Writer {
    fn value(&mut self, value: &Value, depth: usize) {
        match value {
            Value::Null => self.output.push_str("null"),
            Value::Bool(value) => self.output.push_str(if *value { "true" } else { "false" }),
            Value::Number(value) => write_number(&mut self.output, value),
            Value::String(value) => self.string(value),
            Value::Array(values) => {
                self.output.push('[');
                for (index, item) in values.iter().enumerate() {
                    self.start_item(index, depth + 1);
                    self.value(item, depth + 1);
                }
                self.close(']', depth, !values.is_empty());
            }
            Value::Object(values) => {
                self.output.push('{');
                let mut entries: Vec<_> = values.iter().collect();
                if self.sorted {
                    entries.sort_unstable_by_key(|(key, _)| *key);
                }
                for (index, (key, item)) in entries.into_iter().enumerate() {
                    self.start_item(index, depth + 1);
                    self.string(key);
                    self.output.push_str(": ");
                    self.value(item, depth + 1);
                }
                self.close('}', depth, !values.is_empty());
            }
        }
    }

    fn string(&mut self, text: &str) {
        self.output.push('"');
        for ch in text.chars() {
            match ch {
                '"' => self.output.push_str("\\\""),
                '\\' => self.output.push_str("\\\\"),
                '\u{8}' => self.output.push_str("\\b"),
                '\t' => self.output.push_str("\\t"),
                '\n' => self.output.push_str("\\n"),
                '\u{c}' => self.output.push_str("\\f"),
                '\r' => self.output.push_str("\\r"),
                ' '..='~' => self.output.push(ch),
                _ => {
                    for unit in ch.encode_utf16(&mut [0; 2]) {
                        write!(self.output, "\\u{unit:04x}").expect("writing to a string");
                    }
                }
            }
        }
        self.output.push('"');
    }

    fn start_item(&mut self, index: usize, depth: usize) {
        if index > 0 {
            self.output.push(',');
        }
        if self.pretty {
            self.indent(depth);
        } else if index > 0 {
            self.output.push(' ');
        }
    }

    fn close(&mut self, delimiter: char, depth: usize, has_items: bool) {
        if self.pretty && has_items {
            self.indent(depth);
        }
        self.output.push(delimiter);
    }

    fn indent(&mut self, depth: usize) {
        self.output.push('\n');
        for _ in 0..depth {
            self.output.push_str("  ");
        }
    }
}

fn write_number(output: &mut String, value: &Number) {
    let text = value.to_string();
    if !value.is_f64() {
        output.push_str(&text);
        return;
    }
    if let Some((mantissa, exponent)) = text.split_once('e') {
        let exponent: i32 = exponent
            .parse()
            .expect("serde_json emits a numeric exponent");
        output.push_str(mantissa);
        write!(output, "e{exponent:+03}").expect("writing to a string");
        return;
    }

    // serde_json may write an exponent of -5 in decimal form. Python uses scientific
    // notation for all nonzero magnitudes whose decimal exponent is less than -4.
    let magnitude = text.trim_start_matches('-');
    if let Some(fraction) = magnitude
        .strip_prefix("0.")
        .filter(|s| s.starts_with("0000"))
    {
        let significant = fraction.trim_start_matches('0');
        if !significant.is_empty() {
            let exponent = significant.len() as i32 - fraction.len() as i32 - 1;
            let (first, rest) = significant.split_at(1);
            if text.starts_with('-') {
                output.push('-');
            }
            output.push_str(first);
            if !rest.is_empty() {
                output.push('.');
                output.push_str(rest);
            }
            write!(output, "e{exponent:+03}").expect("writing to a string");
            return;
        }
    }
    output.push_str(&text);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn compact_preserves_order_and_escapes_non_ascii() {
        let input = json!({
            "z": "é😀\u{7f}\0\u{8}\u{c}\t\r\n\"\\/",
            "ä": null,
            "a": [true, false, {}, []]
        });
        assert_eq!(
            dumps(&input, false, false),
            r#"{"z": "\u00e9\ud83d\ude00\u007f\u0000\b\f\t\r\n\"\\/", "\u00e4": null, "a": [true, false, {}, []]}"#
        );
    }

    #[test]
    fn sort_is_recursive_and_pretty_uses_two_spaces() {
        let input = json!({"z": [{"b": 0, "a": []}, {}], "a": "é"});
        assert_eq!(
            dumps(&input, true, true),
            concat!(
                "{\n",
                "  \"a\": \"\\u00e9\",\n",
                "  \"z\": [\n",
                "    {\n",
                "      \"a\": [],\n",
                "      \"b\": 0\n",
                "    },\n",
                "    {}\n",
                "  ]\n",
                "}"
            )
        );
    }

    #[test]
    fn formats_float_exponents_like_python() {
        let input = json!([
            -0.0,
            1.0,
            1e-4,
            1e-5,
            -8.125e-5,
            1e-9,
            1e-100,
            1e15,
            1e16,
            2.25e100,
            u64::MAX
        ]);
        assert_eq!(
            dumps(&input, false, false),
            "[-0.0, 1.0, 0.0001, 1e-05, -8.125e-05, 1e-09, 1e-100, 1000000000000000.0, 1e+16, 2.25e+100, 18446744073709551615]"
        );
    }

    #[test]
    fn chooses_the_even_last_digit_for_halfway_rounding() {
        assert_eq!(
            dumps(
                &json!([1902377798806906.2, -9348898275511.812]),
                false,
                false
            ),
            "[1902377798806906.2, -9348898275511.812]"
        );
    }
}

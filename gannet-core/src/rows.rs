use std::borrow::Cow;
use std::fmt;

use serde_json::{Map, Value};

pub(crate) type Row = Map<String, Value>;

#[derive(Debug)]
pub struct BadRows(pub(crate) String);

impl fmt::Display for BadRows {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unexpected rows: {}", self.0)
    }
}

impl std::error::Error for BadRows {}

impl From<serde_json::Error> for BadRows {
    fn from(error: serde_json::Error) -> Self {
        BadRows(error.to_string())
    }
}

pub(crate) fn read_rows(json: &str) -> Result<Vec<Row>, BadRows> {
    Ok(serde_json::from_str(&quote_non_finite(json))?)
}

pub(crate) fn quote_non_finite(json: &str) -> Cow<'_, str> {
    if !json.contains("NaN") && !json.contains("Infinity") {
        return Cow::Borrowed(json);
    }
    let mut quoted = String::with_capacity(json.len());
    let (mut in_text, mut escaped) = (false, false);
    let mut rest = json;
    while let Some(c) = rest.chars().next() {
        if !in_text {
            let word = ["-Infinity", "Infinity", "NaN"]
                .into_iter()
                .find(|word| rest.starts_with(word));
            if let Some(word) = word {
                quoted.extend(["\"", word, "\""]);
                rest = &rest[word.len()..];
                continue;
            }
            in_text = c == '"';
        } else if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            in_text = false;
        }
        quoted.push(c);
        rest = &rest[c.len_utf8()..];
    }
    Cow::Owned(quoted)
}

pub(crate) fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

pub(crate) fn take(row: &mut Row, key: &str) -> Value {
    row.remove(key).unwrap_or(Value::Null)
}

pub(crate) fn bad(key: &str) -> BadRows {
    BadRows(format!("the field {key}"))
}

pub(crate) fn as_text(value: Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(true) => Some("True".into()),
        Value::Bool(false) => Some("False".into()),
        _ => None,
    }
}

pub(crate) fn optional(row: &mut Row, key: &str) -> Result<Option<String>, BadRows> {
    match take(row, key) {
        Value::Null => Ok(None),
        value => as_text(value).map(Some).ok_or_else(|| bad(key)),
    }
}

pub(crate) fn required(row: &mut Row, key: &str) -> Result<String, BadRows> {
    optional(row, key)?.ok_or_else(|| bad(key))
}

pub(crate) fn number(row: &mut Row, key: &str) -> Result<Option<f64>, BadRows> {
    match take(row, key) {
        Value::Null => Ok(None),
        Value::Number(number) => Ok(number.as_f64()),
        Value::Bool(value) => Ok(Some(f64::from(value))),
        Value::String(text) => text.trim().parse().map(Some).map_err(|_| bad(key)),
        _ => Err(bad(key)),
    }
}

pub(crate) fn dict(row: &mut Row, key: &str) -> Result<Row, BadRows> {
    let value = take(row, key);
    if !truthy(&value) {
        return Ok(Row::new());
    }
    match value {
        Value::Object(map) => Ok(map),
        Value::String(text) => serde_json::from_str::<Option<Row>>(&quote_non_finite(&text))
            .map(Option::unwrap_or_default)
            .map_err(|_| bad(key)),
        _ => Err(bad(key)),
    }
}

pub(crate) fn list(row: &mut Row, key: &str) -> Result<Vec<String>, BadRows> {
    let value = take(row, key);
    if !truthy(&value) {
        return Ok(Vec::new());
    }
    let items = match value {
        Value::Array(items) => items,
        Value::String(text) => match serde_json::from_str(&text) {
            Ok(Value::Null) | Err(_) => vec![Value::String(text)],
            Ok(Value::Array(items)) => items,
            Ok(map @ Value::Object(_)) => vec![Value::String(map.to_string())],
            Ok(_) => return Err(bad(key)),
        },
        _ => return Err(bad(key)),
    };
    items
        .into_iter()
        .map(|item| as_text(item).ok_or_else(|| bad(key)))
        .collect()
}

pub(crate) fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    match values.len() {
        0 => 0.0,
        length if length % 2 == 1 => values[middle],
        _ => (values[middle - 1] + values[middle]) / 2.0,
    }
}

pub(crate) fn flag(row: &mut Row, key: &str) -> Result<Option<bool>, BadRows> {
    let value = take(row, key);
    if value.is_null() {
        return Ok(None);
    }
    let word = as_text(value).ok_or_else(|| bad(key))?.to_lowercase();
    match word.as_str() {
        "true" | "1" | "1.0" | "yes" | "on" | "t" | "y" => Ok(Some(true)),
        "false" | "0" | "0.0" | "no" | "off" | "f" | "n" => Ok(Some(false)),
        _ => Err(bad(key)),
    }
}

pub(crate) fn round_2(value: f64) -> f64 {
    format!("{value:.2}").parse().unwrap_or(value)
}

use chainette::Timestamp;
use serde_json::Value;

/// Returns the time up to which the events are complete, if the expected result
/// contains it.
pub fn as_of(expected: &Value) -> Result<Option<Timestamp>, String> {
    match expected.get("as_of") {
        None => Ok(None),
        Some(Value::String(text)) => text
            .parse()
            .map(Some)
            .map_err(|error| format!("`as_of` is `{text}`: {error}")),
        Some(_) => Err("`as_of` is not a text".to_owned()),
    }
}

/// Adds an empty list of skipped rules, unless the expected result contains a list.
pub fn require_no_skipped_rule(expected: &mut Value) {
    if let Some(expected) = expected.as_object_mut() {
        let skipped = expected.entry("skipped");
        skipped.or_insert_with(|| Value::Array(Vec::new()));
    }
}

/// Returns one line for each difference. Keys that are missing in `expected` are
/// not compared. Lists are compared completely.
pub fn differences(expected: &Value, found: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    compare("", expected, found, &mut lines);
    lines
}

fn compare(path: &str, expected: &Value, found: &Value, lines: &mut Vec<String>) {
    match (expected, found) {
        (Value::Object(expected), Value::Object(found)) => {
            for (key, expected) in expected {
                let path = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                match found.get(key) {
                    Some(found) => compare(&path, expected, found, lines),
                    None => lines.push(format!("{path}: the result has no key `{key}`")),
                }
            }
        }
        (Value::Array(expected), Value::Array(found)) => {
            let common = expected.len().min(found.len());
            for (i, (expected, found)) in expected.iter().zip(found).enumerate() {
                compare(&format!("{path}[{i}]"), expected, found, lines);
            }
            for (i, missing) in expected.iter().enumerate().skip(common) {
                lines.push(format!("{path}[{i}]: expected {missing}, found nothing"));
            }
            for (i, extra) in found.iter().enumerate().skip(common) {
                lines.push(format!("{path}[{i}]: expected nothing, found {extra}"));
            }
        }
        _ if is_equal(expected, found) => {}
        _ => lines.push(format!("{path}: expected {expected}, found {found}")),
    }
}

/// Compares numbers by value and times independently of their offset.
fn is_equal(expected: &Value, found: &Value) -> bool {
    match (expected, found) {
        (Value::Number(expected), Value::Number(found)) => expected.as_f64() == found.as_f64(),
        (Value::String(expected), Value::String(found)) => {
            let time = |text: &str| text.parse::<Timestamp>().ok();
            expected == found || (time(expected).is_some() && time(expected) == time(found))
        }
        _ => expected == found,
    }
}

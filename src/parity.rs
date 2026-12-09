//! Immutable Python observations captured by rust-anything before the rewrite.
use crate::port;
use serde_json::Value;

fn number(value: &Value) -> Result<f64, String> {
    match value.get("$num").and_then(Value::as_str) {
        Some("NaN") => Ok(f64::NAN),
        Some("Infinity") => Ok(f64::INFINITY),
        Some("-Infinity") => Ok(f64::NEG_INFINITY),
        Some("-0") => Ok(-0.0),
        _ => value.as_f64().ok_or("expected numeric observation".into()),
    }
}

#[test]
fn original_python_observations_match() -> Result<(), String> {
    let mut count = 0;
    for (index, line) in include_str!("../tests/fixtures/python-cases.jsonl")
        .lines()
        .enumerate()
    {
        let case: Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
        let args = case["args"].as_array().ok_or("missing case arguments")?;
        let arg = |n: usize| args.get(n).cloned().unwrap_or(Value::Null);
        let optional = |n: usize| {
            args.get(n)
                .filter(|v| v.get("$undefined").is_none())
                .cloned()
        };
        let actual = match case["fn"].as_str() {
            Some("clean") => port::clean(arg(0)),
            Some("parse_title") => port::parse_title(arg(0), optional(1)),
            Some("cover_for") => port::cover_for(arg(0), arg(1)),
            Some("catalog_cover") => port::catalog_cover(arg(0), arg(1)),
            Some("make_activity") => port::make_activity(arg(0), optional(1)),
            Some("update_due") => {
                port::update_due(arg(0), arg(1), number(&arg(2))?, number(&arg(3))?)
            }
            _ => return Err(format!("unrecognized observation at {}", index + 1)),
        };
        if let Some(expected) = case.get("ok") {
            assert_eq!(
                actual.as_ref(),
                Ok(expected),
                "case {} ({})",
                index + 1,
                case["fn"]
            );
        } else if let Some(expected) = case.get("error").and_then(Value::as_str) {
            let error = actual
                .err()
                .ok_or_else(|| format!("case {} expected an error", index + 1))?;
            assert_eq!(
                error.split(':').next(),
                expected.split(':').next(),
                "case {}",
                index + 1
            );
        } else {
            return Err("observation has no result".into());
        }
        count += 1;
    }
    assert_eq!(count, 752);
    Ok(())
}

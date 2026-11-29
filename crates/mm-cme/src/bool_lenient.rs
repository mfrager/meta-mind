//! Lenient boolean parsing for model-produced tool arguments.
//!
//! Models sometimes emit a boolean parameter as a string (`"true"`, `"True"`,
//! `"1"`, …) instead of raw JSON `true`/`false`. Every `bool` field in a tool
//! argument struct should deserialize through [`deserialize`] so those spellings
//! are accepted while anything else stays a strict tool error.

use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// The string spellings accepted as `true`.
const TRUE_STRINGS: [&str; 3] = ["true", "True", "1"];
/// The string spellings accepted as `false`.
const FALSE_STRINGS: [&str; 3] = ["false", "False", "0"];

/// Parse a JSON value as a lenient boolean: a raw bool, or one of the six
/// accepted strings. Anything else (numbers, null, other strings) is `None`.
pub fn parse(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(flag) => Some(*flag),
        Value::String(text) if TRUE_STRINGS.contains(&text.as_str()) => Some(true),
        Value::String(text) if FALSE_STRINGS.contains(&text.as_str()) => Some(false),
        _ => None,
    }
}

/// Serde entry point for `bool` fields in tool argument structs.
///
/// ```ignore
/// #[serde(deserialize_with = "crate::bool_lenient::deserialize")]
/// success: bool,
/// ```
pub fn deserialize<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    parse(&value).ok_or_else(|| {
        serde::de::Error::custom(format!(
            "expected a boolean or one of \"True\"/\"true\"/\"1\"/\"False\"/\"false\"/\"0\", got {value}"
        ))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[derive(Debug, Deserialize)]
    struct Args {
        #[serde(deserialize_with = "crate::bool_lenient::deserialize")]
        flag: bool,
    }

    #[test]
    fn raw_bools_parse() {
        assert!(parse(&json!(true)).unwrap());
        assert!(!parse(&json!(false)).unwrap());
    }

    #[test]
    fn accepted_strings_parse() {
        for text in ["true", "True", "1"] {
            assert_eq!(parse(&json!(text)), Some(true), "{text}");
        }
        for text in ["false", "False", "0"] {
            assert_eq!(parse(&json!(text)), Some(false), "{text}");
        }
    }

    #[test]
    fn anything_else_is_rejected() {
        for value in [
            json!("TRUE"),
            json!("False "),
            json!("yes"),
            json!(""),
            json!(2),
            json!(1.0),
            json!(null),
            json!([]),
            json!({}),
        ] {
            assert_eq!(parse(&value), None, "{value}");
        }
    }

    #[test]
    fn serde_struct_accepts_both_spellings() {
        let parsed: Args = serde_json::from_value(json!({ "flag": true })).unwrap();
        assert!(parsed.flag);
        let parsed: Args = serde_json::from_value(json!({ "flag": "False" })).unwrap();
        assert!(!parsed.flag);
        assert!(serde_json::from_value::<Args>(json!({ "flag": "yes" })).is_err());
        assert!(serde_json::from_value::<Args>(json!({ "flag": 1 })).is_err());
    }
}

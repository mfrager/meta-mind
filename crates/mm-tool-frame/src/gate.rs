//! Deterministic gate: type coercion, enum membership, numeric range,
//! string format, unit normalization, required presence, unknown-field
//! rejection, and the grounded check. A value with no provenance is
//! rejected — the gate never invokes the implementation on ungrounded args.

use std::collections::BTreeMap;

use crate::resolver::ProvenanceKind;
use crate::schema::{ParamType, ToolSchema};

/// Gate failures. Distinct from execution failures: these never reach the
/// implementation and trigger a repair (max 2) or a clarification.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GateError {
    /// A required parameter is missing and has no default.
    #[error("missing required parameter `{0}`")]
    MissingRequired(String),
    /// An unexpected property is present (schema is closed).
    #[error("unexpected parameter `{0}`")]
    Unexpected(String),
    /// A value has no provenance (never guess).
    #[error("parameter `{0}` is ungrounded (no provenance)")]
    Ungrounded(String),
    /// Type coercion failed.
    #[error("parameter `{0}`: {1}")]
    Coercion(String, String),
    /// Enum membership failed.
    #[error("parameter `{0}` must be one of [{1}]")]
    BadEnum(String, String),
    /// Numeric range failed.
    #[error("parameter `{0}` out of range")]
    OutOfRange(String),
    /// String format failed.
    #[error("parameter `{0}` is not a valid {1}")]
    BadFormat(String, String),
}

/// Validated, coerced arguments ready for the executor.
#[derive(Debug, Clone, PartialEq)]
pub struct GatedArgs {
    /// Coerced values by parameter name.
    pub values: BTreeMap<String, serde_json::Value>,
    /// Provenance ledger by parameter name.
    pub provenance: BTreeMap<String, ProvenanceKind>,
}

/// Validate `args` against `schema` with per-value `provenance`.
/// Applies defaults for missing optionals (provenance `ExplicitDefault`).
pub fn validate_against_schema(
    schema: &ToolSchema,
    args: &serde_json::Value,
    provenance: &BTreeMap<String, ProvenanceKind>,
) -> Result<GatedArgs, GateError> {
    let object = args.as_object().ok_or_else(|| {
        GateError::Coercion("<args>".into(), "arguments must be a JSON object".into())
    })?;
    for key in object.keys() {
        if !schema.parameters.iter().any(|param| &param.name == key) {
            return Err(GateError::Unexpected(key.clone()));
        }
    }
    let mut values = BTreeMap::new();
    let mut ledger = BTreeMap::new();
    for param in &schema.parameters {
        match object.get(&param.name) {
            Some(raw) if raw.is_null() && !param.required => {
                // Explicit null for an optional parameter means absent.
            }
            Some(raw) => {
                let kind = provenance
                    .get(&param.name)
                    .ok_or_else(|| GateError::Ungrounded(param.name.clone()))?;
                values.insert(param.name.clone(), coerce(param, raw)?);
                ledger.insert(param.name.clone(), kind.clone());
            }
            None => {
                match param.default.as_ref() {
                    // A Null default marks the parameter omissible (absent).
                    Some(default) if default.is_null() && !param.required => {}
                    Some(default) => {
                        // Re-validate the author's default through the same checks.
                        values.insert(param.name.clone(), coerce(param, default)?);
                        ledger.insert(param.name.clone(), ProvenanceKind::ExplicitDefault);
                    }
                    None if param.required => {
                        return Err(GateError::MissingRequired(param.name.clone()));
                    }
                    None => {}
                }
            }
        }
    }
    Ok(GatedArgs {
        values,
        provenance: ledger,
    })
}

/// Validate an author-provided example (grounded by construction).
pub fn validate_example(
    schema: &ToolSchema,
    example: &serde_json::Value,
) -> Result<GatedArgs, GateError> {
    let object = example.as_object().ok_or_else(|| {
        GateError::Coercion("<example>".into(), "example must be a JSON object".into())
    })?;
    let mut values = BTreeMap::new();
    let ledger = BTreeMap::new();
    for param in &schema.parameters {
        match object.get(&param.name) {
            Some(raw) if raw.is_null() && !param.required => {
                // Explicit null for an optional parameter means absent.
            }
            Some(raw) => {
                values.insert(param.name.clone(), coerce(param, raw)?);
            }
            None => match param.default.as_ref() {
                Some(default) if default.is_null() && !param.required => {}
                Some(default) => {
                    values.insert(param.name.clone(), coerce(param, default)?);
                }
                None if param.required => {
                    return Err(GateError::MissingRequired(param.name.clone()));
                }
                None => {}
            },
        }
    }
    for key in object.keys() {
        if !schema.parameters.iter().any(|param| &param.name == key) {
            return Err(GateError::Unexpected(key.clone()));
        }
    }
    Ok(GatedArgs {
        values,
        provenance: ledger,
    })
}

fn coerce(
    param: &crate::schema::ParamSpec,
    raw: &serde_json::Value,
) -> Result<serde_json::Value, GateError> {
    let fail = |why: &str| GateError::Coercion(param.name.clone(), why.into());
    let mut value = match (&param.param_type, raw) {
        (ParamType::String, serde_json::Value::String(text)) => {
            serde_json::Value::String(text.clone())
        }
        (ParamType::String, serde_json::Value::Number(number)) => {
            serde_json::Value::String(number.to_string())
        }
        (ParamType::Integer, serde_json::Value::Number(number)) => number.as_i64().map_or_else(
            || Err(fail(&format!("expected integer, got `{number}`"))),
            |integer| Ok(serde_json::Value::from(integer)),
        )?,
        (ParamType::Integer, serde_json::Value::String(text)) => {
            // Coercion matrix: "42" → 42; unit-bearing strings normalize first.
            if let Some(units) = param.units.as_deref() {
                if let Some(normalized) = crate::units::normalize(units, text) {
                    normalized.parse::<i64>().map_or_else(
                        |_| Err(fail(&format!("cannot coerce `{text}` to integer"))),
                        |integer| Ok(serde_json::Value::from(integer)),
                    )?
                } else {
                    text.trim().parse::<i64>().map_or_else(
                        |_| Err(fail(&format!("cannot coerce `{text}` to integer"))),
                        |integer| Ok(serde_json::Value::from(integer)),
                    )?
                }
            } else {
                text.trim().parse::<i64>().map_or_else(
                    |_| Err(fail(&format!("cannot coerce `{text}` to integer"))),
                    |integer| Ok(serde_json::Value::from(integer)),
                )?
            }
        }
        (ParamType::Number, serde_json::Value::Number(number)) => {
            serde_json::Value::Number(number.clone())
        }
        (ParamType::Number, serde_json::Value::String(text)) => {
            text.trim().parse::<f64>().map_or_else(
                |_| Err(fail(&format!("cannot coerce `{text}` to number"))),
                |number| {
                    serde_json::Number::from_f64(number).map_or_else(
                        || Err(fail("not a finite number")),
                        |number| Ok(serde_json::Value::Number(number)),
                    )
                },
            )?
        }
        (ParamType::Boolean, serde_json::Value::Bool(flag)) => serde_json::Value::Bool(*flag),
        (ParamType::Array, serde_json::Value::Array(items)) => {
            serde_json::Value::Array(items.clone())
        }
        (ParamType::Object, serde_json::Value::Object(map)) => {
            serde_json::Value::Object(map.clone())
        }
        (expected, got) => {
            return Err(fail(&format!("expected {expected:?}, got `{got}`")));
        }
    };
    // Unit normalization for strings ("3 days" → "259200" with units=seconds).
    if param.param_type == ParamType::String {
        if let (Some(units), serde_json::Value::String(text)) =
            (param.units.as_deref(), &value.clone())
        {
            if let Some(normalized) = crate::units::normalize(units, text) {
                value = serde_json::Value::String(normalized);
            }
        }
    }
    // Enum membership (closed).
    if let Some(allowed) = param.enum_values.as_ref() {
        let rendered = match &value {
            serde_json::Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        if !allowed.iter().any(|candidate| candidate == &rendered) {
            return Err(GateError::BadEnum(param.name.clone(), allowed.join(",")));
        }
    }
    // Numeric range.
    if let Some(number) = value.as_f64() {
        if let Some(minimum) = param.minimum {
            if number < minimum {
                return Err(GateError::OutOfRange(param.name.clone()));
            }
        }
        if let Some(maximum) = param.maximum {
            if number > maximum {
                return Err(GateError::OutOfRange(param.name.clone()));
            }
        }
        let _ = number;
    }
    // String formats.
    if let Some(format) = param.format.as_deref() {
        if let serde_json::Value::String(text) = &value {
            if !check_format(format, text) {
                return Err(GateError::BadFormat(param.name.clone(), format.into()));
            }
        } else {
            return Err(GateError::BadFormat(param.name.clone(), format.into()));
        }
    }
    Ok(value)
}

fn check_format(format: &str, text: &str) -> bool {
    match format {
        "email" => {
            let parts: Vec<&str> = text.split('@').collect();
            parts.len() == 2 && !parts[0].is_empty() && parts[1].contains('.')
        }
        "url" => text.starts_with("http://") || text.starts_with("https://"),
        "uuid" => {
            text.len() == 36
                && text.chars().filter(|c| *c == '-').count() == 4
                && text.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
        }
        "ulid" => {
            text.len() == 26
                && text.chars().all(|c| c.is_ascii_alphanumeric())
                && ulid::Ulid::from_string(&text.to_ascii_uppercase()).is_ok()
        }
        "iso8601_date" => {
            crate::units::normalize("iso8601_date", text).is_some_and(|iso| iso == text)
        }
        _ => true,
    }
}

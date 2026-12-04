//! ToolFace discipline: every authoring rule has a negative test.

mod common;

use mm_tool_frame::{
    schema::{load_toolface, ParamSpec, ParamType, SideEffects, ToolFaceError},
    ToolSchema,
};

fn param(name: &str, required: bool, description: &str) -> ParamSpec {
    ParamSpec {
        name: name.into(),
        param_type: ParamType::String,
        required,
        description: description.into(),
        default: None,
        enum_values: None,
        format: None,
        minimum: None,
        maximum: None,
        units: None,
    }
}

fn good_schema() -> ToolSchema {
    ToolSchema {
        name: "mail.search".into(),
        description: "Searches mail.".into(),
        parameters: vec![param("from", true, "Sender to match.")],
        returns: "Messages.".into(),
        side_effects: SideEffects::None,
        example: serde_json::json!({"from": "acme"}),
    }
}

#[test]
fn admissible_schema_loads() {
    assert!(load_toolface(good_schema()).is_ok());
}

#[test]
fn each_authoring_rule_rejects() {
    // Missing description.
    let mut schema = good_schema();
    schema.description.clear();
    assert!(matches!(
        load_toolface(schema),
        Err(ToolFaceError::MissingDescription { .. })
    ));
    // Underspecified parameter (no description).
    let mut schema = good_schema();
    schema.parameters[0].description.clear();
    assert!(matches!(
        load_toolface(schema),
        Err(ToolFaceError::UnderspecifiedParam { .. })
    ));
    // Optional without a default.
    let mut schema = good_schema();
    schema.parameters[0].required = false;
    assert!(matches!(
        load_toolface(schema),
        Err(ToolFaceError::UnderspecifiedParam { .. })
    ));
    // Open enum.
    let mut schema = good_schema();
    schema.parameters[0].enum_values = Some(vec![]);
    assert!(matches!(
        load_toolface(schema),
        Err(ToolFaceError::OpenEnum { .. })
    ));
    // Implied units.
    let mut schema = good_schema();
    schema.parameters[0].description = "The timeout amount.".into();
    assert!(matches!(
        load_toolface(schema),
        Err(ToolFaceError::ImpliedUnits { .. })
    ));
    // Bad example (violates the schema).
    let mut schema = good_schema();
    schema.example = serde_json::json!({"wrong": 1});
    assert!(matches!(
        load_toolface(schema),
        Err(ToolFaceError::BadExample { .. })
    ));
}

#[test]
fn coercion_matrix_unit_and_enum_and_format() {
    // "3 days" → duration; closed enums; email formats.
    let schema = ToolSchema {
        name: "t".into(),
        description: "d".into(),
        parameters: vec![
            ParamSpec {
                param_type: ParamType::Integer,
                units: Some("seconds".into()),
                ..param("timeout", true, "Timeout duration in seconds.")
            },
            ParamSpec {
                enum_values: Some(vec!["a".into(), "b".into()]),
                ..param("mode", true, "Mode flag.")
            },
            ParamSpec {
                format: Some("email".into()),
                ..param("to", true, "Recipient email address.")
            },
        ],
        returns: "ok".into(),
        side_effects: SideEffects::None,
        example: serde_json::json!({"timeout": "3 days", "mode": "a", "to": "x@y.zz"}),
    };
    let schema = load_toolface(schema).expect("coercible example admits");
    assert_eq!(schema.name, "t");
    // Rejections (every provided value is user-grounded; only the
    // candidate value is wrong).
    let provenance = || {
        ["timeout", "mode", "to"]
            .into_iter()
            .map(|name| {
                (
                    name.to_string(),
                    mm_tool_frame::resolver::ProvenanceKind::UserRequest,
                )
            })
            .collect()
    };
    assert!(mm_tool_frame::gate::validate_against_schema(
        &schema,
        &serde_json::json!({"timeout": "soon", "mode": "a", "to": "x@y.zz"}),
        &provenance(),
    )
    .is_err());
    assert!(mm_tool_frame::gate::validate_against_schema(
        &schema,
        &serde_json::json!({"timeout": "3 days", "mode": "c", "to": "x@y.zz"}),
        &provenance(),
    )
    .is_err());
}

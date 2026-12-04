//! ToolFace discipline: strict schema authoring checks. Schemas are
//! authored or generated from a specification and reviewed — never inferred
//! from prose at invocation time.

/// One parameter of a tool schema.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ParamSpec {
    /// Parameter name.
    pub name: String,
    /// Parameter type.
    #[serde(rename = "type")]
    pub param_type: ParamType,
    /// Whether the caller must supply it (or it has a default).
    pub required: bool,
    /// Human description (required by ToolFace rule 1).
    pub description: String,
    /// Default value (makes an optional parameter omissible).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<serde_json::Value>,
    /// Closed enum set (must be documented when present).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enum_values: Option<Vec<String>>,
    /// Declared format (`email`, `url`, `uuid`, `ulid`, `iso8601_date`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// Inclusive numeric minimum.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum: Option<f64>,
    /// Inclusive numeric maximum.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maximum: Option<f64>,
    /// Named units (`usd_cents`, `seconds`, `iso8601_date`, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub units: Option<String>,
}

/// Parameter types. The selector never sees implementation detail.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamType {
    /// UTF-8 string.
    String,
    /// 64-bit integer.
    Integer,
    /// Double.
    Number,
    /// Boolean.
    Boolean,
    /// Array of values.
    Array,
    /// Nested object.
    Object,
}

/// Declared side effects (ToolFace rule: always declared).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideEffects {
    /// Reads only.
    None,
    /// Safe to retry (writes the same value twice).
    Idempotent,
    /// Mutates or destroys.
    Destructive,
    /// Moves money or value.
    Financial,
    /// Contacts the outside world.
    ExternalCommunication,
}

/// How the tool is implemented.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolImplementation {
    /// In-process Rust closure.
    Native {
        /// Handler name.
        handler: String,
    },
    /// HTTP endpoint.
    Http {
        /// Endpoint URL.
        endpoint: String,
    },
    /// MCP server tool, gated by capability.
    Mcp {
        /// Server name.
        server: String,
        /// Tool name on the server.
        tool: String,
    },
    /// OS process (via the runtime shell).
    Process {
        /// Command line.
        command: String,
    },
    /// Script run through a language backend.
    Script {
        /// Language (`python`, `node`, ...).
        language: String,
        /// Script source or path.
        source: String,
    },
}

/// A tool resource: schema plus implementation plus policy.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ToolResource {
    /// Admissible schema (checked by [`load_toolface`](load_toolface)).
    pub schema: ToolSchema,
    /// Implementation.
    pub implementation: ToolImplementation,
    /// Execution policy (timeout, retries, capability grants).
    #[serde(default)]
    pub execution_policy: ExecutionPolicy,
}

/// Per-tool execution policy.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ExecutionPolicy {
    /// Timeout in seconds.
    pub timeout_s: u64,
    /// Max retries on transport failure (never on business-logic failure).
    pub max_retries: u32,
    /// Capability grants (secrets, network allowlist names).
    #[serde(default)]
    pub grants: Vec<String>,
}

impl Default for ExecutionPolicy {
    fn default() -> Self {
        Self {
            timeout_s: 30,
            max_retries: 1,
            grants: Vec::new(),
        }
    }
}

/// The tool schema.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ToolSchema {
    /// Tool name.
    pub name: String,
    /// One-paragraph description.
    pub description: String,
    /// Parameters.
    pub parameters: Vec<ParamSpec>,
    /// Return shape description (including error shapes).
    pub returns: String,
    /// Declared side effects.
    pub side_effects: SideEffects,
    /// One example invocation that validates against the schema.
    pub example: serde_json::Value,
}

/// ToolFace authoring failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ToolFaceError {
    /// A parameter lacks a type, description, or required/default marker.
    #[error("parameter `{param}` of `{tool}` is missing type, description, or required/default")]
    UnderspecifiedParam {
        /// Tool name.
        tool: String,
        /// Parameter name.
        param: String,
    },
    /// Enum is empty or undocumented.
    #[error("parameter `{param}` of `{tool}` has an open or empty enum")]
    OpenEnum {
        /// Tool name.
        tool: String,
        /// Parameter name.
        param: String,
    },
    /// Units implied rather than named.
    #[error("tool `{tool}` implies units without naming them")]
    ImpliedUnits {
        /// Tool name.
        tool: String,
    },
    /// Side effects undeclared.
    #[error("tool `{tool}` does not declare side effects")]
    MissingSideEffects {
        /// Tool name.
        tool: String,
    },
    /// Example invocation does not validate.
    #[error("tool `{tool}` example fails validation: {reason}")]
    BadExample {
        /// Tool name.
        tool: String,
        /// Reason.
        reason: String,
    },
    /// Description missing.
    #[error("tool `{tool}` has no description")]
    MissingDescription {
        /// Tool name.
        tool: String,
    },
}

/// Check one schema against the ToolFace authoring rules and admit it.
pub fn load_toolface(schema: ToolSchema) -> Result<ToolSchema, ToolFaceError> {
    if schema.description.trim().is_empty() {
        return Err(ToolFaceError::MissingDescription { tool: schema.name });
    }
    for param in &schema.parameters {
        if param.description.trim().is_empty() {
            return Err(ToolFaceError::UnderspecifiedParam {
                tool: schema.name.clone(),
                param: param.name.clone(),
            });
        }
        if !param.required && param.default.is_none() {
            // Optional means omissible: a default must exist.
            return Err(ToolFaceError::UnderspecifiedParam {
                tool: schema.name.clone(),
                param: param.name.clone(),
            });
        }
        if let Some(values) = param.enum_values.as_ref() {
            if values.is_empty() {
                return Err(ToolFaceError::OpenEnum {
                    tool: schema.name.clone(),
                    param: param.name.clone(),
                });
            }
        }
        // Units must be named, never implied: a parameter whose description
        // mentions a bare quantity word without a `units` field is rejected.
        if param.units.is_none() {
            let lower = param.description.to_lowercase();
            for hint in ["amount", "duration", "price", "timeout", "quantity"] {
                if lower.contains(hint) {
                    return Err(ToolFaceError::ImpliedUnits {
                        tool: schema.name.clone(),
                    });
                }
            }
        }
    }
    // The example must validate through the deterministic gate (minus the
    // grounded rule: the example is author-provided, hence grounded by
    // construction).
    crate::gate::validate_example(&schema, &schema.example).map_err(|reason| {
        ToolFaceError::BadExample {
            tool: schema.name.clone(),
            reason: reason.to_string(),
        }
    })?;
    Ok(schema)
}

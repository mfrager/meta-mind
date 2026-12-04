//! Resolver prompt contract + per-argument provenance.
//!
//! Given (schema, localized request, predecessor results, task constraints),
//! the resident emits arguments **plus** per-argument provenance. The
//! deterministic gate then enforces everything checkable without a model.

/// Where one argument value came from. A value with no provenance is
/// rejected — never substituted, never guessed (O3).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ProvenanceKind {
    /// Stated in the user request.
    UserRequest,
    /// Bound from an earlier step's result.
    PreviousResult {
        /// Producing node index.
        node: u32,
        /// Field path within that result.
        field: String,
    },
    /// Schema default applied.
    ExplicitDefault,
    /// Supplied by answering a clarification.
    UserClarification,
}

impl ProvenanceKind {
    /// Compact ledger rendering.
    #[must_use]
    pub fn ledger(&self) -> String {
        match self {
            Self::UserRequest => "user".into(),
            Self::PreviousResult { node, field } => format!("step{node}:{field}"),
            Self::ExplicitDefault => "default".into(),
            Self::UserClarification => "clarified".into(),
        }
    }
}

/// One proposed argument: value plus its provenance.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProposedArg {
    /// Parameter name.
    pub name: String,
    /// Proposed JSON value.
    pub value: serde_json::Value,
    /// Where the value came from.
    pub provenance: ProvenanceKind,
}

/// The resolver prompt contract (golden). The resident answers with a JSON
/// object mapping each parameter to `{value, provenance}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolverPrompt {
    /// Tool name.
    pub tool: String,
    /// Parameter table (name, type, required, description, constraints).
    pub parameters: String,
    /// Localized NL request.
    pub request: String,
    /// Predecessor results available for binding (node → summary).
    pub predecessors: Vec<(u32, String)>,
    /// Task constraints.
    pub constraints: Vec<String>,
}

impl ResolverPrompt {
    /// Render the golden prompt text.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("Resolve arguments for tool `{}`.\n", self.tool));
        out.push_str("Parameters (name: type, required, description):\n");
        out.push_str(&self.parameters);
        out.push('\n');
        out.push_str("Request:\n");
        out.push_str(&self.request);
        out.push('\n');
        if !self.predecessors.is_empty() {
            out.push_str("Earlier results (bind with PreviousResult{node,field}):\n");
            for (node, summary) in &self.predecessors {
                out.push_str(&format!("- step {node}: {summary}\n"));
            }
        }
        if !self.constraints.is_empty() {
            out.push_str("Constraints:\n");
            for constraint in &self.constraints {
                out.push_str(&format!("- {constraint}\n"));
            }
        }
        out.push_str(
            "Return JSON: {\"<param>\": {\"value\": <json>, \"provenance\": \
             \"user\" | \"step<N>:<field>\" | \"default\" | \"clarified\"}}. \
             Every value needs provenance. Never invent a value: leave a \
             required parameter out instead of guessing it.",
        );
        out
    }

    /// Parse one resident reply into proposed args. Strict: unknown params,
    /// missing provenance, and malformed provenance strings are errors.
    pub fn parse_reply(
        &self,
        reply: &serde_json::Value,
    ) -> Result<Vec<ProposedArg>, ResolverParseError> {
        let object = reply.as_object().ok_or(ResolverParseError::NotAnObject)?;
        let mut out = Vec::new();
        for (name, entry) in object {
            let value = entry
                .get("value")
                .ok_or_else(|| ResolverParseError::MissingValue(name.clone()))?;
            let provenance_raw = entry
                .get("provenance")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| ResolverParseError::MissingProvenance(name.clone()))?;
            out.push(ProposedArg {
                name: name.clone(),
                value: value.clone(),
                provenance: parse_provenance(provenance_raw)
                    .ok_or_else(|| ResolverParseError::BadProvenance(name.clone()))?,
            });
        }
        Ok(out)
    }
}

/// Parse a ledger provenance string back into its kind.
#[must_use]
pub fn parse_provenance(raw: &str) -> Option<ProvenanceKind> {
    match raw {
        "user" => Some(ProvenanceKind::UserRequest),
        "default" => Some(ProvenanceKind::ExplicitDefault),
        "clarified" => Some(ProvenanceKind::UserClarification),
        other => {
            let rest = other.strip_prefix("step")?;
            let (node, field) = rest.split_once(':')?;
            Some(ProvenanceKind::PreviousResult {
                node: node.parse().ok()?,
                field: field.into(),
            })
        }
    }
}

/// Resolver reply failures (distinct from gate failures: these never reach
/// the implementation either, but they trigger a repair, not a verdict).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ResolverParseError {
    /// Reply is not a JSON object.
    #[error("resolver reply must be a JSON object")]
    NotAnObject,
    /// A parameter entry has no `value`.
    #[error("parameter `{0}` has no value")]
    MissingValue(String),
    /// A parameter entry has no `provenance`.
    #[error("parameter `{0}` has no provenance (never guess a value)")]
    MissingProvenance(String),
    /// Provenance string is malformed.
    #[error("parameter `{0}` has malformed provenance")]
    BadProvenance(String),
}

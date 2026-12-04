//! Descriptor (selection-side only) vs resource (loaded on `invoke`).

use crate::ids::PrimitiveId;

/// Eight families. `core` names them; family crates implement them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrimitiveFamily {
    /// Schema–function tool.
    Tool,
    /// Component bundle `(C,I,D,V,X)`.
    Code,
    /// Lean method contract.
    Math,
    /// Source model.
    Knowledge,
    /// MAS pattern (text-only here).
    Agent,
    /// Repository component.
    Dev,
    /// Information territory.
    Navigation,
    /// Validated control op.
    Harness,
}

/// Semantic version.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct PrimitiveVersion {
    /// Major.
    pub major: u32,
    /// Minor.
    pub minor: u32,
    /// Patch.
    pub patch: u32,
}

impl PrimitiveVersion {
    /// New version triple.
    #[must_use]
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }
}

impl std::fmt::Display for PrimitiveVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Selection-side interface summary. Never the resource.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InterfaceDescriptor {
    /// One-paragraph capability statement.
    pub capability: String,
    /// When the primitive applies.
    #[serde(default)]
    pub applies_when: Vec<String>,
    /// When it does not apply.
    #[serde(default)]
    pub not_when: Vec<String>,
    /// Input contract summary.
    #[serde(default)]
    pub inputs: String,
    /// Output contract summary.
    #[serde(default)]
    pub outputs: String,
    /// Cost class (`cheap`, `moderate`, `expensive`).
    #[serde(default = "default_cost_class")]
    pub cost_class: String,
}

fn default_cost_class() -> String {
    "moderate".into()
}

/// Handle to a family resource. Payloads cross boundaries only as
/// `ArtifactRef` (O1); this handle names *which* resource, never its bytes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceHandle {
    /// Tool resource.
    Tool(String),
    /// Code resource.
    Code(String),
    /// Knowledge source-model ref.
    Knowledge(String),
    /// Math method-contract ref.
    Method(String),
    /// Agent pattern ref.
    AgentPattern(String),
    /// Repo component ref.
    RepoComponent(String),
    /// Territory ref.
    Territory(String),
    /// Harness op ref.
    HarnessOp(String),
    /// Generic artifact.
    Custom(String),
}

/// Content-addressed resource pointer.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct ResourceRef {
    /// Artifact id.
    pub id: String,
    /// Semantic version.
    pub version: String,
    /// Lowercase hex sha256 of the bytes.
    pub hash: String,
    /// Media type.
    pub media_type: String,
    /// Byte size.
    pub size: u64,
}

/// One dependency edge between primitives.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PrimitiveDependency {
    /// Required primitive id.
    pub primitive: PrimitiveId,
    /// Minimum version, when pinned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_version: Option<PrimitiveVersion>,
}

/// One constraint (family, capability tag, availability...).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Constraint {
    /// Constraint kind (`family`, `capability`, `availability`, ...).
    pub kind: String,
    /// Constraint value.
    pub value: String,
}

/// Validation profile id.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct ValidationProfileId(pub String);

/// Provenance: donor, license, validation run.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Provenance {
    /// Donor repo/commit or source.
    #[serde(default)]
    pub donor: String,
    /// License.
    #[serde(default)]
    pub license: String,
    /// Validation run id that admitted this version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_run: Option<String>,
}

/// The catalog record. Selection-side only: name, capability, contracts,
/// constraints, provenance, version. Resource bytes stay in the artifact
/// store and load only on `invoke` (O1).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PrimitiveDescriptor {
    /// Primitive id.
    pub id: PrimitiveId,
    /// Human name.
    pub name: String,
    /// One-paragraph description.
    pub description: String,
    /// Family.
    pub family: PrimitiveFamily,
    /// Version.
    pub version: PrimitiveVersion,
    /// Selection-side interface.
    pub interface: InterfaceDescriptor,
    /// Resource handles (names, never payloads).
    #[serde(default)]
    pub resources: Vec<ResourceRef>,
    /// Dependencies.
    #[serde(default)]
    pub dependencies: Vec<PrimitiveDependency>,
    /// Constraints.
    #[serde(default)]
    pub constraints: Vec<Constraint>,
    /// Validation profile that admitted this version.
    pub validation_profile: ValidationProfileId,
    /// Provenance.
    pub provenance: Provenance,
    /// Withdrawn versions stay resolvable but leave discovery.
    #[serde(default)]
    pub withdrawn: bool,
}

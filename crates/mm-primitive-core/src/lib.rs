//! `mm-primitive-core` — Phase 2 primitive substrate (§2.3, P2).
//!
//! Shared types live once here; family crates implement behavior.
//! `core` never enumerates family logic. All ids are Ulid newtypes.

#![forbid(unsafe_code)]

pub mod budgets;
pub mod descriptor;
pub mod envelope;
pub mod errors;
pub mod evidence;
pub mod graph;
pub mod ids;
pub mod messaging;

pub use budgets::{InvocationBudget, UsageRecord};
pub use descriptor::{
    Constraint, InterfaceDescriptor, PrimitiveDependency, PrimitiveDescriptor, PrimitiveFamily,
    PrimitiveVersion, Provenance, ResourceHandle, ResourceRef, ValidationProfileId,
};
pub use envelope::{
    content_anchor_for, judged_work_product, message_payload_text, PrimitiveOutput,
    PrimitiveRequest, ResultEnvelope,
};
pub use errors::PrimitiveError;
pub use evidence::{Evidence, EvidenceId, EvidenceResult, EvidenceSource, EvidenceSubject};
pub use evidence::{ImplicatedPrimitive, RevisionGuidance, Verdict, VerificationReport};
pub use graph::{Activation, ActivationState, ChannelSet, Dependency, NodeId, TaskGraph};
pub use ids::{MessageId, PrimitiveId, TaskId};
pub use messaging::{MessageKind, MessagePayload, PrimitiveMessage, RelevanceAssessment};

//! `mm-code-frame` — Phase 7 CodeFrame (§4 P7).
//!
//! Reuse becomes adaptation: a component owns its implementation, contract,
//! dependency closure, carried tests, and provenance, and rewrites itself
//! for the target repository; the assembler handles cross-component
//! compatibility (DECOMPOSE → top-2 assess → MATCH → adapt → assemble →
//! verify → revise ≤5 rounds/module). Harvested components stay candidates,
//! never auto-published (O10); the caller never sees component source (O1);
//! every carried test is retained, rewritten, or dropped with a
//! donor-specific justification (O4).

#![forbid(unsafe_code)]

pub mod adapt;
pub mod assembler;
pub mod assess;
pub mod config;
pub mod contract;
pub mod delivery;
pub mod library;
pub mod mine;
pub mod pack;
pub mod rdf;
pub mod telemetry;
pub mod testing;

pub use adapt::{
    check_request, render_adapt_prompt, AdaptError, AdaptOutput, AdaptRequest, Adapter,
    OutgoingRequirement,
};
pub use assembler::{Assembler, Assembly, AssemblyError, CandidateDescriptor, Requirement};
pub use assess::{AssessRequest, AssessVerdict, Assessor, TargetContext, UnsuitableReason};
pub use config::CodeConfig;
pub use contract::{CompatibilityChecker, ComponentContract, ContractError, DependencyClosure};
pub use delivery::{DeliveryReport, DeliveryScore};
pub use library::{CandidateLibrary, CandidateRecord};
pub use mine::{IsolationValidator, MineError, MinedComponent, Miner};
pub use pack::{CodePack, Provenance, ResourceLink};
pub use telemetry::{CodeEvent, Telemetry};
pub use testing::{
    validate_rewrite, CarriedTest, Disposition, DispositionKind, DispositionLedger, LedgerError,
    SynthesizedTest, TestRunner,
};

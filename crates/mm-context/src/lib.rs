//! `mm-context` — narrow RDF/XML assembly plus the `topic.refresh` protocol.
//!
//! The LLM receives small, operation-scoped fragments — never the whole
//! graph — and the conversation topic stays current via the derived (not
//! LLM-supplied) refresh flow. Fragments are read-only snapshots; persistent
//! changes go through the future `graph`/`invoke` tools.
//!
//! ```rust
//! # use std::sync::Arc;
//! # use mm_context::{AssembleRequest, ContextAssembler};
//! let engine = Arc::new(mm_graph::GraphEngine::in_memory().unwrap());
//! let assembler = ContextAssembler::new(engine, "Being", "User", 65536);
//! let request = AssembleRequest::new("memory", "store", "Store a decision");
//! let xml = assembler.assemble(&request).unwrap();
//! assert!(xml.contains("Being"));
//! ```
#![forbid(unsafe_code)]

pub mod assembler;
pub mod topic;

pub use assembler::{AssembleRequest, ContextAssembler, ContextProvider};
pub use topic::{
    conversation_tail, refresh_topic, topic_prompt, topic_registry, topic_schema,
    validate_topic_label, TopicOutcome, DEFAULT_TAIL_MESSAGES, TAIL_CHAR_CAP, TOPIC_MAX_WORDS,
    TOPIC_MIN_WORDS, TOPIC_SCHEMA_ID,
};

//! Operation-scoped RDF/XML assembly.
//!
//! The LLM gets a small, operation-scoped fragment — never the whole graph.
//! Every fragment carries the Being, user, and current-topic triples; the
//! operation block adds only the fields the static v1 policy table allows.
//! Unknown operations fall back to the minimal identity/topic fragment plus
//! an XML warning comment, never the full graph.
//!
//! Read-only guarantee: this crate holds no graph-mutation path. Persistent
//! state changes go through the future `graph`/`invoke` tools, never by
//! editing the returned fragment.

use std::sync::Arc;

use mm_graph::names::{self, graphs};

/// One assembly request: subsystem area + operation + caller-supplied fields.
#[derive(Debug, Clone)]
pub struct AssembleRequest {
    /// Subsystem area (`memory`, `goals`, `cognition`, `agent`, …).
    pub area: String,
    /// Operation within the area (`store`, `recall`, `create`, …).
    pub operation: String,
    /// Operation purpose line (e.g. `Store a relevant decision`).
    pub purpose: String,
    /// Memory type label for memory operations (`episodic` default).
    pub memory_type: Option<String>,
    /// Related-memory hints for `memory.store`.
    pub related: Vec<String>,
    /// Goal label for `goals.complete`.
    pub goal: Option<String>,
}

impl AssembleRequest {
    /// A minimal request for an area/operation pair.
    pub fn new(
        area: impl Into<String>,
        operation: impl Into<String>,
        purpose: impl Into<String>,
    ) -> Self {
        Self {
            area: area.into(),
            operation: operation.into(),
            purpose: purpose.into(),
            memory_type: None,
            related: Vec::new(),
            goal: None,
        }
    }
}

/// Optional per-module context provider hook.
///
/// When the owning module is loaded and exports `context.provide`, Phase 5
/// calls it and merges the result. Until then (and in tests) the static
/// default below is used. A provider returning `Some` wins over the default;
/// returning `None` falls back to the default.
pub trait ContextProvider: Send + Sync {
    /// Returns an operation-fragment override, or `None` to use the default.
    fn provide(&self, request: &AssembleRequest) -> Option<String>;
}

/// Assembles narrow RDF/XML fragments from the live graph.
pub struct ContextAssembler {
    graph: Arc<mm_graph::GraphEngine>,
    being_name: String,
    user_name: String,
    max_fragment_bytes: usize,
    provider: Option<Arc<dyn ContextProvider>>,
}

impl std::fmt::Debug for ContextAssembler {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ContextAssembler")
            .field("being_name", &self.being_name)
            .field("max_fragment_bytes", &self.max_fragment_bytes)
            .field("has_provider", &self.provider.is_some())
            .finish_non_exhaustive()
    }
}

impl ContextAssembler {
    /// Builds an assembler over a live engine with configured identity names.
    pub fn new(
        graph: Arc<mm_graph::GraphEngine>,
        being_name: impl Into<String>,
        user_name: impl Into<String>,
        max_fragment_bytes: usize,
    ) -> Self {
        Self {
            graph,
            being_name: being_name.into(),
            user_name: user_name.into(),
            max_fragment_bytes,
            provider: None,
        }
    }

    /// Attaches a module context-provider override (Phase 5 registry hook).
    #[must_use]
    pub fn with_provider(mut self, provider: Arc<dyn ContextProvider>) -> Self {
        self.provider = Some(provider);
        self
    }

    /// Permitted named-graph scope for an area/operation pair (static v1
    /// policy table; unknown pairs get the minimal identity scope).
    #[must_use]
    pub fn scope_for(area: &str, operation: &str) -> Vec<&'static str> {
        match (area, operation) {
            ("memory", "store") => vec![
                graphs::IDENTITY,
                graphs::USER,
                graphs::CONVERSATION,
                graphs::MEMORY,
            ],
            ("memory", "recall") => vec![graphs::MEMORY, graphs::CONVERSATION],
            ("memory", _) => vec![graphs::MEMORY, graphs::CONVERSATION],
            ("goals", "create") => vec![
                graphs::IDENTITY,
                graphs::USER,
                graphs::GOALS,
                graphs::CONVERSATION,
            ],
            ("goals", _) => vec![graphs::GOALS, graphs::CONVERSATION],
            ("cognition", _) => vec![graphs::COGNITION, graphs::CONVERSATION],
            ("agent", _) => vec![graphs::AGENT, graphs::CONVERSATION],
            ("conversation", _) => vec![graphs::CONVERSATION],
            ("identity", _) | ("user", _) | ("capabilities", _) => {
                vec![graphs::IDENTITY, graphs::USER, graphs::CONVERSATION]
            }
            _ => vec![graphs::IDENTITY, graphs::USER, graphs::CONVERSATION],
        }
    }

    /// Returns true when the pair is a known operation (not the fallback).
    #[must_use]
    pub fn is_known_operation(area: &str, operation: &str) -> bool {
        matches!(
            (area, operation),
            ("memory", "store")
                | ("memory", "recall")
                | ("memory", "consolidate")
                | ("memory", "associate")
                | ("goals", "create")
                | ("goals", "complete")
                | ("goals", "prioritize")
                | ("goals", "progress")
                | ("cognition", "evaluate")
                | ("cognition", "principles")
                | ("agent", "create")
                | ("agent", "submit")
                | ("agent", "inspect")
                | ("agent", "steer")
                | ("agent", "interrupt")
                | ("conversation", "append")
                | ("conversation", "tail")
                | ("conversation", "topic_refresh")
                | ("identity", "inspect")
                | ("identity", "update")
                | ("user", "inspect")
                | ("user", "update")
                | ("user", "preferences")
                | ("capabilities", "list")
                | ("capabilities", "resolve")
                | ("capabilities", "describe")
        )
    }

    /// Assembles one operation-scoped fragment.
    ///
    /// # Errors
    ///
    /// Returns [`mm_core::MmError::Codec`] when names are blank or the
    /// fragment exceeds the byte cap.
    pub fn assemble(&self, request: &AssembleRequest) -> mm_core::Result<String> {
        if self.being_name.trim().is_empty() || self.user_name.trim().is_empty() {
            return Err(mm_core::MmError::Codec(
                "being_name and user_name must not be blank".into(),
            ));
        }
        if let Some(provider) = &self.provider {
            if let Some(fragment) = provider.provide(request) {
                self.check_size(&fragment)?;
                return Ok(fragment);
            }
        }
        let topic = self
            .graph
            .topic_label()?
            .unwrap_or_else(|| names::TOPIC_NONE_SENTINEL.to_owned());
        let xml = self.default_fragment(request, &topic);
        self.check_size(&xml)?;
        Ok(xml)
    }

    fn check_size(&self, xml: &str) -> mm_core::Result<()> {
        if xml.len() > self.max_fragment_bytes {
            return Err(mm_core::MmError::Codec(format!(
                "fragment ({} bytes) exceeds cap of {} bytes",
                xml.len(),
                self.max_fragment_bytes
            )));
        }
        Ok(())
    }

    fn default_fragment(&self, request: &AssembleRequest, topic_label: &str) -> String {
        use mm_graph::rdf_xml::escape_xml;
        let header = format!(
            "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:mm=\"urn:mm:\">\n  <mm:Being rdf:about=\"{being}\">\n    <mm:name>{being_name}</mm:name>\n  </mm:Being>\n  <mm:Person rdf:about=\"{person}\">\n    <mm:name>{user_name}</mm:name>\n  </mm:Person>\n  <mm:Topic rdf:about=\"{topic}\">\n    <mm:label>{topic_label}</mm:label>\n  </mm:Topic>",
            being = names::BEING_SELF,
            person = names::PERSON_USER,
            topic = names::TOPIC_CURRENT,
            being_name = escape_xml(&self.being_name),
            user_name = escape_xml(&self.user_name),
            topic_label = escape_xml(topic_label),
        );
        let body = self.operation_block(request);
        format!("{header}\n{body}\n</rdf:RDF>")
    }

    fn operation_block(&self, request: &AssembleRequest) -> String {
        use mm_graph::rdf_xml::escape_xml;
        let key = format!("{}.{}", request.area, request.operation);
        match key.as_str() {
            "memory.store" => {
                let memory_type = request.memory_type.as_deref().unwrap_or("episodic");
                let mut block = format!(
                    "  <mm:MemoryContext>\n    <mm:purpose>{purpose}</mm:purpose>\n    <mm:memoryType>{memory_type}</mm:memoryType>",
                    purpose = escape_xml(&request.purpose),
                    memory_type = escape_xml(memory_type),
                );
                for related in &request.related {
                    block.push_str(&format!(
                        "\n    <mm:related>{related}</mm:related>",
                        related = escape_xml(related)
                    ));
                }
                block.push_str("\n  </mm:MemoryContext>");
                block
            }
            "memory.recall" => format!(
                "  <mm:MemoryRecall>\n    <mm:query>{query}</mm:query>\n  </mm:MemoryRecall>",
                query = escape_xml(&request.purpose),
            ),
            "goals.create" => format!(
                "  <mm:GoalContext>\n    <mm:purpose>{purpose}</mm:purpose>\n  </mm:GoalContext>",
                purpose = escape_xml(&request.purpose),
            ),
            "goals.complete" => {
                let goal = request.goal.as_deref().unwrap_or(&request.purpose);
                format!(
                    "  <mm:GoalCompletion>\n    <mm:goal>{goal}</mm:goal>\n  </mm:GoalCompletion>",
                    goal = escape_xml(goal),
                )
            }
            "cognition.evaluate" => format!(
                "  <mm:CognitionContext>\n    <mm:purpose>{purpose}</mm:purpose>\n  </mm:CognitionContext>",
                purpose = escape_xml(&request.purpose),
            ),
            "agent.create" => format!(
                "  <mm:AgentContext>\n    <mm:purpose>{purpose}</mm:purpose>\n  </mm:AgentContext>",
                purpose = escape_xml(&request.purpose),
            ),
            _ if Self::is_known_operation(&request.area, &request.operation) => format!(
                "  <mm:OperationContext>\n    <mm:area>{area}</mm:area>\n    <mm:operation>{operation}</mm:operation>\n    <mm:purpose>{purpose}</mm:purpose>\n  </mm:OperationContext>",
                area = escape_xml(&request.area),
                operation = escape_xml(&request.operation),
                purpose = escape_xml(&request.purpose),
            ),
            _ => format!(
                "  <!-- unknown operation {area}.{operation}: minimal identity/topic fragment; no graph data included -->\n  <mm:OperationContext>\n    <mm:purpose>{purpose}</mm:purpose>\n  </mm:OperationContext>",
                area = escape_xml(&request.area),
                operation = escape_xml(&request.operation),
                purpose = escape_xml(&request.purpose),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mm_graph::BeingSeed;

    fn engine() -> Arc<mm_graph::GraphEngine> {
        let engine = mm_graph::GraphEngine::in_memory().unwrap();
        let seed = BeingSeed::new("Test Being", "Test User", "primary-user").unwrap();
        engine.seed(&seed).unwrap();
        Arc::new(engine)
    }

    fn assembler(engine: &Arc<mm_graph::GraphEngine>) -> ContextAssembler {
        ContextAssembler::new(Arc::clone(engine), "Test Being", "Test User", 65536)
    }

    #[test]
    fn memory_store_matches_the_design_shape() {
        let engine = engine();
        let assembler = assembler(&engine);
        let mut request =
            AssembleRequest::new("memory", "store", "Store a relevant architectural decision");
        request.memory_type = Some("episodic".into());
        let xml = assembler.assemble(&request).unwrap();
        assert!(mm_graph::rdf_xml::has_required_blocks(&xml));
        assert!(xml.contains("Test Being"));
        assert!(xml.contains("Test User"));
        assert!(xml.contains("Store a relevant architectural decision"));
        assert!(xml.contains("episodic"));
        // Narrow: nothing from unrelated graphs leaks in.
        assert!(!xml.contains("every memory"));
        assert!(xml.contains("&lt;None&gt;"));
    }

    #[test]
    fn fragment_carries_the_live_topic_label() {
        let engine = engine();
        engine
            .set_topic_label(Some("Being Substrate architecture"))
            .unwrap();
        let assembler = assembler(&engine);
        let request = AssembleRequest::new("memory", "recall", "recall decision");
        let xml = assembler.assemble(&request).unwrap();
        assert!(xml.contains("Being Substrate architecture"));
        assert!(!xml.contains("&lt;None&gt;"));
    }

    #[test]
    fn unknown_operations_fall_back_to_minimal_with_warning() {
        let engine = engine();
        let assembler = assembler(&engine);
        let request = AssembleRequest::new("bogus", "frobnicate", "mystery");
        let xml = assembler.assemble(&request).unwrap();
        assert!(mm_graph::rdf_xml::has_required_blocks(&xml));
        assert!(xml.contains("unknown operation"));
        assert!(!ContextAssembler::is_known_operation("bogus", "frobnicate"));
    }

    #[test]
    fn byte_cap_is_enforced() {
        let engine = engine();
        let assembler = ContextAssembler::new(Arc::clone(&engine), "Test Being", "Test User", 10);
        let request = AssembleRequest::new("memory", "store", "purpose");
        assert!(assembler.assemble(&request).is_err());
    }

    struct OverrideProvider;
    impl ContextProvider for OverrideProvider {
        fn provide(&self, request: &AssembleRequest) -> Option<String> {
            if request.area == "memory" && request.operation == "store" {
                return Some("<rdf:RDF><!-- provider override --></rdf:RDF>".into());
            }
            None
        }
    }

    #[test]
    fn provider_override_wins_over_the_static_default() {
        let engine = engine();
        let assembler = assembler(&engine)
            .with_provider(Arc::new(OverrideProvider) as Arc<dyn ContextProvider>);
        let request = AssembleRequest::new("memory", "store", "purpose");
        assert_eq!(
            assembler.assemble(&request).unwrap(),
            "<rdf:RDF><!-- provider override --></rdf:RDF>"
        );
        // Other operations still use the default.
        let recall = AssembleRequest::new("memory", "recall", "query");
        assert!(assembler
            .assemble(&recall)
            .unwrap()
            .contains("MemoryRecall"));
    }

    #[test]
    fn scope_table_is_minimal_for_unknown_operations() {
        let scope = ContextAssembler::scope_for("bogus", "frobnicate");
        assert_eq!(
            scope,
            vec![graphs::IDENTITY, graphs::USER, graphs::CONVERSATION]
        );
        assert!(ContextAssembler::scope_for("memory", "store").contains(&graphs::MEMORY));
    }
}

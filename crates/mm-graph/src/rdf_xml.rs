//! Minimal RDF/XML fragments for operation-scoped LLM context.
//!
//! Phase 1 implements a strict subset: Being + Person + Topic + one
//! operation context block. The full per-operation provider table arrives in
//! Phase 4 (`mm-context`). Fragments are read-only snapshots; the LLM never
//! edits the graph by editing this XML.

use crate::names::{BEING_SELF, PERSON_USER, TOPIC_CURRENT, TOPIC_NONE_SENTINEL};

/// Upper bound guard: fragments larger than the configured cap are rejected
/// before serialization cost grows. The default (64 KiB) lives in
/// [`mm_core::config::GraphConfig::max_fragment_bytes`].
#[derive(Debug, Clone)]
pub struct FragmentInput {
    /// Configured Being name.
    pub being_name: String,
    /// Configured user name.
    pub user_name: String,
    /// Current topic label, or `None` when no topic is established.
    pub topic: Option<String>,
    /// Operation purpose line (e.g. `Store a relevant architectural decision`).
    pub purpose: String,
    /// Memory type label for memory operations (e.g. `episodic`).
    pub memory_type: Option<String>,
}

/// Escapes one XML text value. Public so `mm-context` builds operation
/// fragments with the same escaping as the Phase 1 memory fragment.
pub fn escape_xml(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Serializes one operation-scoped fragment as RDF/XML.
///
/// # Errors
///
/// Returns [`mm_core::MmError::Codec`] when the fragment exceeds
/// `max_fragment_bytes` or when inputs are blank.
pub fn to_rdf_xml(input: &FragmentInput, max_fragment_bytes: usize) -> mm_core::Result<String> {
    if input.being_name.trim().is_empty() {
        return Err(mm_core::MmError::Codec(
            "being_name must not be blank".into(),
        ));
    }
    if input.user_name.trim().is_empty() {
        return Err(mm_core::MmError::Codec(
            "user_name must not be blank".into(),
        ));
    }
    let topic_label = input.topic.as_deref().unwrap_or(TOPIC_NONE_SENTINEL);
    let memory_type = input.memory_type.as_deref().unwrap_or("episodic");
    let xml = format!(
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:mm=\"urn:mm:\">\n  <mm:Being rdf:about=\"{being}\">\n    <mm:name>{being_name}</mm:name>\n  </mm:Being>\n  <mm:Person rdf:about=\"{person}\">\n    <mm:name>{user_name}</mm:name>\n  </mm:Person>\n  <mm:Topic rdf:about=\"{topic}\">\n    <mm:label>{topic_label}</mm:label>\n  </mm:Topic>\n  <mm:MemoryContext>\n    <mm:purpose>{purpose}</mm:purpose>\n    <mm:memoryType>{memory_type}</mm:memoryType>\n  </mm:MemoryContext>\n</rdf:RDF>",
        being = BEING_SELF,
        person = PERSON_USER,
        topic = TOPIC_CURRENT,
        being_name = escape_xml(&input.being_name),
        user_name = escape_xml(&input.user_name),
        topic_label = escape_xml(topic_label),
        purpose = escape_xml(&input.purpose),
        memory_type = escape_xml(memory_type),
    );
    if xml.len() > max_fragment_bytes {
        return Err(mm_core::MmError::Codec(format!(
            "fragment ({} bytes) exceeds cap of {max_fragment_bytes} bytes",
            xml.len()
        )));
    }
    Ok(xml)
}

/// Returns true when `xml` contains the three mandatory identity/topic blocks.
/// A lightweight well-formedness check for tests and the assembler gate.
#[must_use]
pub fn has_required_blocks(xml: &str) -> bool {
    xml.contains(BEING_SELF)
        && xml.contains(PERSON_USER)
        && xml.contains(TOPIC_CURRENT)
        && xml.contains("<rdf:RDF")
        && xml.contains("</rdf:RDF>")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> FragmentInput {
        FragmentInput {
            being_name: "Test Being".into(),
            user_name: "Test User".into(),
            topic: Some("Being Substrate architecture".into()),
            purpose: "Store a relevant architectural decision".into(),
            memory_type: Some("episodic".into()),
        }
    }

    #[test]
    fn fragment_matches_design_shape() {
        let xml = to_rdf_xml(&input(), 65536).unwrap();
        assert!(has_required_blocks(&xml));
        assert!(xml.contains("Being Substrate architecture"));
        assert!(!xml.contains("every memory"));
    }

    #[test]
    fn missing_topic_renders_none_sentinel() {
        let mut with_none = input();
        with_none.topic = None;
        let xml = to_rdf_xml(&with_none, 65536).unwrap();
        // `<None>` is XML-escaped inside RDF/XML; the decoded label is still `<None>`.
        assert!(xml.contains("&lt;None&gt;"), "{xml}");
        assert!(!xml.contains("<None>"));
    }

    #[test]
    fn oversized_fragments_are_rejected() {
        let result = to_rdf_xml(&input(), 10);
        assert!(result.is_err());
    }

    #[test]
    fn xml_specials_are_escaped() {
        let mut tricky = input();
        tricky.being_name = "A&B <Being>".into();
        let xml = to_rdf_xml(&tricky, 65536).unwrap();
        assert!(xml.contains("A&amp;B &lt;Being&gt;"));
    }
}

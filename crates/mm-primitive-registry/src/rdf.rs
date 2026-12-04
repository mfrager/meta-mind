//! P2 RDF increment (§13.18): catalog records as quads.
//!
//! `Primitive`, `<Family>Version`, `InterfaceDescriptor`, `ResourceRef`,
//! `Dependency`, `Constraint`, `ValidationProfile`, `CatalogState` land in
//! `urn:mm:graph:prim:catalog`. Hash-stable: the same descriptor always
//! yields the same quad set.

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, Term};

use mm_primitive_core::PrimitiveDescriptor;

const CATALOG_GRAPH: &str = "urn:mm:graph:prim:catalog";
const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";

fn iri(value: &str) -> Term {
    Term::Iri(Id::new(value).expect("valid IRI"))
}

fn literal(value: &str) -> Term {
    Term::string(value)
}

fn predicate(local: &str) -> Id {
    Id::new(format!("urn:mm:{local}")).expect("valid IRI")
}

fn graph() -> GraphName {
    GraphName::Iri(Id::new(CATALOG_GRAPH).expect("valid IRI"))
}

/// Project one descriptor into catalog quads (deterministic order).
#[must_use]
pub fn descriptor_quads(descriptor: &PrimitiveDescriptor) -> Vec<Quad> {
    let graph = graph();
    let subject = Term::Iri(
        Id::new(format!("urn:mm:primitive:{}", descriptor.id.as_string())).expect("valid IRI"),
    );
    let mut quads = vec![
        Quad::in_graph(
            subject.clone(),
            predicate("type"),
            iri("urn:mm:Primitive"),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("family"),
            literal(&format!("{:?}", descriptor.family).to_lowercase()),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("version"),
            literal(&descriptor.version.to_string()),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("capability"),
            literal(&descriptor.interface.capability),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("validationProfile"),
            literal(&descriptor.validation_profile.0),
            graph.clone(),
        ),
    ];
    for resource in &descriptor.resources {
        quads.push(Quad::in_graph(
            subject.clone(),
            predicate("resource"),
            literal(&format!("{}:{}", resource.id, resource.hash)),
            graph.clone(),
        ));
    }
    for dependency in &descriptor.dependencies {
        quads.push(Quad::in_graph(
            subject.clone(),
            predicate("dependsOn"),
            iri(&format!(
                "urn:mm:primitive:{}",
                dependency.primitive.as_string()
            )),
            graph.clone(),
        ));
    }
    quads.push(Quad::in_graph(
        subject,
        Id::new(RDF_TYPE).expect("valid IRI"),
        iri("urn:mm:Primitive"),
        graph,
    ));
    quads
}

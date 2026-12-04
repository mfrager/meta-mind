//! `PrimitiveRegistry`: exact lookup, filtered search, version pinning,
//! tombstones, dependency cycle detection, lazy resource loads.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, RwLock};

use mm_primitive_core::{
    PrimitiveDependency, PrimitiveDescriptor, PrimitiveError, PrimitiveFamily, PrimitiveId,
    PrimitiveVersion, ResourceRef,
};

use crate::artifact::ArtifactStore;

/// Filtered search over descriptors (never touches blobs).
#[derive(Debug, Clone, Default)]
pub struct SearchFilter {
    /// Family filter.
    pub family: Option<PrimitiveFamily>,
    /// Capability-tag substring (matches name/description/capability).
    pub capability: Option<String>,
    /// Constraint `kind=value` substring.
    pub constraint: Option<String>,
    /// Cost-class substring.
    pub cost_class: Option<String>,
    /// Max results (default 20, §2.5 bounded output).
    pub limit: Option<usize>,
}

/// Registry failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
    /// Duplicate id registration.
    #[error("duplicate primitive: {0}")]
    Duplicate(String),
    /// Unknown id.
    #[error("unknown primitive: {0}")]
    Unknown(String),
    /// Descriptor/version mismatch.
    #[error("version mismatch: {0}")]
    VersionMismatch(String),
    /// Resource blob missing after a committed descriptor.
    #[error("resource unavailable: {0}")]
    ResourceUnavailable(String),
    /// Dependency cycle.
    #[error("cycle detected: {0}")]
    Cycle(String),
    /// Core error passthrough.
    #[error(transparent)]
    Core(#[from] PrimitiveError),
}

/// In-memory catalog + content-addressed resources. SQL tables and the
/// cubecast graph projection (§13.18 P2) are the durable mirrors; this is
/// the serving index with identical semantics.
#[derive(Debug)]
pub struct PrimitiveRegistry {
    descriptors: RwLock<BTreeMap<(String, String), PrimitiveDescriptor>>,
    store: Arc<ArtifactStore>,
}

impl PrimitiveRegistry {
    /// Empty registry over `store`.
    #[must_use]
    pub fn new(store: Arc<ArtifactStore>) -> Self {
        Self {
            descriptors: RwLock::new(BTreeMap::new()),
            store,
        }
    }

    /// Shared store (for the isolation gate).
    #[must_use]
    pub fn store(&self) -> Arc<ArtifactStore> {
        Arc::clone(&self.store)
    }

    /// Register one descriptor. The resource blob must already be committed:
    /// every `resources` hash must exist in the store.
    pub fn register(&self, descriptor: PrimitiveDescriptor) -> Result<(), RegistryError> {
        for resource in &descriptor.resources {
            if self.store.get(&resource.hash).is_none() {
                return Err(RegistryError::ResourceUnavailable(format!(
                    "blob {} missing for {}",
                    resource.hash, descriptor.name
                )));
            }
        }
        let key = (descriptor.id.as_string(), descriptor.version.to_string());
        let mut descriptors = self.descriptors.write().expect("registry lock");
        if descriptors.contains_key(&key) {
            return Err(RegistryError::Duplicate(format!(
                "{}@{}",
                descriptor.name, descriptor.version
            )));
        }
        // Cycle check: the new descriptor's dependency closure must not
        // reach back to its own id.
        let mut visiting = std::collections::HashSet::new();
        if self.reaches_locked(
            &descriptors,
            &descriptor.dependencies,
            &descriptor.id,
            &mut visiting,
        ) {
            return Err(RegistryError::Cycle(format!(
                "registering {} would close a dependency cycle",
                descriptor.name
            )));
        }
        descriptors.insert(key, descriptor);
        Ok(())
    }

    /// Exact id/version lookup (withdrawn versions resolve for history).
    #[must_use]
    pub fn get(&self, id: &PrimitiveId, version: &PrimitiveVersion) -> Option<PrimitiveDescriptor> {
        self.descriptors
            .read()
            .expect("registry lock")
            .get(&(id.as_string(), version.to_string()))
            .cloned()
    }

    /// Latest non-withdrawn version for `id` ("latest compatible" pin).
    #[must_use]
    pub fn latest(&self, id: &PrimitiveId) -> Option<PrimitiveDescriptor> {
        self.descriptors
            .read()
            .expect("registry lock")
            .iter()
            .filter(|((key_id, _), descriptor)| key_id == &id.as_string() && !descriptor.withdrawn)
            .max_by(|a, b| a.1.version.cmp(&b.1.version))
            .map(|(_, descriptor)| descriptor.clone())
    }

    /// Withdraw a version (tombstone): stays resolvable, leaves discovery.
    pub fn withdraw(
        &self,
        id: &PrimitiveId,
        version: &PrimitiveVersion,
    ) -> Result<(), RegistryError> {
        let mut descriptors = self.descriptors.write().expect("registry lock");
        let entry = descriptors
            .get_mut(&(id.as_string(), version.to_string()))
            .ok_or_else(|| RegistryError::Unknown(id.as_string()))?;
        entry.withdrawn = true;
        Ok(())
    }

    /// Filtered search. Withdrawn versions never match. Never opens a blob
    /// (O1; enforced by `check-descriptor-isolation.sh`).
    #[must_use]
    pub fn search(&self, filter: &SearchFilter) -> Vec<PrimitiveDescriptor> {
        let limit = filter.limit.unwrap_or(20).min(100);
        let descriptors = self.descriptors.read().expect("registry lock");
        let mut out = Vec::new();
        for descriptor in descriptors.values() {
            if descriptor.withdrawn {
                continue;
            }
            if let Some(family) = filter.family {
                if descriptor.family != family {
                    continue;
                }
            }
            if let Some(capability) = filter.capability.as_deref() {
                let haystack = format!(
                    "{} {} {}",
                    descriptor.name, descriptor.description, descriptor.interface.capability
                )
                .to_lowercase();
                if !haystack.contains(&capability.to_lowercase()) {
                    continue;
                }
            }
            if let Some(constraint) = filter.constraint.as_deref() {
                let hit = descriptor.constraints.iter().any(|candidate| {
                    format!("{}={}", candidate.kind, candidate.value)
                        .to_lowercase()
                        .contains(&constraint.to_lowercase())
                });
                if !hit {
                    continue;
                }
            }
            if let Some(cost) = filter.cost_class.as_deref() {
                if !descriptor
                    .interface
                    .cost_class
                    .to_lowercase()
                    .contains(&cost.to_lowercase())
                {
                    continue;
                }
            }
            out.push(descriptor.clone());
            if out.len() >= limit {
                break;
            }
        }
        out
    }

    /// Full interface for one id (latest unless `version` given). No blobs.
    #[must_use]
    pub fn inspect(
        &self,
        id: &PrimitiveId,
        version: Option<&PrimitiveVersion>,
    ) -> Option<PrimitiveDescriptor> {
        match version {
            Some(version) => self.get(id, version),
            None => self.latest(id),
        }
    }

    /// Materialize resource bytes for one `ResourceRef` (the only blob open
    /// on the `invoke` path). Hash mismatch ⇒ unavailable with a repair hint.
    pub fn load(&self, resource: &ResourceRef) -> Result<Vec<u8>, RegistryError> {
        let bytes = self.store.get(&resource.hash).ok_or_else(|| {
            RegistryError::ResourceUnavailable(format!(
                "blob {} missing (expected {} bytes); re-commit the resource",
                resource.hash, resource.size
            ))
        })?;
        if bytes.len() as u64 != resource.size {
            return Err(RegistryError::ResourceUnavailable(format!(
                "blob {} size drift: descriptor says {}, store has {}",
                resource.hash,
                resource.size,
                bytes.len()
            )));
        }
        Ok(bytes)
    }

    /// Number of catalogued versions (including withdrawn).
    #[must_use]
    pub fn len(&self) -> usize {
        self.descriptors.read().expect("registry lock").len()
    }

    /// True when empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn reaches_locked(
        &self,
        descriptors: &BTreeMap<(String, String), PrimitiveDescriptor>,
        dependencies: &[PrimitiveDependency],
        target: &PrimitiveId,
        visiting: &mut std::collections::HashSet<String>,
    ) -> bool {
        for dependency in dependencies {
            let id = dependency.primitive.as_string();
            if &dependency.primitive == target {
                return true;
            }
            if !visiting.insert(id.clone()) {
                continue;
            }
            // Follow each known version's own dependencies.
            let next: Vec<PrimitiveDependency> = descriptors
                .iter()
                .filter(|((key_id, _), _)| key_id == &id)
                .flat_map(|(_, descriptor)| descriptor.dependencies.clone())
                .collect();
            if self.reaches_locked_inner(descriptors, &next, target, visiting) {
                return true;
            }
        }
        false
    }

    fn reaches_locked_inner(
        &self,
        descriptors: &BTreeMap<(String, String), PrimitiveDescriptor>,
        dependencies: &[PrimitiveDependency],
        target: &PrimitiveId,
        visiting: &mut std::collections::HashSet<String>,
    ) -> bool {
        self.reaches_locked(descriptors, dependencies, target, visiting)
    }

    /// Dependency closure cycle probe used by tests (message-only edges are
    /// not modeled here; graph-level cycles live in `mm-primitive-core`).
    #[must_use]
    pub fn dependency_would_cycle(
        &self,
        dependencies: &[PrimitiveDependency],
        target: &PrimitiveId,
    ) -> bool {
        let descriptors = self.descriptors.read().expect("registry lock");
        let mut visiting = std::collections::HashSet::new();
        self.reaches_locked(&descriptors, dependencies, target, &mut visiting)
    }
}

/// Format a HashMap debug helper (keeps an import used across features).
#[allow(dead_code)]
fn _map_keys(map: &HashMap<String, String>) -> Vec<String> {
    map.keys().cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mm_primitive_core::{InterfaceDescriptor, Provenance, ValidationProfileId};

    pub fn test_descriptor(name: &str) -> (PrimitiveDescriptor, Arc<ArtifactStore>) {
        let store = Arc::new(ArtifactStore::new());
        let hash = store.put(b"resource-bytes");
        let descriptor = PrimitiveDescriptor {
            id: PrimitiveId::new(),
            name: name.into(),
            description: format!("does {name}"),
            family: PrimitiveFamily::Tool,
            version: PrimitiveVersion::new(1, 0, 0),
            interface: InterfaceDescriptor {
                capability: format!("can {name}"),
                applies_when: vec![],
                not_when: vec![],
                inputs: "{}".into(),
                outputs: "{}".into(),
                cost_class: "cheap".into(),
            },
            resources: vec![ResourceRef {
                id: "blob".into(),
                version: "1.0.0".into(),
                hash,
                media_type: "application/octet-stream".into(),
                size: 14,
            }],
            dependencies: vec![],
            constraints: vec![],
            validation_profile: ValidationProfileId("test".into()),
            provenance: Provenance {
                donor: "fixture".into(),
                license: "private".into(),
                validation_run: None,
            },
            withdrawn: false,
        };
        (descriptor, store)
    }

    #[test]
    fn register_get_latest_round_trip() {
        let (mut first, store) = test_descriptor("echo");
        let registry = PrimitiveRegistry::new(store);
        registry.register(first.clone()).unwrap();
        assert!(registry.register(first.clone()).is_err());
        first.version = PrimitiveVersion::new(1, 1, 0);
        registry.register(first.clone()).unwrap();
        let latest = registry.latest(&first.id).unwrap();
        assert_eq!(latest.version, PrimitiveVersion::new(1, 1, 0));
        assert!(registry
            .get(&first.id, &PrimitiveVersion::new(1, 0, 0))
            .is_some());
    }

    #[test]
    fn withdrawn_stays_resolvable_but_leaves_discovery() {
        let (descriptor, store) = test_descriptor("old-tool");
        let registry = PrimitiveRegistry::new(store);
        registry.register(descriptor.clone()).unwrap();
        assert_eq!(registry.search(&SearchFilter::default()).len(), 1);
        registry
            .withdraw(&descriptor.id, &descriptor.version)
            .unwrap();
        assert_eq!(registry.search(&SearchFilter::default()).len(), 0);
        assert!(registry.get(&descriptor.id, &descriptor.version).is_some());
    }

    #[test]
    fn search_never_opens_blobs() {
        let (descriptor, store) = test_descriptor("quiet");
        store.reset_opens();
        let registry = PrimitiveRegistry::new(store.clone());
        registry.register(descriptor).unwrap();
        store.reset_opens();
        let _ = registry.search(&SearchFilter::default());
        assert_eq!(store.opens(), 0);
    }

    #[test]
    fn resource_swap_is_detected_on_load() {
        let (descriptor, store) = test_descriptor("swap");
        let registry = PrimitiveRegistry::new(store);
        registry.register(descriptor.clone()).unwrap();
        let mut tampered = descriptor.resources[0].clone();
        tampered.hash = "0".repeat(64);
        assert!(matches!(
            registry.load(&tampered),
            Err(RegistryError::ResourceUnavailable(_))
        ));
    }
}

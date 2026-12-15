//! `mm-resource-registry` — Phase 1 typed registry (design §3.5, §3.7).
//!
//! One owner per binding. `PluginHandle` owns all its bindings.
//! Config and resolve may use string ids. Hot paths must use the typed
//! getters below, never string lookup.

#![forbid(unsafe_code)]

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::Arc;

use mm_plugin_core::{MergeMode, PluginId, ResourceContract, ResourceId};
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RegistryError {
    #[error("duplicate exclusive provider for {0}")]
    DuplicateExclusive(String),
    #[error("no provider for {0}")]
    NotFound(String),
    #[error("bad merge for {0}: {1}")]
    BadMerge(String, String),
}

struct Entry {
    owner: PluginId,
    contract: ResourceContract,
    value: Arc<dyn Any + Send + Sync>,
    type_id: TypeId,
}

/// Live typed faces keyed by contract id, stored as type-erased Arcs.
/// Typed getters cast back, so callers hold `Arc<T>` with no string map hit.
#[derive(Default)]
pub struct Registry {
    by_resource: HashMap<String, Vec<Entry>>,
}

impl Registry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Register one typed face under one contract id.
    /// Enforces `Exclusive` (one source) at once; other modes allow many.
    pub fn register_typed<T: Send + Sync + 'static>(
        &mut self,
        owner: PluginId,
        contract: ResourceContract,
        provider: Arc<T>,
    ) -> Result<(), RegistryError> {
        let key = contract.id.0.clone();
        let list = self.by_resource.entry(key.clone()).or_default();
        if contract.merge == MergeMode::Exclusive && !list.is_empty() {
            return Err(RegistryError::DuplicateExclusive(key));
        }
        list.push(Entry {
            owner,
            contract,
            value: provider as Arc<dyn Any + Send + Sync>,
            type_id: TypeId::of::<T>(),
        });
        Ok(())
    }

    /// Get all typed faces for one contract id (Aggregator / MultiProvider path).
    /// Returns empty vec when none serves it.
    #[must_use]
    pub fn get_all_typed<T: Send + Sync + 'static>(&self, id: &ResourceId) -> Vec<Arc<T>> {
        self.by_resource
            .get(&id.0)
            .map(|list| {
                list.iter()
                    .filter(|e| e.type_id == TypeId::of::<T>())
                    .filter_map(|e| {
                        let any: &Arc<dyn Any + Send + Sync> = &e.value;
                        any.clone().downcast::<T>().ok()
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Get the single typed face for an Exclusive contract.
    pub fn get_one_typed<T: Send + Sync + 'static>(
        &self,
        id: &ResourceId,
    ) -> Result<Arc<T>, RegistryError> {
        let all = self.get_all_typed::<T>(id);
        match all.len() {
            1 => Ok(all.into_iter().next().expect("len checked")),
            0 => Err(RegistryError::NotFound(id.0.clone())),
            _ => Err(RegistryError::BadMerge(
                id.0.clone(),
                "exclusive face has many sources".into(),
            )),
        }
    }

    /// Release every binding owned by `owner`. The manager calls this on retire.
    pub fn release_owner(&mut self, owner: &PluginId) {
        for list in self.by_resource.values_mut() {
            list.retain(|e| &e.owner != owner);
        }
        self.by_resource.retain(|_, list| !list.is_empty());
    }

    /// Owners now serving `id`.
    #[must_use]
    pub fn owners_of(&self, id: &ResourceId) -> Vec<PluginId> {
        self.by_resource
            .get(&id.0)
            .map(|list| list.iter().map(|e| e.owner.clone()).collect())
            .unwrap_or_default()
    }

    /// Contracts now serving `id`. Used by the resolver in Phase 2.
    #[must_use]
    pub fn contracts_for(&self, id: &ResourceId) -> Vec<ResourceContract> {
        self.by_resource
            .get(&id.0)
            .map(|list| list.iter().map(|e| e.contract.clone()).collect())
            .unwrap_or_default()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_resource.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mm_plugin_core::{AccessMode, MergeMode, Scope, Version};

    struct Recall {
        pub tag: String,
    }

    struct Ctx;

    fn contract(id: &str, merge: MergeMode) -> ResourceContract {
        ResourceContract {
            id: ResourceId(id.into()),
            version: Version("1.0".into()),
            face: "MemoryRecall".into(),
            access: vec![AccessMode::Read, AccessMode::Invoke],
            merge,
            scope: Scope::Session,
        }
    }

    #[test]
    fn register_and_release_typed_face() {
        let mut reg = Registry::new();
        let owner = PluginId("graph-store".into());
        let id = ResourceId("memory.recall".into());
        reg.register_typed(
            owner.clone(),
            contract("memory.recall", MergeMode::Exclusive),
            Arc::new(Recall { tag: "g".into() }),
        )
        .unwrap();
        let one = reg.get_one_typed::<Recall>(&id).unwrap();
        assert_eq!(one.tag, "g");
        reg.release_owner(&owner);
        assert!(reg.is_empty());
        assert!(reg.get_one_typed::<Recall>(&id).is_err());
    }

    #[test]
    fn two_plugins_feed_one_aggregator_face() {
        let mut reg = Registry::new();
        let id = ResourceId("memory.recall".into());
        reg.register_typed(
            PluginId("graph-store".into()),
            contract("memory.recall", MergeMode::Aggregator),
            Arc::new(Recall { tag: "graph".into() }),
        )
        .unwrap();
        reg.register_typed(
            PluginId("vector-store".into()),
            contract("memory.recall", MergeMode::Aggregator),
            Arc::new(Recall {
                tag: "vector".into(),
            }),
        )
        .unwrap();
        let all = reg.get_all_typed::<Recall>(&id);
        assert_eq!(all.len(), 2);
        // Drop one owner; peer stays whole.
        reg.release_owner(&PluginId("graph-store".into()));
        let rest = reg.get_all_typed::<Recall>(&id);
        assert_eq!(rest.len(), 1);
        assert_eq!(rest[0].tag, "vector");
    }

    #[test]
    fn exclusive_rejects_second_source() {
        let mut reg = Registry::new();
        reg.register_typed(
            PluginId("a".into()),
            contract("identity.service", MergeMode::Exclusive),
            Arc::new(Ctx),
        )
        .unwrap();
        let err = reg
            .register_typed(
                PluginId("b".into()),
                contract("identity.service", MergeMode::Exclusive),
                Arc::new(Ctx),
            )
            .unwrap_err();
        assert_eq!(
            err,
            RegistryError::DuplicateExclusive("identity.service".into())
        );
    }
}

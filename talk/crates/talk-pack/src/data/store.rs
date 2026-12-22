//! `DataStore` service over the Talk RDF store.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use crate::config::{DataConfig, KNOWN_DATA_ROOTS};
use crate::data::bootstrap;
use crate::data::paths::{self, parse_path};
use crate::data::rdf::{self, DataMeta};
use crate::data::tree::DataTree;
use crate::error::TalkError;
use crate::rdf::RdfStore;
use crate::runtime::{
    DataApplyResult, DataBatchItem, DataNode, DataNodeKind, DataPath, DataSnapshot, DataStore,
    DataValue,
};

/// Limits and allowed roots for the semantic data service.
#[derive(Debug, Clone)]
pub struct DataSettings {
    pub max_items: usize,
    pub max_value_bytes: usize,
    pub max_batch_bytes: usize,
    pub allowed_roots: Vec<String>,
}

impl Default for DataSettings {
    fn default() -> Self {
        Self {
            max_items: 64,
            max_value_bytes: 32_768,
            max_batch_bytes: 262_144,
            allowed_roots: KNOWN_DATA_ROOTS.iter().map(|root| (*root).into()).collect(),
        }
    }
}

impl From<&DataConfig> for DataSettings {
    fn from(config: &DataConfig) -> Self {
        Self {
            max_items: config.max_items,
            max_value_bytes: config.max_value_bytes,
            max_batch_bytes: config.max_batch_bytes,
            allowed_roots: config.allowed_roots.clone(),
        }
    }
}

#[derive(Debug, Clone)]
struct IndexState {
    tree: DataTree,
    meta: DataMeta,
}

/// Semantic data tree service backed by the dedicated Talk data graph.
pub struct DataService {
    rdf: Arc<RdfStore>,
    settings: DataSettings,
    index: Mutex<IndexState>,
}

impl DataService {
    /// Open or bootstrap the data tree under one RDF store.
    pub fn open(
        rdf: Arc<RdfStore>,
        settings: DataSettings,
        prompt_text: Option<&str>,
    ) -> Result<Self, TalkError> {
        let guard = rdf.lock()?;
        let (tree, meta) = rdf::load(&rdf)?;
        let (tree, meta) = match bootstrap::run_if_needed(&rdf, &tree, &meta, prompt_text)? {
            Some((new_tree, new_meta)) => (new_tree, new_meta),
            None => (tree, meta),
        };
        drop(guard);
        Ok(Self {
            rdf,
            settings,
            index: Mutex::new(IndexState { tree, meta }),
        })
    }

    fn lock_index(&self) -> Result<std::sync::MutexGuard<'_, IndexState>, TalkError> {
        self.index
            .lock()
            .map_err(|_| TalkError::Data("data index lock is poisoned".into()))
    }

    /// Reload the tree from RDF whenever it differs from the in-memory index.
    fn sync_locked(
        &self,
        state: &mut IndexState,
    ) -> Result<(), TalkError> {
        let (tree, meta) = rdf::load(&self.rdf)?;
        if tree != state.tree || meta != state.meta {
            *state = IndexState { tree, meta };
        }
        Ok(())
    }

    fn apply_locked(
        &self,
        state: &mut IndexState,
        items: &[DataBatchItem],
    ) -> Result<DataApplyResult, TalkError> {
        self.sync_locked(state)?;
        let old_revision = state.meta.revision;
        if items.is_empty() {
            return Ok(failure(
                old_revision,
                None,
                None,
                "items must contain at least one operation",
            ));
        }
        if items.len() > self.settings.max_items {
            return Ok(failure(
                old_revision,
                None,
                None,
                format!(
                    "too many items: {} (limit {})",
                    items.len(),
                    self.settings.max_items
                ),
            ));
        }

        let new_revision = old_revision.saturating_add(1);
        let old_tree = state.tree.clone();
        let mut working = old_tree.clone();
        let mut total_value_bytes = 0usize;

        for (index, item) in items.iter().enumerate() {
            let (op, raw_path, value) = match item {
                DataBatchItem::Set { key, value } => ("set", key.as_str(), Some(value.as_str())),
                DataBatchItem::Delete { key } => ("delete", key.as_str(), None),
            };
            let parsed = match parse_path(raw_path) {
                Ok(parsed) => parsed,
                Err(error) => {
                    return Ok(failure(
                        old_revision,
                        Some(index),
                        Some(raw_path.to_string()),
                        error,
                    ));
                }
            };
            let path = parsed.path.as_str();
            if paths::is_protected_path(path) {
                return Ok(failure(
                    old_revision,
                    Some(index),
                    Some(raw_path.to_string()),
                    format!("Protected path: `{raw_path}` is read-only"),
                ));
            }
            if !paths::root_is_allowed(path, &self.settings.allowed_roots) {
                return Ok(failure(
                    old_revision,
                    Some(index),
                    Some(raw_path.to_string()),
                    format!("Root is not allowed: `{}`", parsed.root()),
                ));
            }
            match value {
                Some(value) => {
                    if value.len() > self.settings.max_value_bytes {
                        return Ok(failure(
                            old_revision,
                            Some(index),
                            Some(raw_path.to_string()),
                            format!(
                                "value exceeds {} bytes ({} bytes)",
                                self.settings.max_value_bytes,
                                value.len()
                            ),
                        ));
                    }
                    total_value_bytes = total_value_bytes.saturating_add(value.len());
                    if total_value_bytes > self.settings.max_batch_bytes {
                        return Ok(failure(
                            old_revision,
                            Some(index),
                            Some(raw_path.to_string()),
                            format!(
                                "batch value text exceeds {} bytes",
                                self.settings.max_batch_bytes
                            ),
                        ));
                    }
                    let normalized = match paths::validate_value(path, value) {
                        Ok(value) => value,
                        Err(error) => {
                            return Ok(failure(
                                old_revision,
                                Some(index),
                                Some(raw_path.to_string()),
                                error,
                            ));
                        }
                    };
                    if let Err(error) = working.apply_set(path, &normalized, new_revision) {
                        return Ok(failure(
                            old_revision,
                            Some(index),
                            Some(raw_path.to_string()),
                            error,
                        ));
                    }
                }
                None => {
                    if op != "delete" {
                        return Ok(failure(
                            old_revision,
                            Some(index),
                            Some(raw_path.to_string()),
                            "value is required for set",
                        ));
                    }
                    if let Err(error) = working.apply_delete(path) {
                        return Ok(failure(
                            old_revision,
                            Some(index),
                            Some(raw_path.to_string()),
                            error,
                        ));
                    }
                }
            }
        }

        let new_meta = DataMeta {
            revision: new_revision,
            schema_version: state.meta.schema_version.clone(),
            bootstrap_version: state.meta.bootstrap_version.clone(),
        };
        let (deletes, inserts) =
            rdf::plan_quads(&self.rdf, &old_tree, &working, &state.meta, &new_meta)?;
        self.rdf
            .apply_quads_transactional_locked(&deletes, &inserts)?;
        state.tree = working;
        state.meta = new_meta;
        Ok(DataApplyResult {
            revision: new_revision,
            ok: true,
            failed_index: None,
            path: None,
            error: None,
        })
    }
}

fn failure(
    revision: u64,
    failed_index: Option<usize>,
    path: Option<String>,
    error: impl Into<String>,
) -> DataApplyResult {
    DataApplyResult {
        revision,
        ok: false,
        failed_index,
        path,
        error: Some(error.into()),
    }
}

impl DataStore for DataService {
    fn revision(&self) -> u64 {
        let Ok(_guard) = self.rdf.lock() else {
            return self.index.lock().map(|state| state.meta.revision).unwrap_or(0);
        };
        let Ok(mut state) = self.lock_index() else {
            return 0;
        };
        if self.sync_locked(&mut state).is_err() {
            return state.meta.revision;
        }
        state.meta.revision
    }

    fn snapshot(&self) -> Result<DataSnapshot, TalkError> {
        let _guard = self.rdf.lock()?;
        let mut state = self.lock_index()?;
        self.sync_locked(&mut state)?;
        let mut nodes = Vec::new();
        let mut values = Vec::new();
        for (path, node) in state.tree.nodes() {
            if path.is_empty() {
                continue;
            }
            nodes.push(DataNode {
                path: DataPath::new(path.clone()),
                kind: node.kind,
                description: node.description.clone(),
            });
            if node.kind == DataNodeKind::Value {
                values.push(DataValue {
                    path: DataPath::new(path.clone()),
                    value: node.value.clone().unwrap_or_default(),
                    revision: node.revision,
                });
            }
        }
        Ok(DataSnapshot {
            revision: state.meta.revision,
            nodes,
            values,
        })
    }

    fn get(&self, path: &DataPath) -> Result<Option<DataValue>, TalkError> {
        let parsed = parse_path(path.as_str()).map_err(TalkError::Data)?;
        let _guard = self.rdf.lock()?;
        let mut state = self.lock_index()?;
        self.sync_locked(&mut state)?;
        Ok(state.tree.get(&parsed.path).and_then(|node| {
            node.is_value().then(|| DataValue {
                path: DataPath::new(parsed.path.clone()),
                value: node.value.clone().unwrap_or_default(),
                revision: node.revision,
            })
        }))
    }

    fn apply(&self, items: &[DataBatchItem]) -> Result<DataApplyResult, TalkError> {
        let _guard = self.rdf.lock()?;
        let mut state = self.lock_index()?;
        self.apply_locked(&mut state, items)
    }
}

/// Snapshot helper useful to build maps in tests and tools.
#[must_use]
pub fn values_by_path(snapshot: &DataSnapshot) -> BTreeMap<String, String> {
    snapshot
        .values
        .iter()
        .map(|value| (value.path.as_str().to_string(), value.value.clone()))
        .collect()
}

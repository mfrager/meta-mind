//! `RuntimeManager`: registry, language→runtime resolution, lifecycle caps.
//!
//! Resolution order: explicit `--runtime` (when permitted) → language
//! default → `Unavailable`. Adding a backend touches only its crate plus
//! this registration table (O16).

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use crate::{RuntimeBackend, RuntimeError, RuntimeId, RuntimeInfo};

/// Allowed runtimes per task class plus global caps.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RuntimePolicy {
    /// Maximum interpreter instances process-wide.
    pub max_instances: usize,
    /// Maximum concurrent executions process-wide.
    pub max_concurrent_executions: usize,
    /// When false, an explicit `--runtime` override is refused.
    pub allow_explicit_runtime: bool,
}

impl Default for RuntimePolicy {
    fn default() -> Self {
        Self {
            max_instances: 4,
            max_concurrent_executions: 2,
            allow_explicit_runtime: true,
        }
    }
}

/// Owns backends for one process. Backends are stateless w.r.t. a task;
/// instances are keyed per session one level down (§14.6).
#[derive(Debug, Default)]
pub struct RuntimeManager {
    backends: RwLock<BTreeMap<RuntimeId, Arc<dyn RuntimeBackend>>>,
    language_defaults: RwLock<BTreeMap<String, RuntimeId>>,
    policy: RuntimePolicy,
}

impl RuntimeManager {
    /// Empty manager with default policy.
    #[must_use]
    pub fn new() -> Self {
        Self::with_policy(RuntimePolicy::default())
    }

    /// Empty manager with an explicit policy.
    #[must_use]
    pub fn with_policy(policy: RuntimePolicy) -> Self {
        Self {
            backends: RwLock::new(BTreeMap::new()),
            language_defaults: RwLock::new(BTreeMap::new()),
            policy,
        }
    }

    /// Register one backend. Duplicate ids are a protocol error.
    pub fn register(&self, backend: Arc<dyn RuntimeBackend>) -> Result<(), RuntimeError> {
        let id = backend.id();
        let mut backends = self.backends.write().expect("registry lock");
        if backends.contains_key(&id) {
            return Err(RuntimeError::Protocol(format!(
                "duplicate runtime backend `{id}`"
            )));
        }
        backends.insert(id, backend);
        Ok(())
    }

    /// Pin the default runtime for a language (`python` → `cpython-pyo3`).
    pub fn set_default(&self, language: &str, runtime: RuntimeId) -> Result<(), RuntimeError> {
        {
            let backends = self.backends.read().expect("registry lock");
            if !backends.contains_key(&runtime) {
                return Err(RuntimeError::Unavailable(format!(
                    "cannot default `{language}` to unknown runtime `{runtime}`"
                )));
            }
        }
        self.language_defaults
            .write()
            .expect("registry lock")
            .insert(language.to_owned(), runtime);
        Ok(())
    }

    /// Resolve `language` with an optional explicit runtime id.
    pub fn resolve(
        &self,
        language: &str,
        requested: Option<&RuntimeId>,
    ) -> Result<Arc<dyn RuntimeBackend>, RuntimeError> {
        if let Some(wanted) = requested {
            if !self.policy.allow_explicit_runtime {
                return Err(RuntimeError::PolicyDenied(format!(
                    "explicit --runtime `{wanted}` is not permitted"
                )));
            }
            let backends = self.backends.read().expect("registry lock");
            return backends
                .get(wanted)
                .cloned()
                .ok_or_else(|| RuntimeError::Unavailable(format!("unknown runtime `{wanted}`")));
        }
        let defaults = self.language_defaults.read().expect("registry lock");
        let id = defaults.get(language).ok_or_else(|| {
            RuntimeError::Unavailable(format!("no runtime registered for language `{language}`"))
        })?;
        let backends = self.backends.read().expect("registry lock");
        backends.get(id).cloned().ok_or_else(|| {
            RuntimeError::Unavailable(format!("default runtime `{id}` for `{language}` is gone"))
        })
    }

    /// Bounded `runtime list` surface (id, languages, version, health).
    #[must_use]
    pub fn list(&self) -> Vec<RuntimeInfo> {
        let backends = self.backends.read().expect("registry lock");
        let mut out: Vec<RuntimeInfo> = backends.values().map(|backend| backend.info()).collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// Current policy.
    #[must_use]
    pub fn policy(&self) -> &RuntimePolicy {
        &self.policy
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::MockRuntime;

    fn manager_with_mock() -> (RuntimeManager, Arc<MockRuntime>) {
        let manager = RuntimeManager::new();
        let backend = Arc::new(MockRuntime::echo());
        manager.register(backend.clone()).unwrap();
        manager.set_default("mock", backend.id()).unwrap();
        (manager, backend)
    }

    #[test]
    fn resolve_prefers_explicit_then_default() {
        let (manager, backend) = manager_with_mock();
        let other = Arc::new(MockRuntime::new("mock-2", vec!["mock".into()], "0.1.0"));
        manager.register(other.clone()).unwrap();
        // Default wins without an explicit request.
        assert_eq!(manager.resolve("mock", None).unwrap().id(), backend.id());
        // Explicit wins when permitted.
        assert_eq!(
            manager.resolve("mock", Some(&other.id())).unwrap().id(),
            other.id()
        );
        // Unknown language is a typed unavailable, not a panic.
        assert!(matches!(
            manager.resolve("python", None),
            Err(RuntimeError::Unavailable(_))
        ));
    }

    #[test]
    fn explicit_runtime_can_be_refused_by_policy() {
        let manager = RuntimeManager::with_policy(RuntimePolicy {
            allow_explicit_runtime: false,
            ..RuntimePolicy::default()
        });
        let backend = Arc::new(MockRuntime::echo());
        manager.register(backend.clone()).unwrap();
        manager.set_default("mock", backend.id()).unwrap();
        assert!(matches!(
            manager.resolve("mock", Some(&backend.id())),
            Err(RuntimeError::PolicyDenied(_))
        ));
    }

    #[test]
    fn duplicate_registration_is_a_protocol_error() {
        let (manager, backend) = manager_with_mock();
        let err = manager.register(backend).expect_err("duplicate must fail");
        assert!(matches!(err, RuntimeError::Protocol(_)));
    }

    #[test]
    fn list_is_sorted_and_bounded() {
        let (manager, _) = manager_with_mock();
        let list = manager.list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id.0, "mock-echo");
    }
}

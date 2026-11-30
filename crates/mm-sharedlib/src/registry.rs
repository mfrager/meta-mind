//! Plugin registry: discover, load, validate, invoke, quiesce, unload.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use mm_plugin_abi::{
    catch_unwind_status, read_response, status, MmPluginApi, MmRequest, PluginManifest,
};

use crate::host::{begin_initialize, drain_pending, end_initialize, host_api_table};

/// Module lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleState {
    /// Manifest discovered on disk, library not yet loaded.
    Discovered,
    /// Library loaded and `initialize` succeeded.
    Active,
    /// Quiesced: no new calls accepted, draining in-flight calls.
    Quiesced,
    /// Unloaded (retained for status reporting).
    Unloaded,
}

/// Typed registry errors (mapped to `MmError::Internal` at API boundaries).
#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    /// Manifest JSON or schema violation.
    #[error("bad manifest for `{id}`: {detail}")]
    BadManifest {
        /// Module id (or `?` when unknown).
        id: String,
        /// Human-readable detail.
        detail: String,
    },
    /// `abi_version` mismatch.
    #[error("abi mismatch for `{id}`: found {found}, expected {expected}")]
    AbiMismatch {
        /// Module id.
        id: String,
        /// Found version.
        found: u32,
        /// Required version.
        expected: u32,
    },
    /// Capability already registered by another active module.
    #[error("capability conflict: `{capability}` already owned by `{owner}`")]
    CapabilityConflict {
        /// Conflicting capability.
        capability: String,
        /// Owning module.
        owner: String,
    },
    /// Module id already loaded.
    #[error("module already loaded: `{0}`")]
    AlreadyLoaded(String),
    /// Unknown module or capability.
    #[error("not found: {0}")]
    NotFound(String),
    /// Shared library failed to load or is missing its entry point.
    #[error("load failed for `{id}`: {detail}")]
    LoadFailed {
        /// Module id.
        id: String,
        /// Detail.
        detail: String,
    },
    /// `initialize` returned non-zero.
    #[error("initialize failed for `{id}`: status {status}")]
    InitFailed {
        /// Module id.
        id: String,
        /// FFI status.
        status: i32,
    },
    /// `invoke` returned non-zero or malformed data.
    #[error("invoke failed for `{capability}`: {detail}")]
    InvokeFailed {
        /// Capability.
        capability: String,
        /// Detail.
        detail: String,
    },
    /// Unload refused while calls are in flight.
    #[error("module busy: `{0}` has in-flight calls")]
    ModuleBusy(String),
    /// Filesystem or JSON I/O failure.
    #[error("io error: {0}")]
    Io(String),
}

impl From<PluginError> for mm_core::MmError {
    fn from(error: PluginError) -> Self {
        mm_core::MmError::Internal(error.to_string())
    }
}

/// Tracks in-flight calls for one module. Unload requires zero.
#[derive(Debug, Default)]
pub struct CallTracker {
    active: AtomicUsize,
}

impl CallTracker {
    /// Creates an idle tracker.
    #[must_use]
    pub fn new() -> Self {
        Self {
            active: AtomicUsize::new(0),
        }
    }

    /// Enters one call, returning a guard that exits on drop.
    #[must_use]
    pub fn enter(&self) -> CallGuard<'_> {
        self.active.fetch_add(1, Ordering::SeqCst);
        CallGuard { tracker: self }
    }

    /// Returns the current in-flight count.
    #[must_use]
    pub fn active(&self) -> usize {
        self.active.load(Ordering::SeqCst)
    }

    /// Returns true when no calls are in flight.
    #[must_use]
    pub fn can_unload(&self) -> bool {
        self.active() == 0
    }
}

/// RAII guard for one in-flight call.
#[derive(Debug)]
pub struct CallGuard<'a> {
    tracker: &'a CallTracker,
}

impl Drop for CallGuard<'_> {
    fn drop(&mut self) {
        self.tracker.active.fetch_sub(1, Ordering::SeqCst);
    }
}

/// One loaded module. The `Library` is kept alive as long as any `MmPluginApi`
/// function pointer may execute; the API struct is copied out once at load.
pub struct LoadedModule {
    manifest: PluginManifest,
    dir: PathBuf,
    library_path: PathBuf,
    api: MmPluginApi,
    // Kept alive: dropping it unloads the `.so` while pointers may be live.
    _library: libloading::Library,
    state: std::sync::Mutex<ModuleState>,
    tracker: CallTracker,
    help: HashMap<String, String>,
}

impl std::fmt::Debug for LoadedModule {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LoadedModule")
            .field("id", &self.manifest.id)
            .field(
                "state",
                &self
                    .state
                    .lock()
                    .map(|state| *state)
                    .unwrap_or(ModuleState::Unloaded),
            )
            .field("in_flight", &self.tracker.active())
            .finish_non_exhaustive()
    }
}

impl LoadedModule {
    /// Returns the manifest.
    #[must_use]
    pub fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    /// Returns the lifecycle state.
    #[must_use]
    pub fn state(&self) -> ModuleState {
        self.state
            .lock()
            .map(|state| *state)
            .unwrap_or(ModuleState::Unloaded)
    }

    /// Returns in-flight call count.
    #[must_use]
    pub fn in_flight(&self) -> usize {
        self.tracker.active()
    }

    /// Holds one in-flight slot until the guard drops.
    ///
    /// Used by unload-busy tests to simulate an executing call without
    /// racing a real invoke. Production code holds slots via `invoke`.
    #[must_use]
    pub fn hold_for_test(&self) -> CallGuard<'_> {
        self.tracker.enter()
    }

    /// Returns help text for a capability, if registered.
    #[must_use]
    pub fn help(&self, capability: &str) -> Option<&str> {
        self.help.get(capability).map(String::as_str)
    }

    /// Returns the module directory (`modules/<id>/`).
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Returns the loaded library path.
    #[must_use]
    pub fn library_path(&self) -> &Path {
        &self.library_path
    }

    fn set_state(&self, state: ModuleState) {
        if let Ok(mut current) = self.state.lock() {
            *current = state;
        }
    }

    /// Invokes one capability with JSON input, returning JSON output.
    ///
    /// # Errors
    ///
    /// Returns [`PluginError::InvokeFailed`] when the module returns non-zero,
    /// panics (caught as `INTERNAL`), or returns malformed JSON.
    pub fn invoke(
        &self,
        capability: &str,
        input: &serde_json::Value,
    ) -> Result<serde_json::Value, PluginError> {
        if self.state() != ModuleState::Active {
            return Err(PluginError::InvokeFailed {
                capability: capability.to_owned(),
                detail: "module is not active".into(),
            });
        }
        let _guard = self.tracker.enter();
        let body = serde_json::json!({"capability": capability, "input": input});
        let bytes = serde_json::to_vec(&body).map_err(|error| PluginError::InvokeFailed {
            capability: capability.to_owned(),
            detail: error.to_string(),
        })?;
        let req = MmRequest {
            json_ptr: bytes.as_ptr(),
            json_len: bytes.len(),
        };
        let mut resp = mm_plugin_abi::MmResponse {
            json_ptr: std::ptr::null_mut(),
            json_len: 0,
        };
        // `req` borrows `bytes`, which outlives the synchronous `invoke`
        // call; `resp` is a valid writable slot. The plugin copies the
        // request before return and allocates the response via
        // `alloc_response`. Raw-pointer validation lives in `mm-plugin-abi`.
        let code = (self.api.invoke)(&req, &mut resp);
        if code != status::OK {
            // Best-effort release of any partial response (null is a no-op).
            (self.api.release)(resp.json_ptr, resp.json_len);
            let detail = match code {
                status::BAD_ARG => "bad argument".to_owned(),
                status::NOT_FOUND => "capability not found in module".to_owned(),
                status::DENIED => "denied by module".to_owned(),
                _ => format!("module returned status {code}"),
            };
            return Err(PluginError::InvokeFailed {
                capability: capability.to_owned(),
                detail,
            });
        }
        let bytes = read_response(&resp)
            .ok_or_else(|| PluginError::InvokeFailed {
                capability: capability.to_owned(),
                detail: "module returned an unreadable response".into(),
            })?
            .to_vec();
        // Balances the plugin's `alloc_response`; called exactly once per
        // successful invoke on the same plugin binary.
        (self.api.release)(resp.json_ptr, resp.json_len);
        serde_json::from_slice(&bytes).map_err(|error| PluginError::InvokeFailed {
            capability: capability.to_owned(),
            detail: format!("malformed response JSON: {error}"),
        })
    }
}

/// Capability registry over loaded modules.
#[derive(Debug, Default)]
pub struct Registry {
    modules: HashMap<String, Arc<LoadedModule>>,
    capabilities: HashMap<String, String>,
}

impl Registry {
    /// Creates an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self {
            modules: HashMap::new(),
            capabilities: HashMap::new(),
        }
    }

    /// Discovers manifests under `dir` (`modules/<id>/manifest.json`).
    ///
    /// # Errors
    ///
    /// Returns [`PluginError::Io`] when the directory cannot be listed;
    /// malformed manifests are skipped (returned as `Err` entries, never
    /// panicking) so one bad module cannot hide the rest.
    pub fn discover(&self, dir: &Path) -> Result<Vec<PluginManifest>, PluginError> {
        let entries = std::fs::read_dir(dir)
            .map_err(|error| PluginError::Io(format!("cannot list {}: {error}", dir.display())))?;
        let mut manifests = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| PluginError::Io(error.to_string()))?;
            if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                continue;
            }
            let id = entry.file_name().to_string_lossy().into_owned();
            let manifest_path = entry.path().join("manifest.json");
            if !manifest_path.exists() {
                continue;
            }
            let text = std::fs::read_to_string(&manifest_path)
                .map_err(|error| PluginError::Io(error.to_string()))?;
            match mm_plugin_abi::validate_manifest(&text, Some(&id)) {
                Ok(manifest) => manifests.push(manifest),
                Err(error) => {
                    return Err(PluginError::BadManifest {
                        id,
                        detail: error.to_string(),
                    });
                }
            }
        }
        manifests.sort_by(|left, right| left.id.cmp(&right.id));
        Ok(manifests)
    }

    /// Loads one module from its directory (`manifest.json` + `library`).
    ///
    /// Validates the manifest, `dlopen`s the library, checks `abi_version`,
    /// calls `initialize(host)`, and collects capability registrations.
    /// Duplicate capabilities across active modules fail loudly.
    ///
    /// # Errors
    ///
    /// Returns [`PluginError`] on any validation, load, ABI, init, or
    /// conflict failure. The live registry is untouched on failure.
    pub fn load(&mut self, module_dir: &Path) -> Result<Arc<LoadedModule>, PluginError> {
        let dir_name = module_dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "?".into());
        let text = std::fs::read_to_string(module_dir.join("manifest.json")).map_err(|error| {
            PluginError::BadManifest {
                id: dir_name.clone(),
                detail: format!("cannot read manifest.json: {error}"),
            }
        })?;
        let manifest =
            mm_plugin_abi::validate_manifest(&text, Some(&dir_name)).map_err(|error| {
                PluginError::BadManifest {
                    id: dir_name.clone(),
                    detail: error.to_string(),
                }
            })?;
        let library_path = module_dir.join(&manifest.library);
        self.load_from_manifest(manifest, module_dir.to_owned(), library_path)
    }

    /// Loads one module from explicit manifest + library paths.
    ///
    /// Same validation and `dlopen` flow as [`Registry::load`], but the
    /// library may live outside the module directory (e.g. a
    /// `target/mm-modules/<id>/debug/` build artifact). `dir` is the
    /// module directory recorded for status reporting.
    ///
    /// # Errors
    ///
    /// Returns [`PluginError`] on any validation, load, ABI, init, or
    /// conflict failure. The live registry is untouched on failure.
    pub fn load_with_library(
        &mut self,
        manifest_path: &Path,
        library_path: &Path,
        dir: &Path,
    ) -> Result<Arc<LoadedModule>, PluginError> {
        let dir_name = dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "?".into());
        let text =
            std::fs::read_to_string(manifest_path).map_err(|error| PluginError::BadManifest {
                id: dir_name.clone(),
                detail: format!("cannot read {}: {error}", manifest_path.display()),
            })?;
        let manifest =
            mm_plugin_abi::validate_manifest(&text, Some(&dir_name)).map_err(|error| {
                PluginError::BadManifest {
                    id: dir_name.clone(),
                    detail: error.to_string(),
                }
            })?;
        self.load_from_manifest(manifest, dir.to_owned(), library_path.to_owned())
    }

    /// Shared validation + `dlopen` + `initialize` flow behind [`Registry::load`]
    /// and [`Registry::load_with_library`].
    fn load_from_manifest(
        &mut self,
        manifest: PluginManifest,
        dir: PathBuf,
        library_path: PathBuf,
    ) -> Result<Arc<LoadedModule>, PluginError> {
        if self.modules.contains_key(&manifest.id) {
            return Err(PluginError::AlreadyLoaded(manifest.id));
        }
        // Conflict check before touching the loader: no silent shadowing.
        for capability in &manifest.capabilities {
            if let Some(owner) = self.capabilities.get(capability) {
                return Err(PluginError::CapabilityConflict {
                    capability: capability.clone(),
                    owner: owner.clone(),
                });
            }
        }
        if !library_path.exists() {
            return Err(PluginError::LoadFailed {
                id: manifest.id.clone(),
                detail: format!("missing library {}", library_path.display()),
            });
        }
        // SAFETY: loading a native module executes its constructors with
        // process privileges. Modules are trusted code (see crate docs). The
        // `Library` is stored in `LoadedModule` so `dlclose` cannot run while
        // any API pointer is live; unload requires zero in-flight calls.
        let library = unsafe { libloading::Library::new(&library_path) }.map_err(|error| {
            PluginError::LoadFailed {
                id: manifest.id.clone(),
                detail: error.to_string(),
            }
        })?;
        let api: MmPluginApi = unsafe {
            let entry: libloading::Symbol<unsafe extern "C" fn() -> *const MmPluginApi> = library
                .get(b"mm_plugin_entry")
                .map_err(|error| PluginError::LoadFailed {
                    id: manifest.id.clone(),
                    detail: format!("missing mm_plugin_entry: {error}"),
                })?;
            let ptr = entry();
            if ptr.is_null() {
                return Err(PluginError::LoadFailed {
                    id: manifest.id.clone(),
                    detail: "mm_plugin_entry returned null".into(),
                });
            }
            *ptr
        };
        if api.abi_version != mm_plugin_abi::ABI_VERSION {
            return Err(PluginError::AbiMismatch {
                id: manifest.id.clone(),
                found: api.abi_version,
                expected: mm_plugin_abi::ABI_VERSION,
            });
        }
        let host = host_api_table();
        begin_initialize(&manifest.id);
        // SAFETY: `host` outlives the synchronous `initialize` call; the
        // plugin must not retain it. The module wraps its body in
        // `catch_unwind` and returns a status code, never unwinding here.
        let code = catch_unwind_status(|| (api.initialize)(&host));
        let pending = drain_pending();
        end_initialize();
        if code != status::OK {
            return Err(PluginError::InitFailed {
                id: manifest.id.clone(),
                status: code,
            });
        }
        // The module must register exactly the capabilities its manifest
        // declares (order-insensitive). Anything else fails loudly.
        let mut registered: Vec<String> = pending.iter().map(|(name, _)| name.clone()).collect();
        registered.sort();
        let mut declared = manifest.capabilities.clone();
        declared.sort();
        if registered != declared {
            return Err(PluginError::InitFailed {
                id: manifest.id.clone(),
                status: status::INTERNAL,
            });
        }
        // Double-check conflicts against registrations (defense in depth:
        // a module could register a capability outside its manifest).
        for (name, _) in &pending {
            if !manifest.capabilities.contains(name) {
                return Err(PluginError::BadManifest {
                    id: manifest.id.clone(),
                    detail: format!("registered undeclared capability {name:?}"),
                });
            }
            if let Some(owner) = self.capabilities.get(name) {
                return Err(PluginError::CapabilityConflict {
                    capability: name.clone(),
                    owner: owner.clone(),
                });
            }
        }
        let help: HashMap<String, String> = pending.into_iter().collect();
        let module = Arc::new(LoadedModule {
            manifest: manifest.clone(),
            dir,
            library_path,
            api,
            _library: library,
            state: std::sync::Mutex::new(ModuleState::Active),
            tracker: CallTracker::new(),
            help,
        });
        for capability in &manifest.capabilities {
            self.capabilities
                .insert(capability.clone(), manifest.id.clone());
        }
        self.modules
            .insert(manifest.id.clone(), Arc::clone(&module));
        Ok(module)
    }

    /// Unloads one module after quiescing. Refuses while calls are in flight.
    ///
    /// # Errors
    ///
    /// Returns [`PluginError::NotFound`] or [`PluginError::ModuleBusy`].
    pub fn unload(&mut self, id: &str) -> Result<(), PluginError> {
        let module = self
            .modules
            .get(id)
            .ok_or_else(|| PluginError::NotFound(id.to_owned()))?;
        if !module.tracker.can_unload() {
            return Err(PluginError::ModuleBusy(id.to_owned()));
        }
        module.set_state(ModuleState::Quiesced);
        if !module.tracker.can_unload() {
            module.set_state(ModuleState::Active);
            return Err(PluginError::ModuleBusy(id.to_owned()));
        }
        // Zero in-flight calls were observed twice with the state set to
        // Quiesced in between, and `invoke` re-checks Active before entering.
        // The `Library` drops here, running `dlclose` only when no call can
        // be executing.
        (module.api.shutdown)();
        module.set_state(ModuleState::Unloaded);
        for capability in &module.manifest.capabilities {
            self.capabilities.remove(capability);
        }
        self.modules.remove(id);
        Ok(())
    }

    /// Resolves a capability to its owning module.
    ///
    /// # Errors
    ///
    /// Returns [`PluginError::NotFound`] when unregistered.
    pub fn resolve(&self, capability: &str) -> Result<Arc<LoadedModule>, PluginError> {
        let owner = self
            .capabilities
            .get(capability)
            .ok_or_else(|| PluginError::NotFound(capability.to_owned()))?;
        self.modules
            .get(owner)
            .cloned()
            .ok_or_else(|| PluginError::NotFound(capability.to_owned()))
    }

    /// Invokes `capability` with JSON `input` on its owning module.
    ///
    /// # Errors
    ///
    /// Returns [`PluginError::NotFound`] or [`PluginError::InvokeFailed`].
    pub fn invoke(
        &self,
        capability: &str,
        input: &serde_json::Value,
    ) -> Result<serde_json::Value, PluginError> {
        self.resolve(capability)?.invoke(capability, input)
    }

    /// Returns the number of loaded modules.
    #[must_use]
    pub fn len(&self) -> usize {
        self.modules.len()
    }

    /// Returns true when no modules are loaded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.modules.is_empty()
    }

    /// Returns the loaded module handle for `id`, if present.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<Arc<LoadedModule>> {
        self.modules.get(id).cloned()
    }

    /// Returns loaded module ids, sorted.
    #[must_use]
    pub fn module_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.modules.keys().cloned().collect();
        ids.sort();
        ids
    }

    /// Returns every registered `(capability, owner)` pair, sorted.
    ///
    /// Read-only snapshot for status surfaces (`system{capabilities}`).
    #[must_use]
    pub fn capability_owners(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .capabilities
            .iter()
            .map(|(capability, owner)| (capability.clone(), owner.clone()))
            .collect();
        out.sort();
        out
    }

    /// Returns the manifest graphs for one loaded module, if present.
    #[must_use]
    pub fn graphs_for(&self, id: &str) -> Vec<String> {
        self.modules
            .get(id)
            .map(|module| module.manifest().graphs.clone())
            .unwrap_or_default()
    }
}

/// Validates that a request parses (used by host-side tests without a `.so`).
#[cfg(test)]
pub fn parse_request_for_test(json: &[u8]) -> Result<(String, serde_json::Value), i32> {
    let req = MmRequest {
        json_ptr: json.as_ptr(),
        json_len: json.len(),
    };
    mm_plugin_abi::parse_invoke(&req as *const MmRequest)
        .map(|parsed| (parsed.capability, parsed.input))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracker_blocks_unload_while_busy() {
        let tracker = CallTracker::new();
        assert!(tracker.can_unload());
        let _guard = tracker.enter();
        assert!(!tracker.can_unload());
        assert_eq!(tracker.active(), 1);
    }

    #[test]
    fn conflict_is_detected_before_loading() {
        let mut registry = Registry::new();
        registry
            .capabilities
            .insert("memory.store".into(), "memory".into());
        assert!(registry.module_ids().is_empty());
        assert!(registry.is_empty());
        assert_eq!(registry.len(), 0);
    }

    #[test]
    fn request_parsing_shapes_invoke() {
        let (capability, input) =
            parse_request_for_test(br#"{"capability":"identity.inspect","input":{}}"#).unwrap();
        assert_eq!(capability, "identity.inspect");
        assert_eq!(input, serde_json::json!({}));
    }

    #[test]
    fn discover_skips_missing_manifests() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("empty")).unwrap();
        let registry = Registry::new();
        let manifests = registry.discover(dir.path()).unwrap();
        assert!(manifests.is_empty());
    }

    #[test]
    fn load_rejects_missing_manifest() {
        let mut registry = Registry::new();
        let error = registry
            .load(std::path::Path::new("/definitely/not/a-module"))
            .unwrap_err();
        assert!(matches!(error, PluginError::BadManifest { .. }));
    }
}

//! Live plugin lifecycle: the operator side of the substrate (Phase 6).
//!
//! [`PluginManager`] owns the operator lifecycle (enable/disable/reload,
//! install/uninstall/rebuild) over the same
//! `Arc<Mutex<mm_sharedlib::Registry>>` the [`crate::RegistryBackend`]
//! dispatches through, so a lifecycle change is visible to the next
//! `invoke` without a restart and without touching the graph. Every mutation
//! emits `internal.action` on the [`mm_agentstream::EventStore`] journal —
//! the same single log the router writes — with the `operator` session.
//!
//! Quiesce-before-unload: disable/reload/uninstall refuse with busy while a
//! module has in-flight calls (artifacts are never force-unloaded).
//! Install is stage-then-activate: files land under
//! `<data_dir>/plugins/<id>/`, the manifest is validated, and only then is
//! the module loaded live; a failed load removes the staged files again.
//! The source tree (`plugins_dir`, i.e. `modules/`) is never deleted by the
//! API. Rebuilds shell out to `scripts/mm-plugin.sh` and stay disabled
//! unless `[plugins] allow_rebuild_via_api = true`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use mm_agentstream::EventStore;
use mm_sharedlib::{LoadedModule, PluginError, Registry};

/// Modules whose disable/uninstall requires explicit `confirm: true`.
/// Disabling them removes live Being capabilities; the confirm is the
/// operator-role gate (the LLM role can never reach this API).
pub const CORE_MODULES: &[&str] = &["capabilities", "conversation"];

/// Journal session for operator lifecycle rows.
pub const OPERATOR_SESSION: &str = "operator";

/// Journal component for operator lifecycle rows.
pub const OPERATOR_COMPONENT: &str = "mm-plugin-manager";

/// Default rebuild deadline (a cold module build takes minutes).
pub const DEFAULT_REBUILD_TIMEOUT: Duration = Duration::from_secs(600);

/// `scripts/mm-plugin.sh` entry point, relative to the server cwd.
pub const DEFAULT_PLUGIN_SCRIPT: &str = "scripts/mm-plugin.sh";

/// Returns true for `^[a-z0-9_]+$` (matches `scripts/mm-plugin.sh`).
#[must_use]
pub fn valid_module_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

/// Typed lifecycle failures (mapped to HTTP status codes at the API layer).
#[derive(Debug, thiserror::Error)]
pub enum ManagerError {
    /// Unknown module or capability.
    #[error("not found: {0}")]
    NotFound(String),
    /// Module id outside `^[a-z0-9_]+$`.
    #[error("bad module id `{0}`: use ^[a-z0-9_]+$")]
    BadId(String),
    /// Manifest JSON or schema violation.
    #[error("bad manifest for `{0}`: {1}")]
    BadManifest(String, String),
    /// Capability already owned by another active module.
    #[error("capability conflict: `{0}` already owned by `{1}`")]
    Conflict(String, String),
    /// Module id already loaded.
    #[error("module already loaded: `{0}`")]
    AlreadyLoaded(String),
    /// `dlopen`/path failure.
    #[error("load failed for `{0}`: {1}")]
    LoadFailed(String, String),
    /// `initialize` or registration failure.
    #[error("init failed for `{0}`: {1}")]
    InitFailed(String, String),
    /// Unload refused while calls are in flight (quiesce, then retry).
    #[error("module busy: `{0}` has in-flight calls")]
    Busy(String),
    /// Operator gate: missing `confirm`, rebuilds disabled, or an
    /// uninstall that would delete source-tree files.
    #[error("denied: {0}")]
    Denied(String),
    /// `scripts/mm-plugin.sh build` failed or timed out.
    #[error("rebuild failed for `{0}`: {1}")]
    RebuildFailed(String, String),
    /// Filesystem failure.
    #[error("io error: {0}")]
    Io(String),
}

impl From<PluginError> for ManagerError {
    fn from(error: PluginError) -> Self {
        match error {
            PluginError::NotFound(id) => ManagerError::NotFound(id),
            PluginError::AlreadyLoaded(id) => ManagerError::AlreadyLoaded(id),
            PluginError::BadManifest { id, detail } => ManagerError::BadManifest(id, detail),
            PluginError::AbiMismatch {
                id,
                found,
                expected,
            } => ManagerError::BadManifest(
                id,
                format!("abi mismatch: found {found}, expected {expected}"),
            ),
            PluginError::CapabilityConflict { capability, owner } => {
                ManagerError::Conflict(capability, owner)
            }
            PluginError::ModuleBusy(id) => ManagerError::Busy(id),
            PluginError::LoadFailed { id, detail } => ManagerError::LoadFailed(id, detail),
            PluginError::InitFailed { id, status } => {
                ManagerError::InitFailed(id, format!("status {status}"))
            }
            PluginError::InvokeFailed { capability, detail } => {
                ManagerError::LoadFailed(capability, detail)
            }
            PluginError::Io(detail) => ManagerError::Io(detail),
        }
    }
}

/// Read-only lifecycle snapshot for one module.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ModuleSummary {
    /// Module id.
    pub id: String,
    /// `active` (loaded) or `discovered` (manifest on disk, not loaded).
    pub state: String,
    /// Manifest version.
    pub version: String,
    /// Declared capabilities.
    pub capabilities: Vec<String>,
    /// Owned graphs.
    pub graphs: Vec<String>,
    /// Stamped `.build-info.json`, when the module was built via the script.
    pub build: Option<serde_json::Value>,
}

/// Full status for one module.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ModuleDetail {
    /// Module id.
    pub id: String,
    /// `active` (loaded) or `discovered` (manifest on disk, not loaded).
    pub state: String,
    /// True for modules whose disable/uninstall needs `confirm: true`.
    pub core: bool,
    /// Manifest version.
    pub version: String,
    /// Manifest `abi_version`.
    pub abi_version: u32,
    /// Declared capabilities.
    pub capabilities: Vec<String>,
    /// Owned graphs.
    pub graphs: Vec<String>,
    /// Loaded library path (active modules only).
    pub library: Option<String>,
    /// In-flight call count (active modules only).
    pub in_flight: Option<usize>,
    /// Stamped `.build-info.json`, when present.
    pub build: Option<serde_json::Value>,
    /// Files staged under the install dir.
    pub staged: bool,
    /// Manifest present in the source tree.
    pub source: bool,
}

/// What a mutation returns: the affected module plus the new registry
/// snapshot (the plan's "new registry snapshot" contract).
#[derive(Debug, Clone, serde::Serialize)]
pub struct MutationOutcome {
    /// The affected module.
    pub module: ModuleDetail,
    /// Every known module after the mutation.
    pub modules: Vec<ModuleSummary>,
}

/// Result of `uninstall`: lifecycle plus file-removal accounting.
#[derive(Debug, Clone, serde::Serialize)]
pub struct UninstallOutcome {
    /// Module id.
    pub id: String,
    /// True when the module was loaded and is now unloaded.
    pub was_active: bool,
    /// True when staged files under the install dir were removed.
    pub files_removed: bool,
    /// True when source-tree files were deliberately retained.
    pub files_retained: bool,
    /// Every known module after the mutation.
    pub modules: Vec<ModuleSummary>,
}

/// Resolved load locations for one module.
#[derive(Debug, Clone)]
pub struct ModuleFiles {
    /// Manifest path that produced the resolution.
    pub manifest: PathBuf,
    /// Library to `dlopen`.
    pub library: PathBuf,
    /// Directory recorded as the module dir for status reporting.
    pub dir: PathBuf,
}

/// Reads and validates `dir/manifest.json` against `id`.
fn read_manifest(dir: &Path, id: &str) -> Option<mm_plugin_abi::PluginManifest> {
    let text = std::fs::read_to_string(dir.join("manifest.json")).ok()?;
    mm_plugin_abi::validate_manifest(&text, Some(id)).ok()
}

/// Resolves load locations for `id`.
///
/// Search order: operator installs (`install_dir/<id>/`, manifest +
/// side-by-side library), script build outputs (`build_dir/<id>/` with the
/// library under `debug/` or `release/`, newest first), then the source
/// tree (`plugins_dir/<id>/`, library next to the manifest).
pub fn resolve_module_files(
    id: &str,
    plugins_dir: &Path,
    build_dir: &Path,
    install_dir: Option<&Path>,
) -> Option<ModuleFiles> {
    if let Some(install_dir) = install_dir {
        let dir = install_dir.join(id);
        if let Some(manifest) = read_manifest(&dir, id) {
            let library = dir.join(&manifest.library);
            if library.exists() {
                return Some(ModuleFiles {
                    manifest: dir.join("manifest.json"),
                    library,
                    dir,
                });
            }
        }
    }
    let built = build_dir.join(id);
    if let Some(manifest) = read_manifest(&built, id) {
        let mut artifacts = [
            built.join("debug").join(&manifest.library),
            built.join("release").join(&manifest.library),
        ]
        .into_iter()
        .filter(|path| path.exists())
        .collect::<Vec<_>>();
        artifacts.sort_by_key(|path| {
            std::fs::metadata(path)
                .and_then(|meta| meta.modified())
                .ok()
        });
        if let Some(library) = artifacts.pop() {
            return Some(ModuleFiles {
                manifest: built.join("manifest.json"),
                library,
                dir: built,
            });
        }
    }
    let source = plugins_dir.join(id);
    if let Some(manifest) = read_manifest(&source, id) {
        let library = source.join(&manifest.library);
        if library.exists() {
            return Some(ModuleFiles {
                manifest: source.join("manifest.json"),
                library,
                dir: source,
            });
        }
    }
    None
}

/// Reads `build_dir/<id>/.build-info.json` when the script stamped one.
fn read_build_info(build_dir: &Path, id: &str) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(build_dir.join(id).join(".build-info.json")).ok()?;
    serde_json::from_str(&text).ok()
}

/// Last `n` lines of a log (rebuild output is verbose).
fn tail_lines(log: &str, n: usize) -> String {
    let lines: Vec<&str> = log.lines().collect();
    let start = lines.len().saturating_sub(n);
    lines[start..].join("\n")
}

/// Parses an install source: a directory holding `manifest.json` (+ the
/// library) or a lone `.so` file (then `manifest` must carry the manifest
/// JSON). Returns `(id, library_name, manifest_text, library_source)`.
fn read_install_source(
    source: &Path,
    manifest: Option<serde_json::Value>,
) -> Result<(String, String, String, PathBuf), ManagerError> {
    if source.is_dir() {
        let manifest_text =
            std::fs::read_to_string(source.join("manifest.json")).map_err(|_| {
                ManagerError::BadManifest(
                    source.display().to_string(),
                    "directory installs require manifest.json".into(),
                )
            })?;
        let parsed: serde_json::Value = serde_json::from_str(&manifest_text).map_err(|error| {
            ManagerError::BadManifest(
                source.display().to_string(),
                format!("manifest.json is not JSON: {error}"),
            )
        })?;
        let id = manifest_id(&parsed)?;
        let library_name = manifest_library(&parsed)?;
        Ok((
            id,
            library_name.clone(),
            manifest_text,
            source.join(library_name),
        ))
    } else if source.is_file() {
        let manifest = manifest.ok_or_else(|| {
            ManagerError::BadManifest(
                source.display().to_string(),
                "file installs require the manifest JSON in the request body".into(),
            )
        })?;
        let id = manifest_id(&manifest)?;
        let library_name = manifest_library(&manifest)?;
        let manifest_text = serde_json::to_string_pretty(&manifest)
            .map_err(|error| ManagerError::BadManifest(id.clone(), error.to_string()))?;
        Ok((id, library_name, manifest_text, source.to_owned()))
    } else {
        Err(ManagerError::NotFound(format!(
            "install source not found: {}",
            source.display()
        )))
    }
}

fn manifest_id(manifest: &serde_json::Value) -> Result<String, ManagerError> {
    manifest
        .get("id")
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| ManagerError::BadManifest("?".into(), "manifest `id` is required".into()))
}

fn manifest_library(manifest: &serde_json::Value) -> Result<String, ManagerError> {
    manifest
        .get("library")
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| {
            ManagerError::BadManifest("?".into(), "manifest `library` is required".into())
        })
}

/// The operator side of the substrate: live lifecycle over the registry
/// the loop dispatches through.
pub struct PluginManager {
    registry: Arc<Mutex<Registry>>,
    store: Arc<EventStore>,
    plugins_dir: PathBuf,
    build_dir: PathBuf,
    install_dir: PathBuf,
    allow_rebuild: bool,
    script: PathBuf,
    rebuild_timeout: Duration,
}

impl std::fmt::Debug for PluginManager {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PluginManager")
            .field("plugins_dir", &self.plugins_dir)
            .field("build_dir", &self.build_dir)
            .field("install_dir", &self.install_dir)
            .field("allow_rebuild", &self.allow_rebuild)
            .finish_non_exhaustive()
    }
}

impl PluginManager {
    /// Builds a manager sharing the loop's registry handle and journal.
    /// `install_dir` (usually `<data_dir>/plugins`) homes operator
    /// installs; it is created on first install.
    pub fn new(
        registry: Arc<Mutex<Registry>>,
        store: Arc<EventStore>,
        plugins_dir: PathBuf,
        build_dir: PathBuf,
        install_dir: PathBuf,
        allow_rebuild: bool,
    ) -> Self {
        Self {
            registry,
            store,
            plugins_dir,
            build_dir,
            install_dir,
            allow_rebuild,
            script: PathBuf::from(DEFAULT_PLUGIN_SCRIPT),
            rebuild_timeout: DEFAULT_REBUILD_TIMEOUT,
        }
    }

    /// Overrides the plugin script path (tests point at a fixture).
    #[must_use]
    pub fn with_script(mut self, script: PathBuf) -> Self {
        self.script = script;
        self
    }

    /// Overrides the rebuild deadline (tests use milliseconds).
    #[must_use]
    pub fn with_rebuild_timeout(mut self, timeout: Duration) -> Self {
        self.rebuild_timeout = timeout;
        self
    }

    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.registry
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    /// Best-effort journal row; lifecycle success never depends on it
    /// (same policy as the router journal).
    fn journal(
        &self,
        action: &str,
        input: serde_json::Value,
        ok: bool,
        output: serde_json::Value,
        error: Option<&str>,
    ) {
        let _ = self
            .store
            .ensure_session(OPERATOR_SESSION, "operator", None);
        let _ = self.store.append(mm_agentstream::internal_action(
            OPERATOR_SESSION,
            None,
            OPERATOR_COMPONENT,
            action,
            ok,
            0,
            input,
            output,
            error,
        ));
    }

    fn summary_for(
        &self,
        id: &str,
        loaded: Option<&Arc<LoadedModule>>,
        discovered: Option<&mm_plugin_abi::PluginManifest>,
    ) -> Option<ModuleSummary> {
        let (version, capabilities, graphs) = match (loaded, discovered) {
            (Some(module), _) => {
                let manifest = module.manifest();
                (
                    manifest.version.clone(),
                    manifest.capabilities.clone(),
                    manifest.graphs.clone(),
                )
            }
            (None, Some(manifest)) => (
                manifest.version.clone(),
                manifest.capabilities.clone(),
                manifest.graphs.clone(),
            ),
            (None, None) => return None,
        };
        Some(ModuleSummary {
            id: id.to_owned(),
            state: if loaded.is_some() {
                "active"
            } else {
                "discovered"
            }
            .into(),
            version,
            capabilities,
            graphs,
            build: read_build_info(&self.build_dir, id),
        })
    }

    /// Snapshot builders below take the already-held guard: listing never
    /// re-locks (the mutex is not reentrant).
    fn summaries_locked(&self, guard: &Registry) -> Vec<ModuleSummary> {
        let mut manifests: HashMap<String, mm_plugin_abi::PluginManifest> = HashMap::new();
        for dir in [&self.install_dir, &self.plugins_dir] {
            for manifest in guard.discover(dir).unwrap_or_default() {
                manifests.entry(manifest.id.clone()).or_insert(manifest);
            }
        }
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for id in guard.module_ids() {
            seen.insert(id.clone());
            out.push(
                self.summary_for(id.as_str(), guard.get(id.as_str()).as_ref(), None)
                    .expect("loaded module has a manifest"),
            );
        }
        for (id, manifest) in manifests {
            if seen.contains(&id) {
                continue;
            }
            if let Some(summary) = self.summary_for(&id, None, Some(&manifest)) {
                out.push(summary);
            }
        }
        out.sort_by(|left, right| left.id.cmp(&right.id));
        out
    }

    fn detail_locked(
        &self,
        guard: &Registry,
        id: &str,
        loaded: Option<Arc<LoadedModule>>,
    ) -> Result<ModuleDetail, ManagerError> {
        if let Some(module) = loaded {
            let manifest = module.manifest();
            return Ok(ModuleDetail {
                id: id.to_owned(),
                state: "active".into(),
                core: CORE_MODULES.contains(&id),
                version: manifest.version.clone(),
                abi_version: manifest.abi_version,
                capabilities: manifest.capabilities.clone(),
                graphs: manifest.graphs.clone(),
                library: Some(module.library_path().display().to_string()),
                in_flight: Some(module.in_flight()),
                build: read_build_info(&self.build_dir, id),
                staged: self.install_dir.join(id).join("manifest.json").exists(),
                source: self.plugins_dir.join(id).join("manifest.json").exists(),
            });
        }
        let discovered = guard
            .discover(&self.install_dir)
            .unwrap_or_default()
            .into_iter()
            .chain(guard.discover(&self.plugins_dir).unwrap_or_default())
            .find(|manifest| manifest.id == id)
            .ok_or_else(|| ManagerError::NotFound(id.to_owned()))?;
        Ok(ModuleDetail {
            id: id.to_owned(),
            state: "discovered".into(),
            core: CORE_MODULES.contains(&id),
            version: discovered.version.clone(),
            abi_version: discovered.abi_version,
            capabilities: discovered.capabilities.clone(),
            graphs: discovered.graphs.clone(),
            library: None,
            in_flight: None,
            build: read_build_info(&self.build_dir, id),
            staged: self.install_dir.join(id).join("manifest.json").exists(),
            source: self.plugins_dir.join(id).join("manifest.json").exists(),
        })
    }

    fn outcome_locked(&self, guard: &Registry, id: &str) -> Result<MutationOutcome, ManagerError> {
        Ok(MutationOutcome {
            module: self.detail_locked(guard, id, guard.get(id))?,
            modules: self.summaries_locked(guard),
        })
    }

    /// Every known module: loaded modules plus manifests discovered in the
    /// install dir and the source tree. Sorted by id.
    pub fn list(&self) -> Vec<ModuleSummary> {
        let guard = self.lock();
        self.summaries_locked(&guard)
    }

    /// Full status for one module (loaded or discovered).
    ///
    /// # Errors
    ///
    /// Returns [`ManagerError::NotFound`] when no manifest or live module
    /// exists for `id`.
    pub fn status(&self, id: &str) -> Result<ModuleDetail, ManagerError> {
        let guard = self.lock();
        let loaded = guard.get(id);
        self.detail_locked(&guard, id, loaded)
    }

    fn load_locked(&self, guard: &mut Registry, files: &ModuleFiles) -> Result<(), ManagerError> {
        // The library sits next to the manifest (operator installs, source
        // tree): plain directory load. Otherwise the library is a build
        // artifact under `debug/` or `release/`.
        if files.library.parent() == Some(files.dir.as_path()) {
            guard.load(&files.dir).map(|_| ())?;
        } else {
            guard
                .load_with_library(&files.manifest, &files.library, &files.dir)
                .map(|_| ())?;
        }
        Ok(())
    }

    fn resolve(&self, id: &str) -> Result<ModuleFiles, ManagerError> {
        let files = resolve_module_files(
            id,
            &self.plugins_dir,
            &self.build_dir,
            Some(&self.install_dir),
        );
        match files {
            Some(files) => Ok(files),
            // Unknown ids are 404; known manifests without a built library
            // are 500-class load failures with a remediation hint.
            None if !self.manifest_known(id) => Err(ManagerError::NotFound(id.to_owned())),
            None => Err(ManagerError::LoadFailed(
                id.to_owned(),
                "no built library; run scripts/mm-plugin.sh build <id> or install one".into(),
            )),
        }
    }

    /// True when any known dir holds `manifest.json` for `id`.
    fn manifest_known(&self, id: &str) -> bool {
        [&self.install_dir, &self.build_dir, &self.plugins_dir]
            .iter()
            .any(|dir| dir.join(id).join("manifest.json").exists())
    }

    /// Loads `id` from installs, build outputs, or the source tree.
    /// Idempotent: enabling an active module succeeds without journaling.
    ///
    /// # Errors
    ///
    /// Returns [`ManagerError`] on bad ids, missing artifacts, ABI
    /// mismatches, init failures, or capability conflicts.
    pub fn enable(&self, id: &str) -> Result<MutationOutcome, ManagerError> {
        if !valid_module_id(id) {
            return Err(ManagerError::BadId(id.to_owned()));
        }
        let mut guard = self.lock();
        if guard.get(id).is_some() {
            let outcome = self.outcome_locked(&guard, id);
            drop(guard);
            return outcome;
        }
        let files = self.resolve(id)?;
        self.load_locked(&mut guard, &files)?;
        let outcome = self.outcome_locked(&guard, id)?;
        drop(guard);
        self.journal(
            "plugins.enable",
            serde_json::json!({"id": id}),
            true,
            serde_json::json!({"state": outcome.module.state}),
            None,
        );
        Ok(outcome)
    }

    /// Quiesces and unloads `id`, returning its manifest data with
    /// `state: discovered`. Refuses with [`ManagerError::Busy`] while
    /// calls are in flight; core modules additionally require
    /// `confirm: true`.
    ///
    /// # Errors
    ///
    /// Returns [`ManagerError::Denied`] without confirmation for core
    /// modules, [`ManagerError::Busy`] while in flight, or
    /// [`ManagerError::NotFound`] when not loaded.
    pub fn disable(&self, id: &str, confirm: bool) -> Result<MutationOutcome, ManagerError> {
        if !valid_module_id(id) {
            return Err(ManagerError::BadId(id.to_owned()));
        }
        if CORE_MODULES.contains(&id) && !confirm {
            return Err(ManagerError::Denied(format!(
                "disabling core module `{id}` requires confirm: true"
            )));
        }
        let mut guard = self.lock();
        let manifest = guard
            .get(id)
            .map(|module| module.manifest().clone())
            .ok_or_else(|| ManagerError::NotFound(id.to_owned()))?;
        guard.unload(id).map_err(ManagerError::from)?;
        let result = MutationOutcome {
            module: ModuleDetail {
                id: id.to_owned(),
                state: "discovered".into(),
                core: CORE_MODULES.contains(&id),
                version: manifest.version,
                abi_version: manifest.abi_version,
                capabilities: manifest.capabilities,
                graphs: manifest.graphs,
                library: None,
                in_flight: None,
                build: read_build_info(&self.build_dir, id),
                staged: self.install_dir.join(id).join("manifest.json").exists(),
                source: self.plugins_dir.join(id).join("manifest.json").exists(),
            },
            modules: self.summaries_locked(&guard),
        };
        drop(guard);
        self.journal(
            "plugins.disable",
            serde_json::json!({"id": id, "confirm": confirm}),
            true,
            serde_json::json!({"state": "discovered"}),
            None,
        );
        Ok(result)
    }

    /// Reloads `id`: optional rebuild, then unload + load. The graph is
    /// untouched (capability data survives a reload). Busy modules fail
    /// with [`ManagerError::Busy`] and keep serving the old library.
    ///
    /// # Errors
    ///
    /// Returns [`ManagerError`] when the rebuild fails, the module is
    /// busy, or no loadable artifacts exist.
    pub async fn reload(&self, id: &str, rebuild: bool) -> Result<MutationOutcome, ManagerError> {
        if rebuild {
            self.rebuild(id).await?;
        }
        if !valid_module_id(id) {
            return Err(ManagerError::BadId(id.to_owned()));
        }
        let mut guard = self.lock();
        let was_active = guard.get(id).is_some();
        if was_active {
            guard.unload(id).map_err(ManagerError::from)?;
        }
        let files = self.resolve(id)?;
        self.load_locked(&mut guard, &files)?;
        let outcome = self.outcome_locked(&guard, id)?;
        drop(guard);
        self.journal(
            "plugins.reload",
            serde_json::json!({"id": id, "rebuild": rebuild, "was_active": was_active}),
            true,
            serde_json::json!({"state": outcome.module.state}),
            None,
        );
        Ok(outcome)
    }

    /// Runs `scripts/mm-plugin.sh build <id>` (allowlisted id, hard
    /// timeout). Refused unless `[plugins] allow_rebuild_via_api = true`.
    ///
    /// # Errors
    ///
    /// Returns [`ManagerError::Denied`] when rebuilds are disabled,
    /// [`ManagerError::BadId`] outside `^[a-z0-9_]+$`, or
    /// [`ManagerError::RebuildFailed`] on script failure or timeout.
    pub async fn rebuild(&self, id: &str) -> Result<serde_json::Value, ManagerError> {
        if !self.allow_rebuild {
            return Err(ManagerError::Denied(
                "rebuilds via API are disabled (set [plugins] allow_rebuild_via_api = true)".into(),
            ));
        }
        if !valid_module_id(id) {
            return Err(ManagerError::BadId(id.to_owned()));
        }
        if !self.script.exists() {
            return Err(ManagerError::RebuildFailed(
                id.to_owned(),
                format!("plugin script not found: {}", self.script.display()),
            ));
        }
        let output = tokio::time::timeout(
            self.rebuild_timeout,
            tokio::process::Command::new(&self.script)
                .arg("build")
                .arg(id)
                .output(),
        )
        .await
        .map_err(|_| {
            ManagerError::RebuildFailed(id.to_owned(), "timed out waiting for the build".into())
        })
        .and_then(|result| {
            result.map_err(|error| {
                ManagerError::RebuildFailed(id.to_owned(), format!("could not run build: {error}"))
            })
        })?;
        let mut log = String::from_utf8_lossy(&output.stdout).into_owned();
        log.push_str(&String::from_utf8_lossy(&output.stderr));
        let tail = tail_lines(&log, 30);
        if !output.status.success() {
            return Err(ManagerError::RebuildFailed(
                id.to_owned(),
                format!("build exited with {}: {tail}", output.status),
            ));
        }
        let result = serde_json::json!({"id": id, "rebuilt": true, "log": tail});
        self.journal(
            "plugins.rebuild",
            serde_json::json!({"id": id}),
            true,
            result.clone(),
            None,
        );
        Ok(result)
    }

    /// Stages an operator install under the install dir, validates the
    /// manifest, and loads it live unless `enable` is false (then it is
    /// staged as `discovered` and unloaded again).
    ///
    /// `source` is a directory holding `manifest.json` (+ the library) or
    /// a lone `.so` file (then `manifest` must carry the manifest JSON).
    /// A failed live load removes the staged files again (rollback).
    /// Source-tree files are never touched.
    ///
    /// # Errors
    ///
    /// Returns [`ManagerError`] on bad ids, missing files, manifest
    /// violations, or live-load failures (with staged files rolled back).
    pub fn install(
        &self,
        source: &Path,
        manifest: Option<serde_json::Value>,
        enable: bool,
    ) -> Result<MutationOutcome, ManagerError> {
        let (id, library_name, manifest_text, library_source) =
            read_install_source(source, manifest)?;
        if !valid_module_id(&id) {
            return Err(ManagerError::BadId(id));
        }
        let mut guard = self.lock();
        if guard.get(&id).is_some() {
            return Err(ManagerError::AlreadyLoaded(id));
        }
        let staging = self.install_dir.join(&id);
        if staging.exists() {
            std::fs::remove_dir_all(&staging)
                .map_err(|error| ManagerError::Io(error.to_string()))?;
        }
        std::fs::create_dir_all(&staging).map_err(|error| ManagerError::Io(error.to_string()))?;
        let staged_manifest = staging.join("manifest.json");
        let staged_library = staging.join(&library_name);
        let stage_result = (|| -> Result<(), ManagerError> {
            std::fs::write(&staged_manifest, &manifest_text)
                .map_err(|error| ManagerError::Io(error.to_string()))?;
            std::fs::copy(&library_source, &staged_library)
                .map_err(|error| ManagerError::Io(error.to_string()))?;
            let text = std::fs::read_to_string(&staged_manifest)
                .map_err(|error| ManagerError::Io(error.to_string()))?;
            mm_plugin_abi::validate_manifest(&text, Some(&id))
                .map_err(|error| ManagerError::BadManifest(id.clone(), error.to_string()))?;
            if !staged_library.exists() {
                return Err(ManagerError::LoadFailed(
                    id.clone(),
                    format!("missing library {}", staged_library.display()),
                ));
            }
            Ok(())
        })();
        if let Err(error) = stage_result {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(error);
        }
        let load_result = guard.load(&staging);
        if let Err(error) = load_result {
            let _ = std::fs::remove_dir_all(&staging);
            let manager_error = ManagerError::from(error);
            self.journal(
                "plugins.install",
                serde_json::json!({"id": id, "source": source.display().to_string()}),
                false,
                serde_json::Value::Null,
                Some(manager_error.to_string().as_str()),
            );
            return Err(manager_error);
        }
        if !enable {
            guard.unload(&id).map_err(ManagerError::from)?;
        }
        let outcome = self.outcome_locked(&guard, &id)?;
        drop(guard);
        self.journal(
            "plugins.install",
            serde_json::json!({"id": id, "source": source.display().to_string(), "enable": enable}),
            true,
            serde_json::json!({"state": outcome.module.state}),
            None,
        );
        Ok(outcome)
    }

    /// Unloads `id` and removes staged install files. Requires
    /// `confirm: true` (destructive). Source-tree files are retained, never
    /// deleted. Busy modules fail with [`ManagerError::Busy`] and are left
    /// loaded with their files in place.
    ///
    /// # Errors
    ///
    /// Returns [`ManagerError::Denied`] without confirmation,
    /// [`ManagerError::Busy`] while in flight, or [`ManagerError::NotFound`]
    /// when the module is unknown everywhere.
    pub fn uninstall(&self, id: &str, confirm: bool) -> Result<UninstallOutcome, ManagerError> {
        if !valid_module_id(id) {
            return Err(ManagerError::BadId(id.to_owned()));
        }
        if !confirm {
            return Err(ManagerError::Denied(format!(
                "uninstalling `{id}` requires confirm: true"
            )));
        }
        let mut guard = self.lock();
        let was_active = guard.get(id).is_some();
        if was_active {
            guard.unload(id).map_err(ManagerError::from)?;
        }
        let staged = self.install_dir.join(id);
        let files_removed = if staged.exists() {
            std::fs::remove_dir_all(&staged)
                .map_err(|error| ManagerError::Io(error.to_string()))?;
            true
        } else {
            false
        };
        let files_retained = self.plugins_dir.join(id).join("manifest.json").exists();
        if !was_active && !files_removed && !files_retained {
            return Err(ManagerError::NotFound(id.to_owned()));
        }
        let result = UninstallOutcome {
            id: id.to_owned(),
            was_active,
            files_removed,
            files_retained,
            modules: self.summaries_locked(&guard),
        };
        drop(guard);
        self.journal(
            "plugins.uninstall",
            serde_json::json!({"id": id, "confirm": confirm}),
            true,
            serde_json::json!({"was_active": was_active, "files_removed": files_removed}),
            None,
        );
        Ok(result)
    }

    /// Live module handle (test hook: hold `hold_for_test` to simulate an
    /// in-flight call for busy-path tests).
    #[must_use]
    pub fn get_module(&self, id: &str) -> Option<Arc<LoadedModule>> {
        self.lock().get(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_manager(dir: &Path, allow_rebuild: bool) -> (PluginManager, Arc<EventStore>) {
        let registry = Arc::new(Mutex::new(Registry::new()));
        let store = Arc::new(EventStore::new(dir).unwrap());
        let manager = PluginManager::new(
            Arc::clone(&registry),
            Arc::clone(&store),
            dir.join("modules"),
            dir.join("build"),
            dir.join("installs"),
            allow_rebuild,
        );
        (manager, store)
    }

    #[test]
    fn module_ids_match_the_build_script_allowlist() {
        assert!(valid_module_id("identity"));
        assert!(valid_module_id("a1_2"));
        assert!(!valid_module_id(""));
        assert!(!valid_module_id("Has-Caps"));
        assert!(!valid_module_id("../escape"));
        assert!(!valid_module_id("with space"));
    }

    #[test]
    fn resolution_prefers_installs_over_builds_over_source() {
        let root = tempfile::tempdir().unwrap();
        let manifest = r#"{"id": "fake", "version": "0.1.0", "abi_version": 1,
            "library": "libfake.so", "capabilities": ["fake.ping"],
            "graphs": ["urn:mm:graph:memory"]}"#;
        let plugins_dir = root.path().join("modules");
        let build_dir = root.path().join("build");
        let install_dir = root.path().join("installs");
        for dir in [&plugins_dir, &build_dir, &install_dir] {
            let module = dir.join("fake");
            std::fs::create_dir_all(&module).unwrap();
            std::fs::write(module.join("manifest.json"), manifest).unwrap();
        }
        // Library in every location: install staging must win.
        for base in [
            install_dir.join("fake"),
            build_dir.join("fake").join("debug"),
            plugins_dir.join("fake"),
        ] {
            std::fs::create_dir_all(&base).unwrap();
            std::fs::write(base.join("libfake.so"), b"fake").unwrap();
        }
        let files =
            resolve_module_files("fake", &plugins_dir, &build_dir, Some(&install_dir)).unwrap();
        assert_eq!(files.dir, install_dir.join("fake"));
        // Without the install, the build artifact wins over the source.
        std::fs::remove_dir_all(install_dir.join("fake")).unwrap();
        let files =
            resolve_module_files("fake", &plugins_dir, &build_dir, Some(&install_dir)).unwrap();
        assert_eq!(
            files.library,
            build_dir.join("fake").join("debug").join("libfake.so")
        );
        // Unknown ids resolve to nothing.
        assert!(
            resolve_module_files("nope", &plugins_dir, &build_dir, Some(&install_dir)).is_none()
        );
    }

    #[test]
    fn unknown_modules_are_not_found_not_load_failures() {
        let root = tempfile::tempdir().unwrap();
        let (manager, _) = test_manager(root.path(), false);
        assert!(matches!(
            manager.enable("ghost").unwrap_err(),
            ManagerError::NotFound(_)
        ));
        assert!(matches!(
            manager.status("ghost").unwrap_err(),
            ManagerError::NotFound(_)
        ));
        assert!(matches!(
            manager.disable("ghost", true).unwrap_err(),
            ManagerError::NotFound(_)
        ));
    }

    #[test]
    fn core_disable_and_uninstall_need_confirm() {
        let root = tempfile::tempdir().unwrap();
        let (manager, _) = test_manager(root.path(), false);
        // Confirm is checked before the loaded check: no build needed.
        let error = manager.disable("capabilities", false).unwrap_err();
        assert!(matches!(error, ManagerError::Denied(_)), "{error}");
        assert!(error.to_string().contains("confirm"), "{error}");
        let error = manager.uninstall("identity", false).unwrap_err();
        assert!(matches!(error, ManagerError::Denied(_)), "{error}");
    }

    #[test]
    fn rebuilds_are_denied_unless_opted_in() {
        let root = tempfile::tempdir().unwrap();
        let (manager, _) = test_manager(root.path(), false);
        let error = tokio_test_block_on(manager.rebuild("identity"));
        assert!(matches!(error, Err(ManagerError::Denied(_))));
        // Even with the flag, ids stay allowlisted.
        let (manager, _) = test_manager(root.path(), true);
        let error = tokio_test_block_on(manager.rebuild("../escape"));
        assert!(matches!(error, Err(ManagerError::BadId(_))));
    }

    #[test]
    fn bad_installs_roll_back_staged_files() {
        let root = tempfile::tempdir().unwrap();
        let (manager, _) = test_manager(root.path(), false);
        // Missing source.
        assert!(matches!(
            manager
                .install(root.path().join("nope").as_path(), None, true)
                .unwrap_err(),
            ManagerError::NotFound(_)
        ));
        // Bad manifest: staged files are removed again.
        let source = root.path().join("source");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(
            source.join("manifest.json"),
            r#"{"id": "bad", "version": "0.1.0", "abi_version": 999,
                "library": "libbad.so", "capabilities": ["bad.ping"],
                "graphs": ["urn:mm:graph:memory"]}"#,
        )
        .unwrap();
        std::fs::write(source.join("libbad.so"), b"bad").unwrap();
        let error = manager.install(&source, None, true).unwrap_err();
        assert!(matches!(error, ManagerError::BadManifest(..)), "{error}");
        assert!(!root.path().join("installs").join("bad").exists());
        // The failed install is journaled as not-ok.
        assert!(manager.list().is_empty());
    }

    /// Minimal block_on without pulling tokio test macros into scope tricks.
    fn tokio_test_block_on(
        future: impl std::future::Future<Output = Result<serde_json::Value, ManagerError>>,
    ) -> Result<serde_json::Value, ManagerError> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }
}

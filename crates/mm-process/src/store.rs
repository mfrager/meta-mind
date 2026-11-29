//! Filesystem JSON store for the process pipeline.
//!
//! JSON is authoritative here: this workspace has no RDF store, so templates,
//! instances, queues, step executions, and plans persist as files under
//! `<root>/process/`. Writes are revision-checked; a mismatch is a typed
//! `REVISION_CONFLICT`, never a silent overwrite.

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{ProcessError, Result};
use crate::instance::{ProcessInstance, StepExecution};
use crate::plan::Plan;
use crate::queue::InstanceQueue;
use crate::template::ProcessTemplate;

/// Layout version for the store directory.
pub const STORE_VERSION: u32 = 1;

/// The JSON process store.
#[derive(Debug, Clone)]
pub struct ProcessStore {
    root: PathBuf,
}

impl ProcessStore {
    /// Open (or create) a store rooted at `root`.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into().join("process");
        for directory in ["templates", "instances", "queues", "steps", "plans"] {
            fs::create_dir_all(root.join(directory))?;
        }
        fs::write(root.join("VERSION"), STORE_VERSION.to_string())?;
        Ok(Self { root })
    }

    /// The store root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn safe(name: &str) -> String {
        name.chars()
            .map(|char| {
                if char.is_ascii_alphanumeric() || char == '-' || char == '_' {
                    char
                } else {
                    '_'
                }
            })
            .collect()
    }

    fn templates_dir(&self) -> PathBuf {
        self.root.join("templates")
    }

    fn instances_dir(&self) -> PathBuf {
        self.root.join("instances")
    }

    fn queues_dir(&self) -> PathBuf {
        self.root.join("queues")
    }

    fn steps_dir(&self) -> PathBuf {
        self.root.join("steps")
    }

    fn plans_dir(&self) -> PathBuf {
        self.root.join("plans")
    }

    fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>> {
        if !path.exists() {
            return Ok(None);
        }
        let text = fs::read_to_string(path)?;
        Ok(Some(
            serde_json::from_str(&text).map_err(ProcessError::Json)?,
        ))
    }

    fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(value)?;
        fs::write(path, text)?;
        Ok(())
    }

    /// Save a template as a new version. Instances pin versions, so history is
    /// never rewritten: each save appends `<safe>.v<version>.json`.
    pub fn save_template(&self, template: &mut ProcessTemplate) -> Result<()> {
        crate::template::validate_template(template)?;
        let latest = self.latest_template_version(&template.uri)?;
        template.version = latest.map_or(1, |version| version.saturating_add(1));
        template.content_hash = crate::template::content_hash(template);
        let path = self.templates_dir().join(format!(
            "{}.v{}.json",
            Self::safe(&template.uri),
            template.version
        ));
        Self::write_json(&path, &*template)?;
        Ok(())
    }

    fn latest_template_version(&self, uri: &str) -> Result<Option<u32>> {
        let prefix = format!("{}.v", Self::safe(uri));
        let mut versions = vec![];
        let entries = fs::read_dir(self.templates_dir())?;
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(rest) = name.strip_prefix(&prefix) {
                if let Some(number) = rest.strip_suffix(".json") {
                    if let Ok(version) = number.parse::<u32>() {
                        versions.push(version);
                    }
                }
            }
        }
        Ok(versions.into_iter().max())
    }

    /// Load a template: the latest version, or the pinned version.
    pub fn load_template(&self, uri: &str, version: Option<u32>) -> Result<ProcessTemplate> {
        let version = match version {
            Some(version) => version,
            None => self
                .latest_template_version(uri)?
                .ok_or_else(|| ProcessError::NotFound(format!("template `{uri}`")))?,
        };
        let path = self
            .templates_dir()
            .join(format!("{}.v{version}.json", Self::safe(uri)));
        Self::read_json(&path)?
            .ok_or_else(|| ProcessError::NotFound(format!("template `{uri}` version {version}")))
    }

    /// Every template URI at its latest version.
    pub fn list_templates(&self) -> Result<Vec<ProcessTemplate>> {
        let mut uris = std::collections::BTreeSet::new();
        for entry in fs::read_dir(self.templates_dir())? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some((safe, _)) = name.rsplit_once(".v") {
                uris.insert(safe.to_owned());
            }
        }
        let mut templates = Vec::new();
        for safe in uris {
            let mut latest: Option<ProcessTemplate> = None;
            for entry in fs::read_dir(self.templates_dir())? {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with(&format!("{safe}.v")) && name.ends_with(".json") {
                    if let Some(template) = Self::read_json::<ProcessTemplate>(&entry.path())? {
                        if latest
                            .as_ref()
                            .is_none_or(|current| template.version > current.version)
                        {
                            latest = Some(template);
                        }
                    }
                }
            }
            if let Some(template) = latest {
                templates.push(template);
            }
        }
        templates.sort_by(|a, b| a.uri.cmp(&b.uri));
        Ok(templates)
    }

    /// Save an instance. `expected_revision` is the revision at load time; a
    /// mismatch is a typed conflict, never a silent overwrite.
    pub fn save_instance(&self, instance: &ProcessInstance, expected_revision: u64) -> Result<()> {
        let path = self
            .instances_dir()
            .join(format!("{}.json", Self::safe(&instance.uri)));
        if let Some(stored) = Self::read_json::<ProcessInstance>(&path)? {
            if stored.revision != expected_revision {
                return Err(ProcessError::RevisionConflict(format!(
                    "instance `{}` revision {expected_revision} != stored {}",
                    instance.uri, stored.revision
                )));
            }
        } else if expected_revision != 0 {
            return Err(ProcessError::RevisionConflict(format!(
                "instance `{}` does not exist",
                instance.uri
            )));
        }
        Self::write_json(&path, instance)?;
        Ok(())
    }

    /// Load one instance.
    pub fn load_instance(&self, uri: &str) -> Result<ProcessInstance> {
        let path = self
            .instances_dir()
            .join(format!("{}.json", Self::safe(uri)));
        Self::read_json(&path)?.ok_or_else(|| ProcessError::NotFound(format!("instance `{uri}`")))
    }

    /// Every instance, oldest first.
    pub fn list_instances(&self) -> Result<Vec<ProcessInstance>> {
        let mut instances = Vec::new();
        for entry in fs::read_dir(self.instances_dir())? {
            let entry = entry?;
            if entry.path().extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            if let Some(instance) = Self::read_json::<ProcessInstance>(&entry.path())? {
                instances.push(instance);
            }
        }
        instances.sort_by_key(|instance| instance.created_at_ms);
        Ok(instances)
    }

    /// Load one queue (empty when absent).
    pub fn load_queue(&self, instance_uri: &str) -> Result<InstanceQueue> {
        let path = self
            .queues_dir()
            .join(format!("{}.json", Self::safe(instance_uri)));
        Ok(Self::read_json(&path)?.unwrap_or_default())
    }

    /// Persist one queue.
    pub fn save_queue(&self, instance_uri: &str, queue: &InstanceQueue) -> Result<()> {
        let path = self
            .queues_dir()
            .join(format!("{}.json", Self::safe(instance_uri)));
        Self::write_json(&path, queue)
    }

    /// Journal one step execution (at-most-once completion key).
    pub fn save_execution(&self, execution: &StepExecution) -> Result<()> {
        let path = self.steps_dir().join(format!(
            "{}/{}.json",
            Self::safe(&execution.instance_uri),
            Self::safe(&execution.execution_id)
        ));
        Self::write_json(&path, execution)
    }

    /// Load one step execution, if journaled.
    pub fn load_execution(
        &self,
        instance_uri: &str,
        execution_id: &str,
    ) -> Result<Option<StepExecution>> {
        let path = self.steps_dir().join(format!(
            "{}/{}.json",
            Self::safe(instance_uri),
            Self::safe(execution_id)
        ));
        Self::read_json(&path)
    }

    /// Every execution journaled for one instance.
    pub fn list_executions(&self, instance_uri: &str) -> Result<Vec<StepExecution>> {
        let directory = self.steps_dir().join(Self::safe(instance_uri));
        if !directory.exists() {
            return Ok(vec![]);
        }
        let mut executions = Vec::new();
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            if let Some(execution) = Self::read_json::<StepExecution>(&entry.path())? {
                executions.push(execution);
            }
        }
        executions.sort_by_key(|execution| (execution.step_order, execution.attempt));
        Ok(executions)
    }

    /// Save a plan with the same revision-checked convention as instances.
    pub fn save_plan(&self, plan: &Plan, expected_revision: u64) -> Result<()> {
        let path = self
            .plans_dir()
            .join(format!("{}.json", Self::safe(&plan.id)));
        if let Some(stored) = Self::read_json::<Plan>(&path)? {
            if stored.revision != expected_revision {
                return Err(ProcessError::RevisionConflict(format!(
                    "plan `{}` revision {expected_revision} != stored {}",
                    plan.id, stored.revision
                )));
            }
        } else if expected_revision != 0 {
            return Err(ProcessError::RevisionConflict(format!(
                "plan `{}` does not exist",
                plan.id
            )));
        }
        Self::write_json(&path, plan)
    }

    /// Load one plan.
    pub fn load_plan(&self, id: &str) -> Result<Plan> {
        let path = self.plans_dir().join(format!("{}.json", Self::safe(id)));
        Self::read_json(&path)?.ok_or_else(|| ProcessError::NotFound(format!("plan `{id}`")))
    }

    /// Every plan, oldest first.
    pub fn list_plans(&self) -> Result<Vec<Plan>> {
        let mut plans = Vec::new();
        for entry in fs::read_dir(self.plans_dir())? {
            let entry = entry?;
            if entry.path().extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            if let Some(plan) = Self::read_json::<Plan>(&entry.path())? {
                plans.push(plan);
            }
        }
        plans.sort_by_key(|plan| plan.created_at_ms);
        Ok(plans)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::template::{InstanceConfig, ProcessStep, ProcessType, StepType};

    fn template(uri: &str) -> ProcessTemplate {
        ProcessTemplate {
            uri: uri.into(),
            label: "T".into(),
            description: None,
            process_type: ProcessType::LlmOperations,
            steps: vec![ProcessStep {
                uri: format!("{uri}/s1"),
                order: 1,
                label: "One".into(),
                instructions_template: "Do one.".into(),
                step_type: StepType::LlmToolLoop,
                tools_allowed: vec!["conversation.topic".into()],
                wait: None,
                parallel_group: None,
                output_bindings: vec!["reply".into()],
                timeout_ms: None,
                depends_on: vec![],
                subprocess_template: None,
            }],
            parallel_enabled: false,
            batch: None,
            process_doc: None,
            version: 0,
            derived_from_plan: None,
            ephemeral: false,
            created_at_ms: 1,
            created_by: "tests".into(),
            content_hash: String::new(),
        }
    }

    #[test]
    fn template_saves_create_new_versions_and_pin_reads() {
        let dir = tempfile::tempdir().unwrap();
        let store = ProcessStore::open(dir.path()).unwrap();
        let mut first = template("mmd:process/T");
        store.save_template(&mut first).unwrap();
        assert_eq!(first.version, 1);
        let mut second = template("mmd:process/T");
        second.label = "T2".into();
        store.save_template(&mut second).unwrap();
        assert_eq!(second.version, 2);
        let pinned = store.load_template("mmd:process/T", Some(1)).unwrap();
        assert_eq!(pinned.label, "T");
        let latest = store.load_template("mmd:process/T", None).unwrap();
        assert_eq!(latest.label, "T2");
        assert_eq!(store.list_templates().unwrap().len(), 1);
    }

    #[test]
    fn instance_saves_are_revision_checked() {
        use crate::instance::{InstanceState, ProcessInstance};
        let dir = tempfile::tempdir().unwrap();
        let store = ProcessStore::open(dir.path()).unwrap();
        let instance = ProcessInstance {
            uri: "mmd:process/T/I".into(),
            template_uri: "mmd:process/T".into(),
            template_version: 1,
            state: InstanceState::Created,
            current_step: 1,
            completed_steps: vec![],
            attempts: Default::default(),
            data: Default::default(),
            history: vec![],
            session: "process/T/I".into(),
            revision: 1,
            lease_owner: None,
            lease_deadline_ms: 0,
            config: InstanceConfig::default(),
            depth: 0,
            ancestors: vec![],
            pending_prompt: None,
            waiting_for: None,
            wait_deadline_ms: None,
            failure: None,
            created_at_ms: 1,
            updated_at_ms: 1,
            completed_at_ms: None,
            expires_at_ms: None,
        };
        assert!(store.save_instance(&instance, 1).is_err());
        store.save_instance(&instance, 0).unwrap();
        let mut second = store.load_instance("mmd:process/T/I").unwrap();
        second.revision = 2;
        assert!(store.save_instance(&second, 0).is_err());
        store.save_instance(&second, 1).unwrap();
    }
}

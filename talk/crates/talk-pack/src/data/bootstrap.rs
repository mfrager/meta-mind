//! First-boot data tree bootstrap and legacy name migration.

use crate::data::paths::validate_name_value;
use crate::data::rdf::{self, DataMeta};
use crate::data::tree::DataTree;
use crate::error::TalkError;
use crate::rdf::RdfStore;

pub const SCHEMA_VERSION: &str = "1";
pub const BOOTSTRAP_VERSION: &str = "1";
pub const DEFAULT_ASSISTANT_NAME: &str = "Talk";

/// Choose the assistant name from the system prompt or the default `Talk`.
#[must_use]
pub fn assistant_name_from_prompt(prompt: Option<&str>) -> String {
    if let Some(prompt) = prompt {
        for line in prompt.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("You are ") {
                let name = rest
                    .split([',', '.', ';', ':', '\n'])
                    .next()
                    .unwrap_or("")
                    .trim();
                if let Ok(valid) = validate_name_value(name, "assistant.name") {
                    return valid;
                }
            }
        }
    }
    DEFAULT_ASSISTANT_NAME.to_string()
}

/// Run the first-boot bootstrap under the held RDF write lock. Returns None
/// when the bootstrap version is already current.
pub fn run_if_needed(
    rdf: &RdfStore,
    old_tree: &DataTree,
    old_meta: &DataMeta,
    prompt_text: Option<&str>,
) -> Result<Option<(DataTree, DataMeta)>, TalkError> {
    if old_meta.bootstrap_version.as_deref() == Some(BOOTSTRAP_VERSION) {
        return Ok(None);
    }
    let new_revision = old_meta.revision.saturating_add(1);
    let mut tree = old_tree.clone();
    tree.seed_roots(new_revision).map_err(TalkError::Data)?;

    if tree.get("assistant.name").is_none() {
        let name = assistant_name_from_prompt(prompt_text);
        tree.apply_set("assistant.name", &name, new_revision)
            .map_err(TalkError::Data)?;
    }

    // Migrate `/user/name.txt` from the old identity graph once.
    if tree.get("user.name").is_none() {
        if let Some(legacy) = rdf.read_legacy_user_name()? {
            if let Ok(name) = validate_name_value(&legacy, "user.name") {
                tree.apply_set("user.name", &name, new_revision)
                    .map_err(TalkError::Data)?;
            }
        }
    }

    let new_meta = DataMeta {
        revision: new_revision,
        schema_version: Some(SCHEMA_VERSION.into()),
        bootstrap_version: Some(BOOTSTRAP_VERSION.into()),
    };
    let (deletes, inserts) = rdf::plan_quads(rdf, old_tree, &tree, old_meta, &new_meta)?;
    rdf.apply_quads_transactional_locked(&deletes, &inserts)?;
    Ok(Some((tree, new_meta)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assistant_name_comes_from_prompt_or_default() {
        assert_eq!(
            assistant_name_from_prompt(Some("You are Aisling, a helper.")),
            "Aisling"
        );
        assert_eq!(assistant_name_from_prompt(Some("No identity here.")), "Talk");
        assert_eq!(assistant_name_from_prompt(None), "Talk");
        assert_eq!(
            assistant_name_from_prompt(Some("You are  , broken.")),
            "Talk"
        );
    }
}

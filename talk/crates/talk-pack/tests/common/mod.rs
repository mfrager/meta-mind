//! Shared Phase 2 test helpers.

#![allow(dead_code)]

use std::sync::Arc;

use talk_pack::data::DataService;
use talk_pack::{
    DataApplyResult, DataBatchItem, DataSettings, DataStore, RdfStore,
};

pub const PROMPT: &str = "You are Talk, a sarcastic robot.";

pub fn template_text() -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../talk/prompts/system.md"),
    )
    .expect("system prompt template exists")
}

pub fn template() -> talk_pack::prompt::template::PromptTemplate {
    talk_pack::prompt::template::PromptTemplate::parse(&template_text()).unwrap()
}

pub fn open_raw(prompt: Option<&str>) -> (Arc<RdfStore>, DataService) {
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let service = DataService::open(rdf.clone(), DataSettings::default(), prompt).unwrap();
    (rdf, service)
}

pub fn open_with(
    rdf: Arc<RdfStore>,
    settings: DataSettings,
    prompt: Option<&str>,
) -> DataService {
    DataService::open(rdf, settings, prompt).unwrap()
}

pub fn open_settings(settings: DataSettings, prompt: Option<&str>) -> (Arc<RdfStore>, DataService) {
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let service = DataService::open(rdf.clone(), settings, prompt).unwrap();
    (rdf, service)
}

pub fn set_items(items: &[(&str, &str)]) -> Vec<DataBatchItem> {
    items
        .iter()
        .map(|(path, value)| DataBatchItem::Set {
            key: (*path).to_string(),
            value: (*value).to_string(),
        })
        .collect()
}

pub fn delete_items(items: &[&str]) -> Vec<DataBatchItem> {
    items
        .iter()
        .map(|path| DataBatchItem::Delete {
            key: (*path).to_string(),
        })
        .collect()
}

pub fn set(service: &DataService, path: &str, value: &str) -> DataApplyResult {
    service.apply(&set_items(&[(path, value)])).unwrap()
}

pub fn delete(service: &DataService, path: &str) -> DataApplyResult {
    service.apply(&delete_items(&[path])).unwrap()
}

pub fn value(service: &DataService, path: &str) -> Option<String> {
    service
        .get(&talk_pack::DataPath::new(path))
        .unwrap()
        .map(|value| value.value)
}

/// Load the repository Talk config with test-local storage and no IP cache.
pub fn talk_config(dir: &std::path::Path) -> talk_pack::TalkConfig {
    let raw = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../config/talk.toml"),
    )
    .unwrap();
    let mut config: talk_pack::TalkConfig = toml::from_str(&raw).unwrap();
    config.storage.graph_path = dir.join("graph");
    config.context.ccr_path = dir.join("ccr.sqlite");
    config.prompt.path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../talk/prompts/system.md");
    config.llm.openai.cache_ip = false;
    config
}

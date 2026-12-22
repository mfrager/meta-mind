//! Phase 3 prompt template validation and boot checks.

mod common;

use std::path::Path;

use talk_pack::prompt::compiler::compile;
use talk_pack::prompt::template::PromptTemplate;
use talk_pack::{boot, TalkConfig};

fn config_with_prompt(dir: &Path, prompt_path: &Path) -> TalkConfig {
    let raw = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../config/talk.toml"),
    )
    .unwrap();
    let mut config: TalkConfig = toml::from_str(&raw).unwrap();
    config.storage.graph_path = dir.join("graph");
    config.prompt.path = prompt_path.to_path_buf();
    config.llm.openai.cache_ip = false;
    config.context.ccr_path = dir.join("ccr.sqlite");
    config
}

fn write_prompt(dir: &Path, name: &str, text: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path
}

#[test]
fn prompt_template_validation() {
    let valid = common::template_text();
    let parsed = PromptTemplate::parse(&valid).unwrap();
    assert!(parsed.sections().contains_key("identity"));
    assert!(parsed.sections().contains_key("persistent data"));
    assert!(parsed.sections().contains_key("discovery"));
    assert!(parsed.sections().contains_key("conversational planning"));
    assert!(parsed.sections().contains_key("delegation"));
    assert!(parsed.sections().contains_key("tools"));

    // Missing, empty, and incomplete templates fail boot.
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.md");
    let error = boot(config_with_prompt(dir.path(), &missing)).err().unwrap();
    assert!(error.to_string().contains("cannot read"), "{error}");

    let empty = write_prompt(dir.path(), "empty.md", "  \n");
    let error = boot(config_with_prompt(dir.path(), &empty)).err().unwrap();
    assert!(error.to_string().contains("empty"), "{error}");

    for heading in [
        "# Identity",
        "# Persistent Data",
        "# Discovering Information",
        "# Conversational Planning",
        "# Delegation",
        "# Tools",
    ] {
        let broken = valid.replace(heading, "# Other");
        let template = PromptTemplate::parse(&broken);
        assert!(template.is_err(), "heading removal must fail: {heading:?}");
        let path = write_prompt(dir.path(), "broken.md", &broken);
        assert!(
            boot(config_with_prompt(dir.path(), &path)).is_err(),
            "boot must fail for missing section {heading:?}"
        );
    }

    // A valid template fills placeholders and boot succeeds.
    let valid_path = write_prompt(dir.path(), "valid.md", &valid);
    let booted = boot(config_with_prompt(dir.path(), &valid_path)).unwrap();
    let applied = talk_pack::DataStore::apply(
        booted.runtime.data.as_ref(),
        &[
            talk_pack::DataBatchItem::Set {
                key: "assistant.name".into(),
                value: "Aisling".into(),
            },
            talk_pack::DataBatchItem::Set {
                key: "user.name".into(),
                value: "Ada".into(),
            },
        ],
    )
    .unwrap();
    assert!(applied.ok);
    let snapshot = talk_pack::DataStore::snapshot(booted.runtime.data.as_ref()).unwrap();
    let compiled = compile(&parsed, Some(&snapshot));
    assert!(compiled.stable.contains("You are Aisling, speaking with Ada."));
    assert!(!compiled.stable.contains("{ASSISTANT_NAME}"));
    assert!(!compiled.stable.contains("{USER_NAME}"));
    assert!(!compiled.stable.contains("{STABLE_BEHAVIOR_RULES}"));

    // Stable policy blocks appear exactly once.
    for heading in [
        "## Persistent Learning Policy",
        "## Discovery Policy",
        "## Tool Order Policy",
        "## Read-Only VFS Policy",
        "## Delegation Policy",
        "## Frame Planning Policy",
    ] {
        assert_eq!(
            compiled.stable.matches(heading).count(),
            1,
            "heading {heading} must appear once"
        );
    }
    assert_eq!(
        compiled.stable.matches("When new information appears:").count(),
        1
    );
}

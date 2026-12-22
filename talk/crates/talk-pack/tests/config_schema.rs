//! Phase 1 config schema tests: one success case and every Section 15 rule.

use talk_pack::{TalkConfig, TalkError};

fn base() -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../config/talk.toml"),
    )
    .expect("config/talk.toml exists")
}

fn parse(raw: &str) -> Result<TalkConfig, TalkError> {
    TalkConfig::parse(raw)
}

fn replace_section(text: &str, name: &str, body: &str) -> String {
    let header = format!("[{name}]");
    let mut out = Vec::new();
    let mut skipping = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed == header {
            skipping = true;
            out.push(header.clone());
            out.push(body.trim_end().to_string());
            continue;
        }
        if skipping && trimmed.starts_with('[') {
            skipping = false;
        }
        if !skipping {
            out.push(line.to_string());
        }
    }
    out.join("\n") + "\n"
}

fn with_line(text: &str, key: &str, value: &str) -> String {
    let prefix = format!("{key} =");
    let mut found = false;
    let mut out = Vec::new();
    for line in text.lines() {
        if line.trim_start().starts_with(&prefix) {
            found = true;
            out.push(format!("{key} = {value}"));
        } else {
            out.push(line.to_string());
        }
    }
    assert!(found, "config has key {key}");
    out.join("\n") + "\n"
}

fn append(text: &str, extra: &str) -> String {
    format!("{text}\n{extra}\n")
}

fn expect_error(raw: &str, needles: &[&str]) {
    let error = parse(raw).expect_err("config must fail validation");
    let message = error.to_string();
    for needle in needles {
        assert!(
            message.contains(needle),
            "error {message:?} must contain {needle:?}"
        );
    }
}

fn expect_section_unknown(section: &str) {
    let raw = base().replace(
        &format!("[{section}]"),
        &format!("[{section}]\nsurprise = true"),
    );
    let error = parse(&raw).expect_err("unknown key must fail");
    assert!(
        error.to_string().contains("surprise"),
        "unknown key error must name the key: {error}"
    );
}

#[test]
fn repository_config_parses_all_new_sections_with_defaults() {
    let cfg = parse(&base()).unwrap();
    assert!(cfg.context.enabled);
    assert_eq!(cfg.context.compact_at, 65);
    assert_eq!(cfg.context.compact_target, 50);
    assert_eq!(cfg.context.hard_limit, 85);
    assert_eq!(cfg.context.recent_turns, 4);
    assert_eq!(cfg.context.output_reserve, 4096);
    assert_eq!(cfg.context.ccr_path, std::path::PathBuf::from("data/talk/context/ccr.sqlite"));
    assert_eq!(cfg.frames.max_suspended, 8);
    assert_eq!(cfg.frames.max_update_bytes, 4096);
    assert!(!cfg.frames.strict);
    assert_eq!(cfg.data.max_items, 64);
    assert_eq!(cfg.data.allowed_roots.len(), 11);
    assert_eq!(cfg.request.model, "default");
    assert_eq!(cfg.request.max_depth, 1);
    assert!(!cfg.request.allow_tools);
    assert_eq!(cfg.tasks.ps_scope, "session");
    assert!(cfg.scheduler.enabled);
    assert_eq!(cfg.scheduler.default_timezone, "UTC");
    assert_eq!(cfg.agent.max_tool_result_chars, 8192);
    assert!(cfg.models.is_empty());
}

#[test]
fn unknown_keys_fail_in_every_new_section() {
    for section in [
        "context",
        "frames",
        "data",
        "request",
        "tasks",
        "scheduler",
    ] {
        expect_section_unknown(section);
    }
    let raw = append(
        &base(),
        "[models.strong]\nmodel = \"m\"\nhost = \"http://127.0.0.1:9000\"\nmax_tokens = 10\ntemperature = 0.2\nsurprise = true\n",
    );
    assert!(parse(&raw).is_err());
}

#[test]
fn context_validates_threshold_order() {
    for body in [
        "enabled = true\ncompact_target = 0\ncompact_at = 65\nhard_limit = 85",
        "enabled = true\ncompact_target = 50\ncompact_at = 50\nhard_limit = 85",
        "enabled = true\ncompact_target = 50\ncompact_at = 85\nhard_limit = 85",
        "enabled = true\ncompact_target = 50\ncompact_at = 100\nhard_limit = 101",
    ] {
        let raw = replace_section(&base(), "context", body);
        expect_error(&raw, &["context", "compact"]);
    }
    let raw = replace_section(
        &base(),
        "context",
        "enabled = true\ncompact_target = 1\ncompact_at = 2\nhard_limit = 100\nccr_path = \"x.sqlite\"",
    );
    assert!(parse(&raw).is_ok());
}

#[test]
fn context_validates_numeric_and_ccr_rules() {
    let raw = with_line(&base(), "output_reserve", "0");
    expect_error(&raw, &["context.output_reserve"]);
    let raw = with_line(&base(), "safety_margin", "-0.01");
    expect_error(&raw, &["context.safety_margin"]);
    let raw = with_line(&base(), "safety_margin", "0.5");
    expect_error(&raw, &["context.safety_margin"]);
    let raw = with_line(&base(), "window_tokens", "0");
    expect_error(&raw, &["context.window_tokens"]);
    let raw = with_line(&base(), "ccr_path", "\"\"");
    expect_error(&raw, &["context.ccr_path"]);
    let raw = with_line(
        &with_line(&base(), "reversible", "false"),
        "ccr_path",
        "\"\"",
    );
    assert!(parse(&raw).is_ok(), "ccr_path is optional when reversible = false");
}

#[test]
fn frames_validates_counts_update_bytes_and_retention() {
    for (key, value) in [
        ("max_suspended", "33"),
        ("max_known", "0"),
        ("max_known", "1025"),
        ("max_missing", "0"),
        ("max_missing", "1025"),
        ("max_plan", "0"),
        ("max_plan", "129"),
        ("max_goal_chars", "0"),
        ("max_update_bytes", "255"),
        ("max_update_bytes", "16385"),
        ("completed_retention_seconds", "0"),
    ] {
        let raw = with_line(&base(), key, value);
        expect_error(&raw, &["frames", key]);
    }
    let raw = with_line(&with_line(&base(), "max_suspended", "0"), "max_update_bytes", "256");
    assert!(parse(&raw).is_ok());
}

#[test]
fn data_validates_limits_and_roots() {
    for (key, value) in [
        ("max_items", "0"),
        ("max_items", "1025"),
        ("max_value_bytes", "0"),
        ("max_value_bytes", "1048577"),
        ("max_batch_bytes", "0"),
        ("max_batch_bytes", "4194305"),
    ] {
        let raw = with_line(&base(), key, value);
        expect_error(&raw, &["data", key]);
    }
    let empty = replace_section(
        &base(),
        "data",
        "max_items = 4\nmax_value_bytes = 100\nmax_batch_bytes = 200\nallowed_roots = []",
    );
    expect_error(&empty, &["data.allowed_roots"]);

    let unknown = replace_section(
        &base(),
        "data",
        "max_items = 4\nmax_value_bytes = 100\nmax_batch_bytes = 200\nallowed_roots = [\"mystery\"]",
    );
    expect_error(&unknown, &["data.allowed_roots", "mystery"]);

    let duplicate = replace_section(
        &base(),
        "data",
        "max_items = 4\nmax_value_bytes = 100\nmax_batch_bytes = 200\nallowed_roots = [\"user\", \"user\"]",
    );
    expect_error(&duplicate, &["data.allowed_roots", "overlapping"]);

    let protected = replace_section(
        &base(),
        "data",
        "max_items = 4\nmax_value_bytes = 100\nmax_batch_bytes = 200\nallowed_roots = [\"runtime\"]",
    );
    expect_error(&protected, &["data.allowed_roots", "protected"]);
}

#[test]
fn named_model_profiles_need_own_fields_and_validation() {
    let valid_profile = "\
[models.strong]
model = \"strong-model\"
host = \"http://127.0.0.1:9000\"
max_tokens = 256
temperature = 0.2
";
    let raw = append(&base(), valid_profile);
    let cfg = parse(&raw).unwrap();
    assert_eq!(cfg.models["strong"].max_tokens, 256);

    let raw = with_line(&raw, "model", "\"strong\"");
    assert!(parse(&raw).is_ok());

    for missing in ["model", "host", "max_tokens", "temperature"] {
        let partial: String = valid_profile
            .lines()
            .filter(|line| !line.starts_with(&format!("{missing} =")))
            .collect::<Vec<_>>()
            .join("\n");
        let raw = append(&base(), &partial);
        let error = parse(&raw).expect_err("missing profile field must fail");
        assert!(
            error.to_string().contains(missing),
            "error must name missing {missing}: {error}"
        );
    }

    for (key, value) in [
        ("model", "\"\""),
        ("host", "\"not-a-url\""),
        ("max_tokens", "0"),
        ("temperature", "2.5"),
        ("idle_timeout_seconds", "0"),
    ] {
        let profile = valid_profile.replace(
            &format!("{key} = "),
            &format!("{key} = "),
        );
        let mutated = if key == "idle_timeout_seconds" {
            format!("{profile}idle_timeout_seconds = {value}\n")
        } else {
            profile
                .lines()
                .map(|line| {
                    if line.starts_with(&format!("{key} =")) {
                        format!("{key} = {value}")
                    } else {
                        line.to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
                + "\n"
        };
        let raw = append(&base(), &mutated);
        expect_error(&raw, &["models.strong", key]);
    }

    let raw = append(
        &base(),
        "[models.default]\nmodel = \"m\"\nhost = \"http://127.0.0.1:9000\"\nmax_tokens = 10\ntemperature = 0.2\n",
    );
    expect_error(&raw, &["models", "default", "reserved"]);
}

#[test]
fn request_validates_profile_depth_and_limits() {
    let raw = with_line(&base(), "model", "\"missing\"");
    expect_error(&raw, &["request.model", "unknown profile"]);

    for value in ["9", "100"] {
        let replaced = replace_section(
            &base(),
            "request",
            &format!("model = \"default\"\nmax_depth = {value}"),
        );
        expect_error(&replaced, &["request.max_depth"]);
    }
    for value in ["0", "1", "8"] {
        let replaced = replace_section(
            &base(),
            "request",
            &format!("model = \"default\"\nmax_depth = {value}\nmax_tokens = 10\ntemperature = 0.2\ntimeout_seconds = 1\nmax_context_bytes = 10"),
        );
        assert!(parse(&replaced).is_ok(), "max_depth {value} must pass");
    }
    let raw = replace_section(
        &base(),
        "request",
        "model = \"default\"\nmax_tokens = 10\ntemperature = 0.2\ntimeout_seconds = 0\nmax_context_bytes = 10",
    );
    expect_error(&raw, &["request.timeout_seconds"]);
    let raw = replace_section(
        &base(),
        "request",
        "model = \"default\"\nmax_tokens = 0\ntemperature = 0.2\ntimeout_seconds = 1\nmax_context_bytes = 10",
    );
    expect_error(&raw, &["request.max_tokens"]);
    let raw = replace_section(
        &base(),
        "request",
        "model = \"default\"\nmax_tokens = 10\ntemperature = 3.0\ntimeout_seconds = 1\nmax_context_bytes = 10",
    );
    expect_error(&raw, &["request.temperature"]);
    let raw = replace_section(
        &base(),
        "request",
        "model = \"default\"\nmax_tokens = 10\ntemperature = 0.2\ntimeout_seconds = 1\nmax_context_bytes = 0",
    );
    expect_error(&raw, &["request.max_context_bytes"]);
}

#[test]
fn tasks_validate_positive_limits_and_scope() {
    for key in [
        "max_active_tasks",
        "max_schedules",
        "shell_timeout_seconds",
        "history_retention_seconds",
        "history_max_entries",
    ] {
        let raw = with_line(&base(), key, "0");
        expect_error(&raw, &["tasks", key]);
    }
    let raw = with_line(&base(), "ps_scope", "\"world\"");
    expect_error(&raw, &["tasks.ps_scope", "world"]);
    for value in ["\"session\"", "\"global\""] {
        let raw = with_line(&base(), "ps_scope", value);
        assert!(parse(&raw).is_ok());
    }
}

#[test]
fn scheduler_validates_timezone_and_policies() {
    let raw = with_line(&base(), "default_timezone", "\"Not/AZone\"");
    expect_error(&raw, &["scheduler.default_timezone", "Not/AZone"]);
    let raw = with_line(&base(), "default_timezone", "\"America/New_York\"");
    assert!(parse(&raw).is_ok());

    for value in ["\"parallel\"", "\"\"", "\"SKIP\""] {
        let raw = with_line(&base(), "max_overlap", value);
        expect_error(&raw, &["scheduler.max_overlap"]);
    }
    for value in ["\"skip\"", "\"queue\"", "\"allow\"", "\"replace\""] {
        let raw = with_line(&base(), "max_overlap", value);
        assert!(parse(&raw).is_ok(), "overlap {value} must pass");
    }
    for value in ["\"all\"", "\"never\"", "\"ONCE\""] {
        let raw = with_line(&base(), "missed_policy", value);
        expect_error(&raw, &["scheduler.missed_policy"]);
    }
    for value in ["\"skip\"", "\"once\""] {
        let raw = with_line(&base(), "missed_policy", value);
        assert!(parse(&raw).is_ok(), "missed policy {value} must pass");
    }
    let raw = with_line(&base(), "max_history_per_schedule", "0");
    expect_error(&raw, &["scheduler.max_history_per_schedule"]);
}

#[test]
fn agent_max_tool_result_chars_must_be_positive() {
    let raw = with_line(&base(), "max_tool_result_chars", "0");
    expect_error(&raw, &["agent", "max_tool_result_chars"]);
}

//! Phase 2 data path rules.

use talk_pack::data::paths::{
    is_protected_path, parse_path, validate_name_value, validate_value, MAX_PATH_BYTES,
    MAX_PATH_SEGMENTS,
};

#[test]
fn path_syntax_accepts_dotted_lowercase_segments() {
    let parsed = parse_path("conversation.topic").unwrap();
    assert_eq!(parsed.path, "conversation.topic");
    assert_eq!(parsed.root(), "conversation");
    assert!(parse_path("a-b.c_d.e2").is_ok());
}

#[test]
fn path_segment_count_and_byte_limit_are_enforced() {
    let longest = "a".repeat(MAX_PATH_BYTES);
    assert!(parse_path(&longest).is_ok());
    assert!(parse_path(&format!("{longest}a")).is_err());

    let valid_segments = (0..MAX_PATH_SEGMENTS)
        .map(|index| format!("s{index}"))
        .collect::<Vec<_>>()
        .join(".");
    assert!(parse_path(&valid_segments).is_ok());
    assert!(parse_path(&format!("{valid_segments}.s9")).is_err());
}

#[test]
fn uppercase_empty_and_invalid_segments_are_rejected() {
    for bad in [
        "",
        ".user",
        "user.",
        "user..name",
        "User.name",
        "user/name",
        "user.name!",
        "-user",
        "_user",
    ] {
        assert!(parse_path(bad).is_err(), "path {bad:?} must fail");
    }
    let error = parse_path("User.name").unwrap_err();
    assert!(error.contains("lowercase"), "{error}");
}

#[test]
fn protected_roots_and_read_only_paths_are_detected() {
    for path in [
        "runtime",
        "runtime.system_policy",
        "process.1",
        "scheduler.jobs",
        "conversation.frames",
        "conversation.frames.active",
        "conversation.history.folds",
        "identity.role",
        "conversation.session_id",
        "conversation.turn_id",
    ] {
        assert!(is_protected_path(path), "{path}");
    }
    for path in ["user.name", "conversation.topic", "projects.language"] {
        assert!(!is_protected_path(path), "{path}");
    }
}

#[test]
fn name_values_have_strict_rules() {
    assert_eq!(validate_name_value("  Ada  ", "user.name").unwrap(), "Ada");
    assert!(validate_name_value("", "user.name").is_err());
    assert!(validate_name_value(" \t ", "assistant.name").is_err());
    assert!(validate_name_value("a\nb", "user.name").is_err());
    assert!(validate_name_value(&"x".repeat(80), "user.name").is_ok());
    assert!(validate_name_value(&"x".repeat(81), "user.name").is_err());
    assert_eq!(
        validate_value("conversation.topic", "  kept spaces  ").unwrap(),
        "  kept spaces  "
    );
}

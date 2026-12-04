//! Planner tests: golden activation plan, inclusion/exclusion,
//! justification records, budget refusal.

mod common;

use mm_dev_frame::ActivationPlanner;

use common::{index_repo, write_fixture_repo};

#[test]
fn golden_activation_plan() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let index = index_repo(&root);
    let planner = ActivationPlanner::new(24);
    let plan = planner
        .plan(
            &index,
            "change UserId from i64 to u64",
            &["types.rs".into()],
            true,
        )
        .expect("plan");
    // types localized; model/api/auth follow as consumers; lib inspected
    // as the module root is NOT included (no edge to it).
    let mut paths: Vec<_> = plan
        .components
        .iter()
        .map(|component| component.path.clone())
        .collect();
    paths.sort();
    assert_eq!(
        paths,
        vec!["src/api.rs", "src/auth.rs", "src/model.rs", "src/types.rs"],
        "{paths:?}"
    );
    for component in &plan.components {
        assert!(!component.local_objective.is_empty());
        assert!(
            !component.justification.is_empty(),
            "why included: {}",
            component.path
        );
        assert!(["Modify", "Inspect"].contains(&component.action.as_str()));
    }
    insta::assert_json_snapshot!(
        serde_json::json!({
            "issue": plan.issue,
            "components": plan.components.iter().map(|component| serde_json::json!({
                "path": component.path,
                "action": component.action,
                "justification": component.justification,
                "notify": component.notify,
            })).collect::<Vec<_>>(),
        }),
        @r###"
    {
      "components": [
        {
          "action": "Inspect",
          "justification": "consumer of a changed interface: confirm or follow",
          "notify": [],
          "path": "src/api.rs"
        },
        {
          "action": "Inspect",
          "justification": "consumer of a changed interface: confirm or follow",
          "notify": [],
          "path": "src/auth.rs"
        },
        {
          "action": "Inspect",
          "justification": "consumer of a changed interface: confirm or follow",
          "notify": [
            "src/api.rs"
          ],
          "path": "src/model.rs"
        },
        {
          "action": "Modify",
          "justification": "localized from seeds: types.rs",
          "notify": [
            "src/api.rs",
            "src/auth.rs",
            "src/model.rs"
          ],
          "path": "src/types.rs"
        }
      ],
      "issue": "change UserId from i64 to u64"
    }
    "###);
}

#[test]
fn no_consumer_expansion_without_interface_change() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let index = index_repo(&root);
    let planner = ActivationPlanner::new(24);
    // Local comment fix in api.rs: only api + its dependencies.
    let plan = planner
        .plan(&index, "fix a comment", &["src/api.rs".into()], false)
        .expect("plan");
    let paths: Vec<_> = plan
        .components
        .iter()
        .map(|component| component.path.as_str())
        .collect();
    assert!(paths.contains(&"src/api.rs"), "{paths:?}");
    assert!(
        !paths.contains(&"src/auth.rs"),
        "unrelated component excluded: {paths:?}"
    );
}

#[test]
fn budget_refused_with_explanation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let index = index_repo(&root);
    let planner = ActivationPlanner::new(1);
    let error = planner
        .plan(&index, "change everything", &["src/api.rs".into()], true)
        .expect_err("budget");
    assert!(error.to_string().contains("max_activated"), "{error}");
}

#[test]
fn symbol_seed_localizes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let index = index_repo(&root);
    let planner = ActivationPlanner::new(24);
    let plan = planner
        .plan(&index, "rename UserId", &["fn:get_user".into()], false)
        .expect("plan");
    assert!(plan
        .components
        .iter()
        .any(|component| component.path == "src/api.rs"));
}

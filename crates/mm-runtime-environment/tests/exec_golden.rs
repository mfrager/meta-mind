//! Phase 1 exit artifact: golden `ExecResult` JSON (§4 P1).

use mm_runtime_environment::{ExecutionResult, ResourceUsage, TruncationInfo};

#[test]
fn golden_exec_result_json() {
    let result = ExecutionResult {
        stdout: "mean=3.5\n".into(),
        stderr: String::new(),
        exit_status: 0,
        truncated: TruncationInfo {
            truncated: false,
            bytes_kept: 9,
            bytes_total: 9,
        },
        resource_usage: ResourceUsage {
            commands_used: 1,
            output_bytes: 9,
            duration_ms: 180,
        },
        cancelled: false,
        stopped: true,
    };
    let value = serde_json::to_value(&result).unwrap();
    insta::assert_json_snapshot!(value, @r###"
    {
      "cancelled": false,
      "exit_status": 0,
      "resource_usage": {
        "commands_used": 1,
        "duration_ms": 180,
        "output_bytes": 9
      },
      "stderr": "",
      "stdout": "mean=3.5\n",
      "stopped": true,
      "truncated": {
        "bytes_kept": 9,
        "bytes_total": 9,
        "truncated": false
      }
    }
    "###);
    // Round-trip: the golden file is the contract.
    let back: ExecutionResult = serde_json::from_value(value).unwrap();
    assert_eq!(back, result);
    assert!(back.success());
}

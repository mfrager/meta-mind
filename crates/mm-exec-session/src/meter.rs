//! Unified meter: gateway + shell + runtime usage in one snapshot (§14.10).
//!
//! Visibility only — the host enforces ceilings independently before every
//! call. The meter never authorizes anything.

use std::sync::atomic::{AtomicU64, Ordering};

/// Remaining-budget view carried inside the snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BudgetSnapshot {
    /// Percent of the task budget remaining (0–100).
    pub percent_remaining: u64,
    /// True when any ceiling has been hit.
    pub exhausted: bool,
}

/// One point-in-time meter reading (`/runtime/meter`).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MeterSnapshot {
    /// LLM input tokens (gateway).
    pub llm_input_tokens: u64,
    /// LLM output tokens (gateway).
    pub llm_output_tokens: u64,
    /// Cached tokens (gateway).
    pub llm_cached_tokens: u64,
    /// Estimated LLM cost in micro-dollars.
    pub llm_cost_micros: u64,
    /// Shell commands executed (bashkit).
    pub shell_commands: u64,
    /// Runtime executions (manager).
    pub runtime_executions: u64,
    /// Runtime CPU milliseconds.
    pub runtime_cpu_ms: u64,
    /// Runtime wall milliseconds.
    pub runtime_wall_ms: u64,
    /// Workspace bytes.
    pub workspace_bytes: u64,
    /// Artifact bytes written.
    pub artifact_bytes_written: u64,
    /// Session elapsed milliseconds.
    pub elapsed_ms: u64,
    /// Remaining budget view.
    pub remaining_budget: BudgetSnapshot,
}

/// Per-session atomic counters. Cheap to update, trivial to render.
#[derive(Debug, Default)]
pub struct SessionMeter {
    llm_input_tokens: AtomicU64,
    llm_output_tokens: AtomicU64,
    llm_cached_tokens: AtomicU64,
    llm_cost_micros: AtomicU64,
    shell_commands: AtomicU64,
    runtime_executions: AtomicU64,
    runtime_cpu_ms: AtomicU64,
    runtime_wall_ms: AtomicU64,
    workspace_bytes: AtomicU64,
    artifact_bytes_written: AtomicU64,
}

impl SessionMeter {
    /// Zeroed meter.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record gateway usage (one assistant turn).
    pub fn record_llm(&self, input: u64, output: u64, cached: u64, cost_micros: u64) {
        self.llm_input_tokens.fetch_add(input, Ordering::Relaxed);
        self.llm_output_tokens.fetch_add(output, Ordering::Relaxed);
        self.llm_cached_tokens.fetch_add(cached, Ordering::Relaxed);
        self.llm_cost_micros
            .fetch_add(cost_micros, Ordering::Relaxed);
    }

    /// Record one shell command.
    pub fn record_command(&self) {
        self.shell_commands.fetch_add(1, Ordering::Relaxed);
    }

    /// Record one runtime execution with CPU/wall time.
    pub fn record_execution(&self, cpu_ms: u64, wall_ms: u64) {
        self.runtime_executions.fetch_add(1, Ordering::Relaxed);
        self.runtime_cpu_ms.fetch_add(cpu_ms, Ordering::Relaxed);
        self.runtime_wall_ms.fetch_add(wall_ms, Ordering::Relaxed);
    }

    /// Record workspace growth.
    pub fn record_workspace(&self, workspace_bytes: u64, artifact_bytes: u64) {
        self.workspace_bytes
            .store(workspace_bytes, Ordering::Relaxed);
        self.artifact_bytes_written
            .fetch_add(artifact_bytes, Ordering::Relaxed);
    }

    /// Read a consistent-enough snapshot.
    #[must_use]
    pub fn snapshot(&self, elapsed_ms: u64, percent_remaining: u64) -> MeterSnapshot {
        MeterSnapshot {
            llm_input_tokens: self.llm_input_tokens.load(Ordering::Relaxed),
            llm_output_tokens: self.llm_output_tokens.load(Ordering::Relaxed),
            llm_cached_tokens: self.llm_cached_tokens.load(Ordering::Relaxed),
            llm_cost_micros: self.llm_cost_micros.load(Ordering::Relaxed),
            shell_commands: self.shell_commands.load(Ordering::Relaxed),
            runtime_executions: self.runtime_executions.load(Ordering::Relaxed),
            runtime_cpu_ms: self.runtime_cpu_ms.load(Ordering::Relaxed),
            runtime_wall_ms: self.runtime_wall_ms.load(Ordering::Relaxed),
            workspace_bytes: self.workspace_bytes.load(Ordering::Relaxed),
            artifact_bytes_written: self.artifact_bytes_written.load(Ordering::Relaxed),
            elapsed_ms,
            remaining_budget: BudgetSnapshot {
                percent_remaining,
                exhausted: percent_remaining == 0,
            },
        }
    }
}

/// Render `/runtime/meter` compact text (§14.10 golden).
#[must_use]
pub fn render_meter(snapshot: &MeterSnapshot) -> String {
    let dollars = snapshot.llm_cost_micros as f64 / 1_000_000.0;
    let elapsed_s = snapshot.elapsed_ms as f64 / 1000.0;
    let runtime_s = snapshot.runtime_wall_ms as f64 / 1000.0;
    let workspace_mb = snapshot.workspace_bytes as f64 / (1024.0 * 1024.0);
    format!(
        "Session elapsed: {:02}:{:02}\n\
         LLM input tokens: {}    output: {}    cached: {}\n\
         Estimated LLM cost: ${dollars:.3}\n\
         Shell commands: {}          Runtime executions: {}\n\
         Runtime time: {runtime_s:.1}s         Workspace: {workspace_mb:.1} MB\n\
         Remaining: {}% of task budget",
        (elapsed_s as u64) / 60,
        (elapsed_s as u64) % 60,
        snapshot.llm_input_tokens,
        snapshot.llm_output_tokens,
        snapshot.llm_cached_tokens,
        snapshot.shell_commands,
        snapshot.runtime_executions,
        snapshot.remaining_budget.percent_remaining,
    )
}

/// One-line footer appended after each turn (`[harness] turn …`).
#[must_use]
pub fn render_meter_footer(
    turn: u64,
    context_tokens: u64,
    snapshot: &MeterSnapshot,
    elapsed_min: f64,
) -> String {
    format!(
        "[harness] turn {turn} | context {context_tokens} tokens | total in {} (cached {}) out {} | ${:.3} | {elapsed_min:.1} min elapsed",
        snapshot.llm_input_tokens,
        snapshot.llm_cached_tokens,
        snapshot.llm_output_tokens,
        snapshot.llm_cost_micros as f64 / 1_000_000.0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meter_reconciles_with_recorded_events() {
        let meter = SessionMeter::new();
        meter.record_llm(100, 50, 20, 8_300);
        meter.record_llm(200, 70, 0, 12_000);
        meter.record_command();
        meter.record_command();
        meter.record_execution(140, 180);
        let snap = meter.snapshot(252_000, 41);
        assert_eq!(snap.llm_input_tokens, 300);
        assert_eq!(snap.llm_output_tokens, 120);
        assert_eq!(snap.shell_commands, 2);
        assert_eq!(snap.runtime_executions, 1);
        assert_eq!(snap.runtime_cpu_ms, 140);
        let text = render_meter(&snap);
        assert!(text.contains("LLM input tokens: 300"));
        assert!(text.contains("Shell commands: 2"));
        assert!(text.contains("Remaining: 41%"));
        let footer = render_meter_footer(7, 18_450, &snap, 4.2);
        assert!(footer.starts_with("[harness] turn 7"));
        assert!(footer.contains("context 18450 tokens"));
    }

    #[test]
    fn golden_meter_rendering() {
        let snap = MeterSnapshot {
            llm_input_tokens: 18_450,
            llm_output_tokens: 3_120,
            llm_cached_tokens: 12_000,
            llm_cost_micros: 83_000,
            shell_commands: 27,
            runtime_executions: 8,
            runtime_cpu_ms: 11_000,
            runtime_wall_ms: 14_200,
            workspace_bytes: 3_981_312,
            artifact_bytes_written: 1024,
            elapsed_ms: 252_000,
            remaining_budget: BudgetSnapshot {
                percent_remaining: 41,
                exhausted: false,
            },
        };
        let text = render_meter(&snap);
        insta::assert_snapshot!(text, @r"
        Session elapsed: 04:12
        LLM input tokens: 18450    output: 3120    cached: 12000
        Estimated LLM cost: $0.083
        Shell commands: 27          Runtime executions: 8
        Runtime time: 14.2s         Workspace: 3.8 MB
        Remaining: 41% of task budget
        ");
    }
}

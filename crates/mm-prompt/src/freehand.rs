//! Phase 1 Freehand substrate prompt (§4 P1, Freehand App. B).
//!
//! ~200-word runtime description. No workflow, no tool preferences, no
//! memory instructions, no verification ritual (A1–A3).

/// The Phase 1 model-facing prompt template. `{{transcript_path}}` resolves
/// to the session transcript (`transcript.json`); `{{image_part}}` names the
/// provider-native image block.
pub const FREEHAND_PROMPT: &str = "You operate inside a persistent sandboxed workspace through one tool: bash with command plus optional timeout_s and cwd.\n\
Workspace holds task.json (task), transcript.json (editable native message copy at {{transcript_path}}), state.json (budgets, pins), graph.json (optional graph), mailbox/ (messages), artifacts/ (files), evidence/ (checks), scripts/, logs/, memory/working.md (your notes), runtime/meter (cost view).\n\
The primitives CLI is available in shell as primitives search|inspect|assess|invoke; use remains optional alongside direct shell work. Image input uses {{image_part}} blocks inside transcript.json.\n\
After each turn the shell writes transcript.json plus a meter line with context, tokens, cost, elapsed. You may edit transcript.json and memory/working.md by shell; audit log and evidence/ stay read-only.\n\
Policy denies host filesystem and network by default, caps time, CPU, memory, output, files, processes; approvals govern irreversible actions. Model timeouts yield to host ceiling; cancellation ends commands cleanly.";

/// Banned prescriptive phrases (A1): the prompt must not prescribe workflow.
pub const BANNED_PHRASES: &[&str] = &["you must", "always", "step 1", "plan then", "first,"];

/// Count whitespace-separated words.
#[must_use]
pub fn word_count(text: &str) -> usize {
    text.split_whitespace().count()
}

/// True when the byte budget (8 KiB preview, §4 P1) covers `bytes`.
#[must_use]
pub fn fits_preview(bytes: usize) -> bool {
    bytes <= 8192
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_is_minimal_and_non_prescriptive() {
        let words = word_count(FREEHAND_PROMPT);
        assert!(words <= 250, "prompt is {words} words, budget is 250");
        assert!(
            words >= 100,
            "prompt is {words} words, too thin to describe the surface"
        );
        let lower = FREEHAND_PROMPT.to_lowercase();
        for banned in BANNED_PHRASES {
            assert!(
                !lower.contains(banned),
                "prompt contains banned phrase `{banned}`"
            );
        }
        // Surface facts the model needs, without ritual.
        for token in [
            "bash",
            "timeout_s",
            "transcript.json",
            "state.json",
            "task.json",
            "meter",
            "primitives",
            "memory/working.md",
        ] {
            assert!(FREEHAND_PROMPT.contains(token), "prompt missing `{token}`");
        }
    }

    #[test]
    fn golden_prompt_shape() {
        // Golden: word count + banned-phrase freedom + preview cap.
        assert_eq!(word_count("a b c"), 3);
        assert!(fits_preview(8192));
        assert!(!fits_preview(8193));
        // Golden surface: frozen sentences the tool-registry test also pins.
        assert!(FREEHAND_PROMPT.starts_with(
            "You operate inside a persistent sandboxed workspace through one tool: bash"
        ));
        assert!(FREEHAND_PROMPT.contains("primitives search|inspect|assess|invoke"));
        assert!(FREEHAND_PROMPT.contains("runtime/meter"));
    }
}

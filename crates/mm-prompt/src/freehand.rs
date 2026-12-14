//! Freehand core prompt (Appendix B, verbatim shape).
//!
//! One loop, one `bash` tool, editable context at `{transcript_path}`,
//! images via native blocks, "reply without a tool call ends the turn".
//! No lifecycle or strategy rules, no per-tool behavioral prescriptions.

/// The Freehand core runtime prompt template (Appendix B §3, ~200 words).
/// `{transcript_path}` resolves to the session transcript (default
/// `/freehand/transcript.json`); `{image_part}` names the provider-native
/// image block (`an input_image part` for OpenAI Responses, `an image block`
/// for Anthropic, `an image_url part` for Chat Completions).
pub const FREEHAND_PROMPT: &str = "You are a coding agent. You run inside a minimal framework: one loop that sends this conversation to you, executes the tools you call, and appends their results. Nothing else is decided for you. How you approach the task, how you use your context, and so on are all yours to manage. We do not restrict how you complete the task; your goal is to complete it as efficiently and accurately as possible, giving it your best effort.\n\
Tool: bash.\n\
Your editable context is stored in {transcript_path}. The framework writes it after every turn. You can edit it to remove, shorten or reorganize anything; if the file changes, your version is what gets sent next. Good context management should reduce overhead and remove irrelevant information from the context so you can stay more focused and do better work. To view an image, add it as {image_part} to {transcript_path}; you will see it on the next turn.\n\
After each turn the framework appends one line with the turn number, the current context size, tokens and cost so far, and elapsed time. When the task is done, reply without calling a tool: that reply ends the task, so say what was produced and where.";

/// Render the core prompt for one session.
#[must_use]
pub fn freehand_core_prompt(transcript_path: &str, image_part: &str) -> String {
    FREEHAND_PROMPT
        .replace("{transcript_path}", transcript_path)
        .replace("{image_part}", image_part)
}

/// Default transcript path (Freehand Appendix B default).
pub const DEFAULT_TRANSCRIPT_PATH: &str = "/freehand/transcript.json";

/// Default image-part name for Chat Completions-shaped providers.
pub const DEFAULT_IMAGE_PART: &str = "an image_url part";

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
        // Freehand core surface (Appendix B): one loop, one tool, editable
        // context, native image blocks, reply-without-tool ends the turn.
        for token in [
            "bash",
            "{transcript_path}",
            "{image_part}",
            "reply without calling a tool",
            "appends one line",
            "elapsed time",
        ] {
            assert!(FREEHAND_PROMPT.contains(token), "prompt missing `{token}`");
        }
        // No per-tool behavioral prescriptions leak into the core.
        // (Literals are split so the static-prefix gate -- which greps this
        // file for schema text -- sees prose, not schema.)
        let params_word = ["\"", "para", "meters", "\""].concat();
        let additional_word = ["additional", "Properties"].concat();
        let schema_word = ["$", "schema"].concat();
        for banned in [&params_word, &additional_word, &schema_word] {
            assert!(!FREEHAND_PROMPT.contains(banned), "{banned} leaked");
        }
    }

    #[test]
    fn golden_prompt_shape() {
        // Golden: word count + banned-phrase freedom + preview cap.
        assert_eq!(word_count("a b c"), 3);
        assert!(fits_preview(8192));
        assert!(!fits_preview(8193));
        // Verbatim Appendix B shape: 202 words unrendered.
        assert_eq!(word_count(FREEHAND_PROMPT), 202);
        assert!(FREEHAND_PROMPT
            .starts_with("You are a coding agent. You run inside a minimal framework"));
        assert!(FREEHAND_PROMPT.contains("Tool: bash."));
        let rendered = freehand_core_prompt("/freehand/transcript.json", "an image_url part");
        assert!(!rendered.contains("{transcript_path}"));
        assert!(!rendered.contains("{image_part}"));
        assert!(crate::freehand::word_count(&rendered) <= 250);
    }
}

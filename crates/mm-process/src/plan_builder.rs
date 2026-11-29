//! The plan builder: classify, generate, decode, verify-decode.
//!
//! The markdown path is a two-pass build (classify, generate) plus
//! deterministic validation. Flat and tree plans run all four passes; the
//! builder's Pass 4 reuses the judge prompt/schema conventions, not the
//! turn-scoped `VerificationBackend` trait (whose inputs are a `ProcessResult`
//! and a `VerifyContext`). A failing pass is retried with the validator error
//! appended, up to `max_decode_retries`, then the build fails instead of
//! silently downgrading to markdown.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::{ProcessError, Result};

/// The largest markdown plan.
pub const MAX_MARKDOWN_CHARS: usize = 64 * 1024;

/// Which shape to build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanType {
    /// Sequential steps with dependency guards.
    Flat,
    /// Depth-bounded branches.
    Tree,
    /// Heading sections, no decoded structure.
    Markdown,
    /// Let Pass 1 decide.
    Auto,
}

impl PlanType {
    /// Parse the stored form.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "flat" => Some(PlanType::Flat),
            "tree" => Some(PlanType::Tree),
            "markdown" => Some(PlanType::Markdown),
            "auto" => Some(PlanType::Auto),
            _ => None,
        }
    }
}

/// One decoded step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanStepDraft {
    /// Execution order, 1-based.
    pub order: u32,
    /// Non-empty title.
    pub title: String,
    /// Optional detail.
    #[serde(default)]
    pub detail: Option<String>,
    /// Tree depth (0 for flat).
    #[serde(default)]
    pub depth: u32,
    /// Orders this step depends on (flat).
    #[serde(default)]
    pub deps: Vec<u32>,
}

/// The builder output, persisted via the `Plan` store (never RDF directly).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanDraft {
    /// Resolved plan type (never `Auto`).
    pub plan_type: PlanType,
    /// Markdown plan.
    pub markdown: String,
    /// Decoded steps (flat/tree only).
    #[serde(default)]
    pub steps: Vec<PlanStepDraft>,
}

/// The plan builder.
pub struct PlanBuilder {
    client: Arc<dyn mm_llm::LlmClient>,
    model: String,
    max_steps: usize,
    max_tree_depth: u32,
    max_decode_retries: u32,
}

impl std::fmt::Debug for PlanBuilder {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PlanBuilder")
            .field("model", &self.model)
            .finish_non_exhaustive()
    }
}

impl PlanBuilder {
    /// Build over any `LlmClient` (a scripted mock in tests).
    pub fn new(
        client: Arc<dyn mm_llm::LlmClient>,
        model: impl Into<String>,
        max_steps: usize,
        max_tree_depth: u32,
        max_decode_retries: u32,
    ) -> Self {
        Self {
            client,
            model: model.into(),
            max_steps: max_steps.max(1),
            max_tree_depth: max_tree_depth.max(1),
            max_decode_retries: max_decode_retries.max(1),
        }
    }

    /// Build a plan: classify always; markdown stops after generate; flat and
    /// tree run decode plus the judge pass.
    pub async fn build(
        &self,
        session_id: &str,
        request: &str,
        hint: Option<PlanType>,
    ) -> Result<PlanDraft> {
        let (classified, _complexity, _estimated) = self.classify(request).await?;
        let plan_type = match hint {
            Some(PlanType::Auto) | None => classified,
            Some(explicit) => explicit,
        };
        let plan_type = if plan_type == PlanType::Auto {
            PlanType::Flat
        } else {
            plan_type
        };
        let markdown = self.generate(request, plan_type).await?;
        if plan_type == PlanType::Markdown {
            return Ok(PlanDraft {
                plan_type,
                markdown,
                steps: vec![],
            });
        }
        let steps = self
            .decode_with_judge(session_id, request, &markdown, plan_type)
            .await?;
        Ok(PlanDraft {
            plan_type,
            markdown,
            steps,
        })
    }

    /// Pass 1: classify the request.
    async fn classify(&self, request: &str) -> Result<(PlanType, String, u32)> {
        let schema = json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["plan_type", "complexity", "estimated_steps", "reasoning"],
            "properties": {
                "plan_type": { "type": "string", "enum": ["flat", "tree", "markdown"] },
                "complexity": { "type": "string" },
                "estimated_steps": { "type": "integer", "minimum": 1, "maximum": 50 },
                "reasoning": { "type": "string" }
            }
        });
        let system = format!(
            "Classify the request into exactly one plan_type (flat, tree, or markdown). Reply with JSON only, matching this schema: {schema}."
        );
        let mut extra: Option<String> = None;
        for _ in 0..=self.max_decode_retries {
            let prompt = match extra.as_deref() {
                Some(repair) => format!("{system}\nRequest: {request}\nPrevious output was invalid: {repair}. Reply with corrected JSON only."),
                None => format!("{system}\nRequest: {request}"),
            };
            let text = self.call(mm_llm::Purpose::Classify, &prompt, 512).await?;
            match parse_classify(&text) {
                Ok(classified) => return Ok(classified),
                Err(error) => extra = Some(error),
            }
        }
        Err(ProcessError::PlanDecodeInvalid(format!(
            "classify failed after {} attempts: {}",
            self.max_decode_retries + 1,
            extra.unwrap_or_default()
        )))
    }

    /// Pass 2: generate the markdown plan.
    async fn generate(&self, request: &str, plan_type: PlanType) -> Result<String> {
        let hint = match plan_type {
            PlanType::Flat => "a simple sequence of steps",
            PlanType::Tree => "branches of depth at most 3",
            PlanType::Markdown | PlanType::Auto => "unconstrained sections",
        };
        let system = format!(
            "Write a markdown plan for the request ({hint}). Use ## headings for sections. Reply with markdown only, at most {MAX_MARKDOWN_CHARS} characters."
        );
        let mut extra: Option<String> = None;
        for _ in 0..=self.max_decode_retries {
            let prompt = match extra.as_deref() {
                Some(repair) => {
                    format!("{system}\nRequest: {request}\nPrevious output was invalid: {repair}.")
                }
                None => format!("{system}\nRequest: {request}"),
            };
            let text = self.call(mm_llm::Purpose::Plan, &prompt, 4096).await?;
            let text = text.trim().to_owned();
            if text.is_empty() {
                extra = Some("empty plan".into());
                continue;
            }
            if text.chars().count() > MAX_MARKDOWN_CHARS {
                extra = Some("plan exceeds 64 KiB".into());
                continue;
            }
            return Ok(text);
        }
        Err(ProcessError::PlanDecodeInvalid(format!(
            "generate failed after {} attempts: {}",
            self.max_decode_retries + 1,
            extra.unwrap_or_default()
        )))
    }

    /// Passes 3-4: decode flat/tree JSON, then judge faithfulness.
    async fn decode_with_judge(
        &self,
        _session_id: &str,
        request: &str,
        markdown: &str,
        plan_type: PlanType,
    ) -> Result<Vec<PlanStepDraft>> {
        let mut extra: Option<String> = None;
        for _ in 0..=self.max_decode_retries {
            let steps = self
                .decode_once(markdown, plan_type, extra.as_deref())
                .await?;
            if let Err(error) =
                validate_steps(&steps, plan_type, self.max_steps, self.max_tree_depth)
            {
                extra = Some(error);
                continue;
            }
            match self.judge(request, markdown, &steps).await? {
                JudgeVerdict::Faithful => return Ok(steps),
                JudgeVerdict::Unfaithful { reasoning } => {
                    extra = Some(format!("unfaithful decode: {reasoning}"));
                }
            }
        }
        Err(ProcessError::PlanDecodeInvalid(format!(
            "decode failed after {} attempts: {}",
            self.max_decode_retries + 1,
            extra.unwrap_or_default()
        )))
    }

    /// Pass 3: decode the markdown into JSON steps.
    async fn decode_once(
        &self,
        markdown: &str,
        plan_type: PlanType,
        repair: Option<&str>,
    ) -> Result<Vec<PlanStepDraft>> {
        let schema = json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["steps"],
            "properties": {
                "steps": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": 50,
                    "items": {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["order", "title"],
                        "properties": {
                            "order": { "type": "integer", "minimum": 1 },
                            "title": { "type": "string", "minLength": 1 },
                            "detail": { "type": "string" },
                            "depth": { "type": "integer", "minimum": 0 },
                            "deps": { "type": "array", "items": { "type": "integer", "minimum": 1 } }
                        }
                    }
                }
            }
        });
        let kind = match plan_type {
            PlanType::Tree => "a tree (depth at most 3, deps empty)",
            _ => "a flat list (depth 0, deps refer to earlier orders)",
        };
        let mut prompt = format!(
            "Decode the markdown plan into {kind} JSON steps matching this schema: {schema}.\nMarkdown:\n{markdown}"
        );
        if let Some(repair) = repair {
            prompt.push_str(&format!(
                "\nPrevious output was invalid: {repair}. Reply with corrected JSON only."
            ));
        }
        for _ in 0..=self.max_decode_retries {
            let text = self.call(mm_llm::Purpose::Extract, &prompt, 4096).await?;
            match parse_steps(&text) {
                Ok(steps) => {
                    if let Err(error) =
                        validate_steps(&steps, plan_type, self.max_steps, self.max_tree_depth)
                    {
                        prompt.push_str(&format!("\nPrevious output was invalid: {error}. Reply with corrected JSON only."));
                        continue;
                    }
                    return Ok(steps);
                }
                Err(error) => {
                    prompt.push_str(&format!(
                        "\nPrevious output was invalid: {error}. Reply with corrected JSON only."
                    ));
                }
            }
        }
        Err(ProcessError::PlanDecodeInvalid(
            "decode produced no valid steps".into(),
        ))
    }

    /// Pass 4: judge whether the decode is faithful to the markdown.
    async fn judge(
        &self,
        request: &str,
        markdown: &str,
        steps: &[PlanStepDraft],
    ) -> Result<JudgeVerdict> {
        let schema = json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["pass", "reasoning", "confidence"],
            "properties": {
                "pass": { "type": "boolean" },
                "reasoning": { "type": "string" },
                "confidence": { "type": "number", "minimum": 0, "maximum": 1 }
            }
        });
        let prompt = format!(
            "Request: {request}\nMarkdown:\n{markdown}\nDecoded steps: {}\nIs every decoded step faithful to the markdown (no invented or dropped work)? Reply with JSON only matching {schema}.",
            serde_json::to_value(steps).unwrap_or_default()
        );
        let mut extra: Option<String> = None;
        for _ in 0..=self.max_decode_retries {
            let attempt = match extra.as_deref() {
                Some(repair) => format!("{prompt}\nPrevious output was invalid: {repair}. Reply with corrected JSON only."),
                None => prompt.clone(),
            };
            let text = self.call(mm_llm::Purpose::Critique, &attempt, 512).await?;
            match parse_judge(&text) {
                Ok(verdict) => return Ok(verdict),
                Err(error) => extra = Some(error),
            }
        }
        Err(ProcessError::PlanDecodeInvalid(format!(
            "judge failed after {} attempts: {}",
            self.max_decode_retries + 1,
            extra.unwrap_or_default()
        )))
    }

    async fn call(
        &self,
        purpose: mm_llm::Purpose,
        prompt: &str,
        max_tokens: u32,
    ) -> Result<String> {
        let mut llm_request = mm_llm::LlmRequest::new(
            purpose,
            vec![
                mm_llm::Message::system(
                    "You are a plan builder. Reply with exactly the requested format and nothing else.",
                ),
                mm_llm::Message::user(prompt.to_owned()),
            ],
        )
        .with_model(self.model.clone())
        .with_cache(mm_llm::CacheMode::Bypass);
        llm_request.max_tokens = max_tokens;
        llm_request.temperature = 0.0;
        let response = self.client.complete(&llm_request).await?;
        Ok(response.text)
    }
}

/// The judge's verdict on a decode.
#[derive(Debug, Clone, PartialEq)]
pub enum JudgeVerdict {
    /// The decode is faithful.
    Faithful,
    /// The decode must be retried with this reasoning appended.
    Unfaithful {
        /// Why the decode is unfaithful.
        reasoning: String,
    },
}

fn strip_fences(text: &str) -> String {
    let text = text.trim();
    let text = text
        .strip_prefix("```json")
        .or_else(|| text.strip_prefix("```"))
        .unwrap_or(text);
    text.strip_suffix("```").unwrap_or(text).trim().to_owned()
}

fn parse_classify(text: &str) -> std::result::Result<(PlanType, String, u32), String> {
    let value: Value =
        serde_json::from_str(&strip_fences(text)).map_err(|error| error.to_string())?;
    let plan_type = value
        .get("plan_type")
        .and_then(Value::as_str)
        .and_then(PlanType::parse)
        .filter(|plan_type| *plan_type != PlanType::Auto)
        .ok_or_else(|| "invalid plan_type enum".to_owned())?;
    let complexity = value
        .get("complexity")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_owned();
    let estimated = value
        .get("estimated_steps")
        .and_then(Value::as_u64)
        .unwrap_or(1) as u32;
    Ok((plan_type, complexity, estimated.max(1)))
}

fn parse_steps(text: &str) -> std::result::Result<Vec<PlanStepDraft>, String> {
    let value: Value =
        serde_json::from_str(&strip_fences(text)).map_err(|error| error.to_string())?;
    let steps = value
        .get("steps")
        .ok_or_else(|| "missing steps".to_owned())?;
    serde_json::from_value::<Vec<PlanStepDraft>>(steps.clone()).map_err(|error| error.to_string())
}

fn parse_judge(text: &str) -> std::result::Result<JudgeVerdict, String> {
    let value: Value =
        serde_json::from_str(&strip_fences(text)).map_err(|error| error.to_string())?;
    let pass = value
        .get("pass")
        .and_then(Value::as_bool)
        .ok_or_else(|| "missing pass".to_owned())?;
    let reasoning = value
        .get("reasoning")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    if pass {
        Ok(JudgeVerdict::Faithful)
    } else {
        Ok(JudgeVerdict::Unfaithful { reasoning })
    }
}

/// Validate decoded steps. Every rejection names its reason.
pub fn validate_steps(
    steps: &[PlanStepDraft],
    plan_type: PlanType,
    max_steps: usize,
    max_tree_depth: u32,
) -> std::result::Result<(), String> {
    if steps.is_empty() || steps.len() > max_steps.max(1) {
        return Err(format!("plan must have 1..={} steps", max_steps.max(1)));
    }
    let mut orders = std::collections::BTreeSet::new();
    for step in steps {
        if step.title.trim().is_empty() {
            return Err("step title must not be empty".into());
        }
        if !orders.insert(step.order) {
            return Err(format!("duplicate step order {}", step.order));
        }
    }
    if plan_type == PlanType::Tree {
        for step in steps {
            if step.depth > max_tree_depth {
                return Err(format!(
                    "tree depth {} exceeds the cap of {max_tree_depth}",
                    step.depth
                ));
            }
        }
    }
    if plan_type == PlanType::Flat {
        for step in steps {
            for dependency in &step.deps {
                if dependency >= &step.order {
                    return Err(format!(
                        "flat step `{}` depends on a later or missing step",
                        step.title
                    ));
                }
                if !orders.contains(dependency) {
                    return Err(format!(
                        "flat step `{}` depends on unknown order {dependency}",
                        step.title
                    ));
                }
            }
        }
        // Acyclicity follows from deps-only-earlier, but check explicitly so a
        // future shape change cannot silently introduce a cycle.
        let mut visited = std::collections::BTreeSet::new();
        let by_order: std::collections::BTreeMap<u32, &PlanStepDraft> =
            steps.iter().map(|step| (step.order, step)).collect();
        for step in steps {
            let mut chain = vec![step.order];
            let mut cursor = step.order;
            while let Some(current) = by_order.get(&cursor) {
                if current.deps.is_empty() {
                    break;
                }
                cursor = current.deps[0];
                if !visited.insert((step.order, cursor)) && chain.contains(&cursor) {
                    return Err("flat dependencies contain a cycle".into());
                }
                chain.push(cursor);
            }
            visited.clear();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_rejects_bad_enums() {
        assert!(parse_classify(r#"{"plan_type":"graph"}"#).is_err());
        let (plan_type, _, _) = parse_classify(
            r#"{"plan_type":"flat","complexity":"low","estimated_steps":3,"reasoning":"x"}"#,
        )
        .unwrap();
        assert_eq!(plan_type, PlanType::Flat);
    }

    #[test]
    fn step_validation_names_each_rejection() {
        let good = vec![PlanStepDraft {
            order: 1,
            title: "One".into(),
            detail: None,
            depth: 0,
            deps: vec![],
        }];
        assert!(validate_steps(&good, PlanType::Flat, 50, 3).is_ok());
        assert!(validate_steps(&[], PlanType::Flat, 50, 3).is_err());
        let duplicate = vec![
            PlanStepDraft {
                order: 1,
                title: "One".into(),
                detail: None,
                depth: 0,
                deps: vec![],
            },
            PlanStepDraft {
                order: 1,
                title: "Two".into(),
                detail: None,
                depth: 0,
                deps: vec![],
            },
        ];
        assert!(validate_steps(&duplicate, PlanType::Flat, 50, 3).is_err());
        let deep = vec![PlanStepDraft {
            order: 1,
            title: "One".into(),
            detail: None,
            depth: 4,
            deps: vec![],
        }];
        assert!(validate_steps(&deep, PlanType::Tree, 50, 3).is_err());
        let forward = vec![
            PlanStepDraft {
                order: 1,
                title: "One".into(),
                detail: None,
                depth: 0,
                deps: vec![2],
            },
            PlanStepDraft {
                order: 2,
                title: "Two".into(),
                detail: None,
                depth: 0,
                deps: vec![],
            },
        ];
        assert!(validate_steps(&forward, PlanType::Flat, 50, 3).is_err());
    }
}

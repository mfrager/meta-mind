//! Compact frame update parsing and planning modes.

use serde_json::Value;

use crate::conversation::frame::{FrameFact, FrameLimits, FrameStatus, NextAction};

/// Planning mode chosen by the model inside the frame update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameMode {
    NewFrame,
    ContinueFrame,
    InterruptFrame,
}

impl FrameMode {
    fn parse(value: &str) -> Option<Self> {
        Some(match value.trim() {
            "new_frame" => FrameMode::NewFrame,
            "continue_frame" => FrameMode::ContinueFrame,
            "interrupt_frame" => FrameMode::InterruptFrame,
            _ => return None,
        })
    }
}

/// One parsed frame update. Omitted fields keep the current frame value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameUpdate {
    pub mode: FrameMode,
    pub frame_id: Option<String>,
    pub goal: Option<String>,
    pub status: Option<FrameStatus>,
    pub known: Option<Vec<FrameFact>>,
    pub missing: Option<Vec<String>>,
    pub next: Option<NextAction>,
    pub plan: Option<Vec<String>>,
}

impl FrameUpdate {
    /// True when the update carries no frame field other than mode and id.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.goal.is_none()
            && self.status.is_none()
            && self.known.is_none()
            && self.missing.is_none()
            && self.next.is_none()
            && self.plan.is_none()
    }
}

/// Parse and validate one compact or expanded frame update.
pub fn parse_update(raw: &str, limits: &FrameLimits) -> Result<FrameUpdate, String> {
    if raw.len() > limits.max_update_bytes {
        return Err(format!(
            "frame update is {} bytes (limit {})",
            raw.len(),
            limits.max_update_bytes
        ));
    }
    if raw.trim().is_empty() {
        return Err("frame update must not be empty".into());
    }
    let value: Value =
        serde_json::from_str(raw).map_err(|error| format!("malformed frame update: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "frame update must be a JSON object".to_string())?;
    for key in object.keys() {
        if !matches!(
            key.as_str(),
            "mode" | "frame_id" | "goal" | "status" | "known" | "missing" | "next" | "plan"
        ) {
            return Err(format!("unknown frame update field `{key}`"));
        }
    }

    let mode_text = object
        .get("mode")
        .and_then(Value::as_str)
        .ok_or_else(|| "frame update requires string `mode`".to_string())?;
    let mode = FrameMode::parse(mode_text)
        .ok_or_else(|| format!("invalid frame mode `{mode_text}`"))?;

    let frame_id = optional_string(object.get("frame_id"), "frame_id")?;
    if let Some(id) = &frame_id {
        if id.trim().is_empty() {
            return Err("frame_id must not be empty".into());
        }
    }

    let goal = optional_string(object.get("goal"), "goal")?;
    if let Some(goal) = &goal {
        if goal.trim().is_empty() {
            return Err("frame goal must not be empty".into());
        }
        if goal.chars().count() > limits.max_goal_chars {
            return Err(format!(
                "frame goal is {} characters (limit {})",
                goal.chars().count(),
                limits.max_goal_chars
            ));
        }
    }

    let status = match object.get("status") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let text = value
                .as_str()
                .ok_or_else(|| "frame status must be a string".to_string())?;
            Some(FrameStatus::parse(text).ok_or_else(|| format!("invalid frame status `{text}`"))?)
        }
    };

    let known = match object.get("known") {
        None | Some(Value::Null) => None,
        Some(value) => Some(parse_known(value, limits)?),
    };

    let missing = match object.get("missing") {
        None | Some(Value::Null) => None,
        Some(value) => Some(parse_string_list(value, "missing", limits.max_missing)?),
    };

    let plan = match object.get("plan") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let items = parse_string_list(value, "plan", limits.max_plan)?;
            for milestone in &items {
                if milestone.chars().count() > limits.max_plan_item_chars {
                    return Err(format!(
                        "frame plan milestone is {} characters (limit {})",
                        milestone.chars().count(),
                        limits.max_plan_item_chars
                    ));
                }
            }
            Some(items)
        }
    };

    let next = match object.get("next") {
        None | Some(Value::Null) => None,
        Some(value) => Some(parse_next(value)?),
    };

    let update = FrameUpdate {
        mode,
        frame_id,
        goal,
        status,
        known,
        missing,
        next,
        plan,
    };
    if mode == FrameMode::NewFrame && update.goal.is_none() {
        return Err("new_frame requires a non-empty goal".into());
    }
    if update.is_empty() {
        return Err("frame update has no fields to apply".into());
    }
    Ok(update)
}

fn optional_string(value: Option<&Value>, name: &str) -> Result<Option<String>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_str()
            .map(|text| Some(text.to_string()))
            .ok_or_else(|| format!("frame {name} must be a string")),
    }
}

fn parse_known(value: &Value, limits: &FrameLimits) -> Result<Vec<FrameFact>, String> {
    let items = value
        .as_array()
        .ok_or_else(|| "frame known must be an array".to_string())?;
    if items.len() > limits.max_known {
        return Err(format!(
            "frame has {} known facts (limit {})",
            items.len(),
            limits.max_known
        ));
    }
    let mut facts = Vec::with_capacity(items.len());
    for item in items {
        match item {
            Value::String(text) => {
                let (key, fact_value) = text
                    .split_once('=')
                    .ok_or_else(|| format!("known fact `{text}` must use `key=value`"))?;
                let key = key.trim();
                if key.is_empty() {
                    return Err("known fact key must not be empty".into());
                }
                facts.push(FrameFact {
                    key: key.to_string(),
                    value: fact_value.trim().to_string(),
                });
            }
            Value::Object(object) => {
                for key in object.keys() {
                    if !matches!(key.as_str(), "key" | "value") {
                        return Err(format!("unknown known fact field `{key}`"));
                    }
                }
                let key = object
                    .get("key")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "known fact requires string `key`".to_string())?;
                let value = object
                    .get("value")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "known fact requires string `value`".to_string())?;
                if key.trim().is_empty() {
                    return Err("known fact key must not be empty".into());
                }
                facts.push(FrameFact {
                    key: key.trim().to_string(),
                    value: value.to_string(),
                });
            }
            _ => return Err("known fact must be a string or object".into()),
        }
    }
    Ok(facts)
}

fn parse_string_list(value: &Value, name: &str, limit: usize) -> Result<Vec<String>, String> {
    let items = value
        .as_array()
        .ok_or_else(|| format!("frame {name} must be an array"))?;
    if items.len() > limit {
        return Err(format!(
            "frame {name} has {} items (limit {limit})",
            items.len()
        ));
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let text = item
            .as_str()
            .ok_or_else(|| format!("frame {name} items must be strings"))?;
        if text.trim().is_empty() {
            return Err(format!("frame {name} item must not be empty"));
        }
        out.push(text.to_string());
    }
    Ok(out)
}

fn parse_next(value: &Value) -> Result<NextAction, String> {
    match value {
        Value::String(text) => parse_next_string(text),
        Value::Object(object) => parse_next_object(object),
        _ => Err("frame next must be a string or object".into()),
    }
}

fn parse_next_string(text: &str) -> Result<NextAction, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("frame next must not be empty".into());
    }
    let (prefix, rest) = match trimmed.split_once(':') {
        Some((prefix, rest)) => (prefix.trim().to_ascii_lowercase(), Some(rest.trim())),
        None => (trimmed.to_ascii_lowercase(), None),
    };
    let require_arg = |name: &str| -> Result<String, String> {
        let rest = rest.unwrap_or("");
        if rest.is_empty() {
            return Err(format!("frame next `{name}` requires an argument"));
        }
        Ok(rest.to_string())
    };
    let parse_text_arg = |name: &str| -> Result<String, String> {
        let rest = require_arg(name)?;
        if rest.starts_with('"') {
            serde_json::from_str::<String>(&rest)
                .map_err(|error| format!("frame next `{name}` has bad quoted text: {error}"))
        } else {
            Ok(rest)
        }
    };
    match prefix.as_str() {
        "ask" => Ok(NextAction::Ask {
            question: parse_text_arg("ask")?,
        }),
        "clarify" => Ok(NextAction::Clarify {
            question: parse_text_arg("clarify")?,
        }),
        "confirm" => Ok(NextAction::Confirm {
            statement: parse_text_arg("confirm")?,
        }),
        "inform" => Ok(NextAction::Inform {
            topic: parse_text_arg("inform")?,
        }),
        "execute" if rest.is_none() => Ok(NextAction::Execute),
        "delegate" if rest.is_none() => Ok(NextAction::Delegate),
        "wait" if rest.is_none() => Ok(NextAction::Wait),
        "complete" if rest.is_none() => Ok(NextAction::Complete),
        "cancel" if rest.is_none() => Ok(NextAction::Cancel),
        "resume" => Ok(NextAction::Resume {
            frame_id: parse_text_arg("resume")?,
        }),
        _ => Err(format!("invalid frame next `{trimmed}`")),
    }
}

fn parse_next_object(object: &serde_json::Map<String, Value>) -> Result<NextAction, String> {
    let action = object
        .get("action")
        .or_else(|| object.get("type"))
        .and_then(Value::as_str)
        .ok_or_else(|| "frame next object requires string `action`".to_string())?;
    let allowed: &[&str] = match action {
        "ask" | "clarify" => &["action", "type", "question"],
        "confirm" => &["action", "type", "statement"],
        "inform" => &["action", "type", "topic"],
        "resume" => &["action", "type", "frame_id"],
        "execute" | "delegate" | "wait" | "complete" | "cancel" => &["action", "type"],
        _ => return Err(format!("invalid frame next action `{action}`")),
    };
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("unknown frame next field `{key}`"));
        }
    }
    let text = |key: &str| -> Result<String, String> {
        let value = object
            .get(key)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("frame next `{action}` requires string `{key}`"))?;
        if value.trim().is_empty() {
            return Err(format!("frame next `{action}` requires non-empty `{key}`"));
        }
        Ok(value.to_string())
    };
    Ok(match action {
        "ask" => NextAction::Ask {
            question: text("question")?,
        },
        "clarify" => NextAction::Clarify {
            question: text("question")?,
        },
        "confirm" => NextAction::Confirm {
            statement: text("statement")?,
        },
        "inform" => NextAction::Inform {
            topic: text("topic")?,
        },
        "execute" => NextAction::Execute,
        "delegate" => NextAction::Delegate,
        "wait" => NextAction::Wait,
        "resume" => NextAction::Resume {
            frame_id: text("frame_id")?,
        },
        "complete" => NextAction::Complete,
        "cancel" => NextAction::Cancel,
        _ => unreachable!("action was checked above"),
    })
}

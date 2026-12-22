//! Context budget math: usable window, thresholds, and hard limit.

use crate::config::ContextConfig;
use crate::error::TalkError;

/// Token limits derived from `[context]` and the optional model window.
#[derive(Debug, Clone, PartialEq)]
pub struct BudgetInfo {
    pub window_tokens: usize,
    pub output_reserve: usize,
    pub safety_margin: f64,
    pub usable_tokens: usize,
    pub compact_at_tokens: usize,
    pub compact_target_tokens: usize,
    pub hard_limit_tokens: usize,
}

impl BudgetInfo {
    /// True when the conversation reached the compaction threshold.
    #[must_use]
    pub fn should_compact(&self, tokens: usize) -> bool {
        tokens >= self.compact_at_tokens
    }

    /// True when the conversation is at or above the hard limit.
    #[must_use]
    pub fn at_hard_limit(&self, tokens: usize) -> bool {
        tokens >= self.hard_limit_tokens
    }

    /// True when the conversation cannot be sent and must be compacted.
    #[must_use]
    pub fn over_hard_limit(&self, tokens: usize) -> bool {
        tokens > self.hard_limit_tokens
    }
}

/// Compute the effective budget from config and an optional model context
/// window. The effective window is the smaller of the configured window and
/// the model window. The output reserve and safety margin are removed from the
/// window before thresholds are taken as percentages.
pub fn compute_budget(
    config: &ContextConfig,
    model_window: Option<usize>,
) -> Result<BudgetInfo, TalkError> {
    let window_tokens = match model_window {
        Some(model) => config.window_tokens.min(model),
        None => config.window_tokens,
    };
    if window_tokens == 0 || config.output_reserve == 0 {
        return Err(TalkError::Context(
            "context window and output_reserve must be above zero".into(),
        ));
    }
    if window_tokens <= config.output_reserve {
        return Err(TalkError::Context(format!(
            "output_reserve {} leaves no prompt budget in a {window_tokens}-token window",
            config.output_reserve
        )));
    }
    if !(config.safety_margin >= 0.0 && config.safety_margin < 0.5) {
        return Err(TalkError::Context(
            "context safety_margin must be within 0.0..<0.5".into(),
        ));
    }
    let base = window_tokens - config.output_reserve;
    let margin = (base as f64 * config.safety_margin).ceil() as usize;
    let usable_tokens = base.saturating_sub(margin);
    let compact_target_tokens = percent(usable_tokens, config.compact_target);
    let compact_at_tokens = percent(usable_tokens, config.compact_at);
    let hard_limit_tokens = percent(usable_tokens, config.hard_limit);
    Ok(BudgetInfo {
        window_tokens,
        output_reserve: config.output_reserve,
        safety_margin: config.safety_margin,
        usable_tokens,
        compact_at_tokens,
        compact_target_tokens,
        hard_limit_tokens,
    })
}

fn percent(usable: usize, percent: u8) -> usize {
    usable / 100 * usize::from(percent) + (usable % 100 * usize::from(percent)) / 100
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> ContextConfig {
        ContextConfig {
            window_tokens: 1000,
            output_reserve: 100,
            safety_margin: 0.0,
            compact_at: 65,
            compact_target: 50,
            hard_limit: 85,
            ..ContextConfig::default()
        }
    }

    #[test]
    fn budget_uses_smaller_window_and_removes_reserve_and_margin() {
        let info = compute_budget(&config(), None).unwrap();
        assert_eq!(info.usable_tokens, 900);
        assert_eq!(info.compact_at_tokens, 585);
        assert_eq!(info.compact_target_tokens, 450);
        assert_eq!(info.hard_limit_tokens, 765);

        let smaller = compute_budget(&config(), Some(800)).unwrap();
        assert_eq!(smaller.window_tokens, 800);
        assert_eq!(smaller.usable_tokens, 700);

        let mut with_margin = config();
        with_margin.safety_margin = 0.1;
        let info = compute_budget(&with_margin, Some(800)).unwrap();
        assert_eq!(info.usable_tokens, 630);
    }
}

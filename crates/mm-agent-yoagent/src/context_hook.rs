//! The context-refresh bridge: Meta-Mind [`ContextService`] as a yoagent
//! [`TurnHook`].
//!
//! The public contract is the generic [`mm_agent::ContextService`]; the hook
//! is an internal adapter detail. Before each model request the loop asks the
//! hook for one transient note appended to the latest user turn. The hook
//! renders the service's [`ContextUpdate`](mm_agent::ContextUpdate) as text:
//! an empty update yields no note, and a failing service yields no note (and
//! a warning) instead of killing the run — the turn proceeds with the
//! previous context.

use std::sync::Arc;

use mm_agent::{ContextService, RunId};
use yoagent::types::{TurnContext, TurnHook};

/// Refreshes Meta-Mind dynamic context before every yoagent turn.
#[derive(Debug)]
pub struct MetaTurnHook {
    context: Arc<dyn ContextService>,
    run_id: RunId,
}

impl MetaTurnHook {
    /// Refresh `context` for `run_id` before each turn.
    pub fn new(context: Arc<dyn ContextService>, run_id: RunId) -> Self {
        Self { context, run_id }
    }
}

#[async_trait::async_trait]
impl TurnHook for MetaTurnHook {
    async fn before_turn(&self, _turn: &TurnContext<'_>) -> Option<String> {
        match self.context.refresh_before_request(&self.run_id).await {
            Ok(update) => {
                let mut note = String::new();
                for message in &update.messages {
                    let text = message.text_content(false);
                    if !text.trim().is_empty() {
                        if !note.is_empty() {
                            note.push('\n');
                        }
                        note.push_str(text.trim());
                    }
                }
                if note.is_empty() {
                    None
                } else {
                    Some(note)
                }
            }
            Err(error) => {
                tracing::warn!(run = %self.run_id, %error, "context refresh failed; continuing with previous context");
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mm_agent::{AgentLoopError, AgentMessage, ContextUpdate, MockContext};
    use yoagent::provider::traits::ToolDefinition;

    fn turn<'a>(
        system_prompt: &'a str,
        messages: &'a [yoagent::types::Message],
        tools: &'a [ToolDefinition],
        model: &'a str,
    ) -> TurnContext<'a> {
        TurnContext::new(system_prompt, messages, tools, model)
    }

    #[tokio::test]
    async fn empty_updates_produce_no_note() {
        let hook = MetaTurnHook::new(Arc::new(MockContext), RunId::new("r1"));
        let note = hook.before_turn(&turn("sys", &[], &[], "m")).await;
        assert_eq!(note, None);
    }

    #[tokio::test]
    async fn updates_render_as_text_notes() {
        #[derive(Debug)]
        struct Fixed;
        #[async_trait::async_trait]
        impl ContextService for Fixed {
            async fn refresh_before_request(
                &self,
                _run_id: &RunId,
            ) -> Result<ContextUpdate, AgentLoopError> {
                Ok(ContextUpdate {
                    messages: vec![AgentMessage::user("state: clean"), AgentMessage::user("  ")],
                })
            }
        }
        let hook = MetaTurnHook::new(Arc::new(Fixed), RunId::new("r1"));
        assert_eq!(
            hook.before_turn(&turn("sys", &[], &[], "m"))
                .await
                .as_deref(),
            Some("state: clean")
        );
    }

    #[tokio::test]
    async fn refresh_failures_are_warnings_not_run_failures() {
        #[derive(Debug)]
        struct Broken;
        #[async_trait::async_trait]
        impl ContextService for Broken {
            async fn refresh_before_request(
                &self,
                _run_id: &RunId,
            ) -> Result<ContextUpdate, AgentLoopError> {
                Err(AgentLoopError::Context("gone".into()))
            }
        }
        let hook = MetaTurnHook::new(Arc::new(Broken), RunId::new("r1"));
        assert_eq!(hook.before_turn(&turn("sys", &[], &[], "m")).await, None);
    }
}

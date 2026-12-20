//! Talk LLM face over the OpenAI-compatible client.

use std::sync::Arc;

use async_trait::async_trait;
use mm_llm::openai::OpenAiClient;
use mm_llm::{
    DeltaSink, LlmClient, LlmConfig, LlmError, LlmRequest, LlmResponse, ProviderEnv,
};

use crate::error::TalkError;
use crate::runtime::LlmComplete;

struct OpenAiLlm {
    client: Arc<dyn LlmClient>,
}

#[async_trait]
impl LlmComplete for OpenAiLlm {
    async fn complete_stream(
        &self,
        request: &LlmRequest,
        sink: &mut dyn DeltaSink,
    ) -> Result<LlmResponse, LlmError> {
        self.client.complete_stream(request, sink).await
    }
}

/// Build the LLM face. An empty `api_key_env` means no key and no
/// `Authorization` header.
pub fn build_llm(
    api_base: String,
    api_key_env: &str,
    idle_timeout_ms: u32,
) -> Result<Arc<dyn LlmComplete>, TalkError> {
    let api_key = if api_key_env.trim().is_empty() {
        None
    } else {
        let name = api_key_env.trim();
        let value = std::env::var(name).map_err(|_| {
            TalkError::Config(format!("llm.openai.api_key_env names {name}, but it is not set"))
        })?;
        if value.trim().is_empty() {
            return Err(TalkError::Config(format!(
                "llm.openai.api_key_env names {name}, but it is empty"
            )));
        }
        Some(value)
    };

    let mut config = LlmConfig::default();
    config.defaults.idle_timeout_ms = idle_timeout_ms.max(1);
    let env = ProviderEnv::from_pairs_optional_key(Some(api_base), api_key)
        .ok_or_else(|| TalkError::Config("llm.openai.host must be set".into()))?;
    let client = OpenAiClient::from_optional_env(&config, Some(env))
        .map_err(|error| TalkError::Config(error.to_string()))?;
    Ok(Arc::new(OpenAiLlm {
        client: Arc::new(client),
    }))
}

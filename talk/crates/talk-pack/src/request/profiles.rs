//! Request model profile resolution from `[llm]` and `[models.<name>]`.

use crate::config::TalkConfig;

/// One resolved delegated model profile. Secrets stay in the environment.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedProfile {
    /// Profile key used by the request tool: `default` or the named profile.
    pub name: String,
    pub model: String,
    pub api_base: String,
    pub max_tokens: u32,
    pub temperature: f32,
    pub idle_timeout_ms: u32,
    pub api_key_env: String,
}

fn api_base(host: &str) -> String {
    let base = host.trim().trim_end_matches('/');
    if base.ends_with("/v1") {
        base.to_string()
    } else {
        format!("{base}/v1")
    }
}

/// Resolve `None` to `[request].model`, and resolve named `[models.<name>]`.
pub fn resolve_profile(
    config: &TalkConfig,
    requested: Option<&str>,
) -> Result<ResolvedProfile, String> {
    let name = match requested {
        Some(name) if !name.trim().is_empty() => name.trim(),
        Some(_) => return Err("request model profile must not be empty".into()),
        None => config.request.model.trim(),
    };
    if name == "default" {
        let llm = &config.llm;
        let idle_seconds = llm.idle_timeout_seconds.max(1);
        return Ok(ResolvedProfile {
            name: "default".into(),
            model: llm.model.clone(),
            api_base: config.api_base(),
            max_tokens: config.request.max_tokens,
            temperature: config.request.temperature,
            idle_timeout_ms: u32::try_from(idle_seconds.saturating_mul(1000))
                .unwrap_or(u32::MAX),
            api_key_env: llm.openai.api_key_env.clone(),
        });
    }
    let Some(profile) = config.models.get(name) else {
        return Err(format!("unknown model profile `{name}`"));
    };
    let idle_seconds = profile.idle_timeout_seconds.max(1);
    Ok(ResolvedProfile {
        name: name.to_string(),
        model: profile.model.clone(),
        api_base: api_base(&profile.host),
        max_tokens: profile.max_tokens,
        temperature: profile.temperature,
        idle_timeout_ms: u32::try_from(idle_seconds.saturating_mul(1000)).unwrap_or(u32::MAX),
        api_key_env: profile.api_key_env.clone(),
    })
}

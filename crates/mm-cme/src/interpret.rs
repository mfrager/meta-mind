//! The Interpret pass.
//!
//! Phase 2: one fast-path or action decision with explicit protocol repair.
//! A control call must be the only call in its round; text alone triggers one
//! repair turn and then `INTERPRET_PROTOCOL`. Checks validate through the
//! backend registry at registration time, and an omitted process brief derives
//! from the user request so Process always has a task.

use std::time::Instant;

use mm_llm::{Message, Purpose};

use crate::error::{CmeError, Result};
use crate::pipeline::{InterpretOutcome, TurnPipeline, TurnRequest};
use crate::tools;

/// Fast-path replies longer than this are a protocol violation (P2.2).
pub const MAX_FAST_PATH_CHARS: usize = 8_000;

impl TurnPipeline {
    /// Run Interpret: register checks, approve a fast path, or hand off.
    pub(crate) async fn run_interpret(
        &self,
        request: &TurnRequest,
        clean_log: &mm_agentstream::CleanLog,
        state_block: &str,
        base: &crate::prompt::PromptVariables,
        usage: &mut mm_llm::Usage,
    ) -> Result<InterpretOutcome> {
        let session = request.session_id.as_str();
        let turn = request.turn_id.as_str();
        let pass = "interpret";
        let attempt = 1;
        let started = Instant::now();
        self.store.append(mm_agentstream::pass_started(
            session,
            turn,
            pass,
            attempt,
            Some(self.model.clone()),
        ))?;

        let strategy = self.config.interpret.strategy.clone();
        let scope = crate::pass_scope::PassScope::Interpret;
        let schemas = tools::schemas(scope);
        let repair_text = self
            .prompts
            .store()
            .fragment("interpret_repair")
            .map(|fragment| fragment.text.clone())
            .unwrap_or_else(|| {
                "Call exactly one control tool: metamind.approve or metamind.verify.".into()
            });
        let mut budget = self.pass_budget(self.config.interpret.budget_class);
        self.record_budget(request, pass, &budget);
        let mut history: Vec<Message> = Vec::new();
        let mut tokens_in = 0u32;
        let mut tokens_out = 0u32;

        for round in 1..=3u32 {
            if !budget.reserve_round() {
                return Err(CmeError::Protocol("Interpret ran out of rounds".into()));
            }
            let mut variables = base.clone();
            variables.set("tools_summary", tools::tools_summary(scope));
            let (prompt, messages) = self.prepare_messages(
                request,
                pass,
                attempt,
                round,
                &strategy,
                &variables,
                clean_log,
                state_block,
                &history,
            )?;
            let response = self
                .call_model(
                    request,
                    pass,
                    attempt,
                    round,
                    &strategy,
                    &prompt.instance_id,
                    &prompt.hash,
                    Purpose::Interpret,
                    messages,
                    schemas.clone(),
                    self.config.interpret.max_tokens,
                    self.config.interpret.temperature,
                )
                .await?;
            usage.tokens_in = usage.tokens_in.saturating_add(response.usage.tokens_in);
            usage.tokens_out = usage.tokens_out.saturating_add(response.usage.tokens_out);
            usage.cost_micros = usage.cost_micros.saturating_add(response.usage.cost_micros);
            usage.latency_ms = usage.latency_ms.saturating_add(response.usage.latency_ms);
            tokens_in += response.usage.tokens_in;
            tokens_out += response.usage.tokens_out;
            budget.add_tokens(u64::from(
                response.usage.tokens_in + response.usage.tokens_out,
            ));

            let approve = response
                .tool_calls
                .iter()
                .find(|call| call.name == "metamind.approve");
            let verify = response
                .tool_calls
                .iter()
                .find(|call| call.name == "metamind.verify");
            if approve.is_some() && verify.is_some() {
                return Err(CmeError::InterpretProtocol(
                    "Interpret called both metamind.approve and metamind.verify".into(),
                ));
            }

            if let Some(call) = approve {
                if response.tool_calls.len() != 1 {
                    return Err(CmeError::InterpretProtocol(
                        "approve must be the only call".into(),
                    ));
                }
                match tools::parse_approve(&call.arguments) {
                    Ok(approval) => {
                        if !approval.success {
                            return Err(CmeError::InterpretProtocol(
                                "approve(success=false) cannot end Interpret".into(),
                            ));
                        }
                        let text = response.text.trim();
                        let reply = (!text.is_empty()).then(|| text.to_owned()).ok_or_else(|| {
                            CmeError::InterpretProtocol(
                                "approve(true) needs a reply as regular output text".into(),
                            )
                        })?;
                        if reply.chars().count() > MAX_FAST_PATH_CHARS {
                            return Err(CmeError::InterpretProtocol(format!(
                                "approve reply is longer than {MAX_FAST_PATH_CHARS} characters"
                            )));
                        }
                        self.record_tool(request, pass, attempt, round, call, true)?;
                        self.store.append(mm_agentstream::pass_completed(
                            session,
                            turn,
                            pass,
                            attempt,
                            "fast_path",
                            Some(reply.clone()),
                            Vec::new(),
                            tokens_in,
                            tokens_out,
                            started.elapsed().as_millis() as u64,
                        ))?;
                        return Ok(InterpretOutcome::FastPath { reply });
                    }
                    Err(error) => {
                        self.record_tool(request, pass, attempt, round, call, false)?;
                        if round == 1 {
                            history.push(Message::assistant_calls(
                                response.text.clone(),
                                response.tool_calls.clone(),
                            ));
                            history.push(Message::tool(
                                call.id.clone(),
                                call.name.clone(),
                                serde_json::json!({ "ok": false, "error": error.to_string() })
                                    .to_string(),
                            ));
                            history.push(Message::user(repair_text.clone()));
                            continue;
                        }
                        return Err(CmeError::InterpretProtocol(format!("{error}")));
                    }
                }
            }

            if let Some(call) = verify {
                if response.tool_calls.len() != 1 {
                    return Err(CmeError::InterpretProtocol(
                        "verify must be the only call".into(),
                    ));
                }
                let parsed = match tools::parse_verify(&call.arguments) {
                    Ok(parsed) => parsed,
                    Err(error) => {
                        self.record_tool(request, pass, attempt, round, call, false)?;
                        if round == 1 {
                            history.push(Message::assistant_calls(
                                response.text.clone(),
                                response.tool_calls.clone(),
                            ));
                            history.push(Message::tool(
                                call.id.clone(),
                                call.name.clone(),
                                serde_json::json!({ "ok": false, "error": error.to_string() })
                                    .to_string(),
                            ));
                            history.push(Message::user(repair_text.clone()));
                            continue;
                        }
                        return Err(CmeError::InterpretProtocol(format!("{error}")));
                    }
                };
                if let Err(error) = self.backends.validate_checks(&parsed.checks) {
                    self.record_tool(request, pass, attempt, round, call, false)?;
                    if round == 1 {
                        history.push(Message::assistant_calls(
                            response.text.clone(),
                            response.tool_calls.clone(),
                        ));
                        history.push(Message::tool(
                            call.id.clone(),
                            call.name.clone(),
                            serde_json::json!({ "ok": false, "error": error.to_string() })
                                .to_string(),
                        ));
                        history.push(Message::user(repair_text.clone()));
                        continue;
                    }
                    return Err(CmeError::InterpretProtocol(format!("{error}")));
                }
                self.record_tool(request, pass, attempt, round, call, true)?;
                let process = parsed.process.or_else(|| {
                    let task = request.user_input.trim();
                    let task = if task.is_empty() {
                        "answer the request".to_owned()
                    } else {
                        task.to_owned()
                    };
                    Some(crate::verification::ProcessContext {
                        task,
                        constraints: Vec::new(),
                        suggested_tools: None,
                        budget_hint: self.config.process.budget_class,
                    })
                });
                let checks = parsed
                    .checks
                    .iter()
                    .map(|check| check.label.clone())
                    .collect::<Vec<_>>();
                self.store.append(mm_agentstream::pass_completed(
                    session,
                    turn,
                    pass,
                    attempt,
                    "action",
                    None,
                    checks,
                    tokens_in,
                    tokens_out,
                    started.elapsed().as_millis() as u64,
                ))?;
                return Ok(InterpretOutcome::Action {
                    checks: parsed.checks,
                    process,
                });
            }

            // No control call: deny out-of-scope tools explicitly, then repair once.
            if !response.tool_calls.is_empty() {
                let mut denied = false;
                for call in &response.tool_calls {
                    if !scope.allows(&call.name) {
                        denied = true;
                        let output = serde_json::json!({
                            "ok": false,
                            "code": "tool_not_available",
                            "tool": call.name,
                            "pass": pass,
                        })
                        .to_string();
                        self.store.append(mm_agentstream::event::tool_call(
                            session,
                            turn,
                            &call.id,
                            &call.name,
                            &call.arguments,
                            pass,
                            attempt,
                            round,
                        ))?;
                        self.store.append(mm_agentstream::event::tool_result(
                            session, turn, &call.id, &call.name, false, &output, 0, false,
                        ))?;
                        history.push(Message::assistant_calls(
                            response.text.clone(),
                            response.tool_calls.clone(),
                        ));
                        history.push(Message::tool(call.id.clone(), call.name.clone(), output));
                    }
                }
                if denied {
                    if round == 1 {
                        history.push(Message::user(repair_text.clone()));
                        continue;
                    }
                    return Err(CmeError::InterpretProtocol("tool_not_available".into()));
                }
            }

            if round == 1 {
                if !response.text.trim().is_empty() {
                    history.push(Message::assistant(response.text.clone()));
                }
                history.push(Message::user(repair_text.clone()));
                continue;
            }
            return Err(CmeError::InterpretProtocol(
                "Interpret did not call a control tool".into(),
            ));
        }

        Err(CmeError::InterpretProtocol(
            "Interpret did not call a control tool".into(),
        ))
    }

    pub(crate) fn record_tool(
        &self,
        request: &TurnRequest,
        pass: &str,
        attempt: u32,
        round: u32,
        call: &mm_llm::ProviderToolCall,
        ok: bool,
    ) -> Result<()> {
        let output = serde_json::json!({ "ok": ok }).to_string();
        self.store.append(mm_agentstream::event::tool_call(
            request.session_id.as_str(),
            request.turn_id.as_str(),
            &call.id,
            &call.name,
            &call.arguments,
            pass,
            attempt,
            round,
        ))?;
        self.store.append(mm_agentstream::event::tool_result(
            request.session_id.as_str(),
            request.turn_id.as_str(),
            &call.id,
            &call.name,
            ok,
            &output,
            0,
            false,
        ))?;
        Ok(())
    }
}

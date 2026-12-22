//! Ogham conversation context: sessions, budgets, persistent CCR, hydration,
//! compaction, client-history handling, and fold recall.

pub mod budget;
pub mod ccr;
pub mod client_history;
pub mod compaction;
pub mod hydrate;
pub mod ogham;

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use ::ogham::ccr::CcrStore;
use ::ogham::token_counter::counter_for_model;
use ::ogham::{Message, OghamError, TokenCounter};

use crate::config::ContextConfig;
use crate::context::budget::{compute_budget, BudgetInfo};
use crate::context::ccr::FoldEntry;
use crate::error::TalkError;
use crate::rdf::RdfStore;
use crate::runtime::{ContextManage, ConversationHistory, PromptMessage};

struct SessionEntry {
    messages: Vec<Message>,
    loaded: bool,
}

/// One fold summary exposed to the read-only VFS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldSummary {
    pub id: String,
    pub summary: String,
}

/// Conversation context service backed by Ogham and the RDF transcript.
pub struct ContextService {
    rdf: Arc<RdfStore>,
    history: Arc<dyn ConversationHistory>,
    config: ContextConfig,
    budget: BudgetInfo,
    model: String,
    counter: Arc<dyn TokenCounter>,
    ccr: Option<Arc<dyn CcrStore>>,
    sessions: Mutex<HashMap<String, SessionEntry>>,
    ledger: Mutex<BTreeMap<String, FoldEntry>>,
}

impl ContextService {
    /// Open the context service. A configured persistent CCR that cannot open
    /// is a boot error. When context is disabled, no CCR is opened.
    pub fn open(
        rdf: Arc<RdfStore>,
        history: Arc<dyn ConversationHistory>,
        config: &ContextConfig,
        model: &str,
        model_window: Option<usize>,
    ) -> Result<Self, TalkError> {
        let budget = compute_budget(config, model_window)?;
        let ccr = ccr::open_ccr(&config.ccr_path, config.reversible, config.enabled)?;
        let ledger = if config.enabled {
            ccr::load_ledger(&rdf)?
        } else {
            BTreeMap::new()
        };
        let counter = counter_for_model(model);
        Ok(Self {
            rdf,
            history,
            config: config.clone(),
            budget,
            model: model.to_string(),
            counter,
            ccr,
            sessions: Mutex::new(HashMap::new()),
            ledger: Mutex::new(ledger),
        })
    }

    /// Effective token budget.
    #[must_use]
    pub fn budget(&self) -> &BudgetInfo {
        &self.budget
    }

    /// True when `[context] enabled = true`.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.config.enabled
    }

    /// The CCR store, when one is open.
    #[must_use]
    pub fn ccr(&self) -> Option<Arc<dyn CcrStore>> {
        self.ccr.clone()
    }

    /// Count tokens for one session's current context messages.
    pub fn token_count(&self, session_id: &str) -> Result<usize, TalkError> {
        let messages = self.snapshot(session_id)?;
        Ok(ogham::count_tokens(self.counter.as_ref(), &messages))
    }

    /// All fold summaries, sorted by fold ID.
    pub fn folds(&self) -> Result<Vec<FoldSummary>, TalkError> {
        let ledger = self
            .ledger
            .lock()
            .map_err(|_| TalkError::Context("fold ledger lock is poisoned".into()))?;
        Ok(ledger
            .values()
            .map(|entry| FoldSummary {
                id: entry.id.clone(),
                summary: entry.summary.clone(),
            })
            .collect())
    }

    /// Hydrate a persistent session from the RDF transcript once.
    pub fn hydrate(&self, session_id: &str) -> Result<(), TalkError> {
        self.ensure_loaded(session_id)
    }

    fn lock_sessions(
        &self,
    ) -> Result<std::sync::MutexGuard<'_, HashMap<String, SessionEntry>>, TalkError> {
        self.sessions
            .lock()
            .map_err(|_| TalkError::Context("context session lock is poisoned".into()))
    }

    fn ensure_loaded(&self, key: &str) -> Result<(), TalkError> {
        {
            let sessions = self.lock_sessions()?;
            if sessions.get(key).is_some_and(|entry| entry.loaded) {
                return Ok(());
            }
        }
        let hydrated = hydrate::hydrate_messages(self.history.as_ref(), key)?;
        let mut sessions = self.lock_sessions()?;
        let entry = sessions.entry(key.to_string()).or_insert_with(|| SessionEntry {
            messages: Vec::new(),
            loaded: false,
        });
        if !entry.loaded {
            entry.messages = hydrated;
            entry.loaded = true;
        }
        Ok(())
    }

    fn snapshot(&self, key: &str) -> Result<Vec<Message>, TalkError> {
        self.ensure_loaded(key)?;
        let sessions = self.lock_sessions()?;
        Ok(sessions
            .get(key)
            .map(|entry| entry.messages.clone())
            .unwrap_or_default())
    }

    async fn compact_key(&self, key: &str) -> Result<(), TalkError> {
        if !self.config.enabled {
            return Ok(());
        }
        let messages = self.snapshot(key)?;
        let tokens = ogham::count_tokens(self.counter.as_ref(), &messages);
        if !self.budget.should_compact(tokens) && !self.budget.at_hard_limit(tokens) {
            return Ok(());
        }

        let target = self.budget.compact_target_tokens.max(1);
        let hard = self.budget.hard_limit_tokens.max(1);
        let mut final_messages: Option<Vec<Message>> = None;
        let mut drafts: Vec<compaction::FoldDraft> = Vec::new();
        let mut changed = false;

        match compaction::compact_to_limit(
            messages.clone(),
            self.ccr.clone(),
            &self.model,
            &self.config,
            self.config.recent_turns,
            target,
        )
        .await
        {
            Ok(outcome) => {
                drafts = compaction::fold_drafts(
                    &messages,
                    &outcome.folds,
                    self.counter.as_ref(),
                );
                let mut compacted = outcome.messages;
                compaction::normalize_pair_integrity(&mut compacted);
                final_messages = Some(compacted);
                changed = true;
            }
            Err(OghamError::BudgetExceeded { .. }) => {
                let (fallback, fallback_drafts) = compaction::fallback_compact(
                    &messages,
                    self.counter.as_ref(),
                    target,
                    self.config.recent_turns,
                );
                let fallback_tokens = ogham::count_tokens(self.counter.as_ref(), &fallback);
                if fallback_tokens < tokens {
                    drafts = fallback_drafts;
                    final_messages = Some(fallback);
                    changed = true;
                }
            }
            Err(error) => return Err(compaction::map_error(error)),
        }

        let mut final_messages = final_messages.unwrap_or_else(|| messages.clone());
        let mut final_tokens = ogham::count_tokens(self.counter.as_ref(), &final_messages);
        if self.budget.over_hard_limit(final_tokens) {
            let (fallback, fallback_drafts) = compaction::fallback_compact(
                &messages,
                self.counter.as_ref(),
                hard,
                self.config.recent_turns,
            );
            let fallback_tokens = ogham::count_tokens(self.counter.as_ref(), &fallback);
            if !self.budget.over_hard_limit(fallback_tokens) {
                final_messages = fallback;
                final_tokens = fallback_tokens;
                drafts = fallback_drafts;
                changed = true;
            }
        }
        if self.budget.over_hard_limit(final_tokens) {
            return Err(TalkError::ContextTooLarge(format!(
                "conversation needs {final_tokens} tokens and the hard limit is {}",
                self.budget.hard_limit_tokens
            )));
        }
        if !changed {
            // Above compact_at but still under hard_limit: keep the original.
            return Ok(());
        }

        self.record_drafts(key, drafts).await?;
        let mut sessions = self.lock_sessions()?;
        let entry = sessions.entry(key.to_string()).or_insert_with(|| SessionEntry {
            messages: Vec::new(),
            loaded: true,
        });
        entry.messages = final_messages;
        entry.loaded = true;
        Ok(())
    }

    async fn record_drafts(
        &self,
        session_id: &str,
        drafts: Vec<compaction::FoldDraft>,
    ) -> Result<(), TalkError> {
        for draft in drafts {
            if let Some(store) = &self.ccr {
                let present = store
                    .retrieve(&draft.id)
                    .await
                    .map_err(|error| TalkError::Context(format!("CCR lookup failed: {error}")))?;
                if present.is_none() {
                    store
                        .save(&draft.id, &draft.original, None)
                        .await
                        .map_err(|error| TalkError::Context(format!("CCR save failed: {error}")))?;
                }
            }
            let entry = FoldEntry {
                id: draft.id.clone(),
                session_id: session_id.to_string(),
                summary: draft.summary,
            };
            ccr::save_fold_entry(&self.rdf, &entry)?;
            let mut ledger = self
                .ledger
                .lock()
                .map_err(|_| TalkError::Context("fold ledger lock is poisoned".into()))?;
            ledger.insert(entry.id.clone(), entry);
        }
        Ok(())
    }
}

#[async_trait]
impl ContextManage for ContextService {
    async fn push_message(
        &self,
        session_id: &str,
        role: &str,
        content: &str,
        tool_call_id: Option<&str>,
        tool_name: Option<&str>,
    ) -> Result<(), TalkError> {
        self.ensure_loaded(session_id)?;
        let message = ogham::to_ogham(role, content, tool_call_id, tool_name);
        let mut sessions = self.lock_sessions()?;
        let entry = sessions
            .entry(session_id.to_string())
            .or_insert_with(|| SessionEntry {
                messages: Vec::new(),
                loaded: true,
            });
        entry.messages.push(message);
        Ok(())
    }

    async fn compact(&self, session_id: &str) -> Result<(), TalkError> {
        self.compact_key(session_id).await
    }

    fn messages(&self, session_id: &str) -> Result<Vec<PromptMessage>, TalkError> {
        let messages = self.snapshot(session_id)?;
        Ok(messages.iter().map(ogham::to_prompt).collect())
    }

    async fn recall_fold(&self, fold_id: &str) -> Result<String, TalkError> {
        self.read_fold(fold_id)
    }

    fn reset_session(&self, session_id: &str) -> Result<(), TalkError> {
        let mut sessions = self.lock_sessions()?;
        sessions.remove(session_id);
        Ok(())
    }

    async fn load_session(&self, session_id: &str) -> Result<(), TalkError> {
        self.ensure_loaded(session_id)
    }

    async fn begin_client_history(
        &self,
        key: &str,
        history: &[PromptMessage],
    ) -> Result<(), TalkError> {
        let messages = client_history::from_client_history(history);
        let mut sessions = self.lock_sessions()?;
        sessions.insert(
            key.to_string(),
            SessionEntry {
                messages,
                loaded: true,
            },
        );
        Ok(())
    }

    fn fold_ids(&self) -> Result<Vec<String>, TalkError> {
        Ok(self
            .folds()?
            .into_iter()
            .map(|fold| fold.id)
            .collect())
    }

    fn fold_summary(&self, fold_id: &str) -> Result<Option<String>, TalkError> {
        let ledger = self
            .ledger
            .lock()
            .map_err(|_| TalkError::Context("fold ledger lock is poisoned".into()))?;
        Ok(ledger.get(fold_id).map(|entry| entry.summary.clone()))
    }

    fn read_fold(&self, fold_id: &str) -> Result<String, TalkError> {
        let present = {
            let ledger = self
                .ledger
                .lock()
                .map_err(|_| TalkError::Context("fold ledger lock is poisoned".into()))?;
            ledger.contains_key(fold_id)
        };
        if !present {
            return Err(TalkError::NotFound(format!("fold {fold_id}")));
        }
        let Some(store) = &self.ccr else {
            return Err(TalkError::Context(format!(
                "fold {fold_id} cannot be recalled because no CCR store is open"
            )));
        };
        let retrieved = futures::executor::block_on(store.retrieve(fold_id))
            .map_err(|error| TalkError::Context(format!("fold {fold_id}: {error}")))?;
        match retrieved {
            Some(original) => Ok(original),
            None => Err(TalkError::NotFound(format!(
                "fold {fold_id} is missing from the CCR store"
            ))),
        }
    }
}

impl std::fmt::Debug for ContextService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ContextService")
            .field("enabled", &self.config.enabled)
            .field("budget", &self.budget)
            .field("model", &self.model)
            .finish_non_exhaustive()
    }
}

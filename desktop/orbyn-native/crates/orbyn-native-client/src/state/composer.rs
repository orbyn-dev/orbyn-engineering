//! Pure-Rust composer view model: cross-provider model selection, effort/options,
//! draft text, attachment upload queue, and run lifecycle tracking.

use std::collections::BTreeMap;

use orbyn_contracts::{
    AgUiEvent, ModelInfo, ModelOption, ModelOptionValue, PermissionMode, Run, StartRun,
};

use crate::api::{CrossProviderModelCatalog, ProviderModelsGroup};
use crate::sse::StreamEvent;

/// Upload status of a queued composer attachment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachmentUploadState {
    Pending,
    Uploading,
    Uploaded { attachment_id: String },
    Failed(String),
}

/// Queued attachment in [`ComposerState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftAttachment {
    pub local_id: String,
    pub name: String,
    pub content_type: String,
    pub size: u64,
    pub state: AttachmentUploadState,
}

/// Pure-Rust composer state for model/effort/options, draft prompt, attachments, and send/stop gating.
#[derive(Debug, Clone, Default)]
pub struct ComposerState {
    pub catalog: Option<CrossProviderModelCatalog>,
    pub selected_engine_id: Option<String>,
    pub selected_model_id: Option<String>,
    pub selected_effort: Option<String>,
    pub selected_options: BTreeMap<String, String>,
    pub permission_mode: Option<PermissionMode>,
    pub draft_text: String,
    pub attachments: Vec<DraftAttachment>,
    pub active_thread_id: Option<String>,
    pub active_run_id: Option<String>,
    pub sending: bool,
}

impl ComposerState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_active_thread(&mut self, thread_id: Option<String>) {
        if thread_id.is_none() || self.active_thread_id != thread_id {
            self.active_run_id = None;
            self.sending = false;
        }
        self.active_thread_id = thread_id;
    }

    pub fn set_catalog(&mut self, catalog: CrossProviderModelCatalog) {
        let should_pick_default =
            self.selected_engine_id.is_none() || self.selected_model_id.is_none();
        if should_pick_default && let Some(group) = catalog.groups.first() {
            let engine_id = group.engine.status.id.clone();
            let model_id = group
                .remembered
                .as_ref()
                .and_then(|r| r.model.clone())
                .or_else(|| {
                    group
                        .models
                        .iter()
                        .find(|m| m.is_default)
                        .or_else(|| group.models.first())
                        .map(|m| m.id.clone())
                });
            self.selected_engine_id = Some(engine_id);
            self.selected_model_id = model_id;
            if let Some(ref remembered) = group.remembered {
                self.selected_effort = remembered.effort.clone();
                self.selected_options = remembered.options.clone();
            }
        }
        self.catalog = Some(catalog);
    }

    pub fn select_engine(&mut self, engine_id: &str) {
        self.selected_engine_id = Some(engine_id.to_owned());
        if let Some(group) = self.selected_group() {
            let next_model = group
                .remembered
                .as_ref()
                .and_then(|r| r.model.clone())
                .or_else(|| {
                    group
                        .models
                        .iter()
                        .find(|m| m.is_default)
                        .or_else(|| group.models.first())
                        .map(|m| m.id.clone())
                });
            let next_effort = group.remembered.as_ref().and_then(|r| r.effort.clone());
            let next_options = group
                .remembered
                .as_ref()
                .map(|r| r.options.clone())
                .unwrap_or_default();
            self.selected_model_id = next_model;
            self.selected_effort = next_effort;
            self.selected_options = next_options;
        }
    }

    pub fn select_model(&mut self, engine_id: &str, model_id: &str) {
        self.selected_engine_id = Some(engine_id.to_owned());
        self.selected_model_id = Some(model_id.to_owned());
        if let Some(model) = self.selected_model()
            && let Some(effort_opt) = model.options.iter().find(|o| o.id == "effort")
        {
            let valid = self
                .selected_effort
                .as_deref()
                .is_some_and(|e| effort_opt.values.iter().any(|v| v.id == e));
            if !valid {
                self.selected_effort = effort_opt
                    .values
                    .iter()
                    .find(|v| v.default)
                    .map(|v| v.id.clone());
            }
        }
    }

    pub fn set_effort(&mut self, effort: Option<String>) {
        self.selected_effort = effort;
    }

    pub fn set_option(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.selected_options.insert(key.into(), value.into());
    }

    pub fn clear_option(&mut self, key: &str) {
        self.selected_options.remove(key);
    }

    pub fn set_permission_mode(&mut self, mode: Option<PermissionMode>) {
        self.permission_mode = mode;
    }

    pub fn set_draft_text(&mut self, text: impl Into<String>) {
        self.draft_text = text.into();
    }

    pub fn queue_attachment(
        &mut self,
        local_id: impl Into<String>,
        name: impl Into<String>,
        content_type: impl Into<String>,
        size: u64,
    ) {
        self.attachments.push(DraftAttachment {
            local_id: local_id.into(),
            name: name.into(),
            content_type: content_type.into(),
            size,
            state: AttachmentUploadState::Pending,
        });
    }

    pub fn mark_attachment_uploading(&mut self, local_id: &str) {
        if let Some(att) = self.attachments.iter_mut().find(|a| a.local_id == local_id) {
            att.state = AttachmentUploadState::Uploading;
        }
    }

    pub fn mark_attachment_uploaded(&mut self, local_id: &str, attachment_id: impl Into<String>) {
        if let Some(att) = self.attachments.iter_mut().find(|a| a.local_id == local_id) {
            att.state = AttachmentUploadState::Uploaded {
                attachment_id: attachment_id.into(),
            };
        }
    }

    pub fn mark_attachment_failed(&mut self, local_id: &str, error: impl Into<String>) {
        if let Some(att) = self.attachments.iter_mut().find(|a| a.local_id == local_id) {
            att.state = AttachmentUploadState::Failed(error.into());
        }
    }

    pub fn remove_attachment(&mut self, local_id: &str) {
        self.attachments.retain(|a| a.local_id != local_id);
    }

    pub fn selected_group(&self) -> Option<&ProviderModelsGroup> {
        let engine_id = self.selected_engine_id.as_deref()?;
        self.catalog
            .as_ref()?
            .groups
            .iter()
            .find(|g| g.engine.status.id == engine_id)
    }

    pub fn selected_model(&self) -> Option<&ModelInfo> {
        let model_id = self.selected_model_id.as_deref()?;
        self.selected_group()?
            .models
            .iter()
            .find(|m| m.id == model_id)
    }

    pub fn available_efforts(&self) -> Vec<ModelOptionValue> {
        self.selected_model()
            .and_then(|m| m.options.iter().find(|o| o.id == "effort"))
            .map(|o| o.values.clone())
            .unwrap_or_default()
    }

    pub fn available_options(&self) -> Vec<ModelOption> {
        let mut out = Vec::new();
        if let Some(group) = self.selected_group() {
            out.extend(group.options.iter().filter(|o| o.id != "effort").cloned());
        }
        if let Some(model) = self.selected_model() {
            for opt in &model.options {
                if opt.id != "effort" && !out.iter().any(|existing| existing.id == opt.id) {
                    out.push(opt.clone());
                }
            }
        }
        out
    }

    /// True when draft text or uploaded attachments are ready and no upload is in flight.
    pub fn can_send(&self) -> bool {
        if self.sending {
            return false;
        }
        let has_in_flight_or_pending = self.attachments.iter().any(|a| {
            matches!(
                a.state,
                AttachmentUploadState::Pending | AttachmentUploadState::Uploading
            )
        });
        if has_in_flight_or_pending {
            return false;
        }
        let has_uploaded = self
            .attachments
            .iter()
            .any(|a| matches!(a.state, AttachmentUploadState::Uploaded { .. }));
        !self.draft_text.trim().is_empty() || has_uploaded
    }

    /// True when an active run can be cancelled/stopped.
    pub fn can_stop(&self) -> bool {
        self.active_run_id.is_some()
    }

    /// Builds a [`StartRun`] payload from the current draft, attachments, and model selection.
    pub fn build_start_run(&self) -> Option<StartRun> {
        if !self.can_send() {
            return None;
        }
        let attachment_ids = self
            .attachments
            .iter()
            .filter_map(|a| match &a.state {
                AttachmentUploadState::Uploaded { attachment_id } => Some(attachment_id.clone()),
                _ => None,
            })
            .collect();
        Some(StartRun {
            prompt: self.draft_text.clone(),
            attachment_ids,
            permission_mode: self.permission_mode,
            model: self.selected_model_id.clone(),
            effort: self.selected_effort.clone(),
            options: self.selected_options.clone(),
            result_schema: None,
            purpose: None,
        })
    }

    pub fn on_run_started(&mut self, run: &Run) {
        self.sending = false;
        if !run.state.is_terminal() {
            self.active_run_id = Some(run.id.clone());
        } else {
            self.active_run_id = None;
        }
    }

    pub fn clear_draft(&mut self) {
        self.draft_text.clear();
        self.attachments.clear();
    }

    /// Updates active run tracking from a decoded [`StreamEvent`].
    pub fn apply_stream_event(&mut self, event: &StreamEvent) {
        if let StreamEvent::Thread { event: te, .. } = event {
            if let Some(ref tid) = self.active_thread_id
                && tid != &te.thread_id
            {
                return;
            }
            match &te.event {
                AgUiEvent::RunStarted { run_id, .. } => {
                    self.active_run_id = Some(run_id.clone());
                    self.sending = false;
                }
                AgUiEvent::RunFinished { .. } | AgUiEvent::RunError { .. } => {
                    self.active_run_id = None;
                    self.sending = false;
                }
                _ => {}
            }
        }
    }
}

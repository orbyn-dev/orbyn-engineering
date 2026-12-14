//! Pure state, model catalog, and keystroke handling for [`super::composer::MultiProviderComposer`].

use gpui::{Keystroke, SharedString};
use orbyn_native_ui::{ProviderKind, SelectOption};

/// Reasoning effort tier selectable in [`super::composer::MultiProviderComposer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EffortLevel {
    Low,
    #[default]
    Medium,
    High,
    Max,
}

impl EffortLevel {
    pub const ALL: [Self; 4] = [Self::Low, Self::Medium, Self::High, Self::Max];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Max => "max",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Max => "Max",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|level| level.id() == id)
    }
}

/// Single model entry in the cross-provider composer catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelOption {
    pub provider: ProviderKind,
    pub model_id: SharedString,
    pub label: SharedString,
}

impl ModelOption {
    pub fn composite_value(&self) -> SharedString {
        format!("{}:{}", self.provider.id(), self.model_id).into()
    }
}

/// Decodes a composite `provider:model_id` value produced by [`ModelOption::composite_value`].
pub fn parse_composite_model_value(value: &str) -> Option<(ProviderKind, SharedString)> {
    let (pid, mid) = value.split_once(':')?;
    if mid.is_empty() {
        return None;
    }
    let provider = ProviderKind::ALL.into_iter().find(|k| k.id() == pid)?;
    Some((provider, mid.to_owned().into()))
}

/// Default cross-provider model catalog covering all 10 [`ProviderKind::ALL`] providers
/// with multiple curated models per provider.
pub fn default_multi_provider_catalog() -> Vec<ModelOption> {
    use ProviderKind as P;
    [
        (P::Claude, "claude-sonnet-4-5", "Claude Sonnet 4.5"),
        (P::Claude, "claude-opus-4-1", "Claude Opus 4.1"),
        (P::Claude, "claude-haiku-4-5", "Claude Haiku 4.5"),
        (P::Codex, "gpt-5-codex", "GPT-5 Codex"),
        (P::Codex, "gpt-5", "GPT-5"),
        (P::Codex, "o3", "OpenAI o3"),
        (P::Gemini, "gemini-2.5-pro", "Gemini 2.5 Pro"),
        (P::Gemini, "gemini-2.5-flash", "Gemini 2.5 Flash"),
        (P::DeepSeek, "deepseek-reasoner", "DeepSeek R1"),
        (P::DeepSeek, "deepseek-chat", "DeepSeek V3"),
        (P::Cursor, "cursor-agent", "Cursor Agent"),
        (P::Cursor, "cursor-small", "Cursor Small"),
        (P::OpenCode, "opencode-default", "OpenCode"),
        (P::OpenCode, "opencode-fast", "OpenCode Fast"),
        (P::Ollama, "qwen2.5-coder:32b", "Ollama Qwen 2.5"),
        (P::Ollama, "llama3.3:70b", "Ollama Llama 3.3"),
        (P::LmStudio, "local-model", "LM Studio Local"),
        (P::LmStudio, "qwen2.5-coder-14b", "LM Studio Qwen 14B"),
        (P::OpenRouter, "openrouter/auto", "OpenRouter Auto"),
        (
            P::OpenRouter,
            "anthropic/claude-sonnet-4.5",
            "OR Claude Sonnet 4.5",
        ),
        (P::Custom, "custom-endpoint", "Custom Endpoint"),
        (P::Custom, "custom-local", "Custom Local"),
    ]
    .into_iter()
    .map(|(provider, id, label)| ModelOption {
        provider,
        model_id: id.into(),
        label: label.into(),
    })
    .collect()
}

/// Attachment chip staged in [`ComposerState`] before sending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposerAttachment {
    pub id: SharedString,
    pub label: SharedString,
}

/// Pure state model backing [`super::composer::MultiProviderComposer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposerState {
    pub provider: ProviderKind,
    pub model_id: SharedString,
    pub effort: EffortLevel,
    pub draft: SharedString,
    pub attachments: Vec<ComposerAttachment>,
    pub streaming: bool,
    pub model_menu_open: bool,
    pub catalog: Vec<ModelOption>,
}

impl Default for ComposerState {
    fn default() -> Self {
        Self {
            provider: ProviderKind::Claude,
            model_id: "claude-sonnet-4-5".into(),
            effort: EffortLevel::Medium,
            draft: SharedString::default(),
            attachments: Vec::new(),
            streaming: false,
            model_menu_open: false,
            catalog: default_multi_provider_catalog(),
        }
    }
}

impl ComposerState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Atomically updates `provider` + `model_id` and closes the model dropdown.
    pub fn select_model(&mut self, provider: ProviderKind, model_id: impl Into<SharedString>) {
        self.provider = provider;
        self.model_id = model_id.into();
        self.model_menu_open = false;
    }

    /// Switches to `provider` and selects its default model from `self.catalog`.
    pub fn select_provider(&mut self, provider: ProviderKind) {
        let model = self
            .catalog
            .iter()
            .find(|o| o.provider == provider)
            .map(|o| o.model_id.clone())
            .unwrap_or_else(|| provider.id().into());
        self.select_model(provider, model);
    }

    pub fn set_effort(&mut self, effort: EffortLevel) {
        self.effort = effort;
    }

    pub fn add_attachment(&mut self, att: ComposerAttachment) {
        if !self.attachments.iter().any(|cur| cur.id == att.id) {
            self.attachments.push(att);
        }
    }

    pub fn remove_attachment(&mut self, id: &str) -> bool {
        let before = self.attachments.len();
        self.attachments.retain(|att| att.id.as_ref() != id);
        self.attachments.len() < before
    }

    pub fn can_send(&self) -> bool {
        !self.streaming && (!self.draft.trim().is_empty() || !self.attachments.is_empty())
    }

    pub fn selected_composite_value(&self) -> SharedString {
        format!("{}:{}", self.provider.id(), self.model_id).into()
    }

    pub fn select_options(&self) -> Vec<SelectOption> {
        self.catalog
            .iter()
            .map(|o| {
                SelectOption::new(o.composite_value(), o.label.clone()).subtitle(o.provider.label())
            })
            .collect()
    }
}

/// Outcome of handling a keystroke inside the composer draft box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftKeyOutcome {
    Ignored,
    Edited,
    SendRequested,
    CloseMenu,
}

/// Applies a single GPUI [`Keystroke`] to `draft`, handling printable characters, Space,
/// Backspace, `Shift+Enter` newline, `Enter`/`Cmd+Enter` send, and `Escape` menu close.
pub fn apply_draft_keystroke(
    draft: &mut String,
    ks: &Keystroke,
    menu_open: bool,
) -> DraftKeyOutcome {
    let key = ks.key.as_str();
    let mods = &ks.modifiers;

    if (mods.platform || mods.control) && key.eq_ignore_ascii_case("k") {
        return DraftKeyOutcome::Ignored;
    }
    if key == "escape" {
        return if menu_open {
            DraftKeyOutcome::CloseMenu
        } else {
            DraftKeyOutcome::Ignored
        };
    }
    if key == "enter" {
        if mods.shift && !mods.platform && !mods.control && !mods.alt {
            draft.push('\n');
            return DraftKeyOutcome::Edited;
        }
        return DraftKeyOutcome::SendRequested;
    }
    if key == "backspace" && !mods.platform && !mods.control {
        return if draft.pop().is_some() {
            DraftKeyOutcome::Edited
        } else {
            DraftKeyOutcome::Ignored
        };
    }
    if key == "space" && !mods.platform && !mods.control && !mods.alt {
        draft.push(' ');
        return DraftKeyOutcome::Edited;
    }
    if !mods.platform
        && !mods.control
        && !mods.alt
        && let Some(ch) = &ks.key_char
        && !ch.is_empty()
        && !ch.chars().any(char::is_control)
    {
        draft.push_str(ch);
        return DraftKeyOutcome::Edited;
    }
    DraftKeyOutcome::Ignored
}

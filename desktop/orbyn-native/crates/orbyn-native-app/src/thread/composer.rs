//! Multi-provider thread composer with cross-provider model selector across all 10 providers,
//! effort segmented control, attachment chips, and streaming-aware Send/Stop action.

use std::rc::Rc;

use gpui::{
    App, Div, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_theme::ThemeMode;
use orbyn_native_ui::{
    ButtonSize, ButtonVariant, NativeSelect, OrbynButton, OrbynThemeContext, ProviderKind,
    ProviderLogo, SegmentOption, SegmentedControl, SelectOption, to_gpui_hsla,
};

pub type ToggleModelMenuHandler = Rc<dyn Fn(bool, &mut Window, &mut App)>;
pub type SelectModelHandler = Rc<dyn Fn(ProviderKind, &SharedString, &mut Window, &mut App)>;
pub type SelectEffortHandler = Rc<dyn Fn(EffortLevel, &mut Window, &mut App)>;
pub type RemoveAttachmentHandler = Rc<dyn Fn(&str, &mut Window, &mut App)>;
pub type ComposerActionHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Reasoning effort tier selectable in [`MultiProviderComposer`].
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

/// Default cross-provider model catalog covering all 10 [`ProviderKind::ALL`] providers.
pub fn default_multi_provider_catalog() -> Vec<ModelOption> {
    use ProviderKind as P;
    [
        (P::Claude, "claude-sonnet-4-5", "Claude Sonnet 4.5"),
        (P::Codex, "gpt-5-codex", "GPT-5 Codex"),
        (P::Gemini, "gemini-2.5-pro", "Gemini 2.5 Pro"),
        (P::DeepSeek, "deepseek-reasoner", "DeepSeek R1"),
        (P::Cursor, "cursor-agent", "Cursor Agent"),
        (P::OpenCode, "opencode-default", "OpenCode"),
        (P::Ollama, "qwen2.5-coder:32b", "Ollama Qwen 2.5"),
        (P::LmStudio, "local-model", "LM Studio Local"),
        (P::OpenRouter, "openrouter/auto", "OpenRouter Auto"),
        (P::Custom, "custom-endpoint", "Custom Endpoint"),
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

/// Pure state model backing [`MultiProviderComposer`].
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

/// Multi-provider thread composer view rendered at the bottom of the thread pane.
#[derive(IntoElement)]
pub struct MultiProviderComposer {
    id: ElementId,
    state: ComposerState,
    placeholder: SharedString,
    on_toggle_model_menu: Option<ToggleModelMenuHandler>,
    on_select_model: Option<SelectModelHandler>,
    on_select_effort: Option<SelectEffortHandler>,
    on_remove_attachment: Option<RemoveAttachmentHandler>,
    on_send: Option<ComposerActionHandler>,
    on_stop: Option<ComposerActionHandler>,
}

impl MultiProviderComposer {
    pub fn new(id: impl Into<ElementId>, state: ComposerState) -> Self {
        Self {
            id: id.into(),
            state,
            placeholder: "Ask Orbyn anything…".into(),
            on_toggle_model_menu: None,
            on_select_model: None,
            on_select_effort: None,
            on_remove_attachment: None,
            on_send: None,
            on_stop: None,
        }
    }
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }
    pub fn on_toggle_model_menu(mut self, handler: ToggleModelMenuHandler) -> Self {
        self.on_toggle_model_menu = Some(handler);
        self
    }
    pub fn on_select_model(mut self, handler: SelectModelHandler) -> Self {
        self.on_select_model = Some(handler);
        self
    }
    pub fn on_select_effort(mut self, handler: SelectEffortHandler) -> Self {
        self.on_select_effort = Some(handler);
        self
    }
    pub fn on_remove_attachment(mut self, handler: RemoveAttachmentHandler) -> Self {
        self.on_remove_attachment = Some(handler);
        self
    }
    pub fn on_send(mut self, handler: ComposerActionHandler) -> Self {
        self.on_send = Some(handler);
        self
    }
    pub fn on_stop(mut self, handler: ComposerActionHandler) -> Self {
        self.on_stop = Some(handler);
        self
    }
}

fn wrap_row(gap: f32) -> Div {
    div().flex().flex_wrap().items_center().gap(px(gap))
}

fn bordered(bg: Hsla, border: Hsla, radius: f32) -> Div {
    div()
        .rounded(px(radius))
        .bg(bg)
        .border_1()
        .border_color(border)
}

fn render_chips(
    attachments: &[ComposerAttachment],
    theme: &OrbynThemeContext,
    on_remove: &Option<RemoveAttachmentHandler>,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    let t = theme.tokens.typography;
    let r = theme.tokens.radii;
    let mut chips = wrap_row(6.0);
    for att in attachments {
        let id = att.id.clone();
        let mut dismiss = div()
            .id(SharedString::from(format!("composer-att-rm-{id}")))
            .px(px(4.0))
            .text_size(px(t.caption))
            .text_color(to_gpui_hsla(c.ink_muted))
            .child("×");
        if let Some(h) = on_remove.as_ref().map(Rc::clone) {
            dismiss = dismiss
                .cursor_pointer()
                .on_click(move |_, w, cx| h(id.as_ref(), w, cx));
        }
        let lbl = div()
            .text_size(px(t.caption))
            .font_weight(FontWeight::MEDIUM)
            .text_color(to_gpui_hsla(c.ink))
            .child(att.label.clone());
        let chip = bordered(to_gpui_hsla(c.elevated), to_gpui_hsla(c.border), r.pill)
            .h(px(24.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(lbl)
            .child(dismiss);
        chips = chips.child(chip);
    }
    chips
}

impl RenderOnce for MultiProviderComposer {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx
            .try_global::<OrbynThemeContext>()
            .cloned()
            .unwrap_or_else(|| OrbynThemeContext::new(ThemeMode::Dark));
        let c = theme.tokens.colors;
        let t = theme.tokens.typography;
        let r = theme.tokens.radii;
        let s = self.state;

        let mut root = bordered(to_gpui_hsla(c.surface), to_gpui_hsla(c.border_strong), r.lg)
            .id(self.id)
            .w_full()
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(10.0));
        if !s.attachments.is_empty() {
            root = root.child(render_chips(
                &s.attachments,
                &theme,
                &self.on_remove_attachment,
            ));
        }

        let empty = s.draft.is_empty();
        let draft = bordered(to_gpui_hsla(c.canvas), to_gpui_hsla(c.border), r.md)
            .id("composer-draft-box")
            .w_full()
            .min_h(px(44.0))
            .px(px(10.0))
            .py(px(8.0))
            .text_size(px(t.body))
            .text_color(to_gpui_hsla(if empty { c.ink_muted } else { c.ink }))
            .child(if empty {
                self.placeholder
            } else {
                s.draft.clone()
            });

        let mut model_select = NativeSelect::new("composer-model-select", s.select_options())
            .selected(s.selected_composite_value())
            .open(s.model_menu_open)
            .width(220.0);
        if let Some(h) = self.on_toggle_model_menu {
            model_select = model_select.on_toggle(move |open, _, w, cx| h(open, w, cx));
        }
        if let Some(h) = self.on_select_model {
            model_select = model_select.on_select(move |raw, w, cx| {
                if let Some((provider, model_id)) = parse_composite_model_value(raw.as_ref()) {
                    h(provider, &model_id, w, cx);
                }
            });
        }

        let opts: Vec<SegmentOption> = EffortLevel::ALL
            .into_iter()
            .map(|l| SegmentOption::new(l.id(), l.label()))
            .collect();
        let mut effort =
            SegmentedControl::new("composer-effort-select", opts, s.effort.id()).pill(true);
        if let Some(h) = self.on_select_effort {
            effort = effort.on_select(move |seg, w, cx| {
                if let Some(level) = EffortLevel::from_id(seg.as_ref()) {
                    h(level, w, cx);
                }
            });
        }

        let (mut btn, action) = if s.streaming {
            (
                OrbynButton::new("composer-stop-btn", "Stop").variant(ButtonVariant::Danger),
                self.on_stop,
            )
        } else {
            (
                OrbynButton::new("composer-send-btn", "Send")
                    .variant(ButtonVariant::Primary)
                    .disabled(!s.can_send()),
                self.on_send,
            )
        };
        btn = btn.size(ButtonSize::Sm);
        if let Some(h) = action {
            btn = btn.on_click(move |_, w, cx| h(w, cx));
        }

        let left = wrap_row(8.0)
            .child(ProviderLogo::new(s.provider).size(16.0))
            .child(model_select)
            .child(effort);
        root.child(draft).child(
            wrap_row(8.0)
                .w_full()
                .justify_between()
                .child(left)
                .child(btn),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn default_catalog_covers_all_10_providers_and_roundtrips_composite_keys() {
        let catalog = default_multi_provider_catalog();
        let covered: HashSet<ProviderKind> = catalog.iter().map(|m| m.provider).collect();
        assert_eq!(covered.len(), ProviderKind::ALL.len());
        for kind in ProviderKind::ALL {
            assert!(covered.contains(&kind), "missing provider {kind:?}");
        }
        for opt in &catalog {
            let parsed = parse_composite_model_value(opt.composite_value().as_ref());
            assert_eq!(parsed, Some((opt.provider, opt.model_id.clone())));
        }
    }

    #[test]
    fn select_model_and_select_provider_update_atomically() {
        let mut s = ComposerState::new();
        s.model_menu_open = true;
        s.select_model(ProviderKind::Ollama, "qwen2.5-coder:32b");
        assert_eq!(s.provider, ProviderKind::Ollama);
        assert_eq!(s.model_id.as_ref(), "qwen2.5-coder:32b");
        assert!(!s.model_menu_open);
        for kind in ProviderKind::ALL {
            s.model_menu_open = true;
            s.select_provider(kind);
            assert_eq!(s.provider, kind);
            assert!(!s.model_id.is_empty() && !s.model_menu_open);
        }
        s.set_effort(EffortLevel::Max);
        assert_eq!(EffortLevel::from_id(s.effort.id()), Some(EffortLevel::Max));
    }

    #[test]
    fn attachments_and_can_send_gate_empty_non_empty_and_streaming() {
        let mut s = ComposerState::new();
        assert!(!s.can_send());
        s.draft = "   ".into();
        assert!(!s.can_send());
        s.draft = "Ship Phase 2B".into();
        assert!(s.can_send());
        s.streaming = true;
        assert!(!s.can_send());
        s.streaming = false;
        s.draft = SharedString::default();
        let att = ComposerAttachment {
            id: "a1".into(),
            label: "canvas.rs".into(),
        };
        s.add_attachment(att.clone());
        s.add_attachment(att);
        assert_eq!(s.attachments.len(), 1);
        assert!(s.can_send());
        s.streaming = true;
        assert!(!s.can_send());
        s.streaming = false;
        assert!(s.remove_attachment("a1") && !s.remove_attachment("a1") && !s.can_send());
    }
}

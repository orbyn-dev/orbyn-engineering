//! Multi-provider thread composer with cross-provider model selector across all 10 providers,
//! effort segmented control, attachment chips, interactive draft input, and Send/Stop action.

use std::rc::Rc;

use gpui::{
    App, Div, ElementId, FocusHandle, FontWeight, Hsla, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, RenderOnce, SharedString, StatefulInteractiveElement,
    Styled, Window, div, px,
};
use orbyn_native_theme::ThemeMode;
use orbyn_native_ui::{
    ButtonSize, ButtonVariant, OrbynButton, OrbynThemeContext, ProviderKind, ProviderLogo,
    SegmentOption, SegmentedControl, semantic_tints, to_gpui_hsla,
};

use crate::thread::composer_popover::{
    ModelPopoverProps, PopoverFilterState, render_model_popover, resolve_model_label,
};
pub use crate::thread::composer_state::{
    ComposerAttachment, ComposerState, DraftKeyOutcome, EffortLevel, ModelOption,
    apply_draft_keystroke, default_multi_provider_catalog, parse_composite_model_value,
};

pub type ToggleModelMenuHandler = Rc<dyn Fn(bool, &mut Window, &mut App)>;
pub type SelectModelHandler = Rc<dyn Fn(ProviderKind, &SharedString, &mut Window, &mut App)>;
pub type SelectEffortHandler = Rc<dyn Fn(EffortLevel, &mut Window, &mut App)>;
pub type RemoveAttachmentHandler = Rc<dyn Fn(&str, &mut Window, &mut App)>;
pub type DraftChangeHandler = Rc<dyn Fn(&str, &mut Window, &mut App)>;
pub type ComposerActionHandler = Rc<dyn Fn(&mut Window, &mut App)>;

struct DraftLocalState {
    focus_handle: FocusHandle,
    local_draft: String,
    last_external_draft: String,
}

impl DraftLocalState {
    fn new(focus_handle: FocusHandle, initial_draft: &str) -> Self {
        Self {
            focus_handle,
            local_draft: initial_draft.to_owned(),
            last_external_draft: initial_draft.to_owned(),
        }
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
    on_draft_change: Option<DraftChangeHandler>,
    on_add_attachment: Option<ComposerActionHandler>,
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
            on_draft_change: None,
            on_add_attachment: None,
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
    pub fn on_draft_change(mut self, handler: DraftChangeHandler) -> Self {
        self.on_draft_change = Some(handler);
        self
    }
    pub fn on_add_attachment(mut self, handler: ComposerActionHandler) -> Self {
        self.on_add_attachment = Some(handler);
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
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx
            .try_global::<OrbynThemeContext>()
            .cloned()
            .unwrap_or_else(|| OrbynThemeContext::new(ThemeMode::Dark));
        let (c, t, r) = (
            theme.tokens.colors,
            theme.tokens.typography,
            theme.tokens.radii,
        );
        let tints = semantic_tints(theme.mode);
        let hover_bg = to_gpui_hsla(c.hover);
        let s = self.state;

        let draft_entity = window.use_keyed_state((self.id.clone(), "draft"), cx, |_, cx| {
            DraftLocalState::new(cx.focus_handle(), s.draft.as_ref())
        });
        let popover_filter = window.use_keyed_state((self.id.clone(), "popover"), cx, |_, _| {
            PopoverFilterState::new()
        });

        let external_draft = s.draft.as_ref();
        draft_entity.update(cx, |local, _| {
            if external_draft != local.last_external_draft {
                local.local_draft = external_draft.to_owned();
                local.last_external_draft = external_draft.to_owned();
            }
        });

        let (focus_handle, effective_draft) = {
            let local = draft_entity.read(cx);
            (local.focus_handle.clone(), local.local_draft.clone())
        };
        let is_focused = focus_handle.is_focused(window);
        let effective_can_send =
            !s.streaming && (!effective_draft.trim().is_empty() || !s.attachments.is_empty());

        let on_toggle_for_root = self.on_toggle_model_menu.clone();
        let menu_open_for_root = s.model_menu_open;
        let mut root = bordered(to_gpui_hsla(c.surface), to_gpui_hsla(c.border_strong), r.lg)
            .id(self.id)
            .w_full()
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                if menu_open_for_root && ev.keystroke.key.as_str() == "escape" {
                    cx.stop_propagation();
                    if let Some(h) = on_toggle_for_root.as_ref() {
                        h(false, window, cx);
                    }
                }
            });

        if !s.attachments.is_empty() {
            root = root.child(render_chips(
                &s.attachments,
                &theme,
                &self.on_remove_attachment,
            ));
        }

        let empty = effective_draft.is_empty();
        let focus_on_click = focus_handle.clone();
        let draft_for_key = draft_entity.clone();
        let on_draft_change_for_key = self.on_draft_change.clone();
        let on_send_for_key = self.on_send.clone();
        let on_toggle_for_key = self.on_toggle_model_menu.clone();
        let has_attachments = !s.attachments.is_empty();
        let streaming = s.streaming;
        let menu_open_for_key = s.model_menu_open;

        let draft_border = if is_focused {
            tints.accent
        } else {
            to_gpui_hsla(c.border)
        };
        let draft = bordered(to_gpui_hsla(c.canvas), draft_border, r.md)
            .id("composer-draft-box")
            .track_focus(&focus_handle)
            .tab_index(0)
            .cursor_text()
            .w_full()
            .min_h(px(44.0))
            .px(px(10.0))
            .py(px(8.0))
            .text_size(px(t.body))
            .text_color(to_gpui_hsla(if empty { c.ink_muted } else { c.ink }))
            .on_mouse_down(MouseButton::Left, move |_ev, window, cx| {
                window.focus(&focus_on_click, cx);
                cx.stop_propagation();
            })
            .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                let mut next = draft_for_key.read(cx).local_draft.clone();
                match apply_draft_keystroke(&mut next, &ev.keystroke, menu_open_for_key) {
                    DraftKeyOutcome::Ignored => {}
                    DraftKeyOutcome::CloseMenu => {
                        cx.stop_propagation();
                        if let Some(h) = on_toggle_for_key.as_ref() {
                            h(false, window, cx);
                        }
                    }
                    DraftKeyOutcome::Edited => {
                        cx.stop_propagation();
                        draft_for_key.update(cx, |local, cx| {
                            local.local_draft = next.clone();
                            cx.notify();
                        });
                        if let Some(h) = on_draft_change_for_key.as_ref() {
                            h(&next, window, cx);
                        }
                    }
                    DraftKeyOutcome::SendRequested => {
                        cx.stop_propagation();
                        let can_send_now =
                            !streaming && (!next.trim().is_empty() || has_attachments);
                        if can_send_now {
                            if let Some(h) = on_send_for_key.as_ref() {
                                h(window, cx);
                            }
                            if on_draft_change_for_key.is_none() {
                                draft_for_key.update(cx, |local, cx| {
                                    local.local_draft.clear();
                                    cx.notify();
                                });
                            }
                        }
                    }
                }
            })
            .child(if empty {
                self.placeholder
            } else {
                SharedString::from(effective_draft)
            });

        let selected_label = resolve_model_label(&s.catalog, s.provider, s.model_id.as_ref());
        let trigger_chevron = if s.model_menu_open { "▴" } else { "▾" };
        let trigger_border = if s.model_menu_open {
            tints.accent
        } else {
            to_gpui_hsla(c.border_strong)
        };
        let mut model_trigger = div()
            .id("composer-model-trigger")
            .h(px(30.0))
            .px(px(10.0))
            .rounded(px(r.md))
            .bg(to_gpui_hsla(c.elevated))
            .border_1()
            .border_color(trigger_border)
            .flex()
            .items_center()
            .gap(px(8.0))
            .cursor_pointer()
            .hover(move |st| st.bg(hover_bg))
            .child(ProviderLogo::new(s.provider).size(15.0))
            .child(
                div()
                    .max_w(px(170.0))
                    .truncate()
                    .text_size(px(t.meta))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(to_gpui_hsla(c.ink))
                    .child(selected_label),
            )
            .child(
                div()
                    .text_size(px(t.caption))
                    .text_color(to_gpui_hsla(c.ink_muted))
                    .child(trigger_chevron),
            );
        if let Some(h) = self.on_toggle_model_menu.as_ref().map(Rc::clone) {
            let next_open = !s.model_menu_open;
            model_trigger = model_trigger.on_click(move |_ev, window, cx| {
                cx.stop_propagation();
                h(next_open, window, cx);
            });
        }

        let mut model_picker = div().relative().child(model_trigger);
        if s.model_menu_open {
            model_picker = model_picker.child(render_model_popover(
                ModelPopoverProps {
                    catalog: &s.catalog,
                    selected_provider: s.provider,
                    selected_model_id: &s.model_id,
                    filter_state: popover_filter,
                    on_select_model: self.on_select_model,
                    on_toggle_model_menu: self.on_toggle_model_menu,
                },
                &theme,
                cx,
            ));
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

        let mut attach_btn = div()
            .id("composer-attach-btn")
            .h(px(26.0))
            .px(px(10.0))
            .rounded(px(r.pill))
            .bg(to_gpui_hsla(c.elevated))
            .border_1()
            .border_color(to_gpui_hsla(c.border))
            .flex()
            .items_center()
            .text_size(px(t.caption))
            .font_weight(FontWeight::MEDIUM)
            .text_color(to_gpui_hsla(c.ink_muted))
            .cursor_pointer()
            .hover(move |st| st.bg(hover_bg))
            .child("+ Attach");
        if let Some(h) = self.on_add_attachment {
            attach_btn = attach_btn.on_click(move |_ev, window, cx| h(window, cx));
        }

        let draft_for_send_btn = draft_entity;
        let on_draft_change_for_btn = self.on_draft_change;
        let btn = if s.streaming {
            let mut b = OrbynButton::new("composer-stop-btn", "Stop")
                .variant(ButtonVariant::Danger)
                .size(ButtonSize::Sm);
            if let Some(h) = self.on_stop {
                b = b.on_click(move |_, w, cx| h(w, cx));
            }
            b
        } else {
            let mut b = OrbynButton::new("composer-send-btn", "Send")
                .variant(ButtonVariant::Primary)
                .size(ButtonSize::Sm)
                .disabled(!effective_can_send);
            if let Some(h) = self.on_send {
                b = b.on_click(move |_, w, cx| {
                    h(w, cx);
                    if on_draft_change_for_btn.is_none() {
                        draft_for_send_btn.update(cx, |local, cx| {
                            local.local_draft.clear();
                            cx.notify();
                        });
                    }
                });
            }
            b
        };

        let left = wrap_row(8.0).child(model_picker).child(effort);
        let right = wrap_row(8.0).child(attach_btn).child(btn);
        root.child(draft).child(
            wrap_row(8.0)
                .w_full()
                .justify_between()
                .child(left)
                .child(right),
        )
    }
}

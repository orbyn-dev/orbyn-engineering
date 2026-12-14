//! Rendering helpers for [`super::canvas::ThreadCanvas`] message blocks, file pills,
//! copyable code blocks, and inline `Needs you` approval cards.

use std::rc::Rc;

use gpui::{
    ClipboardItem, Div, Entity, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, div, px,
};
use orbyn_native_ui::{
    ButtonSize, ButtonVariant, OrbynButton, OrbynThemeContext, StatusPill, StatusTone,
    semantic_tints, to_gpui_hsla,
};

use crate::thread::canvas::{
    ApprovalCard, ApprovalDecisionHandler, ApprovalState, MessageBlock, MessageRole,
    OpenFileHandler, OpenFileTarget, ThreadMessage, extract_file_targets,
};

pub(crate) struct CanvasLocalState {
    pub scroll_handle: ScrollHandle,
    pub copied_block_id: Option<SharedString>,
}

impl CanvasLocalState {
    pub fn new() -> Self {
        Self {
            scroll_handle: ScrollHandle::new(),
            copied_block_id: None,
        }
    }
}

fn hrow() -> Div {
    div().flex().items_center().gap(px(8.0))
}

fn card(bg: Hsla, border: Hsla, r: f32) -> Div {
    div()
        .w_full()
        .p(px(12.0))
        .rounded(px(r))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex()
        .flex_col()
        .gap(px(8.0))
}

fn txt(size: f32, color: Hsla, s: impl Into<SharedString>) -> Div {
    div().text_size(px(size)).text_color(color).child(s.into())
}

fn file_pill(
    id: String,
    label: SharedString,
    tgt: OpenFileTarget,
    theme: &OrbynThemeContext,
    mono_font: &SharedString,
    on_open: &Option<OpenFileHandler>,
) -> impl IntoElement {
    let tints = semantic_tints(theme.mode);
    let hover_bg = Hsla {
        a: (tints.accent_bg.a + 0.10).min(1.0),
        ..tints.accent_bg
    };
    let hover_border = tints.accent;
    let mut el = txt(theme.tokens.typography.caption, tints.accent, label)
        .id(SharedString::from(id))
        .h(px(22.0))
        .px(px(8.0))
        .rounded(px(theme.tokens.radii.pill))
        .bg(tints.accent_bg)
        .border_1()
        .border_color(tints.accent_border)
        .flex()
        .items_center()
        .font_family(mono_font.clone())
        .hover(move |s| s.bg(hover_bg).border_color(hover_border));
    if let Some(h) = on_open.as_ref().map(Rc::clone) {
        el = el.cursor_pointer().on_click(move |_, w, cx| {
            cx.stop_propagation();
            h(&tgt, w, cx);
        });
    }
    el
}

pub(crate) fn render_approval(
    a: ApprovalCard,
    theme: &OrbynThemeContext,
    on_approval: &Option<ApprovalDecisionHandler>,
) -> impl IntoElement {
    let (c, t) = (theme.tokens.colors, theme.tokens.typography);
    let (border, status) = match a.state {
        ApprovalState::Pending => (semantic_tints(theme.mode).amber_border, "Needs you"),
        ApprovalState::Approved => (to_gpui_hsla(c.border), "Approved"),
        ApprovalState::Denied => (to_gpui_hsla(c.border), "Denied"),
    };
    let tone = a.status_tone();
    let hdr = hrow()
        .justify_between()
        .child(txt(t.body, to_gpui_hsla(c.ink), a.title).font_weight(FontWeight::MEDIUM))
        .child(StatusPill::new(tone).label(status));
    let el = card(to_gpui_hsla(c.surface), border, theme.tokens.radii.md)
        .id(SharedString::from(format!("approval-card-{}", a.id)))
        .child(hdr)
        .child(txt(t.meta, to_gpui_hsla(c.ink_muted), a.summary));

    let settled = a.state != ApprovalState::Pending;
    let mut row = hrow();
    for (tag, lbl, var, ok) in [
        ("ok", "Approve", ButtonVariant::Primary, true),
        ("no", "Deny", ButtonVariant::Danger, false),
    ] {
        let cid = a.id.clone();
        let mut b = OrbynButton::new(SharedString::from(format!("ap-{tag}-{cid}")), lbl)
            .variant(var)
            .size(ButtonSize::Sm)
            .disabled(settled);
        if !settled && let Some(h) = on_approval.as_ref().map(Rc::clone) {
            b = b.on_click(move |_, w, cx| {
                cx.stop_propagation();
                h(cid.as_ref(), ok, w, cx);
            });
        }
        row = row.child(b);
    }
    el.child(row)
}

fn render_code_block(
    block_id: SharedString,
    language: Option<SharedString>,
    code: SharedString,
    theme: &OrbynThemeContext,
    mono_font: &SharedString,
    local_state: &Entity<CanvasLocalState>,
    copied_id: Option<&SharedString>,
) -> impl IntoElement {
    let (c, t, r) = (
        theme.tokens.colors,
        theme.tokens.typography,
        theme.tokens.radii,
    );
    let hover_bg = to_gpui_hsla(c.hover);
    let is_copied = copied_id == Some(&block_id);
    let copy_code = code.to_string();
    let copy_block_id = block_id.clone();
    let state_for_copy = local_state.clone();

    let copy_btn = div()
        .id(SharedString::from(format!("copy-{block_id}")))
        .h(px(22.0))
        .px(px(8.0))
        .rounded(px(r.sm))
        .bg(to_gpui_hsla(c.elevated))
        .border_1()
        .border_color(to_gpui_hsla(c.border))
        .flex()
        .items_center()
        .text_size(px(t.micro))
        .font_weight(FontWeight::MEDIUM)
        .text_color(to_gpui_hsla(if is_copied { c.ink } else { c.ink_muted }))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_click(move |_ev, _w, cx| {
            cx.stop_propagation();
            cx.write_to_clipboard(ClipboardItem::new_string(copy_code.clone()));
            let id_clone = copy_block_id.clone();
            state_for_copy.update(cx, |state, cx| {
                state.copied_block_id = Some(id_clone);
                cx.notify();
            });
        })
        .child(if is_copied { "Copied" } else { "Copy" });

    let lang_label = language.unwrap_or_else(|| "code".into());
    let header = hrow()
        .w_full()
        .justify_between()
        .child(txt(t.micro, to_gpui_hsla(c.ink_muted), lang_label).font_family(mono_font.clone()))
        .child(copy_btn);

    let body = txt(t.meta, to_gpui_hsla(c.ink), code).font_family(mono_font.clone());
    card(to_gpui_hsla(c.canvas), to_gpui_hsla(c.border), r.sm)
        .p(px(10.0))
        .gap(px(6.0))
        .child(header)
        .child(body)
}

pub(crate) fn render_message(
    msg: ThreadMessage,
    theme: &OrbynThemeContext,
    mono_font: &SharedString,
    on_open: &Option<OpenFileHandler>,
    local_state: &Entity<CanvasLocalState>,
    copied_id: Option<&SharedString>,
) -> impl IntoElement {
    let (c, t, r) = (
        theme.tokens.colors,
        theme.tokens.typography,
        theme.tokens.radii,
    );
    let pill = |id: String, lbl: SharedString, tgt: OpenFileTarget| {
        file_pill(id, lbl, tgt, theme, mono_font, on_open)
    };
    let mut hdr = hrow().child(
        txt(t.caption, to_gpui_hsla(c.ink_muted), msg.role.label())
            .font_weight(FontWeight::SEMIBOLD),
    );
    if msg.streaming {
        hdr = hdr.child(StatusPill::new(StatusTone::Working).label("Streaming…"));
    }
    let bg = if msg.role == MessageRole::User {
        c.elevated
    } else {
        c.surface
    };
    let mut el = card(to_gpui_hsla(bg), to_gpui_hsla(c.border), r.md)
        .id(SharedString::from(format!("thread-msg-{}", msg.id)))
        .child(hdr);

    for (idx, block) in msg.blocks.into_iter().enumerate() {
        match block {
            MessageBlock::Paragraph(text) => {
                let targets = extract_file_targets(text.as_ref());
                el = el.child(txt(t.body, to_gpui_hsla(c.ink), text));
                if !targets.is_empty() {
                    let mut row = div().flex().flex_wrap().gap(px(6.0));
                    for (j, tgt) in targets.into_iter().enumerate() {
                        let lbl = tgt.display_label();
                        row = row.child(pill(format!("m-{}-p-{idx}-{j}", msg.id), lbl, tgt));
                    }
                    el = el.child(row);
                }
            }
            MessageBlock::CodeBlock { language, code } => {
                let block_id: SharedString = format!("m-{}-code-{idx}", msg.id).into();
                el = el.child(render_code_block(
                    block_id,
                    language,
                    code,
                    theme,
                    mono_font,
                    local_state,
                    copied_id,
                ));
            }
            MessageBlock::FileReference(tgt) => {
                let lbl = tgt.display_label();
                el = el.child(
                    div()
                        .flex()
                        .child(pill(format!("m-{}-r-{idx}", msg.id), lbl, tgt)),
                );
            }
        }
    }
    if !msg.attachments.is_empty() {
        let mut row = div().flex().flex_wrap().gap(px(6.0));
        for a in msg.attachments {
            row = row.child(pill(format!("m-{}-a-{}", msg.id, a.id), a.label, a.target));
        }
        el = el.child(row);
    }
    el
}

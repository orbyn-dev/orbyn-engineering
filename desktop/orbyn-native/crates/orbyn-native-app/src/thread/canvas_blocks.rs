//! Rendering helpers for [`super::canvas::ThreadCanvas`] message blocks, file pills,
//! copyable code blocks, and inline `Needs you` approval cards.

use std::rc::Rc;

use gpui::{
    ClipboardItem, Div, Entity, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, div, px, relative, svg,
};
use orbyn_native_theme::{RgbaColor, ThemeMode};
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

fn user_bubble_fill(mode: ThemeMode) -> Hsla {
    to_gpui_hsla(match mode {
        ThemeMode::Light => RgbaColor::from_hex(0xf3_f3_f5),
        ThemeMode::Dark => RgbaColor::from_hex(0x1c_1c_1f),
        ThemeMode::Dim => RgbaColor::from_hex(0x252932),
    })
}

fn subtle_card_fill(mode: ThemeMode) -> Hsla {
    to_gpui_hsla(match mode {
        ThemeMode::Light => RgbaColor::from_hex(0xfa_fa_fa),
        ThemeMode::Dark => RgbaColor::from_hex(0x14_14_17),
        ThemeMode::Dim => RgbaColor::from_hex(0x1c_1f_26),
    })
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
        a: (tints.accent_bg.a + 0.08).min(1.0),
        ..tints.accent_bg
    };
    let mut el = div()
        .id(SharedString::from(id))
        .h(px(24.0))
        .px(px(9.0))
        .rounded_full()
        .bg(tints.accent_bg)
        .flex()
        .items_center()
        .gap(px(5.0))
        .hover(move |s| s.bg(hover_bg))
        .child(
            svg()
                .path("icons/file-code.svg")
                .size(px(12.0))
                .text_color(tints.accent)
                .flex_shrink_0(),
        )
        .child(
            div()
                .text_size(px(theme.tokens.typography.caption))
                .font_family(mono_font.clone())
                .text_color(tints.accent)
                .child(label),
        );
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
    let status = match a.state {
        ApprovalState::Pending => "Needs you",
        ApprovalState::Approved => "Approved",
        ApprovalState::Denied => "Denied",
    };
    let tone = a.status_tone();
    let hdr = hrow()
        .justify_between()
        .child(txt(t.body, to_gpui_hsla(c.ink), a.title).font_weight(FontWeight::MEDIUM))
        .child(StatusPill::new(tone).label(status));

    let settled = a.state != ApprovalState::Pending;
    let mut row = hrow().justify_end().pt(px(2.0));
    for (tag, lbl, var, ok) in [
        ("no", "Deny", ButtonVariant::Secondary, false),
        ("ok", "Approve", ButtonVariant::Primary, true),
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

    div()
        .id(SharedString::from(format!("approval-card-{}", a.id)))
        .w_full()
        .px(px(14.0))
        .py(px(12.0))
        .rounded(px(14.0))
        .bg(subtle_card_fill(theme.mode))
        .border_1()
        .border_color(to_gpui_hsla(c.border))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(hdr)
        .child(txt(t.meta, to_gpui_hsla(c.ink_muted), a.summary).line_height(px(18.0)))
        .child(row)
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
    let (c, t) = (theme.tokens.colors, theme.tokens.typography);
    let hover_bg = to_gpui_hsla(c.hover);
    let is_copied = copied_id == Some(&block_id);
    let copy_code = code.to_string();
    let copy_block_id = block_id.clone();
    let state_for_copy = local_state.clone();

    let copy_btn = div()
        .id(SharedString::from(format!("copy-{block_id}")))
        .h(px(22.0))
        .px(px(8.0))
        .rounded_full()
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
        .h(px(30.0))
        .px(px(12.0))
        .border_b_1()
        .border_color(to_gpui_hsla(c.border))
        .justify_between()
        .child(txt(t.micro, to_gpui_hsla(c.ink_muted), lang_label).font_family(mono_font.clone()))
        .child(copy_btn);

    let body = div()
        .w_full()
        .px(px(12.0))
        .py(px(10.0))
        .text_size(px(t.meta))
        .line_height(px(19.0))
        .text_color(to_gpui_hsla(c.ink))
        .font_family(mono_font.clone())
        .child(code);

    div()
        .w_full()
        .rounded(px(14.0))
        .bg(subtle_card_fill(theme.mode))
        .border_1()
        .border_color(to_gpui_hsla(c.border))
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(header)
        .child(body)
}

fn append_message_blocks(
    mut container: Div,
    msg: ThreadMessage,
    theme: &OrbynThemeContext,
    mono_font: &SharedString,
    on_open: &Option<OpenFileHandler>,
    local_state: &Entity<CanvasLocalState>,
    copied_id: Option<&SharedString>,
) -> Div {
    let (c, t) = (theme.tokens.colors, theme.tokens.typography);
    let pill = |id: String, lbl: SharedString, tgt: OpenFileTarget| {
        file_pill(id, lbl, tgt, theme, mono_font, on_open)
    };

    for (idx, block) in msg.blocks.into_iter().enumerate() {
        match block {
            MessageBlock::Paragraph(text) => {
                let targets = extract_file_targets(text.as_ref());
                container =
                    container.child(txt(t.body, to_gpui_hsla(c.ink), text).line_height(px(21.0)));
                if !targets.is_empty() {
                    let mut row = div().flex().flex_wrap().gap(px(6.0));
                    for (j, tgt) in targets.into_iter().enumerate() {
                        let lbl = tgt.display_label();
                        row = row.child(pill(format!("m-{}-p-{idx}-{j}", msg.id), lbl, tgt));
                    }
                    container = container.child(row);
                }
            }
            MessageBlock::CodeBlock { language, code } => {
                let block_id: SharedString = format!("m-{}-code-{idx}", msg.id).into();
                container = container.child(render_code_block(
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
                container = container.child(div().flex().child(pill(
                    format!("m-{}-r-{idx}", msg.id),
                    lbl,
                    tgt,
                )));
            }
        }
    }
    if !msg.attachments.is_empty() {
        let mut row = div().flex().flex_wrap().gap(px(6.0));
        for a in msg.attachments {
            row = row.child(pill(format!("m-{}-a-{}", msg.id, a.id), a.label, a.target));
        }
        container = container.child(row);
    }
    container
}

pub(crate) fn render_message(
    msg: ThreadMessage,
    theme: &OrbynThemeContext,
    mono_font: &SharedString,
    on_open: &Option<OpenFileHandler>,
    local_state: &Entity<CanvasLocalState>,
    copied_id: Option<&SharedString>,
) -> impl IntoElement {
    let (c, t) = (theme.tokens.colors, theme.tokens.typography);
    let msg_id = SharedString::from(format!("thread-msg-{}", msg.id));

    if msg.role == MessageRole::User {
        let bubble = div()
            .max_w(relative(0.76))
            .px(px(14.0))
            .py(px(10.0))
            .rounded(px(18.0))
            .bg(user_bubble_fill(theme.mode))
            .flex()
            .flex_col()
            .gap(px(8.0));
        let bubble = append_message_blocks(
            bubble,
            msg,
            theme,
            mono_font,
            on_open,
            local_state,
            copied_id,
        );
        return div().id(msg_id).w_full().flex().justify_end().child(bubble);
    }

    let mut meta = hrow().gap(px(6.0)).child(
        txt(t.caption, to_gpui_hsla(c.ink_muted), msg.role.label()).font_weight(FontWeight::MEDIUM),
    );
    if msg.streaming {
        meta = meta.child(StatusPill::new(StatusTone::Working).label("Streaming…"));
    }

    let prose = div().w_full().flex().flex_col().gap(px(10.0)).child(meta);
    let prose = append_message_blocks(
        prose,
        msg,
        theme,
        mono_font,
        on_open,
        local_state,
        copied_id,
    );
    div().id(msg_id).w_full().child(prose)
}

//! Streaming thread canvas with pinned `TeamCollabStrip`, safe `path:line` file pills,
//! attachment pills, and inline `Needs you` approval cards.

use std::rc::Rc;

use gpui::{
    App, Div, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_theme::ThemeMode;
use orbyn_native_ui::{
    ButtonSize, ButtonVariant, CollabMember, HandoffArc, OrbynButton, OrbynThemeContext,
    StatusPill, StatusTone, TeamCollabStrip, semantic_tints, to_gpui_hsla,
};

pub type OpenFileHandler = Rc<dyn Fn(&OpenFileTarget, &mut Window, &mut App)>;
pub type ApprovalDecisionHandler = Rc<dyn Fn(&str, bool, &mut Window, &mut App)>;
pub type CollabPeekHandler = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// Validated workspace-relative file target with optional 1-based line number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFileTarget {
    pub path: SharedString,
    pub line: Option<u32>,
}

impl OpenFileTarget {
    pub fn display_label(&self) -> SharedString {
        match self.line {
            Some(line) => format!("{}:{line}", self.path).into(),
            None => self.path.clone(),
        }
    }
}

/// Parses a workspace-relative `path` or `path:line` token with strict confinement.
/// Rejects `..`, leading `/` or `\`, `~`, drive prefixes (`C:\`), URL schemes (`file://`), and `:0`.
pub fn parse_safe_file_target(raw: &str) -> Option<OpenFileTarget> {
    let s = raw
        .trim()
        .trim_end_matches([',', ';', '.', '!', '?'])
        .trim_matches(['`', '(', ')', '[', ']', '<', '>', '"', '\''])
        .trim_end_matches([',', ';', '.', '!', '?']);
    let low = s.to_ascii_lowercase();
    let b = s.as_bytes();
    if s.is_empty()
        || low.contains("://")
        || low.starts_with("file:")
        || s.starts_with(['/', '\\', '~'])
        || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':')
        || s.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let (raw_path, line) = match s.rsplit_once(':') {
        Some((h, t)) if !t.is_empty() && t.bytes().all(|x| x.is_ascii_digit()) => {
            let n = t.parse::<u32>().ok()?;
            (n > 0 && !h.is_empty() && !h.contains(':')).then_some((h, Some(n)))?
        }
        Some(_) => return None,
        None => (s, None),
    };
    let segs: Vec<&str> = raw_path.split(['/', '\\']).collect();
    let ok = segs.iter().all(|seg| {
        !seg.is_empty()
            && !matches!(*seg, "." | "..")
            && !seg.starts_with('~')
            && seg
                .bytes()
                .all(|x| x.is_ascii_alphanumeric() || matches!(x, b'.' | b'_' | b'-'))
    });
    let has_ext = segs.last()?.rsplit_once('.').is_some_and(|(stem, ext)| {
        stem.len() >= 2
            && (2..=12).contains(&ext.len())
            && ext.as_bytes()[0].is_ascii_alphabetic()
            && ext.bytes().all(|x| x.is_ascii_alphanumeric())
    });
    (ok && (segs.len() >= 2 || has_ext)).then(|| OpenFileTarget {
        path: segs.join("/").into(),
        line,
    })
}

/// Extracts unique, workspace-confined [`OpenFileTarget`] references from free-form text.
pub fn extract_file_targets(text: &str) -> Vec<OpenFileTarget> {
    let mut out = Vec::new();
    for tok in text.split_whitespace() {
        if let Some(t) = parse_safe_file_target(tok)
            && !out.contains(&t)
        {
            out.push(t);
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageRole {
    User,
    Assistant,
    System,
}

impl MessageRole {
    pub const fn label(self) -> &'static str {
        match self {
            Self::User => "You",
            Self::Assistant => "Assistant",
            Self::System => "System",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageBlock {
    Paragraph(SharedString),
    CodeBlock {
        language: Option<SharedString>,
        code: SharedString,
    },
    FileReference(OpenFileTarget),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentPill {
    pub id: SharedString,
    pub label: SharedString,
    pub target: OpenFileTarget,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ApprovalState {
    #[default]
    Pending,
    Approved,
    Denied,
}

/// Inline `Needs you` approval card requiring explicit human confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalCard {
    pub id: SharedString,
    pub title: SharedString,
    pub summary: SharedString,
    pub state: ApprovalState,
}

impl ApprovalCard {
    pub fn new(id: &str, title: &str, summary: &str) -> Self {
        Self {
            id: id.to_owned().into(),
            title: title.to_owned().into(),
            summary: summary.to_owned().into(),
            state: ApprovalState::Pending,
        }
    }

    /// Transitions `Pending -> Approved/Denied`; returns `false` if already settled.
    pub fn apply_decision(&mut self, approve: bool) -> bool {
        if self.state != ApprovalState::Pending {
            return false;
        }
        self.state = if approve {
            ApprovalState::Approved
        } else {
            ApprovalState::Denied
        };
        true
    }

    pub const fn status_tone(&self) -> StatusTone {
        match self.state {
            ApprovalState::Pending => StatusTone::Waiting,
            ApprovalState::Approved => StatusTone::Done,
            ApprovalState::Denied => StatusTone::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadMessage {
    pub id: SharedString,
    pub role: MessageRole,
    pub blocks: Vec<MessageBlock>,
    pub attachments: Vec<AttachmentPill>,
    pub streaming: bool,
}

/// Streaming thread canvas with pinned collaboration strip, scrollable turns, and inline approvals.
#[derive(IntoElement)]
pub struct ThreadCanvas {
    id: ElementId,
    pub collab_members: Vec<CollabMember>,
    pub handoffs: Vec<HandoffArc>,
    pub messages: Vec<ThreadMessage>,
    pub approvals: Vec<ApprovalCard>,
    pub on_open_file: Option<OpenFileHandler>,
    pub on_approval: Option<ApprovalDecisionHandler>,
    pub on_collab_select: Option<CollabPeekHandler>,
}

impl ThreadCanvas {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            collab_members: Vec::new(),
            handoffs: Vec::new(),
            messages: Vec::new(),
            approvals: Vec::new(),
            on_open_file: None,
            on_approval: None,
            on_collab_select: None,
        }
    }
    pub fn collab_members(mut self, members: impl IntoIterator<Item = CollabMember>) -> Self {
        self.collab_members = members.into_iter().collect();
        self
    }
    pub fn messages(mut self, messages: impl IntoIterator<Item = ThreadMessage>) -> Self {
        self.messages = messages.into_iter().collect();
        self
    }
    pub fn approvals(mut self, approvals: impl IntoIterator<Item = ApprovalCard>) -> Self {
        self.approvals = approvals.into_iter().collect();
        self
    }
    pub fn on_open_file(mut self, handler: OpenFileHandler) -> Self {
        self.on_open_file = Some(handler);
        self
    }
    pub fn on_approval(mut self, handler: ApprovalDecisionHandler) -> Self {
        self.on_approval = Some(handler);
        self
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
        .font_family(mono_font.clone());
    if let Some(h) = on_open.as_ref().map(Rc::clone) {
        el = el.cursor_pointer().on_click(move |_, w, cx| h(&tgt, w, cx));
    }
    el
}

fn render_approval(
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
    let mut el = card(to_gpui_hsla(c.surface), border, theme.tokens.radii.md)
        .id(SharedString::from(format!("approval-card-{}", a.id)))
        .child(hdr)
        .child(txt(t.meta, to_gpui_hsla(c.ink_muted), a.summary));

    if a.state == ApprovalState::Pending {
        let mut row = hrow();
        for (tag, lbl, var, ok) in [
            ("ok", "Approve", ButtonVariant::Primary, true),
            ("no", "Deny", ButtonVariant::Danger, false),
        ] {
            let cid = a.id.clone();
            let mut b = OrbynButton::new(SharedString::from(format!("ap-{tag}-{cid}")), lbl)
                .variant(var)
                .size(ButtonSize::Sm);
            if let Some(h) = on_approval.as_ref().map(Rc::clone) {
                b = b.on_click(move |_, w, cx| h(cid.as_ref(), ok, w, cx));
            }
            row = row.child(b);
        }
        el = el.child(row);
    }
    el
}

fn render_message(
    msg: ThreadMessage,
    theme: &OrbynThemeContext,
    mono_font: &SharedString,
    on_open: &Option<OpenFileHandler>,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    let t = theme.tokens.typography;
    let r = theme.tokens.radii;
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
                let mut cb = card(to_gpui_hsla(c.canvas), to_gpui_hsla(c.border), r.sm)
                    .p(px(10.0))
                    .gap(px(4.0));
                if let Some(lang) = language {
                    cb = cb.child(
                        txt(t.micro, to_gpui_hsla(c.ink_muted), lang)
                            .font_family(mono_font.clone()),
                    );
                }
                let body = txt(t.meta, to_gpui_hsla(c.ink), code).font_family(mono_font.clone());
                el = el.child(cb.child(body));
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

impl RenderOnce for ThreadCanvas {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx
            .try_global::<OrbynThemeContext>()
            .cloned()
            .unwrap_or_else(|| OrbynThemeContext::new(ThemeMode::Light));
        let mono_font = crate::shell::resolve_mono_font_family(&cx.text_system().all_font_names());
        let pending = self
            .approvals
            .iter()
            .filter(|a| a.state == ApprovalState::Pending)
            .count();
        let vcol = || div().flex().flex_col().flex_1().min_h_0();
        let mut root = vcol()
            .id(self.id)
            .w_full()
            .bg(to_gpui_hsla(theme.tokens.colors.canvas));
        if !self.collab_members.is_empty() {
            let mut strip = TeamCollabStrip::new("thread-canvas-collab")
                .members(self.collab_members)
                .handoffs(self.handoffs)
                .pending_approvals(pending);
            if let Some(h) = self.on_collab_select {
                strip = strip.on_select(h);
            }
            root = root.child(div().px(px(12.0)).pt(px(10.0)).child(strip));
        }
        let mut list = vcol()
            .id("thread-canvas-messages")
            .overflow_y_scroll()
            .px(px(16.0))
            .py(px(12.0))
            .gap(px(12.0));
        for msg in self.messages {
            list = list.child(render_message(msg, &theme, &mono_font, &self.on_open_file));
        }
        for approval in self.approvals {
            list = list.child(render_approval(approval, &theme, &self.on_approval));
        }
        root.child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_file_target_parsing_and_extraction() {
        let tgt = |p: &str, line| OpenFileTarget {
            path: p.to_owned().into(),
            line,
        };
        let a = tgt("src/thread/canvas.rs", Some(42));
        let b = tgt("crates/orbyn-core/src/lib.rs", None);
        for (raw, want) in [
            ("src/thread/canvas.rs:42", a.clone()),
            ("crates/orbyn-core/src/lib.rs", b.clone()),
            ("(`docs/plan.md:10`),", tgt("docs/plan.md", Some(10))),
        ] {
            assert_eq!(parse_safe_file_target(raw), Some(want));
        }
        let bad = "../secrets.env src/../../secrets.env /etc/hosts /etc/passwd \
                   \\Windows\\System32 ~/secrets.env C:\\Windows\\System32\\cmd.exe \
                   C:/Users/me/secret.txt file:///etc/passwd https://example.com/a.rs a/b.rs:0";
        for tok in bad.split_whitespace() {
            assert_eq!(parse_safe_file_target(tok), None, "must reject {tok:?}");
        }
        let prose = format!(
            "See `src/thread/canvas.rs:42`, crates/orbyn-core/src/lib.rs, {bad}, src/thread/canvas.rs:42."
        );
        assert_eq!(extract_file_targets(&prose), vec![a, b]);
    }

    #[test]
    fn approval_card_transitions_are_idempotent_once_settled() {
        let mut ok = ApprovalCard::new("ap-1", "Run cargo test", "Execute tests");
        assert_eq!(ok.status_tone(), StatusTone::Waiting);
        assert!(ok.apply_decision(true) && !ok.apply_decision(false) && !ok.apply_decision(true));
        assert!(ok.state == ApprovalState::Approved && ok.status_tone() == StatusTone::Done);

        let mut no = ApprovalCard::new("ap-2", "Delete build", "Remove target/");
        assert!(no.apply_decision(false) && !no.apply_decision(true));
        assert!(no.state == ApprovalState::Denied && no.status_tone() == StatusTone::Failed);
    }
}

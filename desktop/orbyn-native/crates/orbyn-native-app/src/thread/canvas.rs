//! Streaming thread canvas with pinned `TeamCollabStrip`, safe `path:line` file pills,
//! attachment pills, copyable code blocks, and inline `Needs you` approval cards.

use std::rc::Rc;

use gpui::{
    App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_theme::ThemeMode;
use orbyn_native_ui::{
    CollabMember, HandoffArc, OrbynThemeContext, StatusTone, TeamCollabStrip, to_gpui_hsla,
};

use crate::thread::canvas_blocks::{CanvasLocalState, render_approval, render_message};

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
    scroll_handle: Option<ScrollHandle>,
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
            scroll_handle: None,
        }
    }
    pub fn collab_members(mut self, members: impl IntoIterator<Item = CollabMember>) -> Self {
        self.collab_members = members.into_iter().collect();
        self
    }
    pub fn handoffs(mut self, handoffs: impl IntoIterator<Item = HandoffArc>) -> Self {
        self.handoffs = handoffs.into_iter().collect();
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
    pub fn on_collab_select(mut self, handler: CollabPeekHandler) -> Self {
        self.on_collab_select = Some(handler);
        self
    }
    pub fn scroll_handle(mut self, handle: ScrollHandle) -> Self {
        self.scroll_handle = Some(handle);
        self
    }
}

impl RenderOnce for ThreadCanvas {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx
            .try_global::<OrbynThemeContext>()
            .cloned()
            .unwrap_or_else(|| OrbynThemeContext::new(ThemeMode::Light));
        let mono_font = crate::shell::resolve_mono_font_family(&cx.text_system().all_font_names());
        let local_state = window.use_keyed_state((self.id.clone(), "local"), cx, |_, _| {
            CanvasLocalState::new()
        });
        let (default_scroll, copied_id) = {
            let st = local_state.read(cx);
            (st.scroll_handle.clone(), st.copied_block_id.clone())
        };
        let scroll_handle = self.scroll_handle.unwrap_or(default_scroll);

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
            .track_scroll(&scroll_handle)
            .px(px(20.0))
            .py(px(16.0))
            .gap(px(16.0));
        for msg in self.messages {
            list = list.child(render_message(
                msg,
                &theme,
                &mono_font,
                &self.on_open_file,
                &local_state,
                copied_id.as_ref(),
            ));
        }
        for approval in self.approvals {
            list = list.child(render_approval(approval, &theme, &self.on_approval));
        }
        root.child(list)
    }
}

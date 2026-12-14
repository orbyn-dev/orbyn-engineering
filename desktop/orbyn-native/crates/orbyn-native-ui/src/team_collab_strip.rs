//! Compact multi-bot collaboration strip showing active crew pills, animated handoff
//! connectors (`──▶`), click-to-peek selection, and a right-aligned amber `Needs you (N)` badge.

use std::rc::Rc;

use gpui::{
    App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_theme::ThemeMode;

use crate::bot_face::{BotExpression, BotFace, BotRole};
use crate::theme_context::{OrbynThemeContext, SemanticTints, semantic_tints, to_gpui_hsla};

/// Click callback invoked when a crew member pill is clicked to peek at its stream.
pub type CollabSelectHandler = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// Single bot entry displayed as a compact pill inside [`TeamCollabStrip`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollabMember {
    pub id: SharedString,
    pub name: SharedString,
    pub role: BotRole,
    pub expression: BotExpression,
    pub kicker: SharedString,
    pub active: bool,
}

impl CollabMember {
    /// Creates an idle collaboration member pill.
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        role: BotRole,
        kicker: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            role,
            expression: BotExpression::Idle,
            kicker: kicker.into(),
            active: false,
        }
    }

    pub fn expression(mut self, expression: BotExpression) -> Self {
        self.expression = expression;
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    fn display_label(&self) -> SharedString {
        if self.name.is_empty() {
            SharedString::from(self.role.label())
        } else {
            self.name.clone()
        }
    }
}

/// Directed handoff arc between two crew members with progress clamped to `0.0..=1.0`.
#[derive(Debug, Clone, PartialEq)]
pub struct HandoffArc {
    pub from_id: SharedString,
    pub to_id: SharedString,
    pub progress: f32,
}

impl HandoffArc {
    /// Creates a handoff arc, clamping `progress` into `0.0..=1.0` (non-finite becomes `0.0`).
    pub fn new(
        from_id: impl Into<SharedString>,
        to_id: impl Into<SharedString>,
        progress: f32,
    ) -> Self {
        Self {
            from_id: from_id.into(),
            to_id: to_id.into(),
            progress: clamp_progress(progress),
        }
    }

    /// Returns the sanitized `0.0..=1.0` progress ratio.
    pub fn clamped_progress(&self) -> f32 {
        clamp_progress(self.progress)
    }

    fn sanitized(mut self) -> Self {
        self.progress = clamp_progress(self.progress);
        self
    }
}

/// Compact pinned header/hub strip rendering crew presence pills, handoff connectors,
/// and an optional right-aligned amber approval badge.
#[derive(IntoElement)]
pub struct TeamCollabStrip {
    id: ElementId,
    members: Vec<CollabMember>,
    handoffs: Vec<HandoffArc>,
    pending_approvals: usize,
    elapsed_ms: u64,
    on_select: Option<CollabSelectHandler>,
}

impl TeamCollabStrip {
    /// Creates an empty collaboration strip with the given element `id`.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            members: Vec::new(),
            handoffs: Vec::new(),
            pending_approvals: 0,
            elapsed_ms: 0,
            on_select: None,
        }
    }

    pub fn members(mut self, members: impl IntoIterator<Item = CollabMember>) -> Self {
        self.members = members.into_iter().collect();
        self
    }

    pub fn member(mut self, member: CollabMember) -> Self {
        self.members.push(member);
        self
    }

    pub fn handoffs(mut self, handoffs: impl IntoIterator<Item = HandoffArc>) -> Self {
        self.handoffs = handoffs.into_iter().map(HandoffArc::sanitized).collect();
        self
    }

    pub fn handoff(mut self, handoff: HandoffArc) -> Self {
        self.handoffs.push(handoff.sanitized());
        self
    }

    pub fn pending_approvals(mut self, count: usize) -> Self {
        self.pending_approvals = count;
        self
    }

    pub fn elapsed_ms(mut self, elapsed_ms: u64) -> Self {
        self.elapsed_ms = elapsed_ms;
        self
    }

    pub fn on_select(mut self, handler: CollabSelectHandler) -> Self {
        self.on_select = Some(handler);
        self
    }

    pub fn configured_members(&self) -> &[CollabMember] {
        &self.members
    }

    pub fn configured_handoffs(&self) -> &[HandoffArc] {
        &self.handoffs
    }

    pub fn pending_approval_count(&self) -> usize {
        self.pending_approvals
    }

    /// Formats the amber approval badge text, or `None` when `pending_approvals == 0`.
    pub fn needs_you_label(&self) -> Option<String> {
        (self.pending_approvals > 0).then(|| format!("Needs you ({})", self.pending_approvals))
    }

    fn handoff_between(&self, from_id: &str, to_id: &str) -> Option<f32> {
        self.handoffs
            .iter()
            .find(|a| a.from_id.as_ref() == from_id && a.to_id.as_ref() == to_id)
            .map(HandoffArc::clamped_progress)
    }

    fn is_handoff_endpoint(&self, id: &str) -> bool {
        self.handoffs.iter().any(|a| {
            a.clamped_progress() > 0.0 && (a.from_id.as_ref() == id || a.to_id.as_ref() == id)
        })
    }

    /// Returns handoffs that are reverse or connect non-adjacent members.
    pub fn non_adjacent_handoffs(&self) -> Vec<&HandoffArc> {
        self.handoffs
            .iter()
            .filter(|a| {
                !self
                    .members
                    .windows(2)
                    .any(|p| p[0].id == a.from_id && p[1].id == a.to_id)
            })
            .collect()
    }

    fn member_label(&self, id: &str) -> SharedString {
        self.members
            .iter()
            .find(|m| m.id.as_ref() == id)
            .map(CollabMember::display_label)
            .unwrap_or_else(|| SharedString::from(id.to_owned()))
    }

    fn render_member_pill(
        &self,
        member: &CollabMember,
        theme: &OrbynThemeContext,
        tints: SemanticTints,
    ) -> impl IntoElement {
        let (c, typo) = (theme.tokens.colors, theme.tokens.typography);
        let pill_bg = if member.active {
            tints.accent_bg
        } else if self.is_handoff_endpoint(member.id.as_ref()) {
            to_gpui_hsla(c.active)
        } else {
            to_gpui_hsla(c.hover)
        };
        let mut pill = pill_shell(24.0, pill_bg)
            .id(SharedString::from(format!("collab-pill-{}", member.id)))
            .px(px(6.0))
            .gap(px(3.5))
            .child(
                BotFace::new(member.role)
                    .expression(member.expression)
                    .size_px(14.0)
                    .elapsed_ms(self.elapsed_ms)
                    .reduce_motion(theme.reduce_motion),
            )
            .child(
                div()
                    .text_size(px(typo.caption))
                    .text_color(to_gpui_hsla(c.ink))
                    .whitespace_nowrap()
                    .child(member.display_label()),
            );

        if !member.kicker.is_empty() {
            pill = pill.child(
                div()
                    .text_size(px(typo.micro))
                    .font_family(typo.mono_font)
                    .text_color(to_gpui_hsla(c.ink_muted))
                    .whitespace_nowrap()
                    .child(member.kicker.clone()),
            );
        }
        if let Some(handler) = self.on_select.as_ref().map(Rc::clone) {
            let member_id = member.id.clone();
            pill = pill
                .cursor_pointer()
                .on_click(move |_, w, cx| handler(member_id.as_ref(), w, cx));
        }
        pill
    }
}

fn pill_shell(height: f32, bg: gpui::Hsla) -> gpui::Div {
    div()
        .h(px(height))
        .rounded(px(999.0))
        .bg(bg)
        .flex()
        .items_center()
        .flex_shrink_0()
}

fn connector_dot_x(progress: f32, reduce_motion: bool) -> f32 {
    if reduce_motion {
        18.0
    } else {
        clamp_progress(progress) * 18.0
    }
}

fn render_connector_track(
    active_progress: Option<f32>,
    accent: gpui::Hsla,
    theme: &OrbynThemeContext,
) -> impl IntoElement {
    const TRACK_W: f32 = 14.0;
    const LINE_W: f32 = 9.0;
    let muted = to_gpui_hsla(theme.tokens.colors.ink_muted);
    let line_color = if active_progress.is_some_and(|p| p > 0.0) {
        accent
    } else {
        muted
    };
    let mut track = div()
        .relative()
        .w(px(TRACK_W))
        .h(px(12.0))
        .flex()
        .items_center()
        .flex_shrink_0()
        .child(
            div()
                .w(px(LINE_W))
                .h(px(1.5))
                .rounded(px(1.0))
                .bg(line_color),
        )
        .child(
            div()
                .ml(px(0.5))
                .text_size(px(7.0))
                .text_color(line_color)
                .child("▶"),
        );

    if let Some(progress) = active_progress.filter(|&p| p > 0.0) {
        let dot_left = (connector_dot_x(progress, theme.reduce_motion) / 18.0) * LINE_W;
        track = track.child(
            div()
                .absolute()
                .left(px(dot_left))
                .top(px(3.5))
                .size(px(5.0))
                .rounded(px(999.0))
                .bg(accent),
        );
    }
    track
}

impl RenderOnce for TeamCollabStrip {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx
            .try_global::<OrbynThemeContext>()
            .cloned()
            .unwrap_or_else(|| OrbynThemeContext::with_reduce_motion(ThemeMode::Dark, false));
        let (c, typo, tints) = (
            theme.tokens.colors,
            theme.tokens.typography,
            semantic_tints(theme.mode),
        );

        let mut row = div()
            .flex()
            .flex_1()
            .items_center()
            .gap(px(3.0))
            .min_w_0()
            .overflow_hidden();

        for (idx, member) in self.members.iter().enumerate() {
            if idx > 0 {
                let prev = &self.members[idx - 1];
                let progress = self.handoff_between(prev.id.as_ref(), member.id.as_ref());
                row = row.child(render_connector_track(progress, tints.accent, &theme));
            }
            row = row.child(self.render_member_pill(member, &theme, tints));
        }

        for arc in self.non_adjacent_handoffs() {
            row = row.child(
                pill_shell(24.0, tints.accent_bg)
                    .px(px(6.0))
                    .gap(px(3.5))
                    .text_size(px(typo.micro))
                    .font_family(typo.mono_font)
                    .text_color(tints.accent)
                    .whitespace_nowrap()
                    .child(self.member_label(arc.from_id.as_ref()))
                    .child(render_connector_track(
                        Some(arc.clamped_progress()),
                        tints.accent,
                        &theme,
                    ))
                    .child(self.member_label(arc.to_id.as_ref())),
            );
        }

        let mut container = div()
            .id(self.id.clone())
            .w_full()
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(10.0))
            .bg(to_gpui_hsla(c.surface))
            .border_1()
            .border_color(to_gpui_hsla(c.border))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .child(row);

        if let Some(badge_text) = self.needs_you_label() {
            container = container.child(
                pill_shell(24.0, tints.amber_bg)
                    .px(px(7.0))
                    .text_size(px(typo.caption))
                    .text_color(tints.amber)
                    .whitespace_nowrap()
                    .child(badge_text),
            );
        }

        container
    }
}

fn clamp_progress(progress: f32) -> f32 {
    if progress.is_finite() {
        progress.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_ordering_and_needs_you_badge() {
        let strip = TeamCollabStrip::new("team-strip")
            .members([
                CollabMember::new("chief", "Chief", BotRole::Chief, "plan")
                    .expression(BotExpression::Thinking)
                    .active(true),
                CollabMember::new("builder", "Builder", BotRole::Builder, "cargo")
                    .expression(BotExpression::Coding),
            ])
            .member(
                CollabMember::new("reviewer", "Reviewer", BotRole::Reviewer, "diff")
                    .expression(BotExpression::Reviewing),
            )
            .elapsed_ms(420)
            .pending_approvals(3);

        let m = strip.configured_members();
        assert_eq!(m.len(), 3);
        assert_eq!(
            (m[0].id.as_ref(), m[0].active, strip.elapsed_ms),
            ("chief", true, 420)
        );
        assert_eq!(
            (m[1].id.as_ref(), m[2].id.as_ref()),
            ("builder", "reviewer")
        );
        assert_eq!(strip.pending_approval_count(), 3);
        assert_eq!(strip.needs_you_label().as_deref(), Some("Needs you (3)"));
        let empty = TeamCollabStrip::new("strip-none").pending_approvals(0);
        assert_eq!(
            (empty.pending_approval_count(), empty.needs_you_label()),
            (0, None)
        );
    }

    #[test]
    fn handoff_clamping_non_adjacent_reverse_and_dot_position() {
        assert_eq!(HandoffArc::new("chief", "builder", -0.5).progress, 0.0);
        assert_eq!(HandoffArc::new("builder", "reviewer", 2.4).progress, 1.0);
        assert_eq!(HandoffArc::new("reviewer", "chief", f32::NAN).progress, 0.0);

        let strip = TeamCollabStrip::new("handoff-test")
            .members([
                CollabMember::new("chief", "Chief", BotRole::Chief, "plan"),
                CollabMember::new("builder", "Builder", BotRole::Builder, "edit"),
                CollabMember::new("reviewer", "Reviewer", BotRole::Reviewer, "diff"),
            ])
            .handoffs([
                HandoffArc::new("chief", "builder", 1.75),
                HandoffArc::new("reviewer", "chief", 0.75),
            ])
            .handoff(HandoffArc::new("builder", "chief", -3.0));

        assert_eq!(strip.configured_handoffs()[0].progress, 1.0);
        assert!((strip.configured_handoffs()[1].progress - 0.75).abs() < 1e-6);
        assert_eq!(strip.configured_handoffs()[2].progress, 0.0);
        assert_eq!(strip.handoff_between("chief", "builder"), Some(1.0));
        let extra = strip.non_adjacent_handoffs();
        assert_eq!(extra.len(), 2);
        assert_eq!(extra[0].from_id.as_ref(), "reviewer");
        assert_eq!(extra[0].to_id.as_ref(), "chief");
        assert_eq!(extra[1].from_id.as_ref(), "builder");
        assert!(strip.is_handoff_endpoint("reviewer") && strip.is_handoff_endpoint("chief"));
        assert!((connector_dot_x(0.5, false) - 9.0).abs() < 1e-5);
        assert!((connector_dot_x(0.5, true) - 18.0).abs() < 1e-5);
    }
}

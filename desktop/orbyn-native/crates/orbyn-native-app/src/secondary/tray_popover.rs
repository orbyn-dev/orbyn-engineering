//! Native 336px System Tray Popover view matching `#ng-tray-popover` with
//! deterministic macOS (`⌘`) and Windows/Linux (`Ctrl+`) shortcut labels.

use std::sync::Arc;

use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_platform::OsKind;
use orbyn_native_theme::RgbaColor;
use orbyn_native_ui::{OrbynThemeContext, to_gpui_hsla};

use super::usage::budget_status;
use super::{meta_badge, progress_meter, status_pill};

/// Canonical tray popover body width in logical pixels (`tokens/native-tokens.json`).
pub const TRAY_POPOVER_WIDTH_PX: f32 = 336.0;

/// Callback invoked when the user clicks a thread row or footer action in the tray popover.
pub type TrayActionCallback = Arc<dyn Fn(TrayAction) + Send + Sync>;

/// Explicit OS platform selector for deterministic shortcut rendering & testing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortcutPlatform {
    MacOs,
    Windows,
    Linux,
}

impl ShortcutPlatform {
    /// Resolves the host OS platform.
    pub fn current() -> Self {
        match OsKind::current() {
            OsKind::MacOs => Self::MacOs,
            OsKind::Windows => Self::Windows,
            OsKind::Linux | OsKind::Other => Self::Linux,
        }
    }

    /// Formats a primary shortcut glyph for `key` (`⌘O` on macOS, `Ctrl+O` on Windows/Linux).
    pub fn format_shortcut(self, key: &str) -> String {
        match self {
            Self::MacOs => format!("⌘{key}"),
            Self::Windows | Self::Linux => format!("Ctrl+{key}"),
        }
    }
}

/// Lifecycle state of a thread row in the tray popover.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrayThreadStatus {
    Running,
    Waiting,
    Finished,
}

impl TrayThreadStatus {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Waiting => "Needs you",
            Self::Finished => "Done",
        }
    }

    pub const fn is_active(self) -> bool {
        matches!(self, Self::Running | Self::Waiting)
    }

    pub fn dot_color(self, theme: &OrbynThemeContext) -> RgbaColor {
        let s = theme.tokens.colors.semantic;
        match self {
            Self::Running => s.accent,
            Self::Waiting => s.amber,
            Self::Finished => s.green,
        }
    }
}

/// Compact thread summary displayed inside the tray popover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayThreadItem {
    pub id: String,
    pub title: String,
    pub status: TrayThreadStatus,
    pub meta: String,
}

/// Actions emitted by the tray popover body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayAction {
    FocusThread(String),
    OpenOrbyn,
    NewThread,
    QuitOrbyn,
}

/// Native GPUI 336px Tray Popover view.
pub struct TrayPopoverView {
    platform: ShortcutPlatform,
    threads: Vec<TrayThreadItem>,
    plan_tier: String,
    plan_percent: f32,
    plan_resets: String,
    on_action: Option<TrayActionCallback>,
}

impl TrayPopoverView {
    pub fn new(
        platform: ShortcutPlatform,
        threads: Vec<TrayThreadItem>,
        plan_tier: impl Into<String>,
        plan_percent: f32,
        plan_resets: impl Into<String>,
    ) -> Self {
        Self {
            platform,
            threads,
            plan_tier: plan_tier.into(),
            plan_percent: if plan_percent.is_finite() {
                plan_percent.clamp(0.0, 100.0)
            } else {
                0.0
            },
            plan_resets: plan_resets.into(),
            on_action: None,
        }
    }

    pub fn with_action_callback(
        mut self,
        callback: impl Fn(TrayAction) + Send + Sync + 'static,
    ) -> Self {
        self.on_action = Some(Arc::new(callback));
        self
    }

    pub const fn platform(&self) -> ShortcutPlatform {
        self.platform
    }

    pub fn set_platform(&mut self, platform: ShortcutPlatform) {
        self.platform = platform;
    }

    /// Returns all currently active (`Running` or `Waiting`) threads.
    pub fn active_threads(&self) -> Vec<&TrayThreadItem> {
        self.threads
            .iter()
            .filter(|t| t.status.is_active())
            .collect()
    }

    /// Returns all compact `Finished` threads.
    pub fn finished_threads(&self) -> Vec<&TrayThreadItem> {
        self.threads
            .iter()
            .filter(|t| t.status == TrayThreadStatus::Finished)
            .collect()
    }

    pub fn running_count(&self) -> usize {
        self.threads
            .iter()
            .filter(|t| t.status == TrayThreadStatus::Running)
            .count()
    }

    pub fn waiting_count(&self) -> usize {
        self.threads
            .iter()
            .filter(|t| t.status == TrayThreadStatus::Waiting)
            .count()
    }

    /// Returns the 3 canonical footer actions with OS-formatted shortcuts.
    pub fn footer_shortcuts(&self) -> [(&'static str, String); 3] {
        [
            ("Open Orbyn", self.platform.format_shortcut("O")),
            ("New thread", self.platform.format_shortcut("N")),
            ("Quit Orbyn", self.platform.format_shortcut("Q")),
        ]
    }

    /// Dispatches a tray action to the registered callback, if present.
    pub fn dispatch(&self, action: TrayAction) -> bool {
        if let Some(cb) = &self.on_action {
            cb(action);
            true
        } else {
            false
        }
    }

    /// Representative sample matching `#ng-tray-popover`.
    pub fn sample(platform: ShortcutPlatform) -> Self {
        Self::new(
            platform,
            vec![
                TrayThreadItem {
                    id: "thr-titlebar".into(),
                    title: "GPUI titlebar & vibrancy".into(),
                    status: TrayThreadStatus::Running,
                    meta: "2m".into(),
                },
                TrayThreadItem {
                    id: "thr-handoff".into(),
                    title: "Crew handoff strip".into(),
                    status: TrayThreadStatus::Waiting,
                    meta: "needs you".into(),
                },
                TrayThreadItem {
                    id: "thr-pty".into(),
                    title: "Terminal PTY resize".into(),
                    status: TrayThreadStatus::Finished,
                    meta: "18m".into(),
                },
            ],
            "Pro",
            74.0,
            "Resets Thu 09:00",
        )
    }

    fn render_thread_row(
        &self,
        item: &TrayThreadItem,
        theme: &OrbynThemeContext,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let c = theme.tokens.colors;
        let dot = item.status.dot_color(theme);
        let meta_color = if item.status == TrayThreadStatus::Waiting {
            c.semantic.amber
        } else {
            c.text.t3
        };
        let thread_id = item.id.clone();

        div()
            .id(SharedString::from(format!("tray-thread-{}", item.id)))
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(theme.tokens.radii.sm))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .cursor_pointer()
            .on_click(cx.listener(move |view, _event, _window, _cx| {
                view.dispatch(TrayAction::FocusThread(thread_id.clone()));
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .size(px(7.0))
                            .rounded(px(theme.tokens.radii.pill))
                            .bg(to_gpui_hsla(dot)),
                    )
                    .child(
                        div()
                            .text_size(px(theme.tokens.typography.meta))
                            .text_color(to_gpui_hsla(c.text.t1))
                            .child(item.title.clone()),
                    ),
            )
            .child(
                div()
                    .text_size(px(theme.tokens.typography.caption))
                    .text_color(to_gpui_hsla(meta_color))
                    .child(item.meta.clone()),
            )
    }
}

impl Render for TrayPopoverView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = OrbynThemeContext::read(cx).clone();
        let c = theme.tokens.colors;
        let s = c.semantic;

        let active_count = self.running_count() + self.waiting_count();
        let header_pill = status_pill(
            &format!("{active_count} active"),
            s.accent,
            s.accent_bg,
            s.accent_border,
            &theme,
        );

        let active_items: Vec<TrayThreadItem> =
            self.active_threads().into_iter().cloned().collect();
        let finished_items: Vec<TrayThreadItem> =
            self.finished_threads().into_iter().cloned().collect();

        let mut active_list = div().px(px(6.0)).py(px(4.0)).flex().flex_col().gap(px(2.0));
        for item in &active_items {
            active_list = active_list.child(self.render_thread_row(item, &theme, cx));
        }

        let finished_list = (!finished_items.is_empty()).then(|| {
            let mut list = div()
                .px(px(6.0))
                .py(px(4.0))
                .border_t_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .flex()
                .flex_col()
                .gap(px(2.0));
            for item in &finished_items {
                list = list.child(self.render_thread_row(item, &theme, cx));
            }
            list
        });

        let meter_level = budget_status(self.plan_percent);
        let usage_card = div()
            .mx(px(10.0))
            .my(px(8.0))
            .p(px(10.0))
            .rounded(px(theme.tokens.radii.md))
            .bg(to_gpui_hsla(c.surfaces.bg))
            .border_1()
            .border_color(to_gpui_hsla(c.borders.line))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(theme.tokens.typography.caption))
                            .text_color(to_gpui_hsla(c.text.t1))
                            .child("Plan usage"),
                    )
                    .child(meta_badge(&self.plan_tier, &theme)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(theme.tokens.typography.caption))
                    .child(
                        div()
                            .text_color(to_gpui_hsla(c.text.t2))
                            .child(format!("{:.0}% of weekly limit", self.plan_percent)),
                    )
                    .child(
                        div()
                            .text_color(to_gpui_hsla(c.text.t3))
                            .child(self.plan_resets.clone()),
                    ),
            )
            .child(progress_meter(
                self.plan_percent,
                meter_level.fill_color(&theme),
                &theme,
            ));

        let [(open_lbl, open_sc), (new_lbl, new_sc), (quit_lbl, quit_sc)] = self.footer_shortcuts();

        let footer = div()
            .px(px(6.0))
            .pb(px(6.0))
            .pt(px(4.0))
            .border_t_1()
            .border_color(to_gpui_hsla(c.borders.line))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(tray_footer_row(
                "tray-open-orbyn",
                open_lbl,
                open_sc,
                TrayAction::OpenOrbyn,
                &theme,
                cx,
            ))
            .child(tray_footer_row(
                "tray-new-thread",
                new_lbl,
                new_sc,
                TrayAction::NewThread,
                &theme,
                cx,
            ))
            .child(tray_footer_row(
                "tray-quit-orbyn",
                quit_lbl,
                quit_sc,
                TrayAction::QuitOrbyn,
                &theme,
                cx,
            ));

        div()
            .w(px(TRAY_POPOVER_WIDTH_PX))
            .rounded(px(theme.tokens.radii.lg))
            .bg(to_gpui_hsla(c.surfaces.popover))
            .border_1()
            .border_color(to_gpui_hsla(c.borders.line2))
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(12.0))
                    .py(px(10.0))
                    .border_b_1()
                    .border_color(to_gpui_hsla(c.borders.line))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(theme.tokens.typography.meta))
                            .text_color(to_gpui_hsla(c.text.t1))
                            .child("Orbyn Engineering"),
                    )
                    .child(header_pill),
            )
            .child(active_list)
            .children(finished_list)
            .child(usage_card)
            .child(footer)
    }
}

fn tray_footer_row(
    id: &'static str,
    label: &'static str,
    shortcut: String,
    action: TrayAction,
    theme: &OrbynThemeContext,
    cx: &mut Context<TrayPopoverView>,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    div()
        .id(id)
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(theme.tokens.radii.sm))
        .flex()
        .items_center()
        .justify_between()
        .cursor_pointer()
        .on_click(cx.listener(move |view, _event, _window, _cx| {
            view.dispatch(action.clone());
        }))
        .child(
            div()
                .text_size(px(theme.tokens.typography.meta))
                .text_color(to_gpui_hsla(c.text.t1))
                .child(label),
        )
        .child(
            div()
                .text_size(px(theme.tokens.typography.caption))
                .text_color(to_gpui_hsla(c.text.t3))
                .child(shortcut),
        )
}

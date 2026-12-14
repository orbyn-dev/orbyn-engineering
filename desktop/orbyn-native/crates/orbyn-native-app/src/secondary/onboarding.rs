//! Calm 3-step first-run onboarding GPUI renderer.

use gpui::{
    BorrowAppContext, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px,
};
use orbyn_native_theme::ThemeMode;
use orbyn_native_ui::{OrbynThemeContext, ProviderKind, ProviderLogo, to_gpui_hsla};

use super::settings::SettingsView;
pub use super::settings_model::{ONBOARDING_PROVIDERS, OnboardingState, OnboardingStep};
use super::settings_model::{ProviderConnectionStatus, provider_kind_from_id};
use super::settings_sections::{
    motion_toggle_button, primary_chip_button, selection_row_style, setting_row,
};
use super::settings_workspaces::workspace_input_box;
use super::{meta_badge, status_pill};

struct WorkspacePreset {
    id: String,
    label: String,
    path: String,
}

fn onboarding_workspace_presets(view: &SettingsView) -> Vec<WorkspacePreset> {
    let mut presets: Vec<WorkspacePreset> = Vec::new();
    let mut push_unique = |id: String, label: String, path: String| {
        if !presets.iter().any(|p| p.path == path) {
            presets.push(WorkspacePreset { id, label, path });
        }
    };
    if let Ok(cwd) = std::env::current_dir()
        && let Some(cwd_str) = cwd.to_str()
    {
        push_unique(
            "cwd".into(),
            "Current working directory".into(),
            cwd_str.to_owned(),
        );
    }
    push_unique(
        "repo".into(),
        "Orbyn Engineering".into(),
        "~/Documents/Github/orbyn-engineering".into(),
    );
    push_unique(
        "demo".into(),
        "Demo workspace".into(),
        "~/Workspaces/orbyn-demo".into(),
    );
    for ws in view.saved_workspaces() {
        push_unique(ws.id.clone(), ws.name.clone(), ws.path.clone());
    }
    presets
}

fn current_repo_preset_path() -> String {
    std::env::current_dir()
        .ok()
        .and_then(|p| p.to_str().map(str::to_owned))
        .unwrap_or_else(|| "~/Documents/Github/orbyn-engineering".into())
}

fn provider_status_for_kind(view: &SettingsView, kind: ProviderKind) -> ProviderConnectionStatus {
    view.providers()
        .iter()
        .find(|p| provider_kind_from_id(&p.id) == kind)
        .map(|p| p.status)
        .unwrap_or(ProviderConnectionStatus::NotInstalled)
}

fn render_step_appearance(
    view: &SettingsView,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    let mut btns = div().flex().items_center().gap(px(8.0));
    for mode in ThemeMode::ALL {
        let active = view.theme() == mode;
        let id = SharedString::from(format!("onboard-theme-{}", mode.id()));
        btns = btns.child(
            primary_chip_button(id, mode.label(), active, theme)
                .px(px(14.0))
                .py(px(7.0))
                .on_click(cx.listener(move |view, _event, window, cx| {
                    view.set_theme(mode);
                    OrbynThemeContext::update_mode(cx, mode);
                    view.notify_theme_change(mode, window, cx);
                    cx.notify();
                })),
        );
    }

    let motion_btn =
        motion_toggle_button("onboard-reduce-motion-toggle", view.reduce_motion(), theme).on_click(
            cx.listener(|view, _event, window, cx| {
                let enabled = view.toggle_reduce_motion();
                cx.update_global::<OrbynThemeContext, _>(|theme, _| {
                    theme.reduce_motion = enabled;
                });
                view.notify_reduce_motion_change(enabled, window, cx);
                cx.notify();
            }),
        );

    div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .text_size(px(theme.tokens.typography.body))
                .text_color(to_gpui_hsla(c.text.t2))
                .child("Choose your calm workspace appearance."),
        )
        .child(btns)
        .child(setting_row("Reduce motion", theme, motion_btn))
}

fn render_step_providers(
    view: &SettingsView,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    let selected = view.onboarding().connected_provider();
    let mut list = div().flex().flex_col().gap(px(6.0));

    for kind in ONBOARDING_PROVIDERS {
        let status = provider_status_for_kind(view, kind);
        let is_selected = selected.is_some_and(|s| provider_kind_from_id(s) == kind);
        let (fg, bg, bd) = status.colors(theme);
        let provider_id = kind.id();
        let row_id = SharedString::from(format!("onboard-provider-{provider_id}"));

        list = list.child(
            selection_row_style(row_id, is_selected, theme)
                .cursor_pointer()
                .on_click(cx.listener(move |view, _event, window, cx| {
                    if let Some(canonical_id) = view.select_onboarding_provider(provider_id) {
                        view.notify_provider_change(&canonical_id, window, cx);
                        cx.notify();
                    }
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(ProviderLogo::new(kind).size(18.0))
                        .child(
                            div()
                                .text_size(px(theme.tokens.typography.meta))
                                .text_color(to_gpui_hsla(c.text.t1))
                                .child(kind.label()),
                        ),
                )
                .child(status_pill(status.label(), fg, bg, bd, theme)),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(theme.tokens.typography.body))
                .text_color(to_gpui_hsla(c.text.t2))
                .child("Pick a provider or local engine to connect right away."),
        )
        .child(list)
}

fn render_step_project(
    view: &SettingsView,
    focus: &FocusHandle,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    let active_path = view.onboarding().project_path();
    let mut cards = div().flex().flex_col().gap(px(6.0));

    for preset in onboarding_workspace_presets(view) {
        let selected = active_path == Some(preset.path.as_str());
        let path_click = preset.path.clone();
        let row_id = SharedString::from(format!("onboard-workspace-{}", preset.id));
        let badge = selected.then(|| {
            status_pill(
                "Selected",
                c.semantic.green,
                c.semantic.green_bg,
                c.semantic.green_border,
                theme,
            )
        });
        cards = cards.child(
            selection_row_style(row_id, selected, theme)
                .cursor_pointer()
                .on_click(cx.listener(move |view, _event, _window, cx| {
                    view.select_onboarding_workspace(&path_click);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .child(
                            div()
                                .text_size(px(theme.tokens.typography.meta))
                                .text_color(to_gpui_hsla(c.text.t1))
                                .child(preset.label),
                        )
                        .child(
                            div()
                                .text_size(px(theme.tokens.typography.caption))
                                .text_color(to_gpui_hsla(c.text.t3))
                                .child(preset.path),
                        ),
                )
                .children(badge),
        );
    }

    let quick_actions = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            quick_action_btn("onboard-use-current-repo", "Use current repo", theme).on_click(
                cx.listener(|view, _event, _window, cx| {
                    view.select_onboarding_workspace(current_repo_preset_path());
                    cx.notify();
                }),
            ),
        )
        .child(
            quick_action_btn("onboard-use-demo-workspace", "Use demo workspace", theme).on_click(
                cx.listener(|view, _event, _window, cx| {
                    view.select_onboarding_workspace("~/Workspaces/orbyn-demo");
                    cx.notify();
                }),
            ),
        );

    let custom_entry = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(workspace_input_box(
            "onboarding-workspace-input",
            focus,
            view.workspace_input(),
            "Enter custom workspace path and press Enter...",
            true,
            theme,
            cx,
        ))
        .child(
            quick_action_btn("onboarding-workspace-apply-btn", "Use path", theme).on_click(
                cx.listener(|view, _event, _window, cx| {
                    let typed = view.workspace_input().trim().to_owned();
                    if view.select_onboarding_workspace(typed) {
                        view.set_workspace_input("");
                        cx.notify();
                    }
                }),
            ),
        );

    div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .text_size(px(theme.tokens.typography.body))
                .text_color(to_gpui_hsla(c.text.t2))
                .child(format!(
                    "Workspace folder: {}",
                    active_path.unwrap_or("Not chosen yet")
                )),
        )
        .child(cards)
        .child(quick_actions)
        .child(custom_entry)
}

fn quick_action_btn(
    id: &'static str,
    label: &'static str,
    theme: &OrbynThemeContext,
) -> gpui::Stateful<gpui::Div> {
    let c = theme.tokens.colors;
    div()
        .id(id)
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(theme.tokens.radii.sm))
        .bg(to_gpui_hsla(c.surfaces.raise))
        .border_1()
        .border_color(to_gpui_hsla(c.borders.line2))
        .text_size(px(theme.tokens.typography.caption))
        .text_color(to_gpui_hsla(c.text.t1))
        .cursor_pointer()
        .child(label)
}

/// Renders the calm 3-step onboarding card inside `SettingsView`.
pub(crate) fn render_onboarding_card(
    view: &SettingsView,
    focus: &FocusHandle,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    let onboarding = view.onboarding();
    let step = onboarding.step();
    let can_back = step != OnboardingStep::WelcomeAppearance;
    let can_advance = onboarding.can_advance();

    let body: gpui::AnyElement = match step {
        OnboardingStep::WelcomeAppearance => {
            render_step_appearance(view, theme, cx).into_any_element()
        }
        OnboardingStep::ConnectProvider => {
            render_step_providers(view, theme, cx).into_any_element()
        }
        OnboardingStep::PickProject => {
            render_step_project(view, focus, theme, cx).into_any_element()
        }
    };

    let mut back_btn = footer_btn(
        "onboarding-back-btn",
        "Back",
        c.surfaces.raise,
        if can_back {
            c.borders.line2
        } else {
            c.borders.line
        },
        if can_back { c.text.t2 } else { c.text.t4 },
        theme,
    );
    back_btn = if can_back {
        back_btn
            .cursor_pointer()
            .on_click(cx.listener(|view, _event, _window, cx| {
                view.onboarding_mut().back();
                cx.notify();
            }))
    } else {
        back_btn.cursor_default()
    };

    let skip_btn = footer_btn(
        "onboarding-skip-btn",
        "Skip setup",
        c.surfaces.raise,
        c.borders.line,
        c.text.t3,
        theme,
    )
    .cursor_pointer()
    .on_click(cx.listener(|view, _event, window, cx| {
        view.skip_onboarding();
        view.notify_onboarding_complete(window, cx);
        cx.notify();
    }));

    let (next_bg, next_bd, next_fg) = if can_advance {
        (c.button.btn, c.button.btn, c.button.btnt)
    } else {
        (c.surfaces.raise, c.borders.line, c.text.t4)
    };
    let next_label = if step == OnboardingStep::PickProject {
        "Start Orbyn"
    } else {
        "Continue"
    };
    let mut next_btn = footer_btn(
        "onboarding-next-btn",
        next_label,
        next_bg,
        next_bd,
        next_fg,
        theme,
    );
    next_btn = if can_advance {
        next_btn
            .cursor_pointer()
            .on_click(cx.listener(|view, _event, window, cx| {
                if view.complete_onboarding() {
                    view.notify_onboarding_complete(window, cx);
                }
                cx.notify();
            }))
    } else {
        next_btn.cursor_default()
    };

    div()
        .p(px(18.0))
        .rounded(px(theme.tokens.radii.lg))
        .bg(to_gpui_hsla(c.surfaces.main))
        .border_1()
        .border_color(to_gpui_hsla(c.borders.line2))
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(theme.tokens.typography.title))
                        .text_color(to_gpui_hsla(c.text.t1))
                        .child(step.title()),
                )
                .child(meta_badge(&format!("Step {} of 3", step.number()), theme)),
        )
        .child(body)
        .child(
            div()
                .pt(px(6.0))
                .border_t_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .flex()
                .items_center()
                .justify_between()
                .child(back_btn)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(skip_btn)
                        .child(next_btn),
                ),
        )
}

fn footer_btn(
    id: &'static str,
    label: &'static str,
    bg: orbyn_native_theme::RgbaColor,
    bd: orbyn_native_theme::RgbaColor,
    fg: orbyn_native_theme::RgbaColor,
    theme: &OrbynThemeContext,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px(px(12.0))
        .py(px(6.0))
        .rounded(px(theme.tokens.radii.md))
        .bg(to_gpui_hsla(bg))
        .border_1()
        .border_color(to_gpui_hsla(bd))
        .text_size(px(theme.tokens.typography.meta))
        .text_color(to_gpui_hsla(fg))
        .child(label)
}

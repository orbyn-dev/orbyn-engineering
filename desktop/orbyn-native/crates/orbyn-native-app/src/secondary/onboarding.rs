//! Calm 3-step first-run onboarding GPUI renderer.

use gpui::{
    BorrowAppContext, Context, FocusHandle, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, div, px,
};
use orbyn_native_theme::RgbaColor;
use orbyn_native_ui::{
    ButtonSize, ButtonVariant, OrbynButton, OrbynThemeContext, ProviderKind, StatusPill,
    StatusTone, ToggleSwitch, to_gpui_hsla,
};

use super::settings::SettingsView;
pub use super::settings_model::{ONBOARDING_PROVIDERS, OnboardingState, OnboardingStep};
use super::settings_model::{ProviderConnectionStatus, provider_kind_from_id};
use super::settings_sections::{render_theme_thumbnails, setting_row};
use super::settings_workspaces::workspace_input_box;
use super::{provider_svg, svg_icon};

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

fn render_step_indicator(step: OnboardingStep, theme: &OrbynThemeContext) -> impl IntoElement {
    let c = theme.tokens.colors;
    let steps = [
        (OnboardingStep::WelcomeAppearance, "Appearance"),
        (OnboardingStep::ConnectProvider, "Provider"),
        (OnboardingStep::PickProject, "Workspace"),
    ];
    let current_num = step.number();

    let mut bar = div().flex().items_center().gap(px(10.0)).pb(px(8.0));
    for (idx, (s, label)) in steps.into_iter().enumerate() {
        let num = s.number();
        let done = num < current_num;
        let active = num == current_num;

        let badge = if done {
            div()
                .size(px(20.0))
                .rounded_full()
                .bg(to_gpui_hsla(c.semantic.green_bg))
                .flex()
                .items_center()
                .justify_center()
                .child(svg_icon("check", 11.0, c.semantic.green))
        } else if active {
            div()
                .size(px(20.0))
                .rounded_full()
                .bg(to_gpui_hsla(c.semantic.accent_bg))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(to_gpui_hsla(c.semantic.accent))
                .child(num.to_string())
        } else {
            div()
                .size(px(20.0))
                .rounded_full()
                .bg(to_gpui_hsla(c.surfaces.raise))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.0))
                .text_color(to_gpui_hsla(c.text.t3))
                .child(num.to_string())
        };

        bar = bar.child(
            div().flex().items_center().gap(px(6.0)).child(badge).child(
                div()
                    .text_size(px(12.0))
                    .font_weight(if active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(to_gpui_hsla(if active || done {
                        c.text.t1
                    } else {
                        c.text.t3
                    }))
                    .child(label),
            ),
        );

        if idx < 2 {
            bar = bar.child(div().flex_1().h(px(1.0)).bg(to_gpui_hsla(c.borders.line)));
        }
    }
    bar
}

fn render_step_appearance(
    view: &SettingsView,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    let entity = cx.entity().clone();
    let motion_switch = ToggleSwitch::new("onboard-reduce-motion-toggle", view.reduce_motion())
        .on_change(move |enabled, _event, window, cx| {
            entity.update(cx, |view, cx| {
                view.set_reduce_motion(enabled);
                cx.update_global::<OrbynThemeContext, _>(|theme, _| {
                    theme.reduce_motion = enabled;
                });
                view.notify_reduce_motion_change(enabled, window, cx);
                cx.notify();
            });
        });

    div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(
            div()
                .text_size(px(13.0))
                .text_color(to_gpui_hsla(c.text.t3))
                .child("Choose your calm workspace appearance."),
        )
        .child(render_theme_thumbnails(view, "onboard-theme", theme, cx))
        .child(setting_row(
            "Reduce motion",
            Some("Use gentle opacity fades instead of spring physics"),
            theme,
            motion_switch,
        ))
}

fn render_step_providers(
    view: &SettingsView,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    let hover_bg = to_gpui_hsla(c.surfaces.hover);
    let selected = view.onboarding().connected_provider();
    let mut list = div()
        .flex()
        .flex_col()
        .border_t_1()
        .border_color(to_gpui_hsla(c.borders.line));

    for kind in ONBOARDING_PROVIDERS {
        let status = provider_status_for_kind(view, kind);
        let is_selected = selected.is_some_and(|s| provider_kind_from_id(s) == kind);
        let provider_id = kind.id();
        let row_id = SharedString::from(format!("onboard-provider-{provider_id}"));

        let mut trailing = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(StatusPill::new(status.status_tone()).label(status.label()));
        if is_selected {
            trailing = trailing.child(svg_icon("check", 14.0, c.semantic.accent));
        }

        list = list.child(
            div()
                .id(row_id)
                .py(px(10.0))
                .px(px(8.0))
                .border_b_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .bg(to_gpui_hsla(if is_selected {
                    c.surfaces.sel
                } else {
                    RgbaColor::from_hex_alpha(0x00_00_00, 0.0)
                }))
                .hover(move |s| s.bg(hover_bg))
                .flex()
                .items_center()
                .justify_between()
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
                        .child(provider_svg(provider_id, 16.0, c.text.t1))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(to_gpui_hsla(c.text.t1))
                                .child(kind.label()),
                        ),
                )
                .child(trailing),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .text_size(px(13.0))
                .text_color(to_gpui_hsla(c.text.t3))
                .child("Pick a provider or local CLI engine to connect right away."),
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
    let hover_bg = to_gpui_hsla(c.surfaces.hover);
    let active_path = view.onboarding().project_path();
    let mut rows = div()
        .flex()
        .flex_col()
        .border_t_1()
        .border_color(to_gpui_hsla(c.borders.line));

    for preset in onboarding_workspace_presets(view) {
        let selected = active_path == Some(preset.path.as_str());
        let path_click = preset.path.clone();
        let row_id = SharedString::from(format!("onboard-workspace-{}", preset.id));
        let badge = selected.then(|| StatusPill::new(StatusTone::Done).label("Selected"));

        rows = rows.child(
            div()
                .id(row_id)
                .py(px(10.0))
                .px(px(8.0))
                .border_b_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .bg(to_gpui_hsla(if selected {
                    c.surfaces.sel
                } else {
                    RgbaColor::from_hex_alpha(0x00_00_00, 0.0)
                }))
                .hover(move |s| s.bg(hover_bg))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .cursor_pointer()
                .on_click(cx.listener(move |view, _event, _window, cx| {
                    view.select_onboarding_workspace(&path_click);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(svg_icon(
                            if selected { "folder-open" } else { "folder" },
                            15.0,
                            if selected { c.text.t1 } else { c.text.t3 },
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(1.0))
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(to_gpui_hsla(c.text.t1))
                                        .child(preset.label),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(to_gpui_hsla(c.text.t3))
                                        .child(preset.path),
                                ),
                        ),
                )
                .children(badge),
        );
    }

    let entity_cur = cx.entity().clone();
    let entity_demo = cx.entity().clone();
    let entity_apply = cx.entity().clone();

    let quick_actions = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            OrbynButton::new("onboard-use-current-repo", "Use current repo")
                .variant(ButtonVariant::Secondary)
                .size(ButtonSize::Sm)
                .on_click(move |_event, _window, cx| {
                    entity_cur.update(cx, |view, cx| {
                        view.select_onboarding_workspace(current_repo_preset_path());
                        cx.notify();
                    });
                }),
        )
        .child(
            OrbynButton::new("onboard-use-demo-workspace", "Use demo workspace")
                .variant(ButtonVariant::Ghost)
                .size(ButtonSize::Sm)
                .on_click(move |_event, _window, cx| {
                    entity_demo.update(cx, |view, cx| {
                        view.select_onboarding_workspace("~/Workspaces/orbyn-demo");
                        cx.notify();
                    });
                }),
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
            OrbynButton::new("onboarding-workspace-apply-btn", "Use path")
                .variant(ButtonVariant::Secondary)
                .size(ButtonSize::Md)
                .on_click(move |_event, _window, cx| {
                    entity_apply.update(cx, |view, cx| {
                        let typed = view.workspace_input().trim().to_owned();
                        if view.select_onboarding_workspace(typed) {
                            view.set_workspace_input("");
                            cx.notify();
                        }
                    });
                }),
        );

    div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .text_size(px(13.0))
                .text_color(to_gpui_hsla(c.text.t3))
                .child(format!(
                    "Workspace folder: {}",
                    active_path.unwrap_or("Not chosen yet")
                )),
        )
        .child(rows)
        .child(quick_actions)
        .child(custom_entry)
}

/// Renders the calm centered single-column 3-step onboarding flow inside `SettingsView`.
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

    let entity_back = cx.entity().clone();
    let back_btn = OrbynButton::new("onboarding-back-btn", "Back")
        .variant(ButtonVariant::Ghost)
        .size(ButtonSize::Md)
        .disabled(!can_back)
        .on_click(move |_event, _window, cx| {
            entity_back.update(cx, |view, cx| {
                view.onboarding_mut().back();
                cx.notify();
            });
        });

    let entity_skip = cx.entity().clone();
    let skip_btn = OrbynButton::new("onboarding-skip-btn", "Skip setup")
        .variant(ButtonVariant::Ghost)
        .size(ButtonSize::Md)
        .on_click(move |_event, window, cx| {
            entity_skip.update(cx, |view, cx| {
                view.skip_onboarding();
                view.notify_onboarding_complete(window, cx);
                cx.notify();
            });
        });

    let next_label = if step == OnboardingStep::PickProject {
        "Launch"
    } else {
        "Continue"
    };
    let entity_next = cx.entity().clone();
    let next_btn = OrbynButton::new("onboarding-next-btn", next_label)
        .variant(ButtonVariant::Primary)
        .size(ButtonSize::Md)
        .disabled(!can_advance)
        .on_click(move |_event, window, cx| {
            entity_next.update(cx, |view, cx| {
                if view.complete_onboarding() {
                    view.notify_onboarding_complete(window, cx);
                }
                cx.notify();
            });
        });

    div()
        .w_full()
        .max_w(px(560.0))
        .mx_auto()
        .px(px(24.0))
        .py(px(32.0))
        .flex()
        .flex_col()
        .gap(px(20.0))
        .child(render_step_indicator(step, theme))
        .child(
            div()
                .pb(px(12.0))
                .border_b_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .text_size(px(20.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(to_gpui_hsla(c.text.t1))
                .child(step.title()),
        )
        .child(body)
        .child(
            div()
                .pt(px(16.0))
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

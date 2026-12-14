//! Usage & Budgets secondary view: semantic plan usage meters, per-provider
//! token/cost breakdown rows, and live desktop performance budget readout.

use gpui::{Context, IntoElement, ParentElement, Render, Styled, Window, div, px};
use orbyn_native_theme::RgbaColor;
use orbyn_native_ui::{OrbynThemeContext, to_gpui_hsla};

use super::{meta_badge, progress_meter, status_pill};

/// Maximum idle memory budget for Orbyn Native desktop (`< 100 MiB`).
pub const RAM_BUDGET_MIB: f32 = 100.0;

/// Maximum cold launch latency budget for Orbyn Native desktop (`< 250 ms`).
pub const COLD_LAUNCH_BUDGET_MS: u32 = 250;

/// Semantic threshold band for usage meters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BudgetLevel {
    Healthy,
    Warning,
    Critical,
}

impl BudgetLevel {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Healthy => "Healthy",
            Self::Warning => "High",
            Self::Critical => "Near limit",
        }
    }

    pub fn fill_color(self, theme: &OrbynThemeContext) -> RgbaColor {
        let s = theme.tokens.colors.semantic;
        match self {
            Self::Healthy => s.green,
            Self::Warning => s.amber,
            Self::Critical => s.red,
        }
    }

    pub fn pill_colors(self, theme: &OrbynThemeContext) -> (RgbaColor, RgbaColor, RgbaColor) {
        let s = theme.tokens.colors.semantic;
        match self {
            Self::Healthy => (s.green, s.green_bg, s.green_border),
            Self::Warning => (s.amber, s.amber_bg, s.amber_border),
            Self::Critical => (s.red, s.red_bg, s.red_border),
        }
    }
}

/// Computes a clamped usage percentage in `0.0..=100.0`.
pub fn usage_percent(used: f64, limit: f64) -> f32 {
    if !used.is_finite() || !limit.is_finite() || limit <= 0.0 || used <= 0.0 {
        return 0.0;
    }
    ((used / limit) * 100.0).clamp(0.0, 100.0) as f32
}

/// Maps a usage percentage to semantic green/amber/red budget thresholds.
pub fn budget_status(percent: f32) -> BudgetLevel {
    if percent < 75.0 {
        BudgetLevel::Healthy
    } else if percent < 90.0 {
        BudgetLevel::Warning
    } else {
        BudgetLevel::Critical
    }
}

/// Formats a token count into a compact human-readable string (`850`, `12.4K`, `1.25M`).
pub fn format_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.2}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}K", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}

/// Formats a USD cost figure (`$0.00`, `$12.40`).
pub fn format_usd(cost: f64) -> String {
    if !cost.is_finite() || cost <= 0.0 {
        "$0.00".into()
    } else {
        format!("${cost:.2}")
    }
}

/// Live desktop runtime performance measurements.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DesktopBudgetReadout {
    pub idle_ram_mib: f32,
    pub cold_launch_ms: u32,
}

/// Returns `true` when both desktop performance budgets (`< 100 MiB` RAM and `< 250 ms` launch) pass.
pub fn desktop_budgets_pass(readout: &DesktopBudgetReadout) -> bool {
    readout.idle_ram_mib.is_finite()
        && readout.idle_ram_mib >= 0.0
        && readout.idle_ram_mib < RAM_BUDGET_MIB
        && readout.cold_launch_ms < COLD_LAUNCH_BUDGET_MS
}

/// A single plan quota meter (e.g., Weekly Plan, Monthly API cap).
#[derive(Debug, Clone, PartialEq)]
pub struct PlanMeter {
    pub label: String,
    pub plan_tier: String,
    pub used: f64,
    pub limit: f64,
    pub resets_label: String,
}

impl PlanMeter {
    pub fn percent(&self) -> f32 {
        usage_percent(self.used, self.limit)
    }

    pub fn status(&self) -> BudgetLevel {
        budget_status(self.percent())
    }
}

/// Token and USD spend breakdown row for an individual AI provider/engine.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderUsageRow {
    pub provider: String,
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
}

impl ProviderUsageRow {
    pub const fn total_tokens(&self) -> u64 {
        self.input_tokens.saturating_add(self.output_tokens)
    }
}

/// Native GPUI Usage & Performance Budgets view.
pub struct UsageView {
    meters: Vec<PlanMeter>,
    providers: Vec<ProviderUsageRow>,
    desktop_budget: DesktopBudgetReadout,
}

impl UsageView {
    pub fn new(
        meters: Vec<PlanMeter>,
        providers: Vec<ProviderUsageRow>,
        desktop_budget: DesktopBudgetReadout,
    ) -> Self {
        Self {
            meters,
            providers,
            desktop_budget,
        }
    }

    pub fn meters(&self) -> &[PlanMeter] {
        &self.meters
    }

    pub fn providers(&self) -> &[ProviderUsageRow] {
        &self.providers
    }

    pub fn desktop_budget(&self) -> DesktopBudgetReadout {
        self.desktop_budget
    }

    pub fn total_tokens(&self) -> u64 {
        self.providers
            .iter()
            .fold(0_u64, |acc, row| acc.saturating_add(row.total_tokens()))
    }

    pub fn total_cost_usd(&self) -> f64 {
        self.providers
            .iter()
            .map(|row| {
                if row.cost_usd.is_finite() && row.cost_usd > 0.0 {
                    row.cost_usd
                } else {
                    0.0
                }
            })
            .sum::<f64>()
    }

    pub fn desktop_budgets_pass(&self) -> bool {
        desktop_budgets_pass(&self.desktop_budget)
    }

    /// Representative sample data matching `#ng-secondary-mobile`.
    pub fn sample() -> Self {
        Self::new(
            vec![
                PlanMeter {
                    label: "Weekly Plan".into(),
                    plan_tier: "Pro".into(),
                    used: 74.0,
                    limit: 100.0,
                    resets_label: "Resets Thu 09:00".into(),
                },
                PlanMeter {
                    label: "Crew Burst Quota".into(),
                    plan_tier: "Team".into(),
                    used: 82.0,
                    limit: 100.0,
                    resets_label: "Resets in 6h".into(),
                },
            ],
            vec![
                ProviderUsageRow {
                    provider: "Claude".into(),
                    model: "Opus 4.6".into(),
                    input_tokens: 940_000,
                    output_tokens: 310_000,
                    cost_usd: 18.40,
                },
                ProviderUsageRow {
                    provider: "Codex".into(),
                    model: "GPT-5.2".into(),
                    input_tokens: 610_000,
                    output_tokens: 220_000,
                    cost_usd: 9.85,
                },
                ProviderUsageRow {
                    provider: "OpenCode".into(),
                    model: "Sonnet 4.5".into(),
                    input_tokens: 180_000,
                    output_tokens: 64_000,
                    cost_usd: 2.15,
                },
                ProviderUsageRow {
                    provider: "Cursor".into(),
                    model: "Auto".into(),
                    input_tokens: 95_000,
                    output_tokens: 31_000,
                    cost_usd: 1.20,
                },
            ],
            DesktopBudgetReadout {
                idle_ram_mib: 84.0,
                cold_launch_ms: 190,
            },
        )
    }

    fn render_meter_card(&self, meter: &PlanMeter, theme: &OrbynThemeContext) -> impl IntoElement {
        let c = theme.tokens.colors;
        let pct = meter.percent();
        let status = meter.status();
        let (fg, bg, bd) = status.pill_colors(theme);

        div()
            .p(px(14.0))
            .rounded(px(theme.tokens.radii.lg))
            .bg(to_gpui_hsla(c.surfaces.main))
            .border_1()
            .border_color(to_gpui_hsla(c.borders.line))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(theme.tokens.typography.body))
                                    .text_color(to_gpui_hsla(c.text.t1))
                                    .child(meter.label.clone()),
                            )
                            .child(meta_badge(&meter.plan_tier, theme)),
                    )
                    .child(status_pill(status.label(), fg, bg, bd, theme)),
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
                            .child(format!("{pct:.0}% of quota")),
                    )
                    .child(
                        div()
                            .text_color(to_gpui_hsla(c.text.t3))
                            .child(meter.resets_label.clone()),
                    ),
            )
            .child(progress_meter(pct, status.fill_color(theme), theme))
    }

    fn render_desktop_budget_card(&self, theme: &OrbynThemeContext) -> impl IntoElement {
        let c = theme.tokens.colors;
        let s = c.semantic;
        let pass = self.desktop_budgets_pass();
        let (pill_label, fg, bg, bd) = if pass {
            ("Budgets passing", s.green, s.green_bg, s.green_border)
        } else {
            ("Budget warning", s.amber, s.amber_bg, s.amber_border)
        };
        let ram_ok = self.desktop_budget.idle_ram_mib.is_finite()
            && self.desktop_budget.idle_ram_mib >= 0.0
            && self.desktop_budget.idle_ram_mib < RAM_BUDGET_MIB;
        let launch_ok = self.desktop_budget.cold_launch_ms < COLD_LAUNCH_BUDGET_MS;

        div()
            .p(px(14.0))
            .rounded(px(theme.tokens.radii.lg))
            .bg(to_gpui_hsla(c.surfaces.main))
            .border_1()
            .border_color(to_gpui_hsla(c.borders.line))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(theme.tokens.typography.body))
                            .text_color(to_gpui_hsla(c.text.t1))
                            .child("Desktop Performance Budgets"),
                    )
                    .child(status_pill(pill_label, fg, bg, bd, theme)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(theme.tokens.typography.meta))
                    .child(
                        div()
                            .text_color(to_gpui_hsla(c.text.t3))
                            .child("Idle Memory"),
                    )
                    .child(
                        div()
                            .text_color(to_gpui_hsla(if ram_ok { s.green } else { s.amber }))
                            .child(format!(
                                "{:.0} MiB (< {:.0} MiB)",
                                self.desktop_budget.idle_ram_mib, RAM_BUDGET_MIB
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(theme.tokens.typography.meta))
                    .child(
                        div()
                            .text_color(to_gpui_hsla(c.text.t3))
                            .child("Cold Launch"),
                    )
                    .child(
                        div()
                            .text_color(to_gpui_hsla(if launch_ok { s.green } else { s.amber }))
                            .child(format!(
                                "{} ms (< {} ms)",
                                self.desktop_budget.cold_launch_ms, COLD_LAUNCH_BUDGET_MS
                            )),
                    ),
            )
    }
}

impl Render for UsageView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = OrbynThemeContext::read(cx).clone();
        let c = theme.tokens.colors;

        let mut meter_list = div().flex().flex_col().gap(px(10.0));
        for meter in &self.meters {
            meter_list = meter_list.child(self.render_meter_card(meter, &theme));
        }

        let mut provider_rows = div()
            .p(px(14.0))
            .rounded(px(theme.tokens.radii.lg))
            .bg(to_gpui_hsla(c.surfaces.main))
            .border_1()
            .border_color(to_gpui_hsla(c.borders.line))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(theme.tokens.typography.body))
                            .text_color(to_gpui_hsla(c.text.t1))
                            .child("Provider Breakdown"),
                    )
                    .child(meta_badge(
                        &format!(
                            "{} tokens · {}",
                            format_tokens(self.total_tokens()),
                            format_usd(self.total_cost_usd())
                        ),
                        &theme,
                    )),
            );

        for row in &self.providers {
            provider_rows = provider_rows.child(
                div()
                    .py(px(6.0))
                    .border_t_1()
                    .border_color(to_gpui_hsla(c.borders.line))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(theme.tokens.typography.meta))
                                    .text_color(to_gpui_hsla(c.text.t1))
                                    .child(row.provider.clone()),
                            )
                            .child(meta_badge(&row.model, &theme)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .text_size(px(theme.tokens.typography.meta))
                            .child(
                                div()
                                    .text_color(to_gpui_hsla(c.text.t3))
                                    .child(format!("{} tok", format_tokens(row.total_tokens()))),
                            )
                            .child(
                                div()
                                    .text_color(to_gpui_hsla(c.text.t1))
                                    .child(format_usd(row.cost_usd)),
                            ),
                    ),
            );
        }

        div()
            .size_full()
            .p(px(16.0))
            .bg(to_gpui_hsla(c.surfaces.bg))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .text_size(px(theme.tokens.typography.heading))
                    .text_color(to_gpui_hsla(c.text.t1))
                    .child("Usage & Performance Budgets"),
            )
            .child(meter_list)
            .child(provider_rows)
            .child(self.render_desktop_budget_card(&theme))
    }
}

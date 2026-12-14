//! Usage & Budgets secondary view: calm borderless KPI strip, period `SegmentedControl`,
//! `UsageMeter` quotas, per-provider breakdown with SVG logos, and desktop budget readout.

use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_theme::RgbaColor;
use orbyn_native_ui::{
    MeterTone, OrbynThemeContext, SegmentOption, SegmentedControl, StatusPill, StatusTone,
    UsageMeter, to_gpui_hsla,
};

use super::{provider_svg, text_line};

/// Maximum idle memory budget for Orbyn Native desktop (`< 100 MiB`).
pub const RAM_BUDGET_MIB: f32 = 100.0;

/// Maximum cold launch latency budget for Orbyn Native desktop (`< 250 ms`).
pub const COLD_LAUNCH_BUDGET_MS: u32 = 250;

/// Reporting period selector for `UsageView`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum UsagePeriod {
    #[default]
    SevenDays,
    ThirtyDays,
    AllTime,
}

impl UsagePeriod {
    pub const ALL: [Self; 3] = [Self::SevenDays, Self::ThirtyDays, Self::AllTime];

    pub const fn id(self) -> &'static str {
        match self {
            Self::SevenDays => "7d",
            Self::ThirtyDays => "30d",
            Self::AllTime => "all",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::SevenDays => "7 days",
            Self::ThirtyDays => "30 days",
            Self::AllTime => "All time",
        }
    }
}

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

    pub const fn status_tone(self) -> StatusTone {
        match self {
            Self::Healthy => StatusTone::Done,
            Self::Warning => StatusTone::Waiting,
            Self::Critical => StatusTone::Failed,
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
    if !percent.is_finite() || percent < 75.0 {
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
    period: UsagePeriod,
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
            period: UsagePeriod::SevenDays,
            meters,
            providers,
            desktop_budget,
        }
    }

    pub const fn period(&self) -> UsagePeriod {
        self.period
    }

    pub fn set_period(&mut self, period: UsagePeriod) {
        self.period = period;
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

    fn render_kpi_strip(&self, theme: &OrbynThemeContext) -> impl IntoElement {
        let c = theme.tokens.colors;
        let ram_val = if self.desktop_budget.idle_ram_mib.is_finite() {
            format!("{:.0} MiB", self.desktop_budget.idle_ram_mib)
        } else {
            "—".into()
        };

        let kpi_cell = |label: &'static str, value: String, sub: String, right_border: bool| {
            let mut cell = div()
                .flex_1()
                .py(px(14.0))
                .px(px(14.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(text_line(label, 11.5, c.text.t3))
                .child(
                    div()
                        .text_size(px(22.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_gpui_hsla(c.text.t1))
                        .child(value),
                )
                .child(text_line(sub, 11.0, c.text.t4));
            if right_border {
                cell = cell.border_r_1().border_color(to_gpui_hsla(c.borders.line));
            }
            cell
        };

        div()
            .border_t_1()
            .border_b_1()
            .border_color(to_gpui_hsla(c.borders.line))
            .flex()
            .items_stretch()
            .child(kpi_cell(
                "Total Spend",
                format_usd(self.total_cost_usd()),
                self.period.label().into(),
                true,
            ))
            .child(kpi_cell(
                "Total Tokens",
                format_tokens(self.total_tokens()),
                format!("{} providers", self.providers.len()),
                true,
            ))
            .child(kpi_cell(
                "Idle Memory",
                ram_val,
                format!("Budget < {:.0} MiB", RAM_BUDGET_MIB),
                true,
            ))
            .child(kpi_cell(
                "Cold Launch",
                format!("{} ms", self.desktop_budget.cold_launch_ms),
                format!("Budget < {COLD_LAUNCH_BUDGET_MS} ms"),
                false,
            ))
    }
}

impl Render for UsageView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = OrbynThemeContext::read(cx).clone();
        let c = theme.tokens.colors;

        let entity_period = cx.entity().clone();
        let period_seg = SegmentedControl::new(
            "usage-period-seg",
            UsagePeriod::ALL
                .iter()
                .map(|p| SegmentOption::new(p.id(), p.label()))
                .collect(),
            self.period.id(),
        )
        .pill(true)
        .on_select(move |id, _window, cx| {
            let next = match id.as_ref() {
                "30d" => UsagePeriod::ThirtyDays,
                "all" => UsagePeriod::AllTime,
                _ => UsagePeriod::SevenDays,
            };
            entity_period.update(cx, |view, cx| {
                view.set_period(next);
                cx.notify();
            });
        });

        let mut quotas_section = div().flex().flex_col().gap(px(12.0)).child(
            div()
                .pb(px(8.0))
                .border_b_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(to_gpui_hsla(c.text.t1))
                .child("Plan Quotas"),
        );

        for meter in &self.meters {
            let pct = meter.percent();
            let status = meter.status();
            quotas_section = quotas_section.child(
                div()
                    .py(px(8.0))
                    .border_b_1()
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
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(to_gpui_hsla(c.text.t1))
                                            .child(meter.label.clone()),
                                    )
                                    .child(text_line(meter.plan_tier.clone(), 12.0, c.text.t3)),
                            )
                            .child(StatusPill::new(status.status_tone()).label(status.label())),
                    )
                    .child(
                        UsageMeter::new(pct)
                            .tone(match status {
                                BudgetLevel::Healthy => MeterTone::Normal,
                                BudgetLevel::Warning => MeterTone::Warn,
                                BudgetLevel::Critical => MeterTone::Danger,
                            })
                            .label(format!("{pct:.0}% used"))
                            .value_label(meter.resets_label.clone()),
                    ),
            );
        }

        let total_tok = self.total_tokens().max(1) as f64;
        let mut providers_section = div().flex().flex_col().child(
            div()
                .pb(px(8.0))
                .border_b_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_gpui_hsla(c.text.t1))
                        .child("Provider & Model Breakdown"),
                )
                .child(text_line(
                    format!(
                        "{} tokens · {}",
                        format_tokens(self.total_tokens()),
                        format_usd(self.total_cost_usd())
                    ),
                    12.0,
                    c.text.t3,
                )),
        );

        for row in &self.providers {
            let share_pct = usage_percent(row.total_tokens() as f64, total_tok);
            providers_section = providers_section.child(
                div()
                    .py(px(11.0))
                    .border_b_1()
                    .border_color(to_gpui_hsla(c.borders.line))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .child(
                        div()
                            .w(px(210.0))
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(provider_svg(&row.provider, 16.0, c.text.t1))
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
                                            .child(row.provider.clone()),
                                    )
                                    .child(text_line(row.model.clone(), 11.5, c.text.t3)),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .max_w(px(180.0))
                            .child(UsageMeter::new(share_pct)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(14.0))
                            .child(text_line(
                                format!("{} tok", format_tokens(row.total_tokens())),
                                12.0,
                                c.text.t3,
                            ))
                            .child(
                                div()
                                    .w(px(62.0))
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(to_gpui_hsla(c.text.t1))
                                    .child(format_usd(row.cost_usd)),
                            ),
                    ),
            );
        }

        let (budget_tone, budget_label) = if self.desktop_budgets_pass() {
            (StatusTone::Done, "Budgets passing")
        } else {
            (StatusTone::Waiting, "Budget warning")
        };
        let budget_footer = div()
            .pt(px(10.0))
            .flex()
            .items_center()
            .justify_between()
            .child(text_line(
                "Desktop performance budgets verified continuously",
                12.0,
                c.text.t3,
            ))
            .child(StatusPill::new(budget_tone).label(budget_label));

        div()
            .id("usage-scroll-root")
            .size_full()
            .overflow_y_scroll()
            .bg(to_gpui_hsla(c.surfaces.main))
            .child(
                div()
                    .w_full()
                    .max_w(px(760.0))
                    .mx_auto()
                    .px(px(28.0))
                    .py(px(24.0))
                    .flex()
                    .flex_col()
                    .gap(px(24.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .text_size(px(18.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(to_gpui_hsla(c.text.t1))
                                    .child("Usage & Budgets"),
                            )
                            .child(period_seg),
                    )
                    .child(self.render_kpi_strip(&theme))
                    .child(quotas_section)
                    .child(providers_section)
                    .child(budget_footer),
            )
    }
}

//! Unified PRs & Issues secondary view with status/CI pills, filtering, search,
//! detail preview, and `Open thread` callback.

use std::sync::Arc;

use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_ui::{OrbynThemeContext, to_gpui_hsla};

pub use super::prs_issues_model::{CiStatus, ItemKind, ItemStatus, PrIssueItem, PrsIssuesFilter};
use super::{meta_badge, status_pill, text_line};

/// Callback invoked when the user activates `Open thread` for an item.
pub type OpenThreadCallback = Arc<dyn Fn(&PrIssueItem) + Send + Sync>;

/// Native GPUI PRs & Issues view with list, filters, search, and detail panel.
pub struct PrsIssuesView {
    items: Vec<PrIssueItem>,
    filter: PrsIssuesFilter,
    query: String,
    selected_id: Option<String>,
    on_open_thread: Option<OpenThreadCallback>,
}

impl PrsIssuesView {
    /// Creates a new PRs & Issues view with the given items.
    pub fn new(items: Vec<PrIssueItem>) -> Self {
        let selected_id = items.first().map(|item| item.id.clone());
        Self {
            items,
            filter: PrsIssuesFilter::All,
            query: String::new(),
            selected_id,
            on_open_thread: None,
        }
    }

    /// Attaches a callback invoked when `Open thread` is activated.
    pub fn with_open_thread_callback(
        mut self,
        callback: impl Fn(&PrIssueItem) + Send + Sync + 'static,
    ) -> Self {
        self.on_open_thread = Some(Arc::new(callback));
        self
    }

    /// Updates the active filter preset.
    pub fn set_filter(&mut self, filter: PrsIssuesFilter) {
        self.filter = filter;
    }

    /// Returns the active filter preset.
    pub fn filter(&self) -> PrsIssuesFilter {
        self.filter
    }

    /// Updates the live search query string.
    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
    }

    /// Returns the active search query.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Selects an item by ID. Returns `true` if the ID exists in the list.
    pub fn select_item(&mut self, id: impl Into<String>) -> bool {
        let id = id.into();
        if self.items.iter().any(|item| item.id == id) {
            self.selected_id = Some(id);
            true
        } else {
            false
        }
    }

    /// Returns all items matching both the active filter and case-insensitive search query.
    pub fn filtered_items(&self) -> Vec<&PrIssueItem> {
        let needle = self.query.trim().to_ascii_lowercase();
        self.items
            .iter()
            .filter(|item| self.filter.matches(item))
            .filter(|item| {
                if needle.is_empty() {
                    return true;
                }
                let number_tag = format!("#{}", item.number);
                item.title.to_ascii_lowercase().contains(&needle)
                    || item.repo.to_ascii_lowercase().contains(&needle)
                    || item.author.to_ascii_lowercase().contains(&needle)
                    || number_tag.contains(&needle)
                    || item
                        .branch
                        .as_deref()
                        .is_some_and(|b| b.to_ascii_lowercase().contains(&needle))
            })
            .collect()
    }

    /// Returns the currently selected item from the filtered view, falling back to the first match.
    pub fn selected_item(&self) -> Option<&PrIssueItem> {
        let filtered = self.filtered_items();
        if let Some(id) = self.selected_id.as_deref()
            && let Some(found) = filtered.iter().copied().find(|item| item.id == id)
        {
            return Some(found);
        }
        filtered.first().copied()
    }

    /// Invokes the configured `on_open_thread` callback for the item matching `id`.
    pub fn trigger_open_thread(&self, id: &str) -> bool {
        let Some(item) = self.items.iter().find(|item| item.id == id) else {
            return false;
        };
        if let Some(callback) = &self.on_open_thread {
            callback(item);
            true
        } else {
            false
        }
    }

    /// Returns `(open_prs, open_issues)` summary counts.
    pub fn open_counts(&self) -> (usize, usize) {
        let prs = self
            .items
            .iter()
            .filter(|i| i.kind == ItemKind::PullRequest && i.status.is_open())
            .count();
        let issues = self
            .items
            .iter()
            .filter(|i| i.kind == ItemKind::Issue && i.status.is_open())
            .count();
        (prs, issues)
    }

    /// Representative sample dataset aligned with `#ng-secondary-mobile`.
    pub fn sample() -> Self {
        Self::new(vec![
            PrIssueItem {
                id: "pr-3402".into(),
                number: 3402,
                kind: ItemKind::PullRequest,
                title: "Native GPUI Theme Tokens & Light/Dark/Dim".into(),
                repo: "orbyn/orbyn-engineering".into(),
                branch: Some("feat/native-gpui-theme".into()),
                author: "Builder".into(),
                status: ItemStatus::Open,
                ci: Some(CiStatus::Passing),
                updated_ago: "4m ago".into(),
                summary: "Syncs Light, Dark, and Dim palettes with tokens/native-tokens.json and adds WCAG AA contrast checks.".into(),
                thread_id: Some("thread-theme-01".into()),
            },
            PrIssueItem {
                id: "issue-3391".into(),
                number: 3391,
                kind: ItemKind::Issue,
                title: "PTY Resize & Native Splitter Smoothness".into(),
                repo: "orbyn/orbyn-engineering".into(),
                branch: None,
                author: "Chief".into(),
                status: ItemStatus::Open,
                ci: None,
                updated_ago: "18m ago".into(),
                summary: "Track 120fps drag resize stability for the native GPU terminal workbench.".into(),
                thread_id: Some("thread-pty-91".into()),
            },
            PrIssueItem {
                id: "pr-3388".into(),
                number: 3388,
                kind: ItemKind::PullRequest,
                title: "macOS NSStatusItem + Windows Tray Parity".into(),
                repo: "orbyn/orbyn-engineering".into(),
                branch: Some("feat/native-tray-parity".into()),
                author: "Reviewer".into(),
                status: ItemStatus::Merged,
                ci: Some(CiStatus::Passing),
                updated_ago: "2h ago".into(),
                summary: "Unifies the 336px popover interior while preserving OS-specific anchor chrome.".into(),
                thread_id: Some("thread-tray-88".into()),
            },
        ])
    }

    fn render_list_row(
        &self,
        item: &PrIssueItem,
        is_selected: bool,
        theme: &OrbynThemeContext,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let c = theme.tokens.colors;
        let t = theme.tokens.typography;
        let (st_fg, st_bg, st_bd) = item.status.colors(theme);
        let item_id = item.id.clone();

        let mut badges = div().flex().items_center().gap(px(6.0)).child(status_pill(
            item.status.label(),
            st_fg,
            st_bg,
            st_bd,
            theme,
        ));
        if let Some(ci) = item.ci {
            let (ci_fg, ci_bg, ci_bd) = ci.colors(theme);
            badges = badges.child(status_pill(ci.label(), ci_fg, ci_bg, ci_bd, theme));
        }

        div()
            .id(SharedString::from(format!("pr-issue-row-{}", item.id)))
            .p(px(10.0))
            .rounded(px(theme.tokens.radii.md))
            .bg(to_gpui_hsla(if is_selected {
                c.surfaces.sel
            } else {
                c.surfaces.main
            }))
            .border_1()
            .border_color(to_gpui_hsla(if is_selected {
                c.borders.line2
            } else {
                c.borders.line
            }))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .cursor_pointer()
            .on_click(cx.listener(move |view, _event, _window, cx| {
                view.select_item(item_id.clone());
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(text_line(
                        format!("#{} {}", item.number, item.title),
                        t.body,
                        c.text.t1,
                    ))
                    .child(text_line(item.updated_ago.clone(), t.caption, c.text.t4)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(meta_badge(item.kind.label(), theme))
                            .child(text_line(item.repo.clone(), t.caption, c.text.t3)),
                    )
                    .child(badges),
            )
    }

    fn render_detail(&self, theme: &OrbynThemeContext, cx: &mut Context<Self>) -> impl IntoElement {
        let c = theme.tokens.colors;
        let t = theme.tokens.typography;
        let Some(item) = self.selected_item() else {
            return div()
                .flex_1()
                .p(px(16.0))
                .rounded(px(theme.tokens.radii.lg))
                .bg(to_gpui_hsla(c.surfaces.main))
                .border_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .child(text_line(
                    "No pull requests or issues match the current filter.",
                    t.body,
                    c.text.t3,
                ));
        };

        let (st_fg, st_bg, st_bd) = item.status.colors(theme);
        let open_id = item.id.clone();

        let mut meta_row = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(status_pill(item.status.label(), st_fg, st_bg, st_bd, theme))
            .child(meta_badge(item.kind.label(), theme))
            .child(meta_badge(&item.repo, theme));
        if let Some(branch) = &item.branch {
            meta_row = meta_row.child(meta_badge(branch, theme));
        }
        if let Some(ci) = item.ci {
            let (ci_fg, ci_bg, ci_bd) = ci.colors(theme);
            meta_row = meta_row.child(status_pill(ci.label(), ci_fg, ci_bg, ci_bd, theme));
        }

        div()
            .flex_1()
            .p(px(16.0))
            .rounded(px(theme.tokens.radii.lg))
            .bg(to_gpui_hsla(c.surfaces.main))
            .border_1()
            .border_color(to_gpui_hsla(c.borders.line))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(text_line(
                format!("#{} {}", item.number, item.title),
                t.title,
                c.text.t1,
            ))
            .child(meta_row)
            .child(text_line(item.summary.clone(), t.body, c.text.t2))
            .child(
                div()
                    .pt(px(8.0))
                    .border_t_1()
                    .border_color(to_gpui_hsla(c.borders.line))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(text_line(
                        format!("Author: {} · Updated {}", item.author, item.updated_ago),
                        t.caption,
                        c.text.t3,
                    ))
                    .child(
                        div()
                            .id("prs-issues-open-thread-btn")
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(theme.tokens.radii.md))
                            .bg(to_gpui_hsla(c.button.btn))
                            .text_color(to_gpui_hsla(c.button.btnt))
                            .text_size(px(t.meta))
                            .cursor_pointer()
                            .on_click(cx.listener(move |view, _event, _window, _cx| {
                                view.trigger_open_thread(&open_id);
                            }))
                            .child("Open thread"),
                    ),
            )
    }
}

impl Render for PrsIssuesView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = OrbynThemeContext::read(cx).clone();
        let c = theme.tokens.colors;
        let (open_prs, open_issues) = self.open_counts();

        let mut filter_bar = div().flex().items_center().gap(px(6.0));
        for preset in PrsIssuesFilter::ALL {
            let active = self.filter == preset;
            filter_bar = filter_bar.child(
                div()
                    .id(SharedString::from(format!("pr-filter-{}", preset.id())))
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(theme.tokens.radii.sm))
                    .bg(to_gpui_hsla(if active {
                        c.surfaces.sel
                    } else {
                        c.surfaces.raise
                    }))
                    .border_1()
                    .border_color(to_gpui_hsla(if active {
                        c.borders.line2
                    } else {
                        c.borders.line
                    }))
                    .text_size(px(theme.tokens.typography.meta))
                    .text_color(to_gpui_hsla(if active { c.text.t1 } else { c.text.t3 }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _event, _window, cx| {
                        view.set_filter(preset);
                        cx.notify();
                    }))
                    .child(preset.label()),
            );
        }

        let selected_id = self.selected_item().map(|item| item.id.clone());
        let rows: Vec<PrIssueItem> = self.filtered_items().into_iter().cloned().collect();
        let mut list = div().w(px(360.0)).flex().flex_col().gap(px(8.0));
        for item in &rows {
            let is_selected = selected_id.as_deref() == Some(item.id.as_str());
            list = list.child(self.render_list_row(item, is_selected, &theme, cx));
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
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(theme.tokens.typography.heading))
                            .text_color(to_gpui_hsla(c.text.t1))
                            .child("PRs & Issues"),
                    )
                    .child(meta_badge(
                        &format!("{open_prs} open PRs · {open_issues} open issues"),
                        &theme,
                    )),
            )
            .child(filter_bar)
            .child(
                div()
                    .flex_1()
                    .flex()
                    .gap(px(12.0))
                    .child(list)
                    .child(self.render_detail(&theme, cx)),
            )
    }
}

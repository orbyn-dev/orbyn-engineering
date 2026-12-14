//! Unified PRs & Issues 3-column secondary view with real `TextInput` search,
//! borderless `StatusPill`s, `SegmentedControl` tabs, and CI Checks & Labels rail.

use std::sync::Arc;

use gpui::{
    AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_theme::RgbaColor;
use orbyn_native_ui::{
    OrbynThemeContext, SegmentOption, SegmentedControl, TextInput, TextInputEvent, TextInputState,
    semantic_tints, to_gpui_hsla,
};

use super::prs_issues_detail::{render_checks_rail, render_detail};
pub use super::prs_issues_model::{
    CiStatus, ItemKind, ItemStatus, PrDetailTab, PrIssueItem, PrsIssuesFilter,
};
use super::{svg_icon, text_line};

/// Callback invoked when the user activates `Open thread` / `Review` for an item.
pub type OpenThreadCallback = Arc<dyn Fn(&PrIssueItem) + Send + Sync>;

/// Native GPUI 3-column PRs & Issues view.
pub struct PrsIssuesView {
    items: Vec<PrIssueItem>,
    filter: PrsIssuesFilter,
    query: String,
    query_dirty: bool,
    search_input: Option<Entity<TextInputState>>,
    selected_id: Option<String>,
    detail_tab: PrDetailTab,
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
            query_dirty: false,
            search_input: None,
            selected_id,
            detail_tab: PrDetailTab::Summary,
            on_open_thread: None,
        }
    }

    /// Attaches a callback invoked when `Review` / `Open thread` is activated.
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
        self.query_dirty = true;
    }

    /// Returns the active search query.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Returns the active center detail tab (`Summary` or `Changes`).
    pub const fn detail_tab(&self) -> PrDetailTab {
        self.detail_tab
    }

    /// Switches the center detail tab (`Summary` or `Changes`).
    pub fn set_detail_tab(&mut self, tab: PrDetailTab) {
        self.detail_tab = tab;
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

    /// Marks an open PR as `Merged` (or closes an open issue).
    pub fn approve_or_merge_item(&mut self, id: &str) -> bool {
        let Some(item) = self.items.iter_mut().find(|item| item.id == id) else {
            return false;
        };
        if !item.status.is_open() {
            return false;
        }
        item.status = match item.kind {
            ItemKind::PullRequest => ItemStatus::Merged,
            ItemKind::Issue => ItemStatus::Closed,
        };
        true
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

    fn ensure_search_input(&mut self, cx: &mut Context<Self>) -> Entity<TextInputState> {
        if let Some(input) = &self.search_input {
            if self.query_dirty {
                let q = self.query.clone();
                self.query_dirty = false;
                input.update(cx, |state, cx| {
                    if state.text() != q {
                        state.set_text(q, cx);
                    }
                });
            }
            return input.clone();
        }
        let initial = self.query.clone();
        self.query_dirty = false;
        let input =
            cx.new(|cx| TextInputState::single_line(cx, "Filter PRs & issues...").value(initial));
        cx.subscribe(&input, |this, _, event: &TextInputEvent, cx| {
            let (TextInputEvent::Change(q) | TextInputEvent::Submit(q)) = event;
            if this.query != *q {
                this.query = q.clone();
                this.query_dirty = false;
                cx.notify();
            }
        })
        .detach();
        self.search_input = Some(input.clone());
        input
    }

    fn render_list_row(
        &self,
        item: &PrIssueItem,
        is_selected: bool,
        theme: &OrbynThemeContext,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let c = theme.tokens.colors;
        let (st_fg, _, _) = item.status.colors(theme);
        let hover_bg = to_gpui_hsla(c.surfaces.hover);
        let item_id = item.id.clone();

        let diff_el = item.diff_stats().map(|(add, del)| {
            div()
                .flex()
                .items_center()
                .flex_shrink_0()
                .gap(px(4.0))
                .text_size(px(11.0))
                .child(text_line(format!("+{add}"), 11.0, c.semantic.green))
                .child(text_line(format!("-{del}"), 11.0, c.semantic.red))
        });

        div()
            .id(SharedString::from(format!("pr-issue-row-{}", item.id)))
            .px(px(14.0))
            .py(px(10.0))
            .border_b_1()
            .border_color(to_gpui_hsla(c.borders.line))
            .bg(to_gpui_hsla(if is_selected {
                c.surfaces.sel
            } else {
                RgbaColor::from_hex_alpha(0x00_00_00, 0.0)
            }))
            .hover(move |s| s.bg(hover_bg))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .cursor_pointer()
            .on_click(cx.listener(move |view, _event, _window, cx| {
                view.select_item(item_id.clone());
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap(px(7.0))
                    .child(
                        div()
                            .size(px(6.5))
                            .rounded_full()
                            .bg(to_gpui_hsla(st_fg))
                            .flex_shrink_0(),
                    )
                    .child(text_line(format!("#{}", item.number), 11.5, c.text.t3).flex_shrink_0())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(13.0))
                            .font_weight(if is_selected {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(to_gpui_hsla(c.text.t1))
                            .child(item.title.clone()),
                    ),
            )
            .child(
                div()
                    .pl(px(13.5))
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        text_line(
                            format!("{} · {}", item.author, item.updated_ago),
                            11.5,
                            c.text.t3,
                        )
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis(),
                    )
                    .children(diff_el),
            )
    }
}

impl Render for PrsIssuesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = OrbynThemeContext::read(cx).clone();
        let c = theme.tokens.colors;
        let search_state = self.ensure_search_input(cx);

        let kind_selected = match self.filter {
            PrsIssuesFilter::Prs => "prs",
            PrsIssuesFilter::Issues => "issues",
            _ => "",
        };
        let entity_kind = cx.entity().clone();
        let kind_seg = SegmentedControl::new(
            "prs-kind-seg",
            vec![
                SegmentOption::new("prs", "PRs"),
                SegmentOption::new("issues", "Issues"),
            ],
            kind_selected,
        )
        .pill(true)
        .on_select(move |id, _window, cx| {
            let next = if id.as_ref() == "issues" {
                PrsIssuesFilter::Issues
            } else {
                PrsIssuesFilter::Prs
            };
            entity_kind.update(cx, |view, cx| {
                view.set_filter(next);
                cx.notify();
            });
        });

        let mut filter_pills = div().flex().items_center().gap(px(6.0));
        for preset in [
            PrsIssuesFilter::All,
            PrsIssuesFilter::Open,
            PrsIssuesFilter::ClosedOrMerged,
        ] {
            let active = self.filter == preset;
            filter_pills = filter_pills.child(
                div()
                    .id(SharedString::from(format!("pr-filter-{}", preset.id())))
                    .px(px(9.0))
                    .py(px(3.0))
                    .rounded_full()
                    .bg(to_gpui_hsla(if active {
                        c.surfaces.sel
                    } else {
                        c.surfaces.raise
                    }))
                    .text_size(px(11.5))
                    .font_weight(if active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(to_gpui_hsla(if active { c.text.t1 } else { c.text.t3 }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _event, _window, cx| {
                        view.set_filter(preset);
                        cx.notify();
                    }))
                    .child(preset.label()),
            );
        }

        let search_fh = search_state.read(cx).focus_handle().clone();
        let search_focused = search_fh.is_focused(window);
        let search_bar = div()
            .w_full()
            .min_h(px(30.0))
            .px(px(9.0))
            .py(px(5.0))
            .rounded(px(theme.tokens.radii.md))
            .bg(to_gpui_hsla(c.elevated))
            .border_1()
            .border_color(if search_focused {
                semantic_tints(theme.mode).accent
            } else {
                to_gpui_hsla(c.border)
            })
            .flex()
            .items_center()
            .gap(px(6.0))
            .cursor_text()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                window.focus(&search_fh, cx);
            })
            .child(svg_icon("search", 13.0, c.text.t3))
            .child(
                div().flex_1().min_w_0().child(
                    TextInput::new("prs-search-input", &search_state)
                        .borderless(true)
                        .min_height(18.0),
                ),
            );

        let selected = self.selected_item().cloned();
        let selected_id = selected.as_ref().map(|item| item.id.clone());
        let rows: Vec<PrIssueItem> = self.filtered_items().into_iter().cloned().collect();

        let mut list = div()
            .id("prs-list-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col();
        for item in &rows {
            let is_sel = selected_id.as_deref() == Some(item.id.as_str());
            list = list.child(self.render_list_row(item, is_sel, &theme, cx));
        }

        let left_col = div()
            .w(px(300.0))
            .h_full()
            .flex_shrink_0()
            .bg(to_gpui_hsla(c.surfaces.bg))
            .border_r_1()
            .border_color(to_gpui_hsla(c.borders.line))
            .flex()
            .flex_col()
            .child(
                div()
                    .p(px(14.0))
                    .border_b_1()
                    .border_color(to_gpui_hsla(c.borders.line))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(kind_seg)
                    .child(search_bar)
                    .child(filter_pills),
            )
            .child(list);

        div()
            .size_full()
            .bg(to_gpui_hsla(c.surfaces.main))
            .flex()
            .child(left_col)
            .child(render_detail(self, selected.as_ref(), &theme, cx))
            .child(render_checks_rail(selected.as_ref(), &theme))
    }
}

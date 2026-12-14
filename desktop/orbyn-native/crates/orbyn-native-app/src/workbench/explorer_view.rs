#![forbid(unsafe_code)]
//! GPUI view for the virtualized IDE explorer (`#3391`).

use gpui::{
    Context, Div, FocusHandle, FontFeatures, FontWeight, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ParentElement, Render, ScrollEvent, ScrollHandle,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_theme::ThemeTokens;
use orbyn_native_ui::{OrbynThemeContext, to_gpui_hsla};

use super::explorer::{ExplorerRow, ExplorerRowKind, ExplorerState, GitStatusBadge};

/// GPUI view rendering the `#ng-workbench-terminal` `.ide-tree` explorer sidebar.
pub struct ExplorerView {
    state: ExplorerState,
    scroll_handle: ScrollHandle,
    filter_focus: FocusHandle,
}

impl ExplorerView {
    /// Creates an [`ExplorerView`] wrapping `state`.
    pub fn new(state: ExplorerState, cx: &mut Context<Self>) -> Self {
        Self {
            state,
            scroll_handle: ScrollHandle::new(),
            filter_focus: cx.focus_handle(),
        }
    }

    /// Returns a shared reference to the underlying [`ExplorerState`].
    pub fn state(&self) -> &ExplorerState {
        &self.state
    }

    /// Returns a mutable reference to the underlying [`ExplorerState`].
    pub fn state_mut(&mut self) -> &mut ExplorerState {
        &mut self.state
    }

    fn render_row(
        &self,
        index: usize,
        row: ExplorerRow,
        row_h: f32,
        tokens: ThemeTokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let c = tokens.colors;
        let base = div()
            .id(SharedString::from(format!("explorer-row-{index}")))
            .h(px(row_h))
            .w_full()
            .pl(px(row.indent_px))
            .pr(px(8.0))
            .rounded(px(tokens.radii.sm))
            .flex()
            .items_center()
            .gap(px(6.0))
            .whitespace_nowrap();

        if matches!(
            row.kind,
            ExplorerRowKind::EmptyFolderPlaceholder | ExplorerRowKind::EmptyFilterMessage
        ) {
            return base
                .text_size(px(11.5))
                .italic()
                .text_color(to_gpui_hsla(c.ink_muted))
                .child(row.label);
        }

        let row_path = row.path.clone();
        let is_folder = matches!(row.kind, ExplorerRowKind::Folder { .. });
        let row_bg = if row.selected { c.active } else { c.surface };
        let row_fg = if row.selected { c.ink } else { c.ink_muted };
        let weight = if row.selected {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        };

        let mut el = base
            .bg(to_gpui_hsla(row_bg))
            .text_color(to_gpui_hsla(row_fg))
            .text_size(px(12.0))
            .font_weight(weight)
            .cursor_pointer()
            .hover(move |style| style.bg(to_gpui_hsla(c.hover)))
            .on_click(cx.listener(move |view, _event, _window, cx| {
                if is_folder {
                    view.state.selected_path = Some(row_path.clone());
                    view.state.toggle_folder(&row_path);
                } else {
                    view.state.select_and_open(&row_path);
                }
                cx.notify();
            }));

        match row.kind {
            ExplorerRowKind::Folder { expanded, .. } => {
                let chevron = if expanded { "▾" } else { "▸" };
                el.child(
                    div()
                        .w(px(10.0))
                        .text_color(to_gpui_hsla(c.ink_muted))
                        .child(chevron),
                )
                .child(div().min_w_0().flex_1().text_ellipsis().child(row.label))
            }
            ExplorerRowKind::File { badge } => {
                el = el
                    .child(div().w(px(10.0)))
                    .child(div().text_color(to_gpui_hsla(c.ink_muted)).child("•"))
                    .child(div().min_w_0().flex_1().text_ellipsis().child(row.label));
                if let Some(badge) = badge {
                    let badge_color = badge_tint(badge, tokens);
                    el = el.child(
                        div()
                            .ml_auto()
                            .font_family(tokens.typography.mono_font)
                            .font_features(FontFeatures::disable_ligatures())
                            .text_size(px(10.5))
                            .text_color(to_gpui_hsla(badge_color))
                            .child(badge.short_code()),
                    );
                }
                el
            }
            ExplorerRowKind::EmptyFolderPlaceholder | ExplorerRowKind::EmptyFilterMessage => el,
        }
    }

    fn render_header(&self, tokens: ThemeTokens) -> Div {
        let c = tokens.colors;
        div()
            .px(px(4.0))
            .pb(px(4.0))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(to_gpui_hsla(c.ink))
                    .child("Explorer"),
            )
            .child(
                div()
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(tokens.radii.pill))
                    .bg(to_gpui_hsla(c.hover))
                    .border_1()
                    .border_color(to_gpui_hsla(c.border))
                    .font_family(tokens.typography.mono_font)
                    .font_features(FontFeatures::disable_ligatures())
                    .text_size(px(10.5))
                    .text_color(to_gpui_hsla(c.ink_muted))
                    .child("Virtualized"),
            )
    }

    fn render_filter_bar(
        &self,
        tokens: ThemeTokens,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = tokens.colors;
        let has_filter = !self.state.filter_query.is_empty();
        let filter_label = if has_filter {
            self.state.filter_query.clone()
        } else {
            "Filter files...".to_string()
        };
        let filter_fg = if has_filter { c.ink } else { c.ink_muted };
        let border_col = if focused { c.accent } else { c.border };

        let mut bar = div()
            .id("explorer-filter-bar")
            .h(px(30.0))
            .w_full()
            .px(px(9.0))
            .rounded(px(tokens.radii.md))
            .bg(to_gpui_hsla(c.hover))
            .border_1()
            .border_color(to_gpui_hsla(border_col))
            .flex()
            .items_center()
            .gap(px(7.0))
            .text_size(px(12.0))
            .cursor_text()
            .track_focus(&self.filter_focus)
            .tab_index(0)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _event: &MouseDownEvent, window, cx| {
                    window.focus(&view.filter_focus, cx);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _window, cx| {
                if handle_filter_key(&mut view.state, &event.keystroke) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(div().text_color(to_gpui_hsla(c.ink_muted)).child("⌕"))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_ellipsis()
                    .text_color(to_gpui_hsla(filter_fg))
                    .child(filter_label),
            );

        if has_filter {
            bar = bar.child(
                div()
                    .id("explorer-clear-filter")
                    .cursor_pointer()
                    .text_color(to_gpui_hsla(c.ink_muted))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|view, _event, _window, cx| {
                        view.state.set_filter("");
                        cx.notify();
                    }))
                    .child("×"),
            );
        }
        bar
    }
}

pub(crate) fn handle_filter_key(state: &mut ExplorerState, ks: &gpui::Keystroke) -> bool {
    if ks.key == "escape" {
        if !state.filter_query.is_empty() {
            state.set_filter("");
            return true;
        }
        return false;
    }
    if ks.key == "backspace" {
        if !state.filter_query.is_empty() {
            let mut next = state.filter_query.clone();
            next.pop();
            state.set_filter(next);
            return true;
        }
        return false;
    }
    if ks.modifiers.platform || ks.modifiers.control {
        return false;
    }
    if ks.key == "space" || ks.key_char.as_deref() == Some(" ") {
        let mut next = state.filter_query.clone();
        next.push(' ');
        state.set_filter(next);
        return true;
    }
    if let Some(ch) = ks
        .key_char
        .as_deref()
        .filter(|s| !s.is_empty() && s.chars().all(|c| !c.is_control()))
    {
        let mut next = state.filter_query.clone();
        next.push_str(ch);
        state.set_filter(next);
        return true;
    }
    if !ks.modifiers.alt
        && ks.key.len() == 1
        && let Some(c) = ks.key.chars().next().filter(|c| !c.is_control())
    {
        let mut next = state.filter_query.clone();
        next.push(if ks.modifiers.shift {
            c.to_ascii_uppercase()
        } else {
            c
        });
        state.set_filter(next);
        return true;
    }
    false
}

fn badge_tint(badge: GitStatusBadge, tokens: ThemeTokens) -> orbyn_native_theme::RgbaColor {
    let c = tokens.colors;
    match badge {
        GitStatusBadge::Modified => c.warning,
        GitStatusBadge::Added => c.success,
        GitStatusBadge::Deleted => c.danger,
        GitStatusBadge::Untracked => c.ink_muted,
    }
}

impl Render for ExplorerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bounds_h = f32::from(self.scroll_handle.bounds().size.height);
        if bounds_h > 0.0 {
            let offset_y = (-f32::from(self.scroll_handle.offset().y)).max(0.0);
            self.state.set_scroll(offset_y, bounds_h);
        }

        let slice = self.state.visible_slice();
        let row_h = self.state.effective_row_height();
        let tokens = OrbynThemeContext::read(cx).tokens;
        let c = tokens.colors;

        let mut list = div()
            .id("explorer-tree-scroll")
            .flex_1()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll_handle)
            .on_scroll(cx.listener(|view, _event: &ScrollEvent, _window, cx| {
                let offset_y = (-f32::from(view.scroll_handle.offset().y)).max(0.0);
                view.state
                    .set_scroll(offset_y, view.state.viewport_height_px);
                cx.notify();
            }))
            .flex()
            .flex_col()
            .gap_0();

        if slice.top_spacer_px > 0.0 {
            list = list.child(div().w_full().h(px(slice.top_spacer_px)));
        }
        for (offset, row) in slice.rows.into_iter().enumerate() {
            list = list.child(self.render_row(slice.start_index + offset, row, row_h, tokens, cx));
        }
        if slice.bottom_spacer_px > 0.0 {
            list = list.child(div().w_full().h(px(slice.bottom_spacer_px)));
        }

        div()
            .size_full()
            .bg(to_gpui_hsla(c.surface))
            .border_r_1()
            .border_color(to_gpui_hsla(c.border))
            .p(px(10.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(self.render_header(tokens))
            .child(self.render_filter_bar(tokens, self.filter_focus.is_focused(window), cx))
            .child(list)
    }
}

#![forbid(unsafe_code)]
//! GPUI view for the virtualized IDE explorer (`#3391`).

use gpui::{
    AppContext, Context, Div, ElementInputHandler, Entity, FontFeatures, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Render, ScrollEvent,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window, canvas, div,
    prelude::FluentBuilder, px,
};
use orbyn_native_theme::{RgbaColor, ThemeTokens};
use orbyn_native_ui::{
    OrbynThemeContext, TextInputEvent, TextInputState, semantic_tints, to_gpui_hsla,
};

use crate::assets::icon_path;

use super::explorer::{ExplorerRow, ExplorerRowKind, ExplorerState, GitStatusBadge};

/// GPUI view rendering the `#ng-workbench-terminal` `.ide-tree` explorer sidebar.
pub struct ExplorerView {
    state: ExplorerState,
    scroll_handle: ScrollHandle,
    filter_input: Entity<TextInputState>,
    mono_font_family: SharedString,
}

impl ExplorerView {
    /// Creates an [`ExplorerView`] wrapping `state`.
    pub fn new(state: ExplorerState, cx: &mut Context<Self>) -> Self {
        let mono_font_family =
            crate::shell::resolve_mono_font_family(&cx.text_system().all_font_names());
        let initial_query = state.filter_query.clone();
        let filter_input =
            cx.new(|cx| TextInputState::single_line(cx, "Filter files...").value(initial_query));
        cx.subscribe(&filter_input, |view, _, ev: &TextInputEvent, cx| {
            let query = match ev {
                TextInputEvent::Change(text) | TextInputEvent::Submit(text) => text,
            };
            view.state.set_filter(query);
            cx.notify();
        })
        .detach();
        Self {
            state,
            scroll_handle: ScrollHandle::new(),
            filter_input,
            mono_font_family,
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
                let chevron = if expanded {
                    "chevron-down"
                } else {
                    "chevron-right"
                };
                let folder = if expanded { "folder-open" } else { "folder" };
                el.child(
                    gpui::svg()
                        .path(icon_path(chevron))
                        .size(px(12.0))
                        .flex_shrink_0()
                        .text_color(to_gpui_hsla(c.ink_muted)),
                )
                .child(
                    gpui::svg()
                        .path(icon_path(folder))
                        .size(px(14.0))
                        .flex_shrink_0()
                        .text_color(to_gpui_hsla(row_fg)),
                )
                .child(div().min_w_0().flex_1().text_ellipsis().child(row.label))
            }
            ExplorerRowKind::File { badge } => {
                el = el
                    .child(div().w(px(12.0)).flex_shrink_0())
                    .child(
                        gpui::svg()
                            .path(icon_path("file-code"))
                            .size(px(14.0))
                            .flex_shrink_0()
                            .text_color(to_gpui_hsla(row_fg)),
                    )
                    .child(div().min_w_0().flex_1().text_ellipsis().child(row.label));
                if let Some(badge) = badge {
                    let badge_color = badge_tint(badge, tokens);
                    let badge_bg = RgbaColor {
                        a: if matches!(badge, GitStatusBadge::Untracked) {
                            0.08
                        } else {
                            0.12
                        },
                        ..badge_color
                    };
                    el = el.child(
                        div()
                            .ml_auto()
                            .px(px(5.0))
                            .py(px(1.0))
                            .rounded(px(tokens.radii.pill))
                            .bg(to_gpui_hsla(badge_bg))
                            .font_family(self.mono_font_family.clone())
                            .font_features(FontFeatures::disable_ligatures())
                            .text_size(px(10.0))
                            .font_weight(FontWeight::MEDIUM)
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
        div().px(px(6.0)).pb(px(4.0)).flex().items_center().child(
            div()
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(to_gpui_hsla(c.ink))
                .child("Explorer"),
        )
    }

    fn render_filter_bar(
        &self,
        tokens: ThemeTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = OrbynThemeContext::read(cx);
        let (c, tints) = (tokens.colors, semantic_tints(theme.mode));
        let (fh, sel, cur, is_empty, text) = {
            let s = self.filter_input.read(cx);
            (
                s.focus_handle().clone(),
                s.selection(),
                s.cursor(),
                s.is_empty(),
                s.text().to_owned(),
            )
        };
        let focused = fh.is_focused(window);
        let sel_bg = tints.accent.alpha(0.24);
        let caret = || div().w(px(1.5)).h(px(15.0)).bg(tints.accent);
        let hi_el = |t: &str| div().bg(sel_bg).rounded_sm().child(t.to_owned());
        let row_el = || {
            div()
                .flex()
                .items_center()
                .min_h(px(18.0))
                .whitespace_nowrap()
        };

        let text_content = if is_empty {
            row_el().when(focused, |r| r.child(caret())).child(
                div()
                    .text_color(to_gpui_hsla(c.ink_muted))
                    .child("Filter files..."),
            )
        } else {
            let has_sel = !sel.is_empty() && sel.start < text.len() && sel.end > 0;
            if has_sel || (focused && cur <= text.len()) {
                let (rs, re) = if has_sel {
                    (sel.start.min(text.len()), sel.end.min(text.len()))
                } else {
                    (cur, cur)
                };
                row_el()
                    .when(rs > 0, |r| r.child(text[..rs].to_owned()))
                    .when(focused && cur == rs, |r| r.child(caret()))
                    .when(re > rs, |r| r.child(hi_el(&text[rs..re])))
                    .when(focused && cur == re && re != rs, |r| r.child(caret()))
                    .when(re < text.len(), |r| r.child(text[re..].to_owned()))
            } else {
                row_el().child(text)
            }
        };

        let (fh_c, fh_i) = (fh.clone(), fh.clone());
        let (st_k, st_i) = (self.filter_input.clone(), self.filter_input.clone());
        let overlay = canvas(
            |_, _, _| {},
            move |b, _, w, cx| w.handle_input(&fh_i, ElementInputHandler::new(b, st_i.clone()), cx),
        );

        let mut bar = div()
            .id("explorer-filter-bar")
            .w_full()
            .min_h(px(30.0))
            .px(px(9.0))
            .py(px(5.0))
            .rounded(px(tokens.radii.md))
            .bg(to_gpui_hsla(c.elevated))
            .border_1()
            .border_color(if focused {
                tints.accent
            } else {
                to_gpui_hsla(c.border)
            })
            .flex()
            .items_center()
            .gap(px(6.0))
            .cursor_text()
            .track_focus(&fh)
            .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&fh_c, cx))
            .on_key_down(move |ev: &KeyDownEvent, w, cx| {
                st_k.update(cx, |s, cx| s.handle_key_down(ev, w, cx));
            })
            .child(
                gpui::svg()
                    .path(icon_path("search"))
                    .size(px(13.0))
                    .flex_shrink_0()
                    .text_color(to_gpui_hsla(c.ink_muted)),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_size(px(12.5))
                    .text_color(to_gpui_hsla(c.ink))
                    .child(text_content)
                    .child(overlay.absolute().inset_0()),
            );

        if !is_empty || !self.state.filter_query.is_empty() {
            bar = bar.child(
                div()
                    .id("explorer-clear-filter")
                    .size(px(18.0))
                    .flex_shrink_0()
                    .rounded(px(tokens.radii.sm))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(to_gpui_hsla(c.hover)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|view, _event, _window, cx| {
                        view.filter_input.update(cx, |input, cx| input.clear(cx));
                        view.state.set_filter("");
                        cx.notify();
                    }))
                    .child(
                        gpui::svg()
                            .path(icon_path("x"))
                            .size(px(12.0))
                            .flex_shrink_0()
                            .text_color(to_gpui_hsla(c.ink_muted)),
                    ),
            );
        }
        bar
    }
}

#[cfg_attr(not(test), allow(dead_code))]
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
            .child(self.render_filter_bar(tokens, window, cx))
            .child(list)
    }
}

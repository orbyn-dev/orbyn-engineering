#![forbid(unsafe_code)]
//! GPUI view for the resizable PTY terminal dock (`#3391`).

use std::time::Duration;

use gpui::{
    Context, Div, FocusHandle, FontFeatures, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Render, ScrollEvent,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div, px, svg,
};
use orbyn_native_ui::{OrbynThemeContext, to_gpui_hsla};

use crate::assets::icon_path;

use super::terminal::{
    HeaderAction, TERMINAL_HEADER_HEIGHT_PX, TERMINAL_SPLITTER_HIT_PX, TerminalDockState,
    TerminalTab,
};
use super::terminal_input::{handle_body_key, handle_body_scroll, handle_splitter_key};
use super::terminal_palette::{TerminalPalette, mono, render_snapshot_row, row_box};
use super::terminal_pty::PtyConnectionStatus;

/// GPUI view rendering the terminal dock, splitter, header tabs, and GPU cell grid.
pub struct TerminalDockView {
    pub state: TerminalDockState,
    mono_font_family: SharedString,
    splitter_focus: FocusHandle,
    body_focus: FocusHandle,
    selecting: bool,
    selection_anchor_row: Option<usize>,
}

impl TerminalDockView {
    pub fn new(state: TerminalDockState, cx: &mut Context<Self>) -> Self {
        let mono_font_family =
            crate::shell::resolve_mono_font_family(&cx.text_system().all_font_names());
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let ok = this.update(cx, |view, cx| {
                    if view.state.visible
                        && view.state.pty_status == PtyConnectionStatus::Connected
                        && view.state.pump_pty_output() > 0
                    {
                        cx.notify();
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            state,
            mono_font_family,
            splitter_focus: cx.focus_handle(),
            body_focus: cx.focus_handle(),
            selecting: false,
            selection_anchor_row: None,
        }
    }

    fn icon_btn(
        &self,
        id: &'static str,
        icon: &'static str,
        action: HeaderAction,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = OrbynThemeContext::read(cx).tokens;
        let c = t.colors;
        div()
            .id(id)
            .size(px(24.0))
            .rounded(px(t.radii.sm))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(to_gpui_hsla(c.hover)))
            .on_click(cx.listener(move |v, _e, _w, cx| {
                if action.apply(&mut v.state) {
                    cx.notify();
                }
            }))
            .child(
                svg()
                    .path(icon_path(icon))
                    .size(px(13.0))
                    .flex_shrink_0()
                    .text_color(to_gpui_hsla(c.ink_muted)),
            )
    }

    fn end_splitter_drag(&mut self, _ev: &MouseUpEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if self.state.splitter.dragging {
            self.state.splitter.end_drag();
            cx.notify();
        }
    }

    fn render_splitter(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = OrbynThemeContext::read(cx).tokens;
        let c = t.colors;
        let drag = self.state.splitter.dragging;
        let pill = div()
            .w(px(32.0))
            .h(px(3.0))
            .rounded(px(t.radii.pill))
            .bg(to_gpui_hsla(if drag { c.accent } else { c.border_strong }));
        div()
            .id("term-splitter")
            .h(px(TERMINAL_SPLITTER_HIT_PX))
            .w_full()
            .bg(to_gpui_hsla(if drag { c.hover } else { c.surface }))
            .border_t_1()
            .border_color(to_gpui_hsla(if drag { c.accent } else { c.border }))
            .flex()
            .items_center()
            .justify_center()
            .cursor_ns_resize()
            .track_focus(&self.splitter_focus)
            .tab_index(0)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, ev: &MouseDownEvent, w, cx| {
                    v.state.splitter.begin_drag(f32::from(ev.position.y));
                    w.focus(&v.splitter_focus, cx);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(|v, ev: &KeyDownEvent, _w, cx| {
                if handle_splitter_key(&mut v.state.splitter, &ev.keystroke) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(pill)
    }

    fn render_tab(&self, tab: &TerminalTab, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = OrbynThemeContext::read(cx).tokens;
        let (c, r, tp) = (t.colors, t.radii, t.typography);
        let (on, tid) = (tab.id == self.state.active_tab_id, tab.id);
        let fg = if on { c.ink } else { c.ink_muted };
        let dot_color = match self.state.pty_status {
            PtyConnectionStatus::Connected => c.success,
            PtyConnectionStatus::Connecting => c.warning,
            PtyConnectionStatus::Disconnected | PtyConnectionStatus::Closed => c.ink_muted,
        };
        let close = div()
            .id(SharedString::from(format!("term-tab-close-{tid}")))
            .size(px(16.0))
            .rounded(px(r.xs))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(to_gpui_hsla(c.hover)))
            .on_click(cx.listener(move |v, _e, _w, cx| {
                cx.stop_propagation();
                v.state.close_tab(tid);
                cx.notify();
            }))
            .child(
                svg()
                    .path(icon_path("x"))
                    .size(px(11.0))
                    .flex_shrink_0()
                    .text_color(to_gpui_hsla(c.ink_muted)),
            );
        let mut el = div()
            .id(SharedString::from(format!("term-tab-{tid}")))
            .h(px(26.0))
            .px(px(9.0))
            .gap(px(6.0))
            .rounded(px(r.sm))
            .flex()
            .items_center()
            .cursor_pointer()
            .hover(move |s| s.bg(to_gpui_hsla(if on { c.active } else { c.hover })))
            .on_click(cx.listener(move |v, _e, _w, cx| {
                v.state.select_tab(tid);
                cx.notify();
            }));
        if on {
            el = el.bg(to_gpui_hsla(c.active)).child(
                div()
                    .size(px(6.0))
                    .flex_shrink_0()
                    .rounded(px(r.pill))
                    .bg(to_gpui_hsla(dot_color)),
            );
        }
        el.child(
            svg()
                .path(icon_path("terminal"))
                .size(px(13.0))
                .flex_shrink_0()
                .text_color(to_gpui_hsla(fg)),
        )
        .child(mono(tp.caption, fg, self.mono_font_family.clone()).child(tab.title.clone()))
        .child(close)
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = OrbynThemeContext::read(cx).tokens.colors;
        let mut left = div().flex().items_center().gap(px(4.0));
        for tab in &self.state.tabs {
            left = left.child(self.render_tab(tab, cx));
        }
        left = left.child(self.icon_btn("term-new-tab", "plus", HeaderAction::NewTab, cx));

        let right = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(self.icon_btn("term-clear-btn", "refresh-cw", HeaderAction::Clear, cx))
            .child(self.icon_btn("term-close-btn", "x", HeaderAction::Close, cx));

        div()
            .h(px(TERMINAL_HEADER_HEIGHT_PX))
            .w_full()
            .px(px(12.0))
            .bg(to_gpui_hsla(c.surface))
            .border_b_1()
            .border_color(to_gpui_hsla(c.border))
            .flex()
            .items_center()
            .justify_between()
            .child(left)
            .child(right)
    }

    fn render_body(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = OrbynThemeContext::read(cx).clone();
        let pal = TerminalPalette::for_mode(theme.mode);
        let (c, r, tp) = (
            theme.tokens.colors,
            theme.tokens.radii,
            theme.tokens.typography,
        );
        let (snap, sel, split, split_snap) = self
            .state
            .active_tab()
            .map(|tab| {
                (
                    tab.emulator.snapshot(theme.mode),
                    tab.selection_range,
                    tab.split_active,
                    tab.split_active
                        .then(|| tab.split_emulator.as_ref().map(|e| e.snapshot(theme.mode)))
                        .flatten(),
                )
            })
            .unwrap_or_default();
        let mut grid = div().flex().flex_col().flex_1().min_w_0().overflow_hidden();
        for (row_idx, row) in snap.lines.iter().enumerate() {
            let max_col = row.len().saturating_sub(1);
            let row_el = div()
                .id(SharedString::from(format!("term-row-{row_idx}")))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |v, ev: &MouseDownEvent, w, cx| {
                        w.focus(&v.body_focus, cx);
                        if ev.modifiers.shift {
                            let anchor = v.selection_anchor_row.unwrap_or(row_idx);
                            v.state.select_line_range(anchor, row_idx, max_col);
                        } else if ev.click_count >= 2 {
                            v.selection_anchor_row = Some(row_idx);
                            v.state.select_line_range(row_idx, row_idx, max_col);
                        } else {
                            v.selecting = true;
                            v.selection_anchor_row = Some(row_idx);
                            if let Some(tab) = v.state.active_tab_mut() {
                                tab.selection_range = None;
                            }
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .on_mouse_move(cx.listener(move |v, _: &MouseMoveEvent, _w, cx| {
                    if v.selecting
                        && let Some(anchor) = v.selection_anchor_row
                    {
                        v.state.select_line_range(anchor, row_idx, max_col);
                        cx.notify();
                    }
                }))
                .child(render_snapshot_row(row_idx, row, snap.cursor, sel, &pal));
            grid = grid.child(row_el);
        }
        let mut body = div()
            .id("term-body")
            .flex_1()
            .w_full()
            .px(px(14.0))
            .py(px(10.0))
            .bg(to_gpui_hsla(pal.bg))
            .font_family(self.mono_font_family.clone())
            .font_features(FontFeatures::disable_ligatures())
            .text_size(px(tp.caption))
            .flex()
            .flex_row()
            .gap(px(12.0))
            .overflow_hidden()
            .track_focus(&self.body_focus)
            .tab_index(0)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _e: &MouseDownEvent, w, cx| {
                    w.focus(&v.body_focus, cx);
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, _e: &MouseUpEvent, _w, _cx| v.selecting = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|v, _e: &MouseUpEvent, _w, _cx| v.selecting = false),
            )
            .on_scroll(cx.listener(|v, ev: &ScrollEvent, _w, cx| {
                if handle_body_scroll(&mut v.state, ev.delta) {
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(|v, ev: &KeyDownEvent, _w, cx| {
                if handle_body_key(&mut v.state, &ev.keystroke) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(grid);

        if split {
            let mut right = div()
                .flex_1()
                .min_w_0()
                .pl(px(12.0))
                .border_l_1()
                .border_color(to_gpui_hsla(c.border))
                .overflow_hidden()
                .flex()
                .flex_col();
            if let Some(s_snap) = split_snap {
                for (r_idx, row) in s_snap.lines.iter().enumerate() {
                    right = right.child(render_snapshot_row(r_idx, row, s_snap.cursor, None, &pal));
                }
            } else {
                right = right
                    .text_color(to_gpui_hsla(c.ink_muted))
                    .child("Split pane active");
            }
            body = body.child(right);
        }
        if snap.display_offset > 0 {
            body = body.child(
                row_box("term-scrollback-badge", c.elevated, c.border_strong, r.sm)
                    .px(px(8.0))
                    .py(px(2.0))
                    .h(px(20.0))
                    .cursor_pointer()
                    .text_size(px(tp.micro))
                    .text_color(to_gpui_hsla(c.ink))
                    .on_click(cx.listener(|v, _e, _w, cx| {
                        if let Some(tab) = v.state.active_tab_mut() {
                            tab.emulator.scroll_to_bottom();
                            cx.notify();
                        }
                    }))
                    .child(format!("↑ {} lines", snap.display_offset)),
            );
        }
        body
    }
}

impl Render for TerminalDockView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.state.visible {
            return div().id("term-dock-hidden");
        }
        let c = OrbynThemeContext::read(cx).tokens.colors;
        let mut root = div()
            .id("term-dock-root")
            .w_full()
            .flex()
            .flex_col()
            .bg(to_gpui_hsla(c.canvas))
            .on_mouse_move(cx.listener(|v, ev: &MouseMoveEvent, _w, cx| {
                if v.state.splitter.dragging {
                    v.state.splitter.drag_to(f32::from(ev.position.y));
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::end_splitter_drag))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::end_splitter_drag));
        root = if self.state.maximized {
            root.flex_1()
        } else {
            root.h(px(self.state.splitter.height_px))
        };
        root.child(self.render_splitter(cx))
            .child(self.render_header(cx))
            .child(self.render_body(cx))
    }
}

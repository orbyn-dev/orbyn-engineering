#![forbid(unsafe_code)]
//! GPUI view for the resizable PTY terminal dock (`#3391`).

use gpui::{
    Context, Div, FocusHandle, FontFeatures, FontWeight, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Render,
    ScrollEvent, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_theme::RgbaColor;
use orbyn_native_ui::{OrbynThemeContext, to_gpui_hsla};

use super::terminal::{
    HeaderAction, TERMINAL_HEADER_HEIGHT_PX, TERMINAL_SPLITTER_HIT_PX, TerminalCommandMode,
    TerminalDockState, TerminalTab, handle_body_key, handle_body_scroll, handle_footer_key,
    handle_splitter_key, selection_contains,
};
use super::terminal_pty::{PtyConnectionStatus, TerminalCellSnapshot, TerminalPalette};

/// GPUI view rendering the terminal dock, splitter, header tabs, GPU cell grid, and command footer.
pub struct TerminalDockView {
    pub state: TerminalDockState,
    mono_font_family: SharedString,
    splitter_focus: FocusHandle,
    body_focus: FocusHandle,
    input_focus: FocusHandle,
}

impl TerminalDockView {
    pub fn new(state: TerminalDockState, cx: &mut Context<Self>) -> Self {
        let mono_font_family =
            crate::shell::resolve_mono_font_family(&cx.text_system().all_font_names());
        Self {
            state,
            mono_font_family,
            splitter_focus: cx.focus_handle(),
            body_focus: cx.focus_handle(),
            input_focus: cx.focus_handle(),
        }
    }

    fn action_btn(
        &self,
        id: &'static str,
        label: &'static str,
        raised: bool,
        active_ink: bool,
        action: HeaderAction,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = OrbynThemeContext::read(cx).tokens;
        let bg = if raised {
            t.colors.elevated
        } else {
            t.colors.hover
        };
        let fg = if active_ink {
            t.colors.ink
        } else {
            t.colors.ink_muted
        };
        div()
            .id(id)
            .px(px(7.0))
            .py(px(3.0))
            .rounded(px(t.radii.sm))
            .bg(to_gpui_hsla(bg))
            .text_size(px(11.0))
            .text_color(to_gpui_hsla(fg))
            .cursor_pointer()
            .on_click(cx.listener(move |v, _e, _w, cx| {
                if action.apply(&mut v.state) {
                    cx.notify();
                }
            }))
            .child(label)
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
                    cx.notify();
                }
            }))
            .child(pill)
    }

    fn render_tab(&self, tab: &TerminalTab, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = OrbynThemeContext::read(cx).tokens;
        let (c, r, tp) = (t.colors, t.radii, t.typography);
        let (on, tid) = (tab.id == self.state.active_tab_id, tab.id);
        let (bg, bd, fg) = if on {
            (c.elevated, c.border_strong, c.ink)
        } else {
            (c.surface, c.border, c.ink_muted)
        };
        let close = div()
            .id(SharedString::from(format!("term-tab-close-{tid}")))
            .px(px(3.0))
            .text_size(px(tp.caption))
            .text_color(to_gpui_hsla(c.ink_muted))
            .on_click(cx.listener(move |v, _e, _w, cx| {
                v.state.close_tab(tid);
                cx.notify();
            }))
            .child("×");
        row_box(SharedString::from(format!("term-tab-{tid}")), bg, bd, r.sm)
            .h(px(26.0))
            .px(px(8.0))
            .gap(px(6.0))
            .cursor_pointer()
            .on_click(cx.listener(move |v, _e, _w, cx| {
                v.state.select_tab(tid);
                cx.notify();
            }))
            .child(mono(tp.caption, fg, self.mono_font_family.clone()).child(tab.title.clone()))
            .child(close)
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = OrbynThemeContext::read(cx).tokens;
        let (c, r, tp) = (t.colors, t.radii, t.typography);
        let (dot, label) = match self.state.pty_status {
            PtyConnectionStatus::Connected => (c.success, "PTY Connected"),
            PtyConnectionStatus::Connecting => (c.warning, "PTY Connecting"),
            PtyConnectionStatus::Closed => (c.danger, "PTY Closed"),
            PtyConnectionStatus::Disconnected => (c.ink_muted, "Disconnected"),
        };
        let mut left = div().flex().items_center().gap(px(4.0));
        for tab in &self.state.tabs {
            left = left.child(self.render_tab(tab, cx));
        }
        left = left.child(self.action_btn(
            "term-new-tab",
            "+",
            false,
            false,
            HeaderAction::NewTab,
            cx,
        ));

        let has_sel = self.state.selected_text().is_some();
        let status_pill = row_box("term-status-pill", c.hover, c.border, r.pill)
            .px(px(8.0))
            .py(px(3.0))
            .gap(px(6.0))
            .child(
                div()
                    .size(px(6.0))
                    .rounded(px(r.pill))
                    .bg(to_gpui_hsla(dot)),
            )
            .child(
                div()
                    .text_size(px(tp.micro))
                    .text_color(to_gpui_hsla(c.ink_muted))
                    .child(label),
            );
        let max_lbl = if self.state.maximized {
            "Restore"
        } else {
            "Max"
        };
        let btns = [
            (
                "term-add-selection",
                "Add selection",
                true,
                has_sel,
                HeaderAction::AddSelection,
            ),
            ("term-clear-btn", "Clear", false, false, HeaderAction::Clear),
            ("term-split-btn", "Split", false, false, HeaderAction::Split),
            (
                "term-max-btn",
                max_lbl,
                false,
                false,
                HeaderAction::Maximize,
            ),
            ("term-close-btn", "×", false, false, HeaderAction::Close),
        ];
        let mut right = div().flex().items_center().gap(px(6.0)).child(status_pill);
        for (id, text, raised, ink, act) in btns {
            right = right.child(self.action_btn(id, text, raised, ink, act, cx));
        }
        div()
            .h(px(TERMINAL_HEADER_HEIGHT_PX))
            .w_full()
            .px(px(10.0))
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
        let (snap, sel, split) = self
            .state
            .active_tab()
            .map(|tab| {
                (
                    tab.emulator.snapshot(theme.mode),
                    tab.selection_range,
                    tab.split_active,
                )
            })
            .unwrap_or_default();
        let mut grid = div().flex().flex_col().flex_1().min_w_0().overflow_hidden();
        for (row_idx, row) in snap.lines.iter().enumerate() {
            grid = grid.child(render_snapshot_row(row_idx, row, snap.cursor, sel, &pal));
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
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _e: &MouseDownEvent, w, cx| w.focus(&v.body_focus, cx)),
            )
            .on_scroll(cx.listener(|v, ev: &ScrollEvent, _w, cx| {
                if handle_body_scroll(&mut v.state, ev.delta) {
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(|v, ev: &KeyDownEvent, _w, cx| {
                if handle_body_key(&mut v.state, &ev.keystroke) {
                    cx.notify();
                }
            }))
            .child(grid);

        if split {
            body = body.child(
                div()
                    .w(px(220.0))
                    .pl(px(12.0))
                    .border_l_1()
                    .border_color(to_gpui_hsla(c.border))
                    .text_color(to_gpui_hsla(c.ink_muted))
                    .child("Split pane active"),
            );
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

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = OrbynThemeContext::read(cx).tokens;
        let (c, r, tp) = (t.colors, t.radii, t.typography);
        let mut seg = row_box("term-mode-seg", c.surface, c.border, r.sm).p(px(2.0));
        for mode in TerminalCommandMode::ALL {
            let on = self.state.mode == mode;
            seg = seg.child(
                div()
                    .id(SharedString::from(format!("term-mode-{}", mode.label())))
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(r.xs))
                    .bg(to_gpui_hsla(if on { c.elevated } else { c.surface }))
                    .text_size(px(tp.caption))
                    .text_color(to_gpui_hsla(if on { c.ink } else { c.ink_muted }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |v, _e, _w, cx| {
                        v.state.mode = mode;
                        cx.notify();
                    }))
                    .child(mode.label()),
            );
        }
        let empty = self.state.input_buffer.is_empty();
        let display = if empty {
            format!("{} command...", self.state.mode.label())
        } else {
            self.state.input_buffer.clone()
        };
        let input = row_box("term-cmd-input", c.surface, c.border_strong, r.sm)
            .flex_1()
            .h(px(28.0))
            .px(px(10.0))
            .font_family(self.mono_font_family.clone())
            .font_features(FontFeatures::disable_ligatures())
            .text_size(px(tp.caption))
            .text_color(to_gpui_hsla(if empty { c.ink_muted } else { c.ink }))
            .track_focus(&self.input_focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _e: &MouseDownEvent, w, cx| w.focus(&v.input_focus, cx)),
            )
            .on_key_down(cx.listener(|v, ev: &KeyDownEvent, _w, cx| {
                handle_footer_key(&mut v.state, &ev.keystroke);
                cx.notify();
            }))
            .child(display);

        div()
            .px(px(12.0))
            .py(px(8.0))
            .bg(to_gpui_hsla(c.canvas))
            .border_t_1()
            .border_color(to_gpui_hsla(c.border))
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(seg)
            .child(input)
            .child(
                div()
                    .text_size(px(tp.micro))
                    .text_color(to_gpui_hsla(c.ink_muted))
                    .child("↵ Run · ⌘K Clear"),
            )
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
            .child(self.render_footer(cx))
    }
}

fn row_box(id: impl Into<gpui::ElementId>, bg: RgbaColor, bd: RgbaColor, r: f32) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .rounded(px(r))
        .bg(to_gpui_hsla(bg))
        .border_1()
        .border_color(to_gpui_hsla(bd))
}

fn mono(size: f32, fg: RgbaColor, font_family: SharedString) -> Div {
    div()
        .font_family(font_family)
        .font_features(FontFeatures::disable_ligatures())
        .text_size(px(size))
        .text_color(to_gpui_hsla(fg))
}

type RunKey = (u32, u32, bool, bool, bool);

fn emit_run(s: String, fg: RgbaColor, bg: RgbaColor, (_, _, b, i, u): RunKey) -> Div {
    let mut el = div().bg(to_gpui_hsla(bg)).text_color(to_gpui_hsla(fg));
    if b {
        el = el.font_weight(FontWeight::BOLD);
    }
    if i {
        el = el.italic();
    }
    if u {
        el = el.underline();
    }
    el.child(s)
}

fn render_snapshot_row(
    row_idx: usize,
    cells: &[TerminalCellSnapshot],
    cursor: Option<(usize, usize)>,
    selection: Option<((usize, usize), (usize, usize))>,
    pal: &TerminalPalette,
) -> impl IntoElement {
    let mut row_el = div().flex().flex_row().h(px(18.0)).items_center();
    let mut text = String::new();
    let mut run: Option<(RunKey, RgbaColor, RgbaColor)> = None;
    for (col_idx, cell) in cells.iter().enumerate() {
        let (fg, bg) = if cursor == Some((row_idx, col_idx)) {
            (pal.bg, pal.cursor)
        } else if selection_contains(selection, row_idx, col_idx) {
            (cell.fg, pal.selection)
        } else {
            (cell.fg, cell.bg)
        };
        let key = (
            fg.to_rgba_u32(),
            bg.to_rgba_u32(),
            cell.bold,
            cell.italic,
            cell.underline,
        );
        if run.as_ref().is_some_and(|r| r.0 == key) {
            text.push(cell.ch);
        } else {
            if let Some((pk, pfg, pbg)) = run.replace((key, fg, bg)) {
                row_el = row_el.child(emit_run(std::mem::take(&mut text), pfg, pbg, pk));
            }
            text.push(cell.ch);
        }
    }
    if let Some((pk, pfg, pbg)) = run {
        row_el = row_el.child(emit_run(text, pfg, pbg, pk));
    }
    row_el
}

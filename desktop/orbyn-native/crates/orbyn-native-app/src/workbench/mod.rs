#![forbid(unsafe_code)]
//! Phase 4 pure-GPUI IDE workbench modules (`#3391`).

pub mod code_syntax;
pub mod code_viewer;
pub mod diff_parser;
pub mod diff_viewer;
pub mod explorer;
pub mod explorer_view;
pub mod terminal;
pub(crate) mod terminal_input;
pub mod terminal_palette;
pub mod terminal_pty;
pub mod terminal_view;

#[cfg(test)]
mod tests_explorer_diff;
#[cfg(test)]
mod tests_terminal;

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    AppContext, Context, Div, Entity, FontFeatures, FontWeight, InteractiveElement, IntoElement,
    MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement, Render, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, div, px,
};
pub use orbyn_native_theme::ThemeMode;
use orbyn_native_theme::{RgbaColor, ThemeTokens};
use orbyn_native_ui::{OrbynThemeContext, to_gpui_hsla};
use tokio::sync::mpsc;

use crate::assets::icon_path;

use code_syntax::{JumpTarget, parse_jump_target};
#[cfg(test)]
pub(crate) use code_viewer::read_safe_workspace_file;
use code_viewer::{CodeViewerState, CodeViewerView, resolve_source_or_placeholder};
use diff_viewer::{DiffViewerState, DiffViewerView};
use explorer::ExplorerState;
use explorer_view::ExplorerView;
use terminal::TerminalDockState;
use terminal_view::TerminalDockView;

const DEFAULT_WORKBENCH_HEIGHT_PX: f32 = 720.0;
const EXPLORER_SIDEBAR_WIDTH_PX: f32 = 244.0;

/// Active primary editor/diff pane mode inside the workbench.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkbenchPaneMode {
    #[default]
    Diff,
    Code,
}

/// Pure coordinator state composing explorer, diff, code, and terminal dock models.
pub struct WorkbenchState {
    pub explorer: ExplorerState,
    pub diff_viewer: DiffViewerState,
    pub code_viewer: CodeViewerState,
    pub terminal: TerminalDockState,
    pub pane_mode: WorkbenchPaneMode,
    pub active_file_path: Option<String>,
    pub file_sources: HashMap<String, String>,
    pub composer_draft_selections: Vec<String>,
    pub event_log: Vec<String>,
}

impl Default for WorkbenchState {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkbenchState {
    /// Creates an initialized workbench state with default dock geometry.
    pub fn new() -> Self {
        Self {
            explorer: ExplorerState::default(),
            diff_viewer: DiffViewerState::default(),
            code_viewer: CodeViewerState::default(),
            terminal: TerminalDockState::new(DEFAULT_WORKBENCH_HEIGHT_PX),
            pane_mode: WorkbenchPaneMode::default(),
            active_file_path: None,
            file_sources: HashMap::new(),
            composer_draft_selections: Vec::new(),
            event_log: Vec::new(),
        }
    }

    /// Registers source text for `path` so callback-driven opens and jumps can resolve it.
    pub fn register_file_source(&mut self, path: impl Into<String>, source: impl Into<String>) {
        self.file_sources.insert(path.into(), source.into());
    }

    /// Opens `path` with `source` in the code viewer, syncs explorer/diff selection, and switches to Code mode.
    pub fn open_file(&mut self, path: &str, source: &str) {
        let resolved = resolve_if_needed(&mut self.file_sources, path, source);
        self.explorer.selected_path = Some(path.to_owned());
        self.active_file_path = Some(path.to_owned());
        self.code_viewer.open_source(path, &resolved);
        sync_diff_active_file(&mut self.diff_viewer, path);
        self.pane_mode = WorkbenchPaneMode::Code;
        self.event_log.push(format!("open_file:{path}"));
    }

    /// Parses a `path:line[:col]` spec, opens the file with `source`, and jumps to the target line.
    pub fn open_jump_target(&mut self, spec: &str, source: &str) -> bool {
        let Some(target) = parse_valid_jump(spec, source) else {
            return false;
        };
        self.open_file(&target.path, source);
        self.code_viewer.add_jump_target(target.clone());
        let jumped = self.code_viewer.jump_to(&target);
        if jumped {
            self.event_log.push(format!("jump:{}", target.display()));
        }
        jumped
    }

    /// Switches the primary workbench pane between [`WorkbenchPaneMode::Diff`] and [`WorkbenchPaneMode::Code`].
    pub fn set_pane_mode(&mut self, mode: WorkbenchPaneMode) {
        self.pane_mode = mode;
        self.event_log.push(format!("pane:{mode:?}"));
    }

    /// Appends a non-empty terminal selection snippet to the composer draft queue.
    pub fn push_terminal_selection(&mut self, text: &str) {
        if !text.is_empty() {
            self.composer_draft_selections.push(text.to_owned());
            self.event_log
                .push(format!("terminal_selection:{}", text.len()));
        }
    }
}

enum WorkbenchAction {
    OpenFile(String),
    OpenInEditor(String, Option<u32>),
    StageHunk(String, usize, bool),
    AddSelection(String),
}

/// Root GPUI workbench view composing Explorer, Diff/Code pane switch, and Terminal dock.
pub struct WorkbenchView {
    pub pane_mode: WorkbenchPaneMode,
    pub active_file_path: Option<String>,
    pub file_sources: HashMap<String, String>,
    pub composer_draft_selections: Vec<String>,
    pub event_log: Vec<String>,
    pub explorer: Entity<ExplorerView>,
    pub diff_viewer: Entity<DiffViewerView>,
    pub code_viewer: Entity<CodeViewerView>,
    pub terminal: Entity<TerminalDockView>,
    mono_font_family: SharedString,
}

impl WorkbenchView {
    /// Builds child GPUI view entities from `state` and wires child action callbacks.
    pub fn new(mut state: WorkbenchState, cx: &mut Context<Self>) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<WorkbenchAction>();
        wire_callbacks(&mut state, tx);
        if state.terminal.adapter.is_none() {
            state.terminal.attach_default_pty();
        }
        cx.spawn(async move |this, cx| {
            while let Some(action) = rx.recv().await {
                if this
                    .update(cx, |v, cx| {
                        v.apply_action(action, cx);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let mono_font_family =
            crate::shell::resolve_mono_font_family(&cx.text_system().all_font_names());
        Self {
            pane_mode: state.pane_mode,
            active_file_path: state.active_file_path,
            file_sources: state.file_sources,
            composer_draft_selections: state.composer_draft_selections,
            event_log: state.event_log,
            explorer: cx.new(|cx| ExplorerView::new(state.explorer, cx)),
            diff_viewer: cx.new(|_| DiffViewerView::new(state.diff_viewer).with_show_path(false)),
            code_viewer: cx
                .new(|_| CodeViewerView::new(state.code_viewer).with_embedded_header(false)),
            terminal: cx.new(|cx| TerminalDockView::new(state.terminal, cx)),
            mono_font_family,
        }
    }

    /// Registers source text for `path` on the view for callback-driven opens and jumps.
    pub fn register_file_source(&mut self, path: impl Into<String>, source: impl Into<String>) {
        self.file_sources.insert(path.into(), source.into());
    }

    fn apply_action(&mut self, action: WorkbenchAction, cx: &mut Context<Self>) {
        match action {
            WorkbenchAction::OpenFile(path) => self.open_file(&path, "", cx),
            WorkbenchAction::OpenInEditor(path, line) => {
                self.open_file(&path, "", cx);
                let count = self.code_viewer.read(cx).state.lines.len();
                if let Some(ln) = line.filter(|&n| n > 0 && (n as usize) <= count) {
                    self.jump_in_code_viewer(
                        JumpTarget {
                            path,
                            line: ln,
                            column: None,
                        },
                        cx,
                    );
                }
            }
            WorkbenchAction::StageHunk(path, id, staged) => {
                self.event_log
                    .push(format!("stage_hunk:{path}:{id}:{staged}"));
            }
            WorkbenchAction::AddSelection(text) => self.push_terminal_selection(&text),
        }
    }

    fn jump_in_code_viewer(&mut self, target: JumpTarget, cx: &mut Context<Self>) -> bool {
        let jumped = self.code_viewer.update(cx, |view, cx| {
            view.state.add_jump_target(target.clone());
            let ok = view.jump_and_scroll(&target);
            if ok {
                cx.notify();
            }
            ok
        });
        if jumped {
            self.event_log.push(format!("jump:{}", target.display()));
            cx.notify();
        }
        jumped
    }

    /// Switches the displayed main pane mode.
    pub fn set_pane_mode(&mut self, mode: WorkbenchPaneMode) {
        self.pane_mode = mode;
        self.event_log.push(format!("pane:{mode:?}"));
    }

    /// Opens `path` with `source` in the child code viewer and syncs explorer/diff entities.
    pub fn open_file(&mut self, path: &str, source: &str, cx: &mut Context<Self>) {
        let resolved = resolve_if_needed(&mut self.file_sources, path, source);
        self.active_file_path = Some(path.to_owned());
        self.pane_mode = WorkbenchPaneMode::Code;
        self.explorer.update(cx, |v, cx| {
            v.state_mut().selected_path = Some(path.to_owned());
            cx.notify();
        });
        self.code_viewer.update(cx, |v, cx| {
            v.state.open_source(path, &resolved);
            cx.notify();
        });
        self.diff_viewer.update(cx, |v, cx| {
            if sync_diff_active_file(&mut v.state, path) {
                cx.notify();
            }
        });
        self.event_log.push(format!("open_file:{path}"));
        cx.notify();
    }

    /// Parses a `path:line[:col]` spec, opens `source`, and jumps inside [`CodeViewerView`].
    pub fn open_jump_target(&mut self, spec: &str, source: &str, cx: &mut Context<Self>) -> bool {
        let Some(target) = parse_valid_jump(spec, source) else {
            return false;
        };
        self.open_file(&target.path, source, cx);
        self.jump_in_code_viewer(target, cx)
    }

    /// Appends a non-empty terminal selection to the draft composer selections list.
    pub fn push_terminal_selection(&mut self, text: &str) {
        if !text.is_empty() {
            self.composer_draft_selections.push(text.to_owned());
            self.event_log
                .push(format!("terminal_selection:{}", text.len()));
        }
    }

    fn end_terminal_drag(&mut self, cx: &mut Context<Self>) {
        if self.terminal.read(cx).state.splitter.dragging {
            self.terminal.update(cx, |term, cx| {
                term.state.splitter.end_drag();
                cx.notify();
            });
        }
    }

    fn render_mode_strip(&self, t: &ThemeTokens, term_on: bool, cx: &mut Context<Self>) -> Div {
        let c = t.colors;
        let label = self
            .active_file_path
            .clone()
            .unwrap_or_else(|| "Workbench".into());
        let mut switch = div()
            .p(px(2.0))
            .rounded(px(t.radii.pill))
            .bg(to_gpui_hsla(c.hover))
            .flex()
            .items_center()
            .gap(px(2.0));
        for (id, text, mode) in [
            ("workbench-mode-diff", "Diff", WorkbenchPaneMode::Diff),
            ("workbench-mode-code", "Code", WorkbenchPaneMode::Code),
        ] {
            switch = switch.child(
                mode_chip(id, text, None, self.pane_mode == mode, t).on_click(cx.listener(
                    move |v, _, _, cx| {
                        v.set_pane_mode(mode);
                        cx.notify();
                    },
                )),
            );
        }
        let term_btn = mode_chip(
            "workbench-toggle-terminal",
            "Terminal",
            Some("terminal"),
            term_on,
            t,
        )
        .px(px(10.0))
        .py(px(4.0))
        .bg(to_gpui_hsla(if term_on { c.active } else { c.hover }))
        .on_click(cx.listener(|v, _, _, cx| {
            v.terminal.update(cx, |t, cx| {
                t.state.visible = !t.state.visible;
                cx.notify();
            });
            cx.notify();
        }));
        let mut right = div().flex().items_center().gap(px(8.0)).child(switch);
        if !self.composer_draft_selections.is_empty() {
            right = right.child(
                div()
                    .px(px(8.0))
                    .py(px(2.0))
                    .rounded(px(t.radii.pill))
                    .bg(to_gpui_hsla(c.hover))
                    .text_size(px(t.typography.micro))
                    .text_color(to_gpui_hsla(c.ink_muted))
                    .child(format!("{} sel", self.composer_draft_selections.len())),
            );
        }
        div()
            .h(px(38.0))
            .w_full()
            .px(px(14.0))
            .bg(to_gpui_hsla(c.surface))
            .border_b_1()
            .border_color(to_gpui_hsla(c.border))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_family(self.mono_font_family.clone())
                    .font_features(FontFeatures::disable_ligatures())
                    .text_size(px(t.typography.caption))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(to_gpui_hsla(c.ink))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(label),
            )
            .child(right.child(term_btn))
    }
}

impl Render for WorkbenchView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = OrbynThemeContext::read(cx).tokens;
        let (term_visible, term_max) = {
            let t = &self.terminal.read(cx).state;
            (t.visible, t.visible && t.maximized)
        };
        let mut root = div()
            .id("workbench-root")
            .size_full()
            .bg(to_gpui_hsla(tokens.colors.canvas))
            .flex()
            .flex_col()
            .on_mouse_move(cx.listener(|v, ev: &MouseMoveEvent, _, cx| {
                if v.terminal.read(cx).state.splitter.dragging {
                    let y = f32::from(ev.position.y);
                    v.terminal.update(cx, |t, cx| {
                        t.state.splitter.drag_to(y);
                        cx.notify();
                    });
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, _: &MouseUpEvent, _, cx| v.end_terminal_drag(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|v, _: &MouseUpEvent, _, cx| v.end_terminal_drag(cx)),
            )
            .child(self.render_mode_strip(&tokens, term_visible, cx));
        if !term_max {
            let pane = match self.pane_mode {
                WorkbenchPaneMode::Diff => self.diff_viewer.clone().into_any_element(),
                WorkbenchPaneMode::Code => self.code_viewer.clone().into_any_element(),
            };
            root = root.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_row()
                    .child(
                        div()
                            .w(px(EXPLORER_SIDEBAR_WIDTH_PX))
                            .h_full()
                            .child(self.explorer.clone()),
                    )
                    .child(div().flex_1().min_w_0().h_full().child(pane)),
            );
        }
        root.child(self.terminal.clone())
    }
}

fn resolve_if_needed(sources: &mut HashMap<String, String>, path: &str, source: &str) -> String {
    let (resolved, cache) = if source.is_empty() {
        resolve_source_or_placeholder(sources, path)
    } else {
        (source.to_owned(), true)
    };
    if cache && !resolved.is_empty() {
        sources.insert(path.to_owned(), resolved.clone());
    }
    resolved
}

fn sync_diff_active_file(diff: &mut DiffViewerState, path: &str) -> bool {
    if let Some(i) = diff.files.iter().position(|f| f.display_path() == path) {
        diff.set_active_file(i);
        return true;
    }
    false
}

fn parse_valid_jump(spec: &str, source: &str) -> Option<JumpTarget> {
    parse_jump_target(spec).filter(|t| t.line > 0 && (t.line as usize) <= source.lines().count())
}

type StrCallback = Arc<dyn Fn(&str) + Send + Sync>;

fn wire_callbacks(state: &mut WorkbenchState, tx: mpsc::UnboundedSender<WorkbenchAction>) {
    let wrap = |prev: Option<StrCallback>,
                tx: mpsc::UnboundedSender<WorkbenchAction>,
                make: fn(&str) -> WorkbenchAction|
     -> StrCallback {
        Arc::new(move |value| {
            if let Some(cb) = &prev {
                cb(value);
            }
            let _ = tx.send(make(value));
        })
    };
    state.explorer.on_open_file = Some(wrap(state.explorer.on_open_file.take(), tx.clone(), |s| {
        WorkbenchAction::OpenFile(s.to_owned())
    }));
    let (prev_e, tx_e) = (state.diff_viewer.on_open_in_editor.take(), tx.clone());
    state.diff_viewer.on_open_in_editor = Some(Arc::new(move |p, ln| {
        if let Some(cb) = &prev_e {
            cb(p, ln);
        }
        let _ = tx_e.send(WorkbenchAction::OpenInEditor(p.to_owned(), ln));
    }));
    let (prev_s, tx_s) = (state.diff_viewer.on_stage_hunk.take(), tx.clone());
    state.diff_viewer.on_stage_hunk = Some(Arc::new(move |p, id, st| {
        if let Some(cb) = &prev_s {
            cb(p, id, st);
        }
        let _ = tx_s.send(WorkbenchAction::StageHunk(p.to_owned(), id, st));
    }));
    state.terminal.on_add_selection = Some(wrap(state.terminal.on_add_selection.take(), tx, |s| {
        WorkbenchAction::AddSelection(s.to_owned())
    }));
}

fn mode_chip(
    id: &'static str,
    label: &'static str,
    icon: Option<&'static str>,
    active: bool,
    t: &ThemeTokens,
) -> Stateful<Div> {
    let c = t.colors;
    let (bg, fg, weight) = if active {
        (c.elevated, c.ink, FontWeight::MEDIUM)
    } else {
        (
            RgbaColor::from_hex_alpha(0, 0.0),
            c.ink_muted,
            FontWeight::NORMAL,
        )
    };
    let hover_bg = if active { bg } else { c.hover };
    let mut el = div()
        .id(SharedString::from(id))
        .px(px(10.0))
        .py(px(3.0))
        .rounded(px(t.radii.pill))
        .bg(to_gpui_hsla(bg))
        .flex()
        .items_center()
        .gap(px(5.0))
        .text_size(px(t.typography.caption))
        .font_weight(weight)
        .text_color(to_gpui_hsla(fg))
        .cursor_pointer()
        .hover(move |s| s.bg(to_gpui_hsla(hover_bg)).text_color(to_gpui_hsla(c.ink)));
    if let Some(name) = icon {
        el = el.child(
            gpui::svg()
                .path(icon_path(name))
                .size(px(13.0))
                .flex_shrink_0()
                .text_color(to_gpui_hsla(fg)),
        );
    }
    el.child(label)
}

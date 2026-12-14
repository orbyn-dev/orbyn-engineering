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
use orbyn_native_theme::ThemeTokens;
use orbyn_native_ui::{OrbynThemeContext, to_gpui_hsla};
use tokio::sync::mpsc;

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
        let (resolved, cache) = if source.is_empty() {
            resolve_source_or_placeholder(&self.file_sources, path)
        } else {
            (source.to_owned(), true)
        };
        if cache && !resolved.is_empty() {
            self.file_sources.insert(path.to_owned(), resolved.clone());
        }
        self.explorer.selected_path = Some(path.to_owned());
        self.active_file_path = Some(path.to_owned());
        self.code_viewer.open_source(path, &resolved);
        let pos = self
            .diff_viewer
            .files
            .iter()
            .position(|f| f.display_path() == path);
        if let Some(i) = pos {
            self.diff_viewer.set_active_file(i);
        }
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
}

impl WorkbenchView {
    /// Builds child GPUI view entities from `state` and wires child action callbacks.
    pub fn new(mut state: WorkbenchState, cx: &mut Context<Self>) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<WorkbenchAction>();
        let prev_open = state.explorer.on_open_file.take();
        state.explorer.on_open_file = Some(wrap_str_cb(prev_open, tx.clone(), |s| {
            WorkbenchAction::OpenFile(s.to_owned())
        }));
        let prev_editor = state.diff_viewer.on_open_in_editor.take();
        let tx_editor = tx.clone();
        state.diff_viewer.on_open_in_editor = Some(Arc::new(move |path, line| {
            if let Some(cb) = &prev_editor {
                cb(path, line);
            }
            let _ = tx_editor.send(WorkbenchAction::OpenInEditor(path.to_owned(), line));
        }));
        let prev_stage = state.diff_viewer.on_stage_hunk.take();
        let tx_stage = tx.clone();
        state.diff_viewer.on_stage_hunk = Some(Arc::new(move |path, id, staged| {
            if let Some(cb) = &prev_stage {
                cb(path, id, staged);
            }
            let _ = tx_stage.send(WorkbenchAction::StageHunk(path.to_owned(), id, staged));
        }));
        let prev_sel = state.terminal.on_add_selection.take();
        state.terminal.on_add_selection = Some(wrap_str_cb(prev_sel, tx, |s| {
            WorkbenchAction::AddSelection(s.to_owned())
        }));
        if state.terminal.adapter.is_none() {
            state.terminal.attach_default_pty();
        }
        cx.spawn(async move |this, cx| {
            while let Some(action) = rx.recv().await {
                let ok = this.update(cx, |view, cx| {
                    view.apply_action(action, cx);
                    cx.notify();
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            pane_mode: state.pane_mode,
            active_file_path: state.active_file_path,
            file_sources: state.file_sources,
            composer_draft_selections: state.composer_draft_selections,
            event_log: state.event_log,
            explorer: cx.new(|cx| ExplorerView::new(state.explorer, cx)),
            diff_viewer: cx.new(|_| DiffViewerView::new(state.diff_viewer)),
            code_viewer: cx.new(|_| CodeViewerView::new(state.code_viewer)),
            terminal: cx.new(|cx| TerminalDockView::new(state.terminal, cx)),
        }
    }

    /// Registers source text for `path` on the view for callback-driven opens and jumps.
    pub fn register_file_source(&mut self, path: impl Into<String>, source: impl Into<String>) {
        self.file_sources.insert(path.into(), source.into());
    }

    fn apply_action(&mut self, action: WorkbenchAction, cx: &mut Context<Self>) {
        match action {
            WorkbenchAction::OpenFile(path) => {
                let (source, cache) = resolve_source_or_placeholder(&self.file_sources, &path);
                self.open_file_resolved(&path, &source, cache, cx);
            }
            WorkbenchAction::OpenInEditor(path, line) => {
                let (source, cache) = resolve_source_or_placeholder(&self.file_sources, &path);
                self.open_file_resolved(&path, &source, cache, cx);
                if let Some(ln) = line.filter(|&n| n > 0 && (n as usize) <= source.lines().count())
                {
                    let target = JumpTarget {
                        path,
                        line: ln,
                        column: None,
                    };
                    self.jump_in_code_viewer(target, cx);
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
        let (resolved, cache) = if source.is_empty() {
            resolve_source_or_placeholder(&self.file_sources, path)
        } else {
            (source.to_owned(), true)
        };
        self.open_file_resolved(path, &resolved, cache, cx);
    }

    fn open_file_resolved(
        &mut self,
        path: &str,
        source: &str,
        cache: bool,
        cx: &mut Context<Self>,
    ) {
        if cache && !source.is_empty() {
            self.file_sources.insert(path.to_owned(), source.to_owned());
        }
        self.active_file_path = Some(path.to_owned());
        self.pane_mode = WorkbenchPaneMode::Code;
        self.explorer.update(cx, |view, cx| {
            view.state_mut().selected_path = Some(path.to_owned());
            cx.notify();
        });
        self.code_viewer.update(cx, |view, cx| {
            view.state.open_source(path, source);
            cx.notify();
        });
        self.diff_viewer.update(cx, |view, cx| {
            let pos = view
                .state
                .files
                .iter()
                .position(|f| f.display_path() == path);
            if let Some(i) = pos {
                view.state.set_active_file(i);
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

    fn render_mode_strip(
        &self,
        tokens: &ThemeTokens,
        term_on: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = tokens.colors;
        let label = self
            .active_file_path
            .clone()
            .unwrap_or_else(|| "Workbench".into());
        let mut switch = div()
            .p(px(2.0))
            .rounded(px(tokens.radii.sm))
            .bg(to_gpui_hsla(c.elevated))
            .border_1()
            .border_color(to_gpui_hsla(c.border_strong))
            .flex()
            .items_center()
            .gap(px(2.0));
        for (id, text, mode) in [
            ("workbench-mode-diff", "Diff", WorkbenchPaneMode::Diff),
            ("workbench-mode-code", "Code", WorkbenchPaneMode::Code),
        ] {
            switch = switch.child(
                mode_chip(id, text, self.pane_mode == mode, tokens).on_click(cx.listener(
                    move |v, _, _, cx| {
                        v.set_pane_mode(mode);
                        cx.notify();
                    },
                )),
            );
        }
        let term_btn = mode_chip("workbench-toggle-terminal", "Terminal", term_on, tokens)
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
                    .rounded(px(tokens.radii.pill))
                    .bg(to_gpui_hsla(c.elevated))
                    .border_1()
                    .border_color(to_gpui_hsla(c.border))
                    .text_size(px(tokens.typography.micro))
                    .text_color(to_gpui_hsla(c.ink_muted))
                    .child(format!("{} sel", self.composer_draft_selections.len())),
            );
        }
        div()
            .h(px(36.0))
            .w_full()
            .px(px(12.0))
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
                    .font_family(tokens.typography.mono_font)
                    .font_features(FontFeatures::disable_ligatures())
                    .text_size(px(tokens.typography.caption))
                    .text_color(to_gpui_hsla(c.ink))
                    .whitespace_nowrap()
                    .overflow_hidden()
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
            let sidebar = div()
                .w(px(EXPLORER_SIDEBAR_WIDTH_PX))
                .h_full()
                .child(self.explorer.clone());
            let main = div().flex_1().min_w_0().h_full().child(pane);
            root = root.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_row()
                    .child(sidebar)
                    .child(main),
            );
        }
        root.child(self.terminal.clone())
    }
}

fn parse_valid_jump(spec: &str, source: &str) -> Option<JumpTarget> {
    parse_jump_target(spec).filter(|t| t.line > 0 && (t.line as usize) <= source.lines().count())
}

type StrCallback = Arc<dyn Fn(&str) + Send + Sync>;

fn wrap_str_cb(
    prev: Option<StrCallback>,
    tx: mpsc::UnboundedSender<WorkbenchAction>,
    make: fn(&str) -> WorkbenchAction,
) -> StrCallback {
    Arc::new(move |value| {
        if let Some(cb) = &prev {
            cb(value);
        }
        let _ = tx.send(make(value));
    })
}

fn mode_chip(
    id: &'static str,
    label: &'static str,
    active: bool,
    tokens: &ThemeTokens,
) -> Stateful<Div> {
    let c = tokens.colors;
    let (bg, fg, weight) = if active {
        (c.active, c.ink, FontWeight::MEDIUM)
    } else {
        (c.surface, c.ink_muted, FontWeight::NORMAL)
    };
    div()
        .id(SharedString::from(id))
        .px(px(10.0))
        .py(px(3.0))
        .rounded(px(tokens.radii.xs))
        .bg(to_gpui_hsla(bg))
        .text_size(px(tokens.typography.caption))
        .font_weight(weight)
        .text_color(to_gpui_hsla(fg))
        .cursor_pointer()
        .child(label)
}

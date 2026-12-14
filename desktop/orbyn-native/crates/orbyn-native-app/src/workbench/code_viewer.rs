//! Phase 4 GPU Code Viewer state and GPUI view (`#3391`).

use std::collections::HashMap;
use std::io::Read;
use std::ops::Range;
use std::path::{Component, Path};
use std::sync::Arc;

use gpui::{
    Context, Div, Font, FontFeatures, InteractiveElement, IntoElement, ParentElement, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, StyledText, TextRun, Window,
    div, px,
};
use orbyn_native_theme::{RgbaColor, ThemeColors, ThemeTokens};
use orbyn_native_ui::{OrbynThemeContext, to_gpui_hsla};

pub use super::code_syntax::*;

pub type JumpCallback = Arc<dyn Fn(&JumpTarget) + Send + Sync>;

/// State backing [`CodeViewerView`] with jump navigation and virtualized line range math.
pub struct CodeViewerState {
    pub file_path: String,
    pub language: CodeLanguage,
    pub lines: Vec<String>,
    pub highlighted_line: Option<u32>,
    pub scroll_top_px: f32,
    pub viewport_height_px: f32,
    pub row_height_px: f32,
    pub jump_targets: Vec<JumpTarget>,
    pub on_jump: Option<JumpCallback>,
}

impl Default for CodeViewerState {
    fn default() -> Self {
        Self {
            file_path: String::new(),
            language: CodeLanguage::PlainText,
            lines: Vec::new(),
            highlighted_line: None,
            scroll_top_px: 0.0,
            viewport_height_px: 400.0,
            row_height_px: 20.0,
            jump_targets: Vec::new(),
            on_jump: None,
        }
    }
}

impl CodeViewerState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn open_source(&mut self, path: impl Into<String>, source: &str) {
        self.file_path = path.into();
        self.language = CodeLanguage::from_path(&self.file_path);
        self.lines = if source.is_empty() {
            Vec::new()
        } else {
            source
                .lines()
                .map(|l| l.strip_suffix('\r').unwrap_or(l).to_owned())
                .collect()
        };
        self.highlighted_line = None;
        self.scroll_top_px = 0.0;
    }

    pub fn add_jump_target(&mut self, target: JumpTarget) {
        if !self.jump_targets.contains(&target) {
            self.jump_targets.push(target);
        }
    }

    pub fn jump_to(&mut self, target: &JumpTarget) -> bool {
        if target.line == 0 {
            return false;
        }
        let same_file = self.file_path.is_empty() || target.path == self.file_path;
        if !same_file {
            if let Some(cb) = &self.on_jump {
                cb(target);
                return true;
            }
            return false;
        }
        if (target.line as usize) > self.lines.len() {
            return false;
        }
        self.highlighted_line = Some(target.line);
        if self.row_height_px > 0.0 {
            let target_y = (target.line.saturating_sub(1) as f32) * self.row_height_px;
            let centered =
                (target_y - (self.viewport_height_px - self.row_height_px).max(0.0) * 0.5).max(0.0);
            let max_scroll =
                ((self.lines.len() as f32) * self.row_height_px - self.viewport_height_px).max(0.0);
            self.scroll_top_px = centered.min(max_scroll);
        }
        if let Some(cb) = &self.on_jump {
            cb(target);
        }
        true
    }

    pub fn jump_to_spec(&mut self, spec: &str) -> Option<JumpTarget> {
        let target = parse_jump_target(spec)?;
        self.jump_to(&target).then_some(target)
    }

    pub fn visible_line_range(&self) -> Range<usize> {
        if self.lines.is_empty() || self.row_height_px <= 0.0 || self.viewport_height_px <= 0.0 {
            return 0..0;
        }
        let top = self.scroll_top_px.max(0.0);
        let start = (top / self.row_height_px).floor() as usize;
        let end = ((top + self.viewport_height_px) / self.row_height_px).ceil() as usize;
        let len = self.lines.len();
        start.min(len)..end.min(len)
    }
}

/// GPUI view rendering syntax-highlighted source code and line gutter.
pub struct CodeViewerView {
    pub state: CodeViewerState,
    pub show_header: bool,
    scroll_handle: ScrollHandle,
    pending_scroll_line: Option<usize>,
    mono_font_family: Option<SharedString>,
}

impl Default for CodeViewerView {
    fn default() -> Self {
        Self::new(CodeViewerState::default())
    }
}

impl CodeViewerView {
    pub fn new(state: CodeViewerState) -> Self {
        Self {
            state,
            show_header: true,
            scroll_handle: ScrollHandle::new(),
            pending_scroll_line: None,
            mono_font_family: None,
        }
    }

    /// Shows or hides the standalone file-path header when embedded inside [`super::WorkbenchView`].
    pub fn with_embedded_header(mut self, show: bool) -> Self {
        self.show_header = show;
        self
    }

    pub fn jump_and_scroll(&mut self, target: &JumpTarget) -> bool {
        let jumped = self.state.jump_to(target);
        if jumped {
            self.pending_scroll_line = Some(target.line.saturating_sub(1) as usize);
        }
        jumped
    }

    fn render_header(&self, tokens: &ThemeTokens, mono_family: &SharedString) -> Div {
        let c = tokens.colors;
        let path = if self.state.file_path.is_empty() {
            "No file open".to_owned()
        } else {
            self.state.file_path.clone()
        };
        div()
            .h(px(38.0))
            .w_full()
            .px(px(14.0))
            .bg(to_gpui_hsla(c.surface))
            .border_b_1()
            .border_color(to_gpui_hsla(c.border))
            .flex()
            .items_center()
            .child(
                mono_box(mono_family.clone())
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(tokens.typography.meta))
                    .text_color(to_gpui_hsla(c.ink))
                    .child(path),
            )
    }
}

impl Render for CodeViewerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = OrbynThemeContext::read(cx).tokens;
        let c = tokens.colors;
        if let Some(idx) = self.pending_scroll_line.take() {
            self.scroll_handle.scroll_to_item(idx);
        }
        let mono_family = self
            .mono_font_family
            .get_or_insert_with(|| {
                crate::shell::resolve_mono_font_family(&cx.text_system().all_font_names())
            })
            .clone();
        let mono_font = Font {
            family: mono_family.clone(),
            features: FontFeatures::disable_ligatures(),
            ..Default::default()
        };
        let mut list = div()
            .id("code-viewer-scroll")
            .flex_1()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll_handle)
            .py(px(6.0))
            .flex()
            .flex_col();

        for (idx, line) in self.state.lines.iter().enumerate() {
            let line_no = (idx + 1) as u32;
            let active = self.state.highlighted_line == Some(line_no);
            let row_bg = if active {
                RgbaColor {
                    a: 0.12,
                    ..c.accent
                }
            } else {
                RgbaColor::from_hex_alpha(0, 0.0)
            };
            let hover_bg = if active { row_bg } else { c.hover };
            let target_path = self.state.file_path.clone();
            let content_el: gpui::AnyElement = if line.is_empty() {
                div().child(" ").into_any_element()
            } else {
                let runs = highlight_line(self.state.language, line)
                    .into_iter()
                    .map(|span| TextRun {
                        len: span.text.len(),
                        font: mono_font.clone(),
                        color: to_gpui_hsla(token_color(span.kind, &c)),
                        ..Default::default()
                    })
                    .collect();
                StyledText::new(line.clone())
                    .with_runs(runs)
                    .into_any_element()
            };
            list = list.child(
                mono_box(mono_family.clone())
                    .w_full()
                    .min_h(px(self.state.row_height_px.max(20.0)))
                    .px(px(12.0))
                    .bg(to_gpui_hsla(row_bg))
                    .hover(move |s| s.bg(to_gpui_hsla(hover_bg)))
                    .text_size(px(tokens.typography.caption))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("code-ln-{line_no}")))
                            .w(px(40.0))
                            .flex_shrink_0()
                            .text_right()
                            .text_color(to_gpui_hsla(if active { c.ink } else { c.ink_muted }))
                            .cursor_pointer()
                            .on_click(cx.listener(move |view, _ev, _win, cx| {
                                view.state.jump_to(&JumpTarget {
                                    path: target_path.clone(),
                                    line: line_no,
                                    column: None,
                                });
                                cx.notify();
                            }))
                            .child(line_no.to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(content_el),
                    ),
            );
        }

        let mut root = div()
            .size_full()
            .bg(to_gpui_hsla(c.canvas))
            .flex()
            .flex_col();
        if self.show_header {
            root = root.child(self.render_header(&tokens, &mono_family));
        }
        root.child(list)
    }
}

fn mono_box(mono_family: SharedString) -> Div {
    div()
        .font_family(mono_family)
        .font_features(FontFeatures::disable_ligatures())
}

fn token_color(kind: SyntaxTokenKind, c: &ThemeColors) -> RgbaColor {
    match kind {
        SyntaxTokenKind::Plain => c.ink,
        SyntaxTokenKind::Keyword => c.bot.research,
        SyntaxTokenKind::StringLiteral => c.success,
        SyntaxTokenKind::Comment => c.ink_muted,
        SyntaxTokenKind::Number => c.warning,
        SyntaxTokenKind::TypeOrMacro => c.bot.build,
        SyntaxTokenKind::Punctuation => c.ink_muted,
    }
}

const MAX_WORKSPACE_FILE_BYTES: usize = 256 * 1024;

pub(crate) fn resolve_source_or_placeholder(
    file_sources: &HashMap<String, String>,
    path: &str,
) -> (String, bool) {
    if let Some(src) = file_sources.get(path).filter(|s| !s.is_empty()) {
        return (src.clone(), true);
    }
    if let Some(disk_src) = read_safe_workspace_file(path) {
        return (disk_src, true);
    }
    let placeholder = format!(
        "// Source preview unavailable for `{path}`\n// No in-memory buffer or readable workspace file was found.\n"
    );
    (placeholder, false)
}

pub(crate) fn read_safe_workspace_file(path: &str) -> Option<String> {
    if path.is_empty() || path.contains('\0') {
        return None;
    }
    let rel = Path::new(path);
    if rel.is_absolute()
        || rel.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return None;
    }
    let cwd = std::env::current_dir().ok()?.canonicalize().ok()?;
    let candidate = cwd.join(rel).canonicalize().ok()?;
    if !candidate.starts_with(&cwd) {
        return None;
    }
    let meta = std::fs::metadata(&candidate).ok()?;
    if !meta.is_file() || meta.len() > MAX_WORKSPACE_FILE_BYTES as u64 {
        return None;
    }
    let file = std::fs::File::open(&candidate).ok()?;
    let mut buf = Vec::with_capacity(meta.len() as usize);
    file.take((MAX_WORKSPACE_FILE_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() > MAX_WORKSPACE_FILE_BYTES {
        return None;
    }
    String::from_utf8(buf).ok()
}

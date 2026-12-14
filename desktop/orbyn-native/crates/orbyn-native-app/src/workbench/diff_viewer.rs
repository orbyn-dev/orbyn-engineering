//! Phase 4 GPU Diff Viewer state and GPUI view (`#3391`).

use std::sync::Arc;

use gpui::{
    ClickEvent, Context, Div, FontFeatures, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Render, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement,
    Styled, Window, div, px,
};
use orbyn_native_theme::{RgbaColor, ThemeColors, ThemeTokens};
use orbyn_native_ui::{ButtonSize, ButtonVariant, OrbynButton, OrbynThemeContext, to_gpui_hsla};

use crate::workbench::diff_parser::{
    DiffGranularity, DiffHunk, DiffLine, DiffLineKind, DiffViewMode, ParsedFileDiff, SemanticGroup,
    build_split_rows, group_hunks_semantically, parse_unified_diff,
};

pub type StageHunkCallback = Arc<dyn Fn(&str, usize, bool) + Send + Sync>;
pub type OpenInEditorCallback = Arc<dyn Fn(&str, Option<u32>) + Send + Sync>;

/// State backing the GPU Diff Viewer across Unified/Split and Line/Semantic modes.
#[derive(Default)]
pub struct DiffViewerState {
    pub files: Vec<ParsedFileDiff>,
    pub active_file_index: usize,
    pub view_mode: DiffViewMode,
    pub granularity: DiffGranularity,
    pub on_stage_hunk: Option<StageHunkCallback>,
    pub on_open_in_editor: Option<OpenInEditorCallback>,
}

impl DiffViewerState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_diff_text(&mut self, diff: &str) {
        self.set_files(parse_unified_diff(diff));
    }

    pub fn set_files(&mut self, files: Vec<ParsedFileDiff>) {
        self.files = files;
        self.active_file_index = 0;
    }

    pub fn active_file(&self) -> Option<&ParsedFileDiff> {
        self.files.get(self.active_file_index)
    }

    pub fn set_active_file(&mut self, index: usize) {
        if index < self.files.len() {
            self.active_file_index = index;
        }
    }

    pub fn set_view_mode(&mut self, mode: DiffViewMode) {
        self.view_mode = mode;
    }

    pub fn set_granularity(&mut self, granularity: DiffGranularity) {
        self.granularity = granularity;
    }

    pub fn toggle_stage_hunk(&mut self, hunk_id: usize) -> Option<bool> {
        let file = self.files.get_mut(self.active_file_index)?;
        let path = file.display_path().to_owned();
        let hunk = file.hunks.iter_mut().find(|h| h.id == hunk_id)?;
        hunk.staged = !hunk.staged;
        let new_staged = hunk.staged;
        if let Some(cb) = &self.on_stage_hunk {
            cb(&path, hunk_id, new_staged);
        }
        Some(new_staged)
    }

    pub fn open_active_in_editor(&self, line: Option<u32>) {
        if let (Some(file), Some(cb)) = (self.active_file(), &self.on_open_in_editor) {
            cb(file.display_path(), line);
        }
    }
}

/// GPUI view rendering unified or split diffs with hunk staging and semantic grouping.
pub struct DiffViewerView {
    pub state: DiffViewerState,
    pub show_header: bool,
    pub show_path: bool,
    scroll_handle: ScrollHandle,
    mono_font_family: Option<SharedString>,
}

impl Default for DiffViewerView {
    fn default() -> Self {
        Self::new(DiffViewerState::default())
    }
}

#[derive(Clone, Copy)]
struct StyleCtx<'a> {
    t: &'a ThemeTokens,
    mono: &'a SharedString,
}

impl DiffViewerView {
    pub fn new(state: DiffViewerState) -> Self {
        Self {
            state,
            show_header: true,
            show_path: true,
            scroll_handle: ScrollHandle::new(),
            mono_font_family: None,
        }
    }

    pub fn from_diff(diff: &str) -> Self {
        let mut state = DiffViewerState::new();
        state.set_diff_text(diff);
        Self::new(state)
    }

    /// Shows or hides the diff toolbar header.
    pub fn with_show_header(mut self, show: bool) -> Self {
        self.show_header = show;
        self
    }

    /// Shows or hides the file path inside the diff toolbar (hidden when embedded in Workbench).
    pub fn with_show_path(mut self, show: bool) -> Self {
        self.show_path = show;
        self
    }

    fn render_header(&self, s: StyleCtx<'_>, cx: &mut Context<Self>) -> Div {
        let c = s.t.colors;
        let active = self.state.active_file();
        let path = active
            .map(|f| f.display_path().to_owned())
            .unwrap_or_else(|| "No diff selected".to_owned());
        let (adds, dels) = active.map(|f| (f.additions, f.deletions)).unwrap_or((0, 0));
        let open_view = cx.entity();
        let open_btn = OrbynButton::new("diff-open-in-editor", "Open in editor")
            .variant(ButtonVariant::Secondary)
            .size(ButtonSize::Sm)
            .on_click(move |_, _, cx| {
                open_view.update(cx, |v, cx| {
                    v.state.open_active_in_editor(None);
                    cx.notify();
                })
            });
        let mut bar = surface_bar(s.t, 10.0).h(px(40.0)).px(px(14.0));
        if self.show_path {
            bar = bar.child(trunc_caption(s, c.ink, path).text_size(px(s.t.typography.meta)));
        }
        bar.child(render_delta_pill(adds, dels, s)).child(
            row_box(8.0)
                .ml_auto()
                .child(self.render_toggle(true, s.t, cx))
                .child(self.render_toggle(false, s.t, cx))
                .child(open_btn),
        )
    }

    fn render_toggle(&self, is_mode: bool, t: &ThemeTokens, cx: &mut Context<Self>) -> Div {
        let c = t.colors;
        let (prefix, l_lbl, r_lbl, l_on) = if is_mode {
            (
                "diff-mode",
                "Unified",
                "Split",
                self.state.view_mode == DiffViewMode::Unified,
            )
        } else {
            (
                "diff-gran",
                "Line",
                "Semantic",
                self.state.granularity == DiffGranularity::Line,
            )
        };
        let mut shell = div()
            .h(px(26.0))
            .p(px(2.0))
            .rounded(px(t.radii.pill))
            .bg(to_gpui_hsla(c.hover))
            .flex()
            .items_center()
            .gap(px(2.0));
        for (label, active, is_l) in [(l_lbl, l_on, true), (r_lbl, !l_on, false)] {
            let (bg, fg) = if active {
                (c.elevated, c.ink)
            } else {
                (tint(c.ink, 0.0), c.ink_muted)
            };
            let btn = soft_pill_btn(format!("{prefix}-{label}"), label, bg, fg, active, t)
                .h(px(22.0))
                .on_click(cx.listener(move |v, _: &ClickEvent, _, cx| {
                    if is_mode {
                        v.state.set_view_mode(if is_l {
                            DiffViewMode::Unified
                        } else {
                            DiffViewMode::Split
                        });
                    } else {
                        v.state.set_granularity(if is_l {
                            DiffGranularity::Line
                        } else {
                            DiffGranularity::Semantic
                        });
                    }
                    cx.notify();
                }));
            shell = shell.child(btn);
        }
        shell
    }

    fn render_file_tabs(&self, s: StyleCtx<'_>, cx: &mut Context<Self>) -> Option<Div> {
        if self.state.files.len() <= 1 {
            return None;
        }
        let c = s.t.colors;
        let mut bar = surface_bar(s.t, 6.0).px(px(14.0)).py(px(6.0));
        for (idx, file) in self.state.files.iter().enumerate() {
            let selected = idx == self.state.active_file_index;
            let (bg, fg) = if selected {
                (c.active, c.ink)
            } else {
                (c.hover, c.ink_muted)
            };
            let id = format!("diff-file-tab-{idx}");
            let tab = soft_pill_btn(id, file.display_path().to_owned(), bg, fg, selected, s.t)
                .font_family(s.mono.clone())
                .font_features(FontFeatures::disable_ligatures())
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.state.set_active_file(idx);
                    cx.notify();
                }));
            bar = bar.child(tab);
        }
        Some(bar)
    }

    fn render_hunk_card(&self, hunk: &DiffHunk, s: StyleCtx<'_>, cx: &mut Context<Self>) -> Div {
        let c = s.t.colors;
        let hunk_id = hunk.id;
        let (label, bg, fg) = if hunk.staged {
            ("Unstage hunk", tint(c.success, 0.14), c.success)
        } else {
            ("Stage hunk", c.hover, c.ink)
        };
        let stage_id = format!("stage-hunk-{hunk_id}");
        let stage_btn = soft_pill_btn(stage_id, label, bg, fg, hunk.staged, s.t).on_click(
            cx.listener(move |v, _, _, cx| {
                v.state.toggle_stage_hunk(hunk_id);
                cx.notify();
            }),
        );
        let header = row_box(8.0)
            .px(px(12.0))
            .py(px(6.0))
            .border_b_1()
            .border_color(to_gpui_hsla(c.border))
            .justify_between()
            .child(trunc_caption(s, c.ink_muted, hunk.header.clone()))
            .child(stage_btn);

        let mut card = framed_box(c.surface, c.border, s.t.radii.lg)
            .w_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(header);
        match self.state.view_mode {
            DiffViewMode::Unified => {
                for (i, line) in hunk.lines.iter().enumerate() {
                    card = card.child(self.render_diff_row((hunk_id, i, None), Some(line), s, cx));
                }
            }
            DiffViewMode::Split => {
                for (i, row) in build_split_rows(hunk).into_iter().enumerate() {
                    let l =
                        self.render_diff_row((hunk_id, i, Some(true)), row.left.as_ref(), s, cx);
                    let r =
                        self.render_diff_row((hunk_id, i, Some(false)), row.right.as_ref(), s, cx);
                    card = card.child(
                        div()
                            .w_full()
                            .min_h(px(22.0))
                            .overflow_hidden()
                            .flex()
                            .child(l)
                            .child(div().w(px(1.0)).bg(to_gpui_hsla(c.border)))
                            .child(r),
                    );
                }
            }
        }
        card
    }

    fn render_diff_row(
        &self,
        (hunk_id, idx, split_is_left): (usize, usize, Option<bool>),
        line: Option<&DiffLine>,
        s: StyleCtx<'_>,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = s.t.colors;
        let Some(line) = line else {
            let empty = div()
                .w_full()
                .min_h(px(22.0))
                .py(px(1.5))
                .px(px(8.0))
                .bg(to_gpui_hsla(c.hover));
            return if split_is_left.is_some() {
                empty.flex_1().min_w_0().overflow_hidden()
            } else {
                empty
            };
        };
        let (bg, fg, marker) = row_style(line.kind, &c);
        let jump_line = line.new_line.or(line.old_line);
        let gutter_id = match split_is_left {
            None => format!("diff-u-ln-{hunk_id}-{idx}"),
            Some(true) => format!("diff-s-ln-{hunk_id}-{idx}-l"),
            Some(false) => format!("diff-s-ln-{hunk_id}-{idx}-r"),
        };
        let mut gutter = row_box(4.0)
            .id(SharedString::from(gutter_id))
            .text_color(to_gpui_hsla(c.ink_muted))
            .cursor_pointer()
            .on_click(cx.listener(move |v, _, _, cx| {
                v.state.open_active_in_editor(jump_line);
                cx.notify();
            }));
        gutter = match split_is_left {
            None => gutter
                .child(ln_cell(line.old_line))
                .child(ln_cell(line.new_line)),
            Some(is_l) => gutter.child(ln_cell(if is_l { line.old_line } else { line.new_line })),
        };
        let row = mono_text(s.mono, s.t.typography.caption, fg)
            .w_full()
            .min_h(px(22.0))
            .px(px(8.0))
            .py(px(1.5))
            .bg(to_gpui_hsla(bg))
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(gutter)
            .child(div().w(px(12.0)).text_color(to_gpui_hsla(fg)).child(marker))
            .child(trunc_caption(s, fg, line.text.clone()));
        if split_is_left.is_some() {
            row.flex_1().min_w_0().overflow_hidden()
        } else {
            row
        }
    }
}

impl Render for DiffViewerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = OrbynThemeContext::read(cx).tokens;
        let c = tokens.colors;
        let mono = self
            .mono_font_family
            .get_or_insert_with(|| {
                crate::shell::resolve_mono_font_family(&cx.text_system().all_font_names())
            })
            .clone();
        let s = StyleCtx {
            t: &tokens,
            mono: &mono,
        };

        let mut body = div()
            .id("diff-viewer-scroll")
            .flex_1()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll_handle)
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(10.0));

        if let Some(file) = self.state.active_file().cloned() {
            match self.state.granularity {
                DiffGranularity::Line => {
                    for hunk in &file.hunks {
                        body = body.child(self.render_hunk_card(hunk, s, cx));
                    }
                }
                DiffGranularity::Semantic => {
                    for group in group_hunks_semantically(&file) {
                        body = body.child(render_semantic_banner(&group, s));
                        for hunk in group
                            .hunk_indices
                            .into_iter()
                            .filter_map(|i| file.hunks.get(i))
                        {
                            body = body.child(self.render_hunk_card(hunk, s, cx));
                        }
                    }
                }
            }
        } else {
            let empty_msg = mono_text(&mono, tokens.typography.meta, c.ink_muted)
                .p(px(16.0))
                .child("No diff hunks to display.");
            body = body.child(empty_msg);
        }

        let mut root = div()
            .size_full()
            .bg(to_gpui_hsla(c.canvas))
            .flex()
            .flex_col();
        if self.show_header {
            root = root.child(self.render_header(s, cx));
        }
        if let Some(tabs) = self.render_file_tabs(s, cx) {
            root = root.child(tabs);
        }
        root.child(body)
    }
}

fn row_box(gap_px: f32) -> Div {
    div().flex().items_center().gap(px(gap_px))
}

fn surface_bar(t: &ThemeTokens, gap_px: f32) -> Div {
    let c = t.colors;
    row_box(gap_px)
        .w_full()
        .bg(to_gpui_hsla(c.surface))
        .border_b_1()
        .border_color(to_gpui_hsla(c.border))
}

fn mono_text(mono: &SharedString, size: f32, fg: RgbaColor) -> Div {
    div()
        .font_family(mono.clone())
        .font_features(FontFeatures::disable_ligatures())
        .text_size(px(size))
        .text_color(to_gpui_hsla(fg))
}

fn trunc_caption(s: StyleCtx<'_>, fg: RgbaColor, text: String) -> Div {
    mono_text(s.mono, s.t.typography.caption, fg)
        .flex_1()
        .min_w_0()
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
        .child(text)
}

fn framed_box(bg: RgbaColor, border: RgbaColor, radius: f32) -> Div {
    div()
        .rounded(px(radius))
        .bg(to_gpui_hsla(bg))
        .border_1()
        .border_color(to_gpui_hsla(border))
}

fn soft_pill_btn(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    bg: RgbaColor,
    fg: RgbaColor,
    active: bool,
    t: &ThemeTokens,
) -> Stateful<Div> {
    let c = t.colors;
    let hover_bg = if active { bg } else { c.hover };
    div()
        .id(id.into())
        .px(px(9.0))
        .py(px(3.0))
        .rounded(px(t.radii.pill))
        .bg(to_gpui_hsla(bg))
        .text_size(px(t.typography.caption))
        .font_weight(if active {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .text_color(to_gpui_hsla(fg))
        .flex()
        .items_center()
        .cursor_pointer()
        .hover(move |s| s.bg(to_gpui_hsla(hover_bg)).text_color(to_gpui_hsla(c.ink)))
        .child(label.into())
}

fn tint(color: RgbaColor, alpha: f32) -> RgbaColor {
    RgbaColor { a: alpha, ..color }
}

fn row_style(kind: DiffLineKind, c: &ThemeColors) -> (RgbaColor, RgbaColor, &'static str) {
    match kind {
        DiffLineKind::Addition => (tint(c.success, 0.09), c.ink, "+"),
        DiffLineKind::Deletion => (tint(c.danger, 0.09), c.danger, "-"),
        DiffLineKind::Context => (RgbaColor::from_hex_alpha(0, 0.0), c.ink, " "),
    }
}

fn ln_cell(line: Option<u32>) -> Div {
    let text = line.map_or_else(|| "    ".to_owned(), |n| format!("{n:>4}"));
    div().w(px(34.0)).text_right().child(text)
}

fn render_delta_pill(adds: usize, dels: usize, s: StyleCtx<'_>) -> Div {
    let c = s.t.colors;
    let stat = |bg: RgbaColor, col: RgbaColor, txt: String| {
        mono_text(s.mono, s.t.typography.caption, col)
            .px(px(7.0))
            .py(px(2.0))
            .rounded(px(s.t.radii.pill))
            .bg(to_gpui_hsla(bg))
            .font_weight(FontWeight::MEDIUM)
            .child(txt)
    };
    row_box(4.0)
        .child(stat(tint(c.success, 0.12), c.success, format!("+{adds}")))
        .child(stat(tint(c.danger, 0.12), c.danger, format!("-{dels}")))
}

fn render_semantic_banner(group: &SemanticGroup, s: StyleCtx<'_>) -> Div {
    let c = s.t.colors;
    framed_box(tint(c.bot.build, 0.08), c.border, s.t.radii.md)
        .w_full()
        .px(px(12.0))
        .py(px(6.0))
        .flex()
        .items_center()
        .justify_between()
        .child(mono_text(s.mono, s.t.typography.caption, c.ink).child(group.symbol.clone()))
        .child(render_delta_pill(group.additions, group.deletions, s))
}

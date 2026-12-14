//! Phase 4 GPU Diff Viewer state and GPUI view (`#3391`).

use std::sync::Arc;

use gpui::{
    ClickEvent, Context, Div, FontFeatures, InteractiveElement, IntoElement, ParentElement, Render,
    ScrollHandle, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_theme::{RgbaColor, ThemeColors, ThemeTokens};
use orbyn_native_ui::{OrbynThemeContext, to_gpui_hsla};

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
    scroll_handle: ScrollHandle,
}

impl Default for DiffViewerView {
    fn default() -> Self {
        Self::new(DiffViewerState::default())
    }
}

impl DiffViewerView {
    pub fn new(state: DiffViewerState) -> Self {
        Self {
            state,
            scroll_handle: ScrollHandle::new(),
        }
    }

    pub fn from_diff(diff: &str) -> Self {
        let mut state = DiffViewerState::new();
        state.set_diff_text(diff);
        Self::new(state)
    }

    fn render_header(&self, tokens: &ThemeTokens, cx: &mut Context<Self>) -> Div {
        let c = tokens.colors;
        let active = self.state.active_file();
        let path = active
            .map(|f| f.display_path().to_owned())
            .unwrap_or_else(|| "No diff selected".to_owned());
        let (adds, dels) = active.map(|f| (f.additions, f.deletions)).unwrap_or((0, 0));

        let open_btn = chip_btn(
            "diff-open-in-editor",
            "Open in editor",
            (c.elevated, c.ink, true),
            tokens,
        )
        .on_click(cx.listener(|v, _, _, cx| {
            v.state.open_active_in_editor(None);
            cx.notify();
        }));

        surface_bar(tokens, 10.0)
            .h(px(40.0))
            .px(px(14.0))
            .child(trunc_caption(tokens, c.ink, path).text_size(px(tokens.typography.meta)))
            .child(render_delta_pill(adds, dels, tokens))
            .child(self.render_toggle(true, tokens, cx))
            .child(self.render_toggle(false, tokens, cx))
            .child(open_btn)
    }

    fn render_toggle(&self, is_mode: bool, tokens: &ThemeTokens, cx: &mut Context<Self>) -> Div {
        let c = tokens.colors;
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
        let mut shell = framed_box(c.elevated, c.border_strong, tokens.radii.sm)
            .h(px(26.0))
            .p(px(2.0))
            .flex()
            .items_center()
            .gap(px(2.0));

        for (label, active, is_l) in [(l_lbl, l_on, true), (r_lbl, !l_on, false)] {
            let (bg, fg) = if active {
                (c.active, c.ink)
            } else {
                (tint(c.ink, 0.0), c.ink_muted)
            };
            let btn = chip_btn(format!("{prefix}-{label}"), label, (bg, fg, false), tokens)
                .h(px(20.0))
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

    fn render_file_tabs(&self, tokens: &ThemeTokens, cx: &mut Context<Self>) -> Option<Div> {
        if self.state.files.len() <= 1 {
            return None;
        }
        let c = tokens.colors;
        let mut bar = surface_bar(tokens, 6.0).px(px(14.0)).py(px(6.0));
        for (idx, file) in self.state.files.iter().enumerate() {
            let selected = idx == self.state.active_file_index;
            let (bg, fg) = if selected {
                (c.active, c.ink)
            } else {
                (c.hover, c.ink_muted)
            };
            let id = format!("diff-file-tab-{idx}");
            let tab = chip_btn(id, file.display_path().to_owned(), (bg, fg, false), tokens)
                .font_family(tokens.typography.mono_font)
                .font_features(FontFeatures::disable_ligatures())
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.state.set_active_file(idx);
                    cx.notify();
                }));
            bar = bar.child(tab);
        }
        Some(bar)
    }

    fn render_hunk_card(
        &self,
        hunk: &DiffHunk,
        tokens: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = tokens.colors;
        let hunk_id = hunk.id;
        let (label, bg, fg) = if hunk.staged {
            ("Unstage hunk", tint(c.success, 0.16), c.success)
        } else {
            ("Stage hunk", c.elevated, c.ink)
        };
        let stage_id = format!("stage-hunk-{hunk_id}");
        let stage_btn = chip_btn(stage_id, label, (bg, fg, true), tokens).on_click(cx.listener(
            move |v, _, _, cx| {
                v.state.toggle_stage_hunk(hunk_id);
                cx.notify();
            },
        ));
        let header = row_box(8.0)
            .px(px(12.0))
            .py(px(6.0))
            .border_b_1()
            .border_color(to_gpui_hsla(c.border))
            .justify_between()
            .child(trunc_caption(tokens, c.ink_muted, hunk.header.clone()))
            .child(stage_btn);

        let mut card = framed_box(c.surface, c.border_strong, tokens.radii.md)
            .w_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(header);

        match self.state.view_mode {
            DiffViewMode::Unified => {
                for (i, line) in hunk.lines.iter().enumerate() {
                    let id = format!("diff-u-ln-{hunk_id}-{i}");
                    card = card.child(self.render_diff_row(id, Some(line), None, tokens, cx));
                }
            }
            DiffViewMode::Split => {
                for (i, row) in build_split_rows(hunk).into_iter().enumerate() {
                    let l_id = format!("diff-s-ln-{hunk_id}-{i}-l");
                    let r_id = format!("diff-s-ln-{hunk_id}-{i}-r");
                    let l = self.render_diff_row(l_id, row.left.as_ref(), Some(true), tokens, cx);
                    let r = self.render_diff_row(r_id, row.right.as_ref(), Some(false), tokens, cx);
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
        gutter_id: String,
        line: Option<&DiffLine>,
        split_is_left: Option<bool>,
        tokens: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = tokens.colors;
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
        let mut gutter = row_box(4.0)
            .id(SharedString::from(gutter_id))
            .text_color(to_gpui_hsla(c.ink_muted))
            .cursor_pointer()
            .on_click(cx.listener(move |v, _, _, cx| {
                v.state.open_active_in_editor(jump_line);
                cx.notify();
            }));

        match split_is_left {
            None => {
                gutter = gutter
                    .child(ln_cell(line.old_line))
                    .child(ln_cell(line.new_line))
            }
            Some(is_l) => {
                gutter = gutter.child(ln_cell(if is_l { line.old_line } else { line.new_line }))
            }
        }

        let row = mono_text(tokens, tokens.typography.caption, fg)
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
            .child(trunc_caption(tokens, fg, line.text.clone()));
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
                        body = body.child(self.render_hunk_card(hunk, &tokens, cx));
                    }
                }
                DiffGranularity::Semantic => {
                    for group in group_hunks_semantically(&file) {
                        body = body.child(render_semantic_banner(&group, &tokens));
                        for hunk in group
                            .hunk_indices
                            .into_iter()
                            .filter_map(|i| file.hunks.get(i))
                        {
                            body = body.child(self.render_hunk_card(hunk, &tokens, cx));
                        }
                    }
                }
            }
        } else {
            let empty_msg = mono_text(&tokens, tokens.typography.meta, c.ink_muted)
                .p(px(16.0))
                .child("No diff hunks to display.");
            body = body.child(empty_msg);
        }

        let mut root = div()
            .size_full()
            .bg(to_gpui_hsla(c.canvas))
            .flex()
            .flex_col()
            .child(self.render_header(&tokens, cx));
        if let Some(tabs) = self.render_file_tabs(&tokens, cx) {
            root = root.child(tabs);
        }
        root.child(body)
    }
}

fn row_box(gap_px: f32) -> Div {
    div().flex().items_center().gap(px(gap_px))
}

fn surface_bar(tokens: &ThemeTokens, gap_px: f32) -> Div {
    let c = tokens.colors;
    row_box(gap_px)
        .w_full()
        .bg(to_gpui_hsla(c.surface))
        .border_b_1()
        .border_color(to_gpui_hsla(c.border))
}

fn mono_text(tokens: &ThemeTokens, size: f32, fg: RgbaColor) -> Div {
    div()
        .font_family(tokens.typography.mono_font)
        .font_features(FontFeatures::disable_ligatures())
        .text_size(px(size))
        .text_color(to_gpui_hsla(fg))
}

fn trunc_caption(tokens: &ThemeTokens, fg: RgbaColor, text: String) -> Div {
    mono_text(tokens, tokens.typography.caption, fg)
        .flex_1()
        .min_w_0()
        .whitespace_nowrap()
        .overflow_hidden()
        .child(text)
}

fn framed_box(bg: RgbaColor, border: RgbaColor, radius: f32) -> Div {
    div()
        .rounded(px(radius))
        .bg(to_gpui_hsla(bg))
        .border_1()
        .border_color(to_gpui_hsla(border))
}

fn chip_btn(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    (bg, fg, bordered): (RgbaColor, RgbaColor, bool),
    tokens: &ThemeTokens,
) -> Stateful<Div> {
    let c = tokens.colors;
    let border = if bordered {
        c.border_strong
    } else {
        tint(fg, 0.0)
    };
    let hover_bg = if bg == c.active { c.active } else { c.hover };
    let hover_bd = if bordered { c.border_strong } else { c.border };
    framed_box(bg, border, tokens.radii.xs)
        .id(id.into())
        .px(px(8.0))
        .py(px(3.0))
        .text_size(px(tokens.typography.caption))
        .text_color(to_gpui_hsla(fg))
        .flex()
        .items_center()
        .cursor_pointer()
        .hover(move |s| {
            s.bg(to_gpui_hsla(hover_bg))
                .border_color(to_gpui_hsla(hover_bd))
                .text_color(to_gpui_hsla(c.ink))
        })
        .child(label.into())
}

fn tint(color: RgbaColor, alpha: f32) -> RgbaColor {
    RgbaColor { a: alpha, ..color }
}

fn row_style(kind: DiffLineKind, c: &ThemeColors) -> (RgbaColor, RgbaColor, &'static str) {
    match kind {
        DiffLineKind::Addition => (tint(c.success, 0.11), c.ink, "+"),
        DiffLineKind::Deletion => (tint(c.danger, 0.11), c.danger, "-"),
        DiffLineKind::Context => (RgbaColor::from_hex_alpha(0, 0.0), c.ink, " "),
    }
}

fn ln_cell(line: Option<u32>) -> Div {
    let text = line
        .map(|n| format!("{n:>4}"))
        .unwrap_or_else(|| "    ".to_owned());
    div().w(px(34.0)).child(text)
}

fn render_delta_pill(adds: usize, dels: usize, tokens: &ThemeTokens) -> Div {
    let c = tokens.colors;
    let stat = |col, txt: String| div().text_color(to_gpui_hsla(col)).child(txt);
    framed_box(tint(c.success, 0.12), c.border, tokens.radii.pill)
        .px(px(8.0))
        .py(px(2.0))
        .font_family(tokens.typography.mono_font)
        .font_features(FontFeatures::disable_ligatures())
        .text_size(px(tokens.typography.caption))
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(stat(c.success, format!("+{adds}")))
        .child(stat(c.danger, format!("-{dels}")))
}

fn render_semantic_banner(group: &SemanticGroup, tokens: &ThemeTokens) -> Div {
    let c = tokens.colors;
    framed_box(tint(c.bot.build, 0.10), c.border_strong, tokens.radii.sm)
        .w_full()
        .px(px(12.0))
        .py(px(6.0))
        .flex()
        .items_center()
        .justify_between()
        .child(mono_text(tokens, tokens.typography.caption, c.ink).child(group.symbol.clone()))
        .child(render_delta_pill(group.additions, group.deletions, tokens))
}

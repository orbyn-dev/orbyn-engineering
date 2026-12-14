#![forbid(unsafe_code)]
//! Virtualized IDE file explorer state, flattening, filtering, and slice math (`#3391`).

use std::fmt;
use std::sync::Arc;

pub use super::explorer_view::ExplorerView;

/// Leading left padding (in logical px) for root explorer rows (`depth = 0`).
pub const EXPLORER_BASE_PAD_PX: f32 = 8.0;
/// Per-depth indentation step (in logical px) matching the `.ng-tree-row` spec.
pub const EXPLORER_DEPTH_STEP_PX: f32 = 14.0;
/// Default row height (in logical px) for virtualized height/offset math.
pub const EXPLORER_DEFAULT_ROW_HEIGHT_PX: f32 = 24.0;

/// Computes the horizontal indentation in logical pixels for a tree row at `depth`.
pub fn indent_px_for_depth(depth: usize) -> f32 {
    EXPLORER_BASE_PAD_PX + (depth as f32) * EXPLORER_DEPTH_STEP_PX
}

/// Kind of node in the explorer tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExplorerNodeKind {
    Folder,
    File,
}

/// Git status badge shown on modified/added/deleted/untracked file rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitStatusBadge {
    Modified,
    Added,
    Deleted,
    Untracked,
}

impl GitStatusBadge {
    /// Short single-character status code rendered at the trailing edge of a row.
    pub const fn short_code(self) -> &'static str {
        match self {
            Self::Modified => "M",
            Self::Added => "+",
            Self::Deleted => "D",
            Self::Untracked => "?",
        }
    }
}

/// Hierarchical file or folder node in the explorer tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplorerNode {
    pub path: String,
    pub name: String,
    pub kind: ExplorerNodeKind,
    pub badge: Option<GitStatusBadge>,
    pub expanded: bool,
    pub children: Vec<ExplorerNode>,
}

impl ExplorerNode {
    fn new_node(path: impl Into<String>, name: impl Into<String>, kind: ExplorerNodeKind) -> Self {
        Self {
            path: path.into(),
            name: name.into(),
            kind,
            badge: None,
            expanded: false,
            children: Vec::new(),
        }
    }

    /// Constructs a collapsed folder node with no children.
    pub fn folder(path: impl Into<String>, name: impl Into<String>) -> Self {
        Self::new_node(path, name, ExplorerNodeKind::Folder)
    }

    /// Constructs a file node with no Git status badge.
    pub fn file(path: impl Into<String>, name: impl Into<String>) -> Self {
        Self::new_node(path, name, ExplorerNodeKind::File)
    }

    /// Attaches child nodes (builder helper).
    pub fn with_children(mut self, children: Vec<ExplorerNode>) -> Self {
        self.children = children;
        self
    }

    /// Attaches an optional Git status badge (builder helper).
    pub fn with_badge(mut self, badge: impl Into<Option<GitStatusBadge>>) -> Self {
        self.badge = badge.into();
        self
    }

    /// Sets the initial expanded state of a folder node (builder helper).
    pub fn with_expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }
}

/// Discriminator for flattened, render-ready explorer rows.
#[derive(Debug, Clone, PartialEq)]
pub enum ExplorerRowKind {
    Folder { expanded: bool, child_count: usize },
    File { badge: Option<GitStatusBadge> },
    EmptyFolderPlaceholder,
    EmptyFilterMessage,
}

/// Single flattened row emitted by [`ExplorerState::flatten_rows`].
#[derive(Debug, Clone, PartialEq)]
pub struct ExplorerRow {
    pub path: String,
    pub label: String,
    pub depth: usize,
    pub indent_px: f32,
    pub kind: ExplorerRowKind,
    pub selected: bool,
}

/// Virtualized window of rows plus top/bottom spacer heights.
#[derive(Debug, Clone, PartialEq)]
pub struct VirtualSlice {
    pub start_index: usize,
    pub end_index: usize,
    pub total_rows: usize,
    pub top_spacer_px: f32,
    pub bottom_spacer_px: f32,
    pub rows: Vec<ExplorerRow>,
}

/// Callback invoked when a user selects and opens a file row.
pub type OpenFileCallback = Arc<dyn Fn(&str) + Send + Sync>;

/// State model for the virtualized explorer tree, filter, selection, and scroll window.
#[derive(Clone)]
pub struct ExplorerState {
    pub roots: Vec<ExplorerNode>,
    pub selected_path: Option<String>,
    pub filter_query: String,
    pub scroll_top_px: f32,
    pub viewport_height_px: f32,
    pub row_height_px: f32,
    pub overscan_rows: usize,
    pub on_open_file: Option<OpenFileCallback>,
}

impl fmt::Debug for ExplorerState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExplorerState")
            .field("roots", &self.roots)
            .field("selected_path", &self.selected_path)
            .field("filter_query", &self.filter_query)
            .field("scroll_top_px", &self.scroll_top_px)
            .field("viewport_height_px", &self.viewport_height_px)
            .field("row_height_px", &self.row_height_px)
            .field("overscan_rows", &self.overscan_rows)
            .field("has_on_open_file", &self.on_open_file.is_some())
            .finish()
    }
}

impl Default for ExplorerState {
    fn default() -> Self {
        Self::new(Vec::new())
    }
}

impl ExplorerState {
    /// Creates an explorer state for `roots` with default virtualization parameters.
    pub fn new(roots: Vec<ExplorerNode>) -> Self {
        Self {
            roots,
            selected_path: None,
            filter_query: String::new(),
            scroll_top_px: 0.0,
            viewport_height_px: 360.0,
            row_height_px: EXPLORER_DEFAULT_ROW_HEIGHT_PX,
            overscan_rows: 4,
            on_open_file: None,
        }
    }

    /// Registers an optional callback invoked when a file is opened via [`Self::select_and_open`].
    pub fn with_on_open_file(mut self, callback: OpenFileCallback) -> Self {
        self.on_open_file = Some(callback);
        self
    }

    /// Flattens the visible tree into ordered rows with exact depth indentation.
    pub fn flatten_rows(&self) -> Vec<ExplorerRow> {
        let mut rows = Vec::new();
        let query = self.filter_query.trim().to_lowercase();
        if query.is_empty() {
            for node in &self.roots {
                self.flatten_unfiltered(node, 0, &mut rows);
            }
        } else {
            for node in &self.roots {
                self.flatten_filtered(node, 0, &query, &mut rows);
            }
            if rows.is_empty() {
                rows.push(make_row(
                    "__empty_filter__",
                    "No matching files.",
                    0,
                    ExplorerRowKind::EmptyFilterMessage,
                    false,
                ));
            }
        }
        rows
    }

    fn flatten_unfiltered(&self, node: &ExplorerNode, depth: usize, out: &mut Vec<ExplorerRow>) {
        let selected = self.selected_path.as_deref() == Some(node.path.as_str());
        match node.kind {
            ExplorerNodeKind::File => out.push(make_row(
                &node.path,
                &node.name,
                depth,
                ExplorerRowKind::File { badge: node.badge },
                selected,
            )),
            ExplorerNodeKind::Folder => {
                out.push(make_row(
                    &node.path,
                    &node.name,
                    depth,
                    ExplorerRowKind::Folder {
                        expanded: node.expanded,
                        child_count: node.children.len(),
                    },
                    selected,
                ));
                if node.expanded {
                    if node.children.is_empty() {
                        out.push(empty_folder_row(&node.path, depth + 1));
                    } else {
                        for child in &node.children {
                            self.flatten_unfiltered(child, depth + 1, out);
                        }
                    }
                }
            }
        }
    }

    fn flatten_filtered(
        &self,
        node: &ExplorerNode,
        depth: usize,
        query: &str,
        out: &mut Vec<ExplorerRow>,
    ) -> bool {
        let self_matches =
            node.name.to_lowercase().contains(query) || node.path.to_lowercase().contains(query);
        let selected = self.selected_path.as_deref() == Some(node.path.as_str());
        match node.kind {
            ExplorerNodeKind::File => {
                if self_matches {
                    out.push(make_row(
                        &node.path,
                        &node.name,
                        depth,
                        ExplorerRowKind::File { badge: node.badge },
                        selected,
                    ));
                }
                self_matches
            }
            ExplorerNodeKind::Folder => {
                let mut child_rows = Vec::new();
                for child in &node.children {
                    self.flatten_filtered(child, depth + 1, query, &mut child_rows);
                }
                if !self_matches && child_rows.is_empty() {
                    return false;
                }
                out.push(make_row(
                    &node.path,
                    &node.name,
                    depth,
                    ExplorerRowKind::Folder {
                        expanded: true,
                        child_count: node.children.len(),
                    },
                    selected,
                ));
                if child_rows.is_empty() && self_matches && node.children.is_empty() {
                    out.push(empty_folder_row(&node.path, depth + 1));
                } else {
                    out.extend(child_rows);
                }
                true
            }
        }
    }

    /// Toggles the expanded state of the folder at `path`; returns `true` if found.
    pub fn toggle_folder(&mut self, path: &str) -> bool {
        toggle_folder_in(&mut self.roots, path)
    }

    /// Marks `path` selected and invokes `on_open_file` if registered.
    pub fn select_and_open(&mut self, path: &str) {
        self.selected_path = Some(path.to_string());
        if let Some(callback) = &self.on_open_file {
            callback(path);
        }
    }

    /// Updates the case-insensitive filter query and resets scroll to top.
    pub fn set_filter(&mut self, query: impl Into<String>) {
        self.filter_query = query.into();
        self.scroll_top_px = 0.0;
    }

    /// Updates the virtualized scroll offset and viewport height (clamped non-negative).
    pub fn set_scroll(&mut self, scroll_top_px: f32, viewport_height_px: f32) {
        self.scroll_top_px = sanitize_non_neg(scroll_top_px);
        self.viewport_height_px = sanitize_non_neg(viewport_height_px);
    }

    /// Returns the sanitized row height used by layout and virtualization math.
    pub fn effective_row_height(&self) -> f32 {
        if self.row_height_px.is_finite() && self.row_height_px > 0.0 {
            self.row_height_px
        } else {
            EXPLORER_DEFAULT_ROW_HEIGHT_PX
        }
    }

    /// Computes the clamped visible slice `[start_index, end_index)` with overscan and spacers.
    pub fn visible_slice(&self) -> VirtualSlice {
        let all_rows = self.flatten_rows();
        let total_rows = all_rows.len();
        if total_rows == 0 {
            return VirtualSlice {
                start_index: 0,
                end_index: 0,
                total_rows: 0,
                top_spacer_px: 0.0,
                bottom_spacer_px: 0.0,
                rows: Vec::new(),
            };
        }
        let row_h = self.effective_row_height();
        let viewport_h = sanitize_non_neg(self.viewport_height_px);
        let max_scroll = ((total_rows as f32) * row_h - viewport_h).max(0.0);
        let clamped_scroll = sanitize_non_neg(self.scroll_top_px).min(max_scroll);
        let first_visible = (clamped_scroll / row_h).floor() as usize;
        let visible_end = if viewport_h <= 0.0 {
            first_visible
        } else {
            ((clamped_scroll + viewport_h) / row_h).ceil() as usize
        };
        let start_index = first_visible
            .saturating_sub(self.overscan_rows)
            .min(total_rows);
        let end_index = visible_end
            .saturating_add(self.overscan_rows)
            .min(total_rows)
            .max(start_index);
        VirtualSlice {
            start_index,
            end_index,
            total_rows,
            top_spacer_px: (start_index as f32) * row_h,
            bottom_spacer_px: ((total_rows - end_index) as f32) * row_h,
            rows: all_rows[start_index..end_index].to_vec(),
        }
    }
}

fn sanitize_non_neg(val: f32) -> f32 {
    if val.is_finite() { val.max(0.0) } else { 0.0 }
}

fn make_row(
    path: &str,
    label: &str,
    depth: usize,
    kind: ExplorerRowKind,
    selected: bool,
) -> ExplorerRow {
    ExplorerRow {
        path: path.to_string(),
        label: label.to_string(),
        depth,
        indent_px: indent_px_for_depth(depth),
        kind,
        selected,
    }
}

fn empty_folder_row(folder_path: &str, depth: usize) -> ExplorerRow {
    make_row(
        &format!("{folder_path}::__empty__"),
        "This folder is empty.",
        depth,
        ExplorerRowKind::EmptyFolderPlaceholder,
        false,
    )
}

fn toggle_folder_in(nodes: &mut [ExplorerNode], path: &str) -> bool {
    for node in nodes {
        if node.kind == ExplorerNodeKind::Folder {
            if node.path == path {
                node.expanded = !node.expanded;
                return true;
            }
            if toggle_folder_in(&mut node.children, path) {
                return true;
            }
        }
    }
    false
}

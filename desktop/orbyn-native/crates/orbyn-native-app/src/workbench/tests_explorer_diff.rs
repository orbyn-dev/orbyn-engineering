use super::*;

use code_syntax::{CodeLanguage, SyntaxTokenKind, highlight_line, parse_jump_target};
use code_viewer::CodeViewerState;
use diff_parser::{
    DiffGranularity, DiffLineKind, DiffViewMode, build_split_rows, group_hunks_semantically,
    parse_unified_diff,
};
use diff_viewer::DiffViewerState;
use explorer::{ExplorerNode, ExplorerRowKind, ExplorerState, GitStatusBadge, indent_px_for_depth};

#[test]
fn explorer_depth_indentation_follows_spec_across_nested_folders_and_files() {
    let tree = vec![
        ExplorerNode::folder("src", "src")
            .with_expanded(true)
            .with_children(vec![
                ExplorerNode::folder("src/workbench", "workbench")
                    .with_expanded(true)
                    .with_children(vec![
                        ExplorerNode::file("src/workbench/mod.rs", "mod.rs")
                            .with_badge(GitStatusBadge::Modified),
                        ExplorerNode::file("src/workbench/new.rs", "new.rs")
                            .with_badge(GitStatusBadge::Added),
                    ]),
                ExplorerNode::file("src/lib.rs", "lib.rs").with_badge(GitStatusBadge::Deleted),
            ]),
        ExplorerNode::file("README.md", "README.md").with_badge(GitStatusBadge::Untracked),
    ];

    let mut state = ExplorerState::new(tree);
    let rows = state.flatten_rows();
    let expected = [
        ("src", 0usize, 8.0f32),
        ("src/workbench", 1, 22.0),
        ("src/workbench/mod.rs", 2, 36.0),
        ("src/workbench/new.rs", 2, 36.0),
        ("src/lib.rs", 1, 22.0),
        ("README.md", 0, 8.0),
    ];
    assert_eq!(rows.len(), expected.len());
    for (row, (path, depth, px)) in rows.iter().zip(expected) {
        assert_eq!(row.path, path);
        assert_eq!(row.depth, depth);
        assert_eq!(row.indent_px, indent_px_for_depth(depth));
        assert!((row.indent_px - px).abs() < f32::EPSILON);
    }

    assert_eq!(GitStatusBadge::Modified.short_code(), "M");
    assert_eq!(GitStatusBadge::Added.short_code(), "+");
    assert_eq!(GitStatusBadge::Deleted.short_code(), "D");
    assert_eq!(GitStatusBadge::Untracked.short_code(), "?");

    assert!(state.toggle_folder("src/workbench"));
    let collapsed = state.flatten_rows();
    assert_eq!(collapsed.len(), 4);
    assert!(!state.toggle_folder("missing/folder"));
}

#[test]
fn expanded_empty_folder_emits_indented_placeholder_never_depth_zero() {
    let tree = vec![
        ExplorerNode::folder("empty_root", "empty_root").with_expanded(true),
        ExplorerNode::folder("parent", "parent")
            .with_expanded(true)
            .with_children(vec![
                ExplorerNode::folder("parent/child", "child")
                    .with_expanded(true)
                    .with_children(vec![
                        ExplorerNode::folder("parent/child/empty_leaf", "empty_leaf")
                            .with_expanded(true),
                        ExplorerNode::folder("parent/child/collapsed_empty", "collapsed_empty")
                            .with_expanded(false),
                    ]),
            ]),
    ];

    let rows = ExplorerState::new(tree).flatten_rows();
    let placeholders: Vec<_> = rows
        .iter()
        .filter(|r| r.kind == ExplorerRowKind::EmptyFolderPlaceholder)
        .collect();

    assert_eq!(placeholders.len(), 2);
    assert_eq!(placeholders[0].label, "This folder is empty.");
    assert_eq!(placeholders[0].depth, 1);
    assert_eq!(placeholders[0].indent_px, 22.0);
    assert_eq!(placeholders[1].label, "This folder is empty.");
    assert_eq!(placeholders[1].depth, 3);
    assert_eq!(placeholders[1].indent_px, 50.0);
    assert!(placeholders.iter().all(|r| r.depth > 0));
}

#[test]
fn case_insensitive_filter_keeps_ancestors_hides_unrelated_empty_folders_and_handles_no_match() {
    let tree = vec![
        ExplorerNode::folder("src", "src")
            .with_expanded(false)
            .with_children(vec![
                ExplorerNode::folder("src/workbench", "workbench")
                    .with_expanded(false)
                    .with_children(vec![
                        ExplorerNode::file("src/workbench/Terminal_View.rs", "Terminal_View.rs"),
                        ExplorerNode::file("src/workbench/explorer.rs", "explorer.rs"),
                    ]),
            ]),
        ExplorerNode::folder("empty_dir", "empty_dir").with_expanded(true),
        ExplorerNode::folder("docs", "docs")
            .with_expanded(true)
            .with_children(vec![ExplorerNode::file("docs/README.md", "README.md")]),
    ];

    let mut state = ExplorerState::new(tree);
    state.set_scroll(120.0, 240.0);
    state.set_filter("TERMINAL_view");
    assert_eq!(state.scroll_top_px, 0.0);

    let rows = state.flatten_rows();
    let paths: Vec<&str> = rows.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(
        paths,
        vec!["src", "src/workbench", "src/workbench/Terminal_View.rs"]
    );
    assert_eq!(rows[0].depth, 0);
    assert_eq!(rows[1].depth, 1);
    assert_eq!(rows[2].depth, 2);
    assert!(!rows.iter().any(|r| r.path.contains("empty_dir")));

    state.set_filter("EMPTY_DIR");
    let empty_match = state.flatten_rows();
    assert_eq!(empty_match.len(), 2);
    assert_eq!(empty_match[0].path, "empty_dir");
    assert_eq!(empty_match[1].kind, ExplorerRowKind::EmptyFolderPlaceholder);
    assert_eq!(empty_match[1].depth, 1);

    state.set_filter("definitely-no-such-file");
    let none = state.flatten_rows();
    assert_eq!(none.len(), 1);
    assert_eq!(none[0].label, "No matching files.");
    assert_eq!(none[0].kind, ExplorerRowKind::EmptyFilterMessage);
    assert_eq!(none[0].depth, 0);
}

#[test]
fn virtualization_slicing_across_600_rows_clamps_scroll_and_computes_spacers() {
    let nodes: Vec<ExplorerNode> = (0..600)
        .map(|i| ExplorerNode::file(format!("files/item_{i:03}.rs"), format!("item_{i:03}.rs")))
        .collect();
    let mut state = ExplorerState::new(nodes);
    state.row_height_px = 24.0;
    state.overscan_rows = 4;
    state.set_scroll(0.0, 240.0);

    let top = state.visible_slice();
    assert_eq!(top.total_rows, 600);
    assert_eq!(top.start_index, 0);
    assert_eq!(top.end_index, 14);
    assert_eq!(top.top_spacer_px, 0.0);
    assert_eq!(top.bottom_spacer_px, (600 - 14) as f32 * 24.0);
    assert_eq!(top.rows.len(), 14);

    state.set_scroll(2400.0, 240.0);
    let mid = state.visible_slice();
    assert_eq!(mid.start_index, 96);
    assert_eq!(mid.end_index, 114);
    assert_eq!(mid.top_spacer_px, 96.0 * 24.0);
    assert_eq!(mid.bottom_spacer_px, (600 - 114) as f32 * 24.0);
    assert_eq!(mid.rows.len(), 18);
    assert_eq!(mid.rows[0].label, "item_096.rs");

    state.set_scroll(999_999.0, 240.0);
    let bottom = state.visible_slice();
    assert_eq!(bottom.start_index, 586);
    assert_eq!(bottom.end_index, 600);
    assert_eq!(bottom.bottom_spacer_px, 0.0);
    assert_eq!(bottom.top_spacer_px, 586.0 * 24.0);
    assert_eq!(
        bottom.rows.last().expect("non-empty bottom slice").label,
        "item_599.rs"
    );

    state.set_scroll(-50.0, 240.0);
    assert_eq!(state.scroll_top_px, 0.0);
}

#[test]
fn explorer_select_and_open_fires_callback_with_exact_path_and_marks_selected() {
    let opened = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let opened_cb = std::sync::Arc::clone(&opened);
    let mut state = ExplorerState::new(vec![
        ExplorerNode::file("src/main.rs", "main.rs"),
        ExplorerNode::file("src/workbench/mod.rs", "mod.rs"),
    ])
    .with_on_open_file(std::sync::Arc::new(move |path| {
        opened_cb.lock().expect("lock opened").push(path.to_owned());
    }));

    state.select_and_open("src/workbench/mod.rs");
    assert_eq!(state.selected_path.as_deref(), Some("src/workbench/mod.rs"));
    assert_eq!(
        *opened.lock().expect("lock opened"),
        vec!["src/workbench/mod.rs".to_owned()]
    );

    let rows = state.flatten_rows();
    assert!(!rows[0].selected);
    assert!(rows[1].selected);
}

#[test]
fn unified_diff_split_rows_semantic_grouping_and_hunk_staging_callbacks() {
    let diff = "\
diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,4 +1,3 @@
 // header
-const OLD_A: i32 = 1;
-const OLD_B: i32 = 2;
+const NEW_A: i32 = 10;
 // tail
@@ -10,2 +9,3 @@ fn compute()
 let x = 1;
+let y = 2;
 return x;
@@ -30,2 +30,2 @@ fn compute()
-let z = 3;
+let z = 4;
 return z;
diff --git a/obsolete.txt b/dev/null
--- a/obsolete.txt
+++ /dev/null
@@ -1,1 +0,0 @@
-gone
";

    let files = parse_unified_diff(diff);
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].display_path(), "src/lib.rs");
    assert_eq!(files[0].additions, 3);
    assert_eq!(files[0].deletions, 3);
    assert_eq!(files[0].hunks.len(), 3);
    assert_eq!(files[1].display_path(), "obsolete.txt");
    assert_eq!(files[1].deletions, 1);

    let split = build_split_rows(&files[0].hunks[0]);
    assert_eq!(split.len(), 4);
    assert_eq!(
        split[0].left.as_ref().expect("left ctx").kind,
        DiffLineKind::Context
    );
    assert_eq!(
        split[0].right.as_ref().expect("right ctx").kind,
        DiffLineKind::Context
    );
    assert_eq!(
        split[1].left.as_ref().expect("left del 1").text,
        "const OLD_A: i32 = 1;"
    );
    assert_eq!(
        split[1].right.as_ref().expect("right add 1").text,
        "const NEW_A: i32 = 10;"
    );
    assert_eq!(
        split[2].left.as_ref().expect("left del 2").text,
        "const OLD_B: i32 = 2;"
    );
    assert!(split[2].right.is_none());

    let groups = group_hunks_semantically(&files[0]);
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].symbol, "Top-level changes");
    assert_eq!(groups[0].hunk_indices, vec![0]);
    assert_eq!(groups[1].symbol, "fn compute()");
    assert_eq!(groups[1].hunk_indices, vec![1, 2]);
    assert_eq!(groups[1].additions, 2);
    assert_eq!(groups[1].deletions, 1);

    let staged_events =
        std::sync::Arc::new(std::sync::Mutex::new(Vec::<(String, usize, bool)>::new()));
    let staged_cb = std::sync::Arc::clone(&staged_events);
    let editor_events =
        std::sync::Arc::new(std::sync::Mutex::new(Vec::<(String, Option<u32>)>::new()));
    let editor_cb = std::sync::Arc::clone(&editor_events);

    let mut viewer = DiffViewerState::new();
    viewer.on_stage_hunk = Some(std::sync::Arc::new(move |path, id, staged| {
        staged_cb
            .lock()
            .expect("lock staged")
            .push((path.to_owned(), id, staged));
    }));
    viewer.on_open_in_editor = Some(std::sync::Arc::new(move |path, line| {
        editor_cb
            .lock()
            .expect("lock editor")
            .push((path.to_owned(), line));
    }));

    viewer.set_diff_text(diff);
    viewer.set_view_mode(DiffViewMode::Split);
    viewer.set_granularity(DiffGranularity::Semantic);
    assert_eq!(viewer.view_mode, DiffViewMode::Split);
    assert_eq!(viewer.granularity, DiffGranularity::Semantic);

    assert_eq!(viewer.toggle_stage_hunk(1), Some(true));
    assert_eq!(viewer.toggle_stage_hunk(1), Some(false));
    assert!(viewer.toggle_stage_hunk(99).is_none());
    viewer.set_active_file(1);
    viewer.open_active_in_editor(Some(1));

    assert_eq!(
        *staged_events.lock().expect("lock staged"),
        vec![
            ("src/lib.rs".to_owned(), 1, true),
            ("src/lib.rs".to_owned(), 1, false),
        ]
    );
    assert_eq!(
        *editor_events.lock().expect("lock editor"),
        vec![("obsolete.txt".to_owned(), Some(1))]
    );
}

#[test]
fn syntax_highlighting_is_lossless_across_all_languages_and_jump_targets_validate() {
    let samples = [
        (
            CodeLanguage::Rust,
            "src/main.rs",
            "pub fn run() { println!(\"hi\", 42); } // note",
        ),
        (
            CodeLanguage::TypeScript,
            "web/app.tsx",
            "export const count = 7; // 'ok' \"str\"",
        ),
        (
            CodeLanguage::Python,
            "scripts/check.py",
            "def solve(x): return 'ok' # 123",
        ),
        (
            CodeLanguage::Swift,
            "ios/App.swift",
            "public struct View { let n = 3 } // swift",
        ),
        (
            CodeLanguage::Kotlin,
            "android/Main.kt",
            "data class Item(val id: Int = 9) // kt",
        ),
        (
            CodeLanguage::Json,
            "config/app.json",
            "{\"enabled\": true, \"retries\": 5}",
        ),
        (
            CodeLanguage::Shell,
            "scripts/build.sh",
            "if [ \"$CI\" = '1' ]; then export OK=1; fi # sh",
        ),
        (CodeLanguage::PlainText, "README.txt", "plain text 123"),
    ];

    for (lang, path, line) in samples {
        assert_eq!(CodeLanguage::from_path(path), lang);
        let spans = highlight_line(lang, line);
        let reconstructed: String = spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(reconstructed, line);
        if lang != CodeLanguage::PlainText {
            assert!(spans.iter().any(|s| s.kind != SyntaxTokenKind::Plain));
        }
    }
    assert!(highlight_line(CodeLanguage::Rust, "").is_empty());

    let t1 = parse_jump_target("src/main.rs:42").expect("path:line");
    assert_eq!(
        (t1.path.as_str(), t1.line, t1.column),
        ("src/main.rs", 42, None)
    );

    let t2 = parse_jump_target("`crates/app/src/lib.rs:12:7`").expect("backticked path:line:col");
    assert_eq!(
        (t2.path.as_str(), t2.line, t2.column),
        ("crates/app/src/lib.rs", 12, Some(7))
    );

    let t3 = parse_jump_target("C:\\repo\\src\\main.rs:18").expect("windows path:line");
    assert_eq!(
        (t3.path.as_str(), t3.line, t3.column),
        ("C:\\repo\\src\\main.rs", 18, None)
    );

    let t4 = parse_jump_target("C:\\repo\\src\\main.rs:18:9").expect("windows path:line:col");
    assert_eq!(
        (t4.path.as_str(), t4.line, t4.column),
        ("C:\\repo\\src\\main.rs", 18, Some(9))
    );

    for invalid in [
        "",
        "no_line_number",
        ":10",
        "src/main.rs:0",
        "src/main.rs:0:4",
        "src/main.rs:abc",
    ] {
        assert!(
            parse_jump_target(invalid).is_none(),
            "expected None for {invalid}"
        );
    }

    let mut code = CodeViewerState::new();
    code.open_source("src/main.rs", "l1\nl2\nl3\nl4\n");
    let jumped = code.jump_to_spec("src/main.rs:3:2").expect("valid jump");
    assert_eq!(jumped.line, 3);
    assert_eq!(code.highlighted_line, Some(3));
    assert_eq!(code.visible_line_range(), 0..4);
}

fn test_ks(key: &str, key_char: Option<&str>, shift: bool, ctrl: bool) -> gpui::Keystroke {
    gpui::Keystroke {
        modifiers: gpui::Modifiers {
            shift,
            control: ctrl,
            ..Default::default()
        },
        key: key.to_owned(),
        key_char: key_char.map(str::to_owned),
    }
}

#[test]
fn explorer_filter_bar_key_handling_supports_typing_space_backspace_and_escape() {
    let mut state = ExplorerState::new(vec![
        ExplorerNode::file("src/alpha beta.rs", "alpha beta.rs"),
        ExplorerNode::file("src/gamma.rs", "gamma.rs"),
    ]);

    assert!(explorer_view::handle_filter_key(
        &mut state,
        &test_ks("a", None, false, false)
    ));
    assert!(explorer_view::handle_filter_key(
        &mut state,
        &test_ks("l", Some("l"), false, false)
    ));
    assert!(explorer_view::handle_filter_key(
        &mut state,
        &test_ks("space", None, false, false)
    ));
    assert!(explorer_view::handle_filter_key(
        &mut state,
        &test_ks("b", None, true, false)
    ));
    assert_eq!(state.filter_query, "al B");

    assert!(explorer_view::handle_filter_key(
        &mut state,
        &test_ks("backspace", None, false, false)
    ));
    assert_eq!(state.filter_query, "al ");

    assert!(!explorer_view::handle_filter_key(
        &mut state,
        &test_ks("k", None, false, true)
    ));
    assert_eq!(state.filter_query, "al ");

    assert!(explorer_view::handle_filter_key(
        &mut state,
        &test_ks("escape", None, false, false)
    ));
    assert!(state.filter_query.is_empty());
    assert!(!explorer_view::handle_filter_key(
        &mut state,
        &test_ks("escape", None, false, false)
    ));
}

#[test]
fn workbench_open_file_resolves_safe_sources_placeholders_and_stage_hunk() {
    assert!(read_safe_workspace_file("../Cargo.toml").is_none());
    assert!(read_safe_workspace_file("/etc/passwd").is_none());

    let mut wb = WorkbenchState::new();
    wb.open_file("missing/example.rs", "");
    assert_eq!(wb.pane_mode, WorkbenchPaneMode::Code);
    assert_eq!(wb.active_file_path.as_deref(), Some("missing/example.rs"));
    assert!(
        wb.code_viewer
            .lines
            .first()
            .is_some_and(|line| line.contains("missing/example.rs"))
    );
    assert!(!wb.file_sources.contains_key("missing/example.rs"));

    wb.register_file_source("src/lib.rs", "pub fn ok() {}\n");
    wb.open_file("src/lib.rs", "");
    assert_eq!(wb.code_viewer.lines, vec!["pub fn ok() {}".to_owned()]);

    let staged = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let staged_cb = std::sync::Arc::clone(&staged);
    wb.diff_viewer.set_diff_text(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n",
    );
    wb.diff_viewer.on_stage_hunk = Some(std::sync::Arc::new(move |path, id, is_staged| {
        staged_cb
            .lock()
            .expect("lock staged")
            .push(format!("stage_hunk:{path}:{id}:{is_staged}"));
    }));
    assert_eq!(wb.diff_viewer.toggle_stage_hunk(0), Some(true));
    assert_eq!(wb.diff_viewer.toggle_stage_hunk(0), Some(false));
    assert_eq!(
        *staged.lock().expect("lock staged"),
        vec![
            "stage_hunk:src/lib.rs:0:true".to_owned(),
            "stage_hunk:src/lib.rs:0:false".to_owned(),
        ]
    );
}

//! Unit tests for `thread/` interactive controls, catalogs, keystrokes, builders, and state.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{Keystroke, Modifiers, ScrollHandle};
use orbyn_native_ui::{BotRole, CollabMember, HandoffArc, ProviderKind, StatusTone};

use crate::thread::canvas::{
    ApprovalCard, ApprovalState, ThreadCanvas, extract_file_targets, parse_safe_file_target,
};
use crate::thread::composer::{
    ComposerAttachment, ComposerState, DraftKeyOutcome, EffortLevel, MultiProviderComposer,
    apply_draft_keystroke, default_multi_provider_catalog, parse_composite_model_value,
};
use crate::thread::composer_popover::{filter_catalog_by_provider, resolve_model_label};
use crate::thread::inspector::{
    INSPECTOR_DEFAULT_WIDTH_PX, INSPECTOR_MAX_WIDTH_PX, INSPECTOR_MIN_WIDTH_PX, InspectorShell,
    InspectorState, InspectorTab, WorkspaceMode,
};
use crate::thread::sidebar::{
    ProjectGroup, SIDEBAR_WIDTH_PX, SidebarNavItem, SidebarState, SidebarThreadItem, SidebarView,
    ThreadFilter, ThreadStatus,
};

fn make_keystroke(key: &str, key_char: Option<&str>, modifiers: Modifiers) -> Keystroke {
    Keystroke {
        modifiers,
        key: key.to_owned(),
        key_char: key_char.map(str::to_owned),
    }
}

#[test]
fn default_catalog_covers_all_10_providers_with_multiple_models_and_roundtrips() {
    let catalog = default_multi_provider_catalog();
    let mut counts: HashMap<ProviderKind, usize> = HashMap::new();
    for opt in &catalog {
        *counts.entry(opt.provider).or_insert(0) += 1;
        let parsed = parse_composite_model_value(opt.composite_value().as_ref());
        assert_eq!(parsed, Some((opt.provider, opt.model_id.clone())));
    }
    let covered: HashSet<ProviderKind> = counts.keys().copied().collect();
    assert_eq!(covered.len(), ProviderKind::ALL.len());
    for kind in ProviderKind::ALL {
        let count = counts.get(&kind).copied().unwrap_or(0);
        assert!(
            count >= 2,
            "expected multiple models for {kind:?}, got {count}"
        );
    }
}

#[test]
fn popover_filter_by_provider_and_label_resolution() {
    let catalog = default_multi_provider_catalog();
    let all = filter_catalog_by_provider(&catalog, None);
    assert_eq!(all.len(), catalog.len());

    for kind in ProviderKind::ALL {
        let filtered = filter_catalog_by_provider(&catalog, Some(kind));
        assert!(filtered.len() >= 2);
        assert!(filtered.iter().all(|m| m.provider == kind));
    }

    assert_eq!(
        resolve_model_label(&catalog, ProviderKind::Claude, "claude-opus-4-1").as_ref(),
        "Claude Opus 4.1"
    );
    assert_eq!(
        resolve_model_label(&catalog, ProviderKind::Custom, "unknown-id").as_ref(),
        "unknown-id"
    );
}

#[test]
fn select_model_and_select_provider_update_atomically() {
    let mut s = ComposerState::new();
    s.model_menu_open = true;
    s.select_model(ProviderKind::Ollama, "qwen2.5-coder:32b");
    assert_eq!(s.provider, ProviderKind::Ollama);
    assert_eq!(s.model_id.as_ref(), "qwen2.5-coder:32b");
    assert!(!s.model_menu_open);

    for kind in ProviderKind::ALL {
        s.model_menu_open = true;
        s.select_provider(kind);
        assert_eq!(s.provider, kind);
        assert!(!s.model_id.is_empty() && !s.model_menu_open);
    }
    s.set_effort(EffortLevel::Max);
    assert_eq!(EffortLevel::from_id(s.effort.id()), Some(EffortLevel::Max));
}

#[test]
fn attachments_and_can_send_gate_empty_non_empty_and_streaming() {
    let mut s = ComposerState::new();
    assert!(!s.can_send());
    s.draft = "   ".into();
    assert!(!s.can_send());
    s.draft = "Ship Phase 2B".into();
    assert!(s.can_send());
    s.streaming = true;
    assert!(!s.can_send());
    s.streaming = false;
    s.draft = Default::default();

    let att = ComposerAttachment {
        id: "a1".into(),
        label: "canvas.rs".into(),
    };
    s.add_attachment(att.clone());
    s.add_attachment(att);
    assert_eq!(s.attachments.len(), 1);
    assert!(s.can_send());
    s.streaming = true;
    assert!(!s.can_send());
    s.streaming = false;
    assert!(s.remove_attachment("a1") && !s.remove_attachment("a1") && !s.can_send());
}

#[test]
fn draft_keystroke_handling_edits_sends_and_closes_menu() {
    let mut draft = String::new();
    let none = Modifiers::none();
    let shift = Modifiers {
        shift: true,
        ..Modifiers::none()
    };
    let cmd = Modifiers {
        platform: true,
        ..Modifiers::none()
    };

    assert_eq!(
        apply_draft_keystroke(&mut draft, &make_keystroke("h", Some("h"), none), false),
        DraftKeyOutcome::Edited
    );
    assert_eq!(
        apply_draft_keystroke(&mut draft, &make_keystroke("i", Some("i"), none), false),
        DraftKeyOutcome::Edited
    );
    assert_eq!(
        apply_draft_keystroke(&mut draft, &make_keystroke("space", Some(" "), none), false),
        DraftKeyOutcome::Edited
    );
    assert_eq!(
        apply_draft_keystroke(&mut draft, &make_keystroke("a", Some("a"), none), false),
        DraftKeyOutcome::Edited
    );
    assert_eq!(draft, "hi a");

    assert_eq!(
        apply_draft_keystroke(&mut draft, &make_keystroke("backspace", None, none), false),
        DraftKeyOutcome::Edited
    );
    assert_eq!(draft, "hi ");

    assert_eq!(
        apply_draft_keystroke(&mut draft, &make_keystroke("enter", None, shift), false),
        DraftKeyOutcome::Edited
    );
    assert_eq!(draft, "hi \n");

    let mut state = ComposerState::new();
    state.draft = draft.clone().into();
    assert!(state.can_send());

    assert_eq!(
        apply_draft_keystroke(&mut draft, &make_keystroke("enter", None, none), false),
        DraftKeyOutcome::SendRequested
    );
    assert_eq!(
        apply_draft_keystroke(&mut draft, &make_keystroke("enter", None, cmd), false),
        DraftKeyOutcome::SendRequested
    );
    assert_eq!(
        apply_draft_keystroke(&mut draft, &make_keystroke("k", Some("k"), cmd), false),
        DraftKeyOutcome::Ignored
    );
    assert_eq!(
        apply_draft_keystroke(&mut draft, &make_keystroke("escape", None, none), true),
        DraftKeyOutcome::CloseMenu
    );
    assert_eq!(
        apply_draft_keystroke(&mut draft, &make_keystroke("escape", None, none), false),
        DraftKeyOutcome::Ignored
    );
}

#[test]
fn composer_builder_wires_draft_and_attachment_callbacks() {
    let _composer = MultiProviderComposer::new("test-composer", ComposerState::new())
        .placeholder("Type here…")
        .on_toggle_model_menu(Rc::new(|_, _, _| {}))
        .on_select_model(Rc::new(|_, _, _, _| {}))
        .on_select_effort(Rc::new(|_, _, _| {}))
        .on_remove_attachment(Rc::new(|_, _, _| {}))
        .on_draft_change(Rc::new(|_, _, _| {}))
        .on_add_attachment(Rc::new(|_, _| {}))
        .on_send(Rc::new(|_, _| {}))
        .on_stop(Rc::new(|_, _| {}));
}

#[test]
fn safe_file_target_parsing_and_extraction() {
    let tgt = |p: &str, line| crate::thread::OpenFileTarget {
        path: p.to_owned().into(),
        line,
    };
    let a = tgt("src/thread/canvas.rs", Some(42));
    let b = tgt("crates/orbyn-core/src/lib.rs", None);
    for (raw, want) in [
        ("src/thread/canvas.rs:42", a.clone()),
        ("crates/orbyn-core/src/lib.rs", b.clone()),
        ("(`docs/plan.md:10`),", tgt("docs/plan.md", Some(10))),
    ] {
        assert_eq!(parse_safe_file_target(raw), Some(want));
    }
    let bad = "../secrets.env src/../../secrets.env /etc/hosts /etc/passwd \
               \\Windows\\System32 ~/secrets.env C:\\Windows\\System32\\cmd.exe \
               C:/Users/me/secret.txt file:///etc/passwd https://example.com/a.rs a/b.rs:0";
    for tok in bad.split_whitespace() {
        assert_eq!(parse_safe_file_target(tok), None, "must reject {tok:?}");
    }
    let prose = format!(
        "See `src/thread/canvas.rs:42`, crates/orbyn-core/src/lib.rs, {bad}, src/thread/canvas.rs:42."
    );
    assert_eq!(extract_file_targets(&prose), vec![a, b]);
}

#[test]
fn approval_card_transitions_are_idempotent_once_settled() {
    let mut ok = ApprovalCard::new("ap-1", "Run cargo test", "Execute tests");
    assert_eq!(ok.status_tone(), StatusTone::Waiting);
    assert!(ok.apply_decision(true) && !ok.apply_decision(false) && !ok.apply_decision(true));
    assert!(ok.state == ApprovalState::Approved && ok.status_tone() == StatusTone::Done);

    let mut no = ApprovalCard::new("ap-2", "Delete build", "Remove target/");
    assert!(no.apply_decision(false) && !no.apply_decision(true));
    assert!(no.state == ApprovalState::Denied && no.status_tone() == StatusTone::Failed);
}

#[test]
fn thread_canvas_builder_wires_handoffs_and_collab_select() {
    let canvas = ThreadCanvas::new("test-canvas")
        .collab_members([CollabMember::new("chief", "Chief", BotRole::Chief, "plan")])
        .handoffs([HandoffArc::new("chief", "builder", 0.5)])
        .approvals([ApprovalCard::new("ap-1", "Approve", "Summary")])
        .scroll_handle(ScrollHandle::new())
        .on_open_file(Rc::new(|_, _, _| {}))
        .on_approval(Rc::new(|_, _, _, _| {}))
        .on_collab_select(Rc::new(|_, _, _| {}));

    assert_eq!(canvas.collab_members.len(), 1);
    assert_eq!(canvas.handoffs.len(), 1);
    assert_eq!(canvas.approvals.len(), 1);
    assert!(canvas.on_open_file.is_some());
    assert!(canvas.on_approval.is_some());
    assert!(canvas.on_collab_select.is_some());
}

fn sample_sidebar_state() -> SidebarState {
    let th = |id: &str, status, settled| SidebarThreadItem {
        id: id.into(),
        title: id.into(),
        status,
        settled,
        unread: status == ThreadStatus::Working,
    };
    let grp = |id: &str, threads| ProjectGroup {
        id: id.into(),
        name: id.into(),
        threads,
    };
    let p1 = vec![
        th("t1", ThreadStatus::Working, false),
        th("t2", ThreadStatus::Waiting, false),
        th("t3", ThreadStatus::Done, false),
        th("t4", ThreadStatus::Done, true),
    ];
    let p2 = vec![
        th("t5", ThreadStatus::Idle, false),
        th("t6", ThreadStatus::Failed, true),
    ];
    SidebarState::new(vec![grp("Orbyn", p1), grp("Docs", p2)])
}

#[test]
fn sidebar_filtering_and_settled_separation() {
    let mut s = sample_sidebar_state();
    let all = s.visible_projects();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].threads.len(), 3);
    assert_eq!(all[1].threads.len(), 1);
    assert!(all.iter().all(|g| g.threads.iter().all(|t| !t.settled)));
    let settled: Vec<&str> = s.settled_threads().iter().map(|t| t.id.as_ref()).collect();
    assert_eq!(settled, vec!["t4", "t6"]);
    s.set_filter(ThreadFilter::Active);
    let active = s.visible_projects();
    assert_eq!(active.len(), 1);
    let ids: Vec<&str> = active[0].threads.iter().map(|t| t.id.as_ref()).collect();
    assert_eq!(ids, vec!["t1", "t2"]);
}

#[test]
fn sidebar_selection_nav_status_and_builders() {
    assert_eq!(SIDEBAR_WIDTH_PX, 244.0);
    let mut s = sample_sidebar_state();
    assert_eq!(s.active_nav, SidebarNavItem::Crew);
    assert!(s.selected_thread_id.is_none() && !s.settled_open);
    s.select_thread("t2");
    assert_eq!(s.selected_thread_id.as_deref(), Some("t2"));
    s.set_nav(SidebarNavItem::PullRequests);
    assert_eq!(
        (s.active_nav.id(), s.active_nav.label()),
        ("pull-requests", "Pull requests")
    );
    assert_eq!(SidebarNavItem::ALL.len(), 4);
    assert!(s.toggle_settled() && s.settled_open && !s.toggle_settled() && !s.settled_open);
    assert!(ThreadStatus::Working.is_active() && ThreadStatus::Waiting.is_active());
    assert!(!ThreadStatus::Done.is_active() && !ThreadStatus::Failed.is_active());
    assert!(!ThreadStatus::Idle.is_active());
    assert_eq!(ThreadStatus::Working.status_tone(), StatusTone::Working);
    assert_eq!(ThreadStatus::Failed.status_tone(), StatusTone::Failed);

    let _view_a = SidebarView::new(s.clone())
        .on_quick_jump(|_, _, _| {})
        .on_new_thread(|_, _, _| {})
        .on_nav_select(|_, _, _| {})
        .on_filter_change(|_, _, _| {})
        .on_select_thread(|_, _, _| {})
        .on_toggle_settled(|_, _, _| {})
        .on_open_settings(|_, _, _| {})
        .scroll_handle(ScrollHandle::new());

    let _view_b = SidebarView::new(s).on_select_nav(|_, _, _| {});
}

#[test]
fn inspector_collapse_spring_and_reduce_motion_and_resize() {
    let mut state = InspectorState::new(true);
    assert_eq!(state.effective_width_px(), INSPECTOR_DEFAULT_WIDTH_PX);

    state.set_open(false, false);
    for _ in 0..240 {
        if !state.step_animation(1.0 / 120.0, false) {
            break;
        }
    }
    assert!(state.collapse_spring.is_settled());
    assert_eq!(state.effective_width_px(), 0.0);

    state.set_open(true, false);
    for _ in 0..240 {
        if !state.step_animation(1.0 / 120.0, false) {
            break;
        }
    }
    assert!(state.collapse_spring.is_settled());
    assert_eq!(state.effective_width_px(), INSPECTOR_DEFAULT_WIDTH_PX);

    assert!(!state.toggle(true));
    assert!(state.collapse_spring.is_settled());
    assert_eq!(state.effective_width_px(), 0.0);
    assert!(state.toggle(true));
    assert!(state.collapse_spring.is_settled());
    assert_eq!(state.effective_width_px(), INSPECTOR_DEFAULT_WIDTH_PX);

    assert_eq!(state.apply_resize_delta(40.0), 420.0);
    assert_eq!(state.apply_resize_delta(500.0), INSPECTOR_MAX_WIDTH_PX);
    assert_eq!(state.apply_resize_delta(-900.0), INSPECTOR_MIN_WIDTH_PX);
    assert_eq!(state.apply_resize_delta(f32::NAN), INSPECTOR_MIN_WIDTH_PX);
    assert_eq!(state.effective_width_px(), INSPECTOR_MIN_WIDTH_PX);

    state.set_tab(InspectorTab::Memory);
    assert_eq!(state.tab, InspectorTab::Memory);
    assert_eq!(InspectorTab::from_id("plan"), Some(InspectorTab::Plan));
    assert_eq!(InspectorTab::from_id("missing"), None);

    state.set_mode(WorkspaceMode::Ide);
    assert_eq!(state.mode, WorkspaceMode::Ide);
    assert_eq!(WorkspaceMode::from_id("ade"), Some(WorkspaceMode::Ade));
    assert_eq!(WorkspaceMode::from_id("missing"), None);

    let _shell = InspectorShell::new(state)
        .on_mode_change(|_, _, _| {})
        .on_tab_change(|_, _, _| {})
        .on_toggle(|_, _, _| {})
        .on_resize_delta(|_, _, _, _| {});
}

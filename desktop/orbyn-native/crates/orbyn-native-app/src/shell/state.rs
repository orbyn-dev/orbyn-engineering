//! Pure, testable coordinator state for the full Orbyn Native GPUI application shell.

use gpui::SharedString;
use orbyn_native_theme::ThemeMode;
use orbyn_native_ui::{
    BotExpression, BotRole, CollabMember, CommandItem, HandoffArc, ToastTone, fuzzy_filter_commands,
};

use crate::crew::{BotPeekState, CrewHubState, SessionPlanViewState, TeamSetupState};
use crate::shell::daemon::ConnectionState;
use crate::thread::{
    ApprovalCard, ComposerState, InspectorState, MessageBlock, MessageRole, OpenFileTarget,
    ThreadMessage, WorkspaceMode, parse_safe_file_target,
};
use crate::workbench::WorkbenchState;
use crate::workbench::explorer::{ExplorerNode, GitStatusBadge};

/// Top-level navigation routes across the unified Orbyn Native GPUI shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AppRoute {
    #[default]
    Thread,
    Crew,
    Workbench,
    PrsIssues,
    Usage,
    SkillsMemory,
    Settings,
    Onboarding,
    TrayPopover,
}

impl AppRoute {
    /// All 9 integrated shell routes in sidebar display order.
    pub const ALL: [Self; 9] = [
        Self::Thread,
        Self::Crew,
        Self::Workbench,
        Self::PrsIssues,
        Self::Usage,
        Self::SkillsMemory,
        Self::Settings,
        Self::Onboarding,
        Self::TrayPopover,
    ];

    /// Stable machine identifier used for command palette IDs and GPUI element IDs.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Thread => "thread",
            Self::Crew => "crew",
            Self::Workbench => "workbench",
            Self::PrsIssues => "prs-issues",
            Self::Usage => "usage",
            Self::SkillsMemory => "skills-memory",
            Self::Settings => "settings",
            Self::Onboarding => "onboarding",
            Self::TrayPopover => "tray-popover",
        }
    }

    /// Human-readable navigation label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Thread => "Thread",
            Self::Crew => "Crew",
            Self::Workbench => "Workbench",
            Self::PrsIssues => "PRs & Issues",
            Self::Usage => "Usage",
            Self::SkillsMemory => "Skills & Memory",
            Self::Settings => "Settings",
            Self::Onboarding => "Onboarding",
            Self::TrayPopover => "Tray Popover",
        }
    }

    /// Resolves an [`AppRoute`] from its stable identifier.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|route| route.id() == id)
    }
}

/// Serializable-friendly toast record rendered into [`orbyn_native_ui::ToastStack`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellToast {
    pub id: SharedString,
    pub tone: ToastTone,
    pub message: SharedString,
}

/// Pure coordinator state integrating routing, theme, motion, workbench, crew, thread,
/// command palette, toasts, and `orbynd` daemon connection status.
pub struct OrbynShellState {
    pub route: AppRoute,
    pub workspace_mode: WorkspaceMode,
    pub theme_mode: ThemeMode,
    pub reduce_motion: bool,
    pub workbench: WorkbenchState,
    pub crew_hub: CrewHubState,
    pub team_setup: TeamSetupState,
    pub session_plan: SessionPlanViewState,
    pub bot_peek: BotPeekState,
    pub thread_messages: Vec<ThreadMessage>,
    pub thread_approvals: Vec<ApprovalCard>,
    pub composer: ComposerState,
    pub inspector: InspectorState,
    pub command_palette_open: bool,
    pub command_query: String,
    pub command_selected_index: usize,
    pub command_items: Vec<CommandItem>,
    pub toasts: Vec<ShellToast>,
    next_toast_seq: u64,
    pub collab_members: Vec<CollabMember>,
    pub handoff_arcs: Vec<HandoffArc>,
    pub connection: ConnectionState,
    pub reconnect_requested: bool,
}

impl OrbynShellState {
    /// Constructs a pre-seeded demo shell state ready for interactive use or `--smoke-exit`.
    pub fn demo(theme_mode: ThemeMode, reduce_motion: bool) -> Self {
        let team_setup = TeamSetupState::new();
        let mut crew_hub = CrewHubState::new();
        crew_hub.sync_from_team_setup(&team_setup);

        let workbench = build_demo_workbench();
        let collab_members = vec![
            CollabMember::new("chief", "Chief", BotRole::Chief, "plan")
                .expression(BotExpression::Thinking)
                .active(true),
            CollabMember::new("builder", "Builder", BotRole::Builder, "gpui")
                .expression(BotExpression::Coding),
            CollabMember::new("reviewer", "Reviewer", BotRole::Reviewer, "clippy")
                .expression(BotExpression::Reviewing),
            CollabMember::new("researcher", "Researcher", BotRole::Researcher, "docs")
                .expression(BotExpression::Idle),
        ];
        let handoff_arcs = vec![
            HandoffArc::new("chief", "builder", 0.72),
            HandoffArc::new("builder", "reviewer", 0.35),
        ];

        let thread_messages = build_demo_messages();
        let thread_approvals = vec![ApprovalCard::new(
            "appr-cargo-test",
            "Run workspace verification",
            "Execute cargo test --workspace inside desktop/orbyn-native before packaging.",
        )];

        Self {
            route: AppRoute::Thread,
            workspace_mode: WorkspaceMode::Ade,
            theme_mode,
            reduce_motion,
            workbench,
            crew_hub,
            team_setup,
            session_plan: SessionPlanViewState::sample(),
            bot_peek: BotPeekState::default(),
            thread_messages,
            thread_approvals,
            composer: ComposerState::new(),
            inspector: InspectorState::new(true),
            command_palette_open: false,
            command_query: String::new(),
            command_selected_index: 0,
            command_items: default_command_items(),
            toasts: Vec::new(),
            next_toast_seq: 1,
            collab_members,
            handoff_arcs,
            connection: ConnectionState::Connecting,
            reconnect_requested: false,
        }
    }

    /// Navigates to `route`.
    pub fn navigate(&mut self, route: AppRoute) {
        self.route = route;
    }

    /// Switches between [`WorkspaceMode::Ade`] and [`WorkspaceMode::Ide`].
    pub fn set_workspace_mode(&mut self, mode: WorkspaceMode) {
        self.workspace_mode = mode;
        self.inspector.set_mode(mode);
    }

    /// Validates and normalizes `target`, opens it in the workbench (clamping line to `1` for
    /// placeholder sources when the file is not pre-seeded), switches to `Ide` + `Workbench`,
    /// pushes an informational toast, and returns `(normalized_target, source)`.
    pub fn open_file_target_resolved(
        &mut self,
        target: &OpenFileTarget,
    ) -> Option<(OpenFileTarget, String)> {
        let spec = target.display_label();
        let validated = parse_safe_file_target(spec.as_ref())?;
        let path = validated.path.as_ref();

        let (source, is_placeholder) = match self.workbench.file_sources.get(path) {
            Some(existing) => (existing.clone(), false),
            None => (format!("// Preview unavailable on disk for {path}\n"), true),
        };

        let line_count = source.lines().count().max(1) as u32;
        let effective_line = validated.line.map(|ln| {
            if is_placeholder && ln > line_count {
                1
            } else {
                ln.min(line_count)
            }
        });
        let resolved = OpenFileTarget {
            path: validated.path.clone(),
            line: effective_line,
        };

        if resolved.line.is_some() {
            let jump_spec = resolved.display_label();
            if !self.workbench.open_jump_target(jump_spec.as_ref(), &source) {
                self.workbench.open_file(path, &source);
            }
        } else {
            self.workbench.open_file(path, &source);
        }

        self.workspace_mode = WorkspaceMode::Ide;
        self.inspector.set_mode(WorkspaceMode::Ide);
        self.route = AppRoute::Workbench;
        self.push_toast(
            ToastTone::Info,
            format!("Opened {}", validated.display_label()),
        );
        Some((resolved, source))
    }

    /// Opens a validated [`OpenFileTarget`] in the workbench, switches to `Ide` + `Workbench`,
    /// and pushes an informational toast. Rejects unsafe paths with `false`.
    pub fn open_file_target(&mut self, target: &OpenFileTarget) -> bool {
        self.open_file_target_resolved(target).is_some()
    }

    /// Validates `spec` (`path` or `path:line`) with strict workspace confinement and opens it
    /// in the workbench. Rejects traversal (`../etc/passwd:1`), absolute paths, and URL schemes.
    pub fn open_path_line(&mut self, spec: &str) -> bool {
        let Some(target) = parse_safe_file_target(spec) else {
            return false;
        };
        self.open_file_target(&target)
    }

    /// Sets the active [`ThemeMode`].
    pub fn set_theme_mode(&mut self, mode: ThemeMode) {
        self.theme_mode = mode;
    }

    /// Cycles `Light -> Dark -> Dim -> Light` and returns the new [`ThemeMode`].
    pub fn cycle_theme_mode(&mut self) -> ThemeMode {
        let next = self.theme_mode.next();
        self.theme_mode = next;
        next
    }

    /// Explicitly enables or disables reduced motion.
    pub fn set_reduce_motion(&mut self, enabled: bool) {
        self.reduce_motion = enabled;
    }

    /// Toggles reduced motion and returns the new value.
    pub fn toggle_reduce_motion(&mut self) -> bool {
        self.reduce_motion = !self.reduce_motion;
        self.reduce_motion
    }

    /// Pushes a toast notification (capped at 4 visible toasts) and returns its generated ID.
    pub fn push_toast(
        &mut self,
        tone: ToastTone,
        message: impl Into<SharedString>,
    ) -> SharedString {
        let id: SharedString = format!("toast-{}", self.next_toast_seq).into();
        self.next_toast_seq = self.next_toast_seq.wrapping_add(1);
        self.toasts.push(ShellToast {
            id: id.clone(),
            tone,
            message: message.into(),
        });
        if self.toasts.len() > 4 {
            let overflow = self.toasts.len() - 4;
            self.toasts.drain(0..overflow);
        }
        id
    }

    /// Dismisses a toast by ID; returns `true` if removed.
    pub fn dismiss_toast(&mut self, id: &str) -> bool {
        let before = self.toasts.len();
        self.toasts.retain(|t| t.id.as_ref() != id);
        self.toasts.len() < before
    }

    /// Toggles the Command Palette overlay and resets query/selection state.
    pub fn toggle_command_palette(&mut self) {
        self.command_palette_open = !self.command_palette_open;
        self.command_query.clear();
        self.command_selected_index = 0;
    }

    /// Returns ranked indices into [`Self::command_items`] for the active [`Self::command_query`].
    pub fn filtered_command_indices(&self) -> Vec<usize> {
        fuzzy_filter_commands(&self.command_items, &self.command_query)
    }

    /// Executes a command palette action ID (`nav:*`, `mode:ade|ide`, `theme:light|dark|dim`,
    /// `motion:toggle`, `daemon:reconnect`). Returns `true` if recognized.
    pub fn execute_command(&mut self, id: &str) -> bool {
        let handled = if let Some(route_id) = id.strip_prefix("nav:") {
            if let Some(route) = AppRoute::from_id(route_id) {
                self.navigate(route);
                true
            } else {
                false
            }
        } else {
            match id {
                "mode:ade" => {
                    self.set_workspace_mode(WorkspaceMode::Ade);
                    true
                }
                "mode:ide" => {
                    self.set_workspace_mode(WorkspaceMode::Ide);
                    true
                }
                "theme:light" => {
                    self.set_theme_mode(ThemeMode::Light);
                    true
                }
                "theme:dark" => {
                    self.set_theme_mode(ThemeMode::Dark);
                    true
                }
                "theme:dim" => {
                    self.set_theme_mode(ThemeMode::Dim);
                    true
                }
                "motion:toggle" => {
                    let enabled = self.toggle_reduce_motion();
                    self.push_toast(
                        ToastTone::Info,
                        if enabled {
                            "Reduced motion enabled"
                        } else {
                            "Reduced motion disabled"
                        },
                    );
                    true
                }
                "daemon:reconnect" => {
                    self.reconnect_requested = true;
                    self.push_toast(ToastTone::Info, "Reconnecting to orbynd…");
                    true
                }
                _ => false,
            }
        };

        if handled {
            self.command_palette_open = false;
            self.command_query.clear();
            self.command_selected_index = 0;
        }
        handled
    }
}

/// Builds a pre-seeded [`WorkbenchState`] with sample files and a unified diff so clicking
/// `path:line` targets in the Thread canvas opens real code immediately.
pub fn build_demo_workbench() -> WorkbenchState {
    let mut wb = WorkbenchState::new();

    let shell_src = "\
//! Orbyn Native GPUI root application shell.
use orbyn_native_platform::create_platform_shell;
use orbyn_native_theme::ThemeMode;

pub fn boot_shell() {
    let platform = create_platform_shell();
    let metrics = platform.chrome_metrics();
    let reduce_motion = platform.reduce_motion();
    let mode = ThemeMode::Light;
    tracing::info!(
        os = ?platform.os_kind(),
        titlebar = metrics.titlebar_height_px,
        reduce_motion,
        ?mode,
        \"Orbyn Native GPUI shell initialized\"
    );
}
";

    let viewer_src = "\
//! Virtualized syntax-highlighted code viewer with path:line jump targets.
pub struct CodeJump {
    pub path: String,
    pub line: u32,
}

impl CodeJump {
    pub fn new(path: impl Into<String>, line: u32) -> Self {
        Self {
            path: path.into(),
            line,
        }
    }

    pub fn is_valid(&self, total_lines: usize) -> bool {
        self.line > 0 && (self.line as usize) <= total_lines
    }
}
";

    wb.register_file_source("src/shell/mod.rs", shell_src);
    wb.register_file_source("src/workbench/code_viewer.rs", viewer_src);

    let mut src_folder = ExplorerNode::folder("src", "src").with_children(vec![
        ExplorerNode::file("src/shell/mod.rs", "mod.rs").with_badge(GitStatusBadge::Modified),
        ExplorerNode::file("src/workbench/code_viewer.rs", "code_viewer.rs")
            .with_badge(GitStatusBadge::Added),
    ]);
    src_folder.expanded = true;
    wb.explorer.roots = vec![src_folder];

    let sample_diff = "\
diff --git a/src/shell/mod.rs b/src/shell/mod.rs
--- a/src/shell/mod.rs
+++ b/src/shell/mod.rs
@@ -1,4 +1,6 @@
 //! Orbyn Native GPUI root application shell.
+use orbyn_native_platform::create_platform_shell;
+use orbyn_native_theme::ThemeMode;
 
 pub fn boot_shell() {
";
    wb.diff_viewer.set_diff_text(sample_diff);
    wb.open_file("src/shell/mod.rs", shell_src);
    wb
}

fn build_demo_messages() -> Vec<ThreadMessage> {
    let shell_target = OpenFileTarget {
        path: "src/shell/mod.rs".into(),
        line: Some(10),
    };
    let viewer_target = OpenFileTarget {
        path: "src/workbench/code_viewer.rs".into(),
        line: Some(8),
    };
    vec![
        ThreadMessage {
            id: "msg-user-1".into(),
            role: MessageRole::User,
            blocks: vec![MessageBlock::Paragraph(
                "Wire all native GPUI modules into the unified shell and verify path:line handoff."
                    .into(),
            )],
            attachments: Vec::new(),
            streaming: false,
        },
        ThreadMessage {
            id: "msg-asst-1".into(),
            role: MessageRole::Assistant,
            blocks: vec![
                MessageBlock::Paragraph(
                    "All 9 routes, Command Palette, ToastStack, and Workbench path:line handoffs are wired. Click a reference below to jump straight into the IDE code viewer:"
                        .into(),
                ),
                MessageBlock::FileReference(shell_target),
                MessageBlock::FileReference(viewer_target),
            ],
            attachments: Vec::new(),
            streaming: false,
        },
    ]
}

fn default_command_items() -> Vec<CommandItem> {
    let mut items: Vec<CommandItem> = AppRoute::ALL
        .into_iter()
        .map(|route| {
            CommandItem::new(
                format!("nav:{}", route.id()),
                format!("Go to {}", route.label()),
                "Navigation",
            )
            .subtitle(format!("Switch main canvas to {}", route.label()))
        })
        .collect();

    items.extend([
        CommandItem::new("mode:ade", "Switch to ADE Mode", "Workspace")
            .subtitle("Agent-first calm thread workspace"),
        CommandItem::new("mode:ide", "Switch to IDE Mode", "Workspace")
            .subtitle("Full code explorer, diff viewer, and terminal workbench"),
        CommandItem::new("theme:light", "Theme: Light", "Appearance")
            .subtitle("Switch to daylight palette"),
        CommandItem::new("theme:dark", "Theme: Dark", "Appearance")
            .subtitle("Switch to high-contrast dark palette"),
        CommandItem::new("theme:dim", "Theme: Dim", "Appearance")
            .subtitle("Switch to low-glare slate dim palette"),
        CommandItem::new("motion:toggle", "Toggle Reduce Motion", "Accessibility")
            .subtitle("Disable or enable spring animations across views"),
        CommandItem::new("daemon:reconnect", "Reconnect to orbynd", "Daemon")
            .subtitle("Re-discover service.json or spawn bundled orbynd"),
    ]);

    items
}

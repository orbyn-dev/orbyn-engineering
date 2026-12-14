//! Pure, testable coordinator state for the full Orbyn Native GPUI application shell.

use gpui::SharedString;
use orbyn_native_theme::ThemeMode;
use orbyn_native_ui::{
    BotExpression, BotRole, CollabMember, CommandItem, HandoffArc, ToastTone, fuzzy_filter_commands,
};

use crate::crew::{BotPeekState, CrewHubState, SessionPlanViewState, TeamSetupState};
use crate::shell::daemon::ConnectionState;
use crate::thread::{
    ApprovalCard, ComposerState, InspectorState, OpenFileTarget, SidebarNavItem, SidebarState,
    ThreadMessage, WorkspaceMode, parse_safe_file_target,
};
use crate::workbench::WorkbenchState;

pub use super::build_demo_workbench;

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

    const fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::Thread => ("thread", "Thread"),
            Self::Crew => ("crew", "Crew"),
            Self::Workbench => ("workbench", "Workbench"),
            Self::PrsIssues => ("prs-issues", "PRs & Issues"),
            Self::Usage => ("usage", "Usage"),
            Self::SkillsMemory => ("skills-memory", "Skills & Memory"),
            Self::Settings => ("settings", "Settings"),
            Self::Onboarding => ("onboarding", "Onboarding"),
            Self::TrayPopover => ("tray-popover", "Tray Popover"),
        }
    }

    /// Stable machine identifier used for command palette IDs and GPUI element IDs.
    pub const fn id(self) -> &'static str {
        self.meta().0
    }

    /// Human-readable navigation label.
    pub const fn label(self) -> &'static str {
        self.meta().1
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
    pub sidebar: SidebarState,
    pub sidebar_open: bool,
    pub nav_history: Vec<AppRoute>,
    pub nav_history_index: usize,
    pub offline_banner_dismissed: bool,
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

        let thread_messages = super::build_demo_messages();
        let thread_approvals = vec![ApprovalCard::new(
            "appr-cargo-test",
            "Run workspace verification",
            "Execute cargo test --workspace inside desktop/orbyn-native before packaging.",
        )];

        let sidebar = super::build_demo_sidebar();

        Self {
            route: AppRoute::Thread,
            workspace_mode: WorkspaceMode::Ade,
            theme_mode,
            reduce_motion,
            sidebar,
            sidebar_open: true,
            nav_history: vec![AppRoute::Thread],
            nav_history_index: 0,
            offline_banner_dismissed: false,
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

    /// Navigates to `route` and records a history entry when changing routes.
    pub fn navigate(&mut self, route: AppRoute) {
        if self.route != route {
            self.nav_history.truncate(self.nav_history_index + 1);
            self.nav_history.push(route);
            self.nav_history_index = self.nav_history.len().saturating_sub(1);
            self.route = route;
        }
        self.sync_sidebar_nav_for_route(route);
    }

    fn sync_sidebar_nav_for_route(&mut self, route: AppRoute) {
        match route {
            AppRoute::Thread => self.sidebar.set_nav(SidebarNavItem::Workspace),
            AppRoute::Crew => self.sidebar.set_nav(SidebarNavItem::Crew),
            AppRoute::PrsIssues
                if !matches!(
                    self.sidebar.active_nav,
                    SidebarNavItem::PullRequests | SidebarNavItem::Issues
                ) =>
            {
                self.sidebar.set_nav(SidebarNavItem::PullRequests);
            }
            _ => {}
        }
    }

    /// Toggles left sidebar visibility and returns the new open state.
    pub fn toggle_sidebar(&mut self) -> bool {
        self.sidebar_open = !self.sidebar_open;
        self.sidebar_open
    }

    /// Returns `true` when there is a previous route in navigation history.
    pub fn can_go_back(&self) -> bool {
        self.nav_history_index > 0
    }

    /// Returns `true` when there is a forward route in navigation history.
    pub fn can_go_forward(&self) -> bool {
        self.nav_history_index + 1 < self.nav_history.len()
    }

    /// Steps backward in navigation history; returns `true` if the route changed.
    pub fn go_back(&mut self) -> bool {
        if !self.can_go_back() {
            return false;
        }
        self.nav_history_index -= 1;
        self.route = self.nav_history[self.nav_history_index];
        self.sync_sidebar_nav_for_route(self.route);
        true
    }

    /// Steps forward in navigation history; returns `true` if the route changed.
    pub fn go_forward(&mut self) -> bool {
        if !self.can_go_forward() {
            return false;
        }
        self.nav_history_index += 1;
        self.route = self.nav_history[self.nav_history_index];
        self.sync_sidebar_nav_for_route(self.route);
        true
    }

    /// Maps a [`SidebarNavItem`] click to its corresponding shell route.
    pub fn select_sidebar_nav(&mut self, item: SidebarNavItem) {
        match item {
            SidebarNavItem::Crew => self.navigate(AppRoute::Crew),
            SidebarNavItem::PullRequests | SidebarNavItem::Issues => {
                self.navigate(AppRoute::PrsIssues);
            }
            SidebarNavItem::Workspace => {
                self.set_workspace_mode(WorkspaceMode::Ade);
                self.navigate(AppRoute::Thread);
            }
        }
        self.sidebar.set_nav(item);
    }

    /// Selects a thread from the sidebar and activates the ADE Thread workspace.
    pub fn select_sidebar_thread(&mut self, id: impl Into<SharedString>) {
        self.sidebar.select_thread(id);
        self.set_workspace_mode(WorkspaceMode::Ade);
        self.navigate(AppRoute::Thread);
    }

    /// Starts a fresh thread in ADE mode and clears any active thread selection.
    pub fn start_new_thread(&mut self) {
        self.sidebar.selected_thread_id = None;
        self.composer.draft = SharedString::default();
        self.composer.streaming = false;
        self.set_workspace_mode(WorkspaceMode::Ade);
        self.navigate(AppRoute::Thread);
    }

    /// Dismisses the inline offline daemon banner until the next reconnect attempt.
    pub fn dismiss_offline_banner(&mut self) {
        self.offline_banner_dismissed = true;
    }

    /// Returns `(primary, secondary)` titlebar context for the active route and selected thread.
    pub fn active_titlebar_context(&self) -> (String, String) {
        match self.route {
            AppRoute::Thread => {
                if let Some(selected_id) = self.sidebar.selected_thread_id.as_ref() {
                    for group in &self.sidebar.projects {
                        if let Some(thread) = group.threads.iter().find(|t| &t.id == selected_id) {
                            return (group.name.to_string(), thread.title.to_string());
                        }
                    }
                }
                let project = self
                    .sidebar
                    .projects
                    .first()
                    .map(|g| g.name.to_string())
                    .unwrap_or_else(|| "Workspace".to_owned());
                (project, "New thread".to_owned())
            }
            AppRoute::Crew => ("Crew".to_owned(), "Living team & handoffs".to_owned()),
            AppRoute::Workbench => (
                "Workbench".to_owned(),
                self.workbench
                    .active_file_path
                    .as_deref()
                    .unwrap_or("Code & diff")
                    .to_owned(),
            ),
            AppRoute::PrsIssues => ("PRs & Issues".to_owned(), "Reviews & triage".to_owned()),
            AppRoute::Usage => ("Usage".to_owned(), "Tokens & sessions".to_owned()),
            AppRoute::SkillsMemory => {
                ("Skills & Memory".to_owned(), "Project knowledge".to_owned())
            }
            AppRoute::Settings => ("Settings".to_owned(), "Appearance & daemon".to_owned()),
            AppRoute::Onboarding => ("Onboarding".to_owned(), "Workspace setup".to_owned()),
            AppRoute::TrayPopover => ("Quick Tray".to_owned(), "Background status".to_owned()),
        }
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
        self.navigate(AppRoute::Workbench);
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
            AppRoute::from_id(route_id)
                .map(|route| self.navigate(route))
                .is_some()
        } else {
            let mut ok = true;
            match id {
                "mode:ade" => self.set_workspace_mode(WorkspaceMode::Ade),
                "mode:ide" => self.set_workspace_mode(WorkspaceMode::Ide),
                "theme:light" => self.set_theme_mode(ThemeMode::Light),
                "theme:dark" => self.set_theme_mode(ThemeMode::Dark),
                "theme:dim" => self.set_theme_mode(ThemeMode::Dim),
                "motion:toggle" => {
                    let msg = if self.toggle_reduce_motion() {
                        "Reduced motion enabled"
                    } else {
                        "Reduced motion disabled"
                    };
                    self.push_toast(ToastTone::Info, msg);
                }
                "daemon:reconnect" => {
                    self.reconnect_requested = true;
                    self.push_toast(ToastTone::Info, "Reconnecting to orbynd…");
                }
                _ => ok = false,
            }
            ok
        };

        if handled {
            self.command_palette_open = false;
            self.command_query.clear();
            self.command_selected_index = 0;
        }
        handled
    }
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
    const EXTRAS: [(&str, &str, &str, &str); 7] = [
        (
            "mode:ade",
            "Switch to ADE Mode",
            "Workspace",
            "Agent-first calm thread workspace",
        ),
        (
            "mode:ide",
            "Switch to IDE Mode",
            "Workspace",
            "Full code explorer, diff viewer, and terminal workbench",
        ),
        (
            "theme:light",
            "Theme: Light",
            "Appearance",
            "Switch to daylight palette",
        ),
        (
            "theme:dark",
            "Theme: Dark",
            "Appearance",
            "Switch to high-contrast dark palette",
        ),
        (
            "theme:dim",
            "Theme: Dim",
            "Appearance",
            "Switch to low-glare slate dim palette",
        ),
        (
            "motion:toggle",
            "Toggle Reduce Motion",
            "Accessibility",
            "Disable or enable spring animations across views",
        ),
        (
            "daemon:reconnect",
            "Reconnect to orbynd",
            "Daemon",
            "Re-discover service.json or spawn bundled orbynd",
        ),
    ];
    items.extend(
        EXTRAS
            .into_iter()
            .map(|(id, title, cat, sub)| CommandItem::new(id, title, cat).subtitle(sub)),
    );
    items
}

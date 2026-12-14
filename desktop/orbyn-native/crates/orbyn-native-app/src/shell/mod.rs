//! Unified Phase 6B Orbyn Native GPUI application shell integrating Thread, Crew,
//! Workbench, PRs & Issues, Usage, Skills & Memory, Settings, Onboarding, Tray Popover,
//! Command Palette, ToastStack, and live loopback `orbynd` wiring.

pub mod daemon;
pub mod live_wiring;
pub mod render;
mod render_thread;
pub mod state;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use gpui::{
    AppContext, BorrowAppContext, Context, Entity, FocusHandle, KeyDownEvent, SharedString,
    Subscription,
};
use orbyn_native_client::OrbyndSupervisor;
use orbyn_native_platform::{PlatformShell, WindowChromeMetrics};
use orbyn_native_theme::ThemeMode;
use orbyn_native_ui::{OrbynThemeContext, TextInputEvent, TextInputState, ToastTone};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

use crate::crew::{LivingCrewWorkspace, TeamSetupState};
use crate::secondary::{
    PrsIssuesView, SettingsView, ShortcutPlatform, SkillsMemoryView, TrayPopoverView, UsageView,
};
use crate::shell::daemon::{LiveDaemonEvent, LiveDaemonHandle, spawn_live_daemon_worker};
use crate::thread::{
    MessageBlock, MessageRole, OpenFileTarget, ProjectGroup, SidebarNavItem, SidebarState,
    SidebarThreadItem, ThreadMessage, ThreadStatus,
};
use crate::workbench::explorer::{ExplorerNode, GitStatusBadge};
use crate::workbench::{WorkbenchState, WorkbenchView};

pub use daemon::ConnectionState;
pub use state::{AppRoute, OrbynShellState, ShellToast};

gpui::actions!(orbyn_shell, [ToggleCommandPalette, DismissOverlay]);

/// Resolves the UI font family at runtime: prefers `"Geist"` when installed, otherwise falls
/// back to the platform's native system UI font so text renders crisply without warnings.
pub fn resolve_ui_font_family(installed_fonts: &[String]) -> SharedString {
    if installed_fonts
        .iter()
        .any(|name| name.eq_ignore_ascii_case("Geist"))
    {
        return SharedString::from("Geist");
    }
    #[cfg(target_os = "macos")]
    {
        SharedString::from(".SystemUIFont")
    }
    #[cfg(target_os = "windows")]
    {
        SharedString::from("Segoe UI")
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        SharedString::from("sans-serif")
    }
}

/// Resolves the monospace font family at runtime: prefers `"JetBrains Mono"` when installed,
/// otherwise falls back to a crisp native monospace font (`"Menlo"` on macOS, `"Consolas"` on
/// Windows, `"monospace"` elsewhere).
pub fn resolve_mono_font_family(installed_fonts: &[String]) -> SharedString {
    if installed_fonts
        .iter()
        .any(|name| name.eq_ignore_ascii_case("JetBrains Mono"))
    {
        return SharedString::from("JetBrains Mono");
    }
    #[cfg(target_os = "macos")]
    {
        SharedString::from("Menlo")
    }
    #[cfg(target_os = "windows")]
    {
        SharedString::from("Consolas")
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        SharedString::from("monospace")
    }
}

/// Root GPUI view composing all Orbyn Native workspace routes, overlays, and `orbynd` state.
pub struct OrbynShellView {
    pub state: OrbynShellState,
    runtime: Arc<Runtime>,
    supervisor: Arc<Mutex<Option<OrbyndSupervisor>>>,
    pub(crate) chrome_metrics: WindowChromeMetrics,
    pub(crate) ui_font_family: SharedString,
    pub(crate) focus_handle: FocusHandle,
    generation: u64,
    pub(crate) daemon_handle: Option<LiveDaemonHandle>,
    pub(crate) composer_input: Entity<TextInputState>,
    _composer_subscription: Subscription,
    pub(crate) pending_prompt: Option<String>,
    pub(crate) pending_jump: Option<(String, Option<u32>)>,
    pub(crate) active_run_id: Option<String>,
    pub(crate) live_thread_ids: HashSet<String>,
    pub(crate) crew_view: Entity<LivingCrewWorkspace>,
    pub(crate) workbench_view: Entity<WorkbenchView>,
    pub(crate) prs_issues_view: Entity<PrsIssuesView>,
    pub(crate) usage_view: Entity<UsageView>,
    pub(crate) skills_memory_view: Entity<SkillsMemoryView>,
    pub(crate) settings_view: Entity<SettingsView>,
    pub(crate) onboarding_view: Entity<SettingsView>,
    pub(crate) tray_popover_view: Entity<TrayPopoverView>,
}

impl Drop for OrbynShellView {
    fn drop(&mut self) {
        if let Some(handle) = self.daemon_handle.take() {
            handle.abort();
        }
    }
}

impl OrbynShellView {
    /// Constructs the unified shell view, mounts all child GPUI entities, and starts `orbynd` discovery.
    pub fn new(
        runtime: Arc<Runtime>,
        supervisor: Arc<Mutex<Option<OrbyndSupervisor>>>,
        platform: Box<dyn PlatformShell>,
        cx: &mut Context<Self>,
    ) -> Self {
        let chrome_metrics = platform.chrome_metrics();
        let reduce_motion = platform.reduce_motion();
        let theme_mode = cx
            .try_global::<OrbynThemeContext>()
            .map(|theme| theme.mode)
            .unwrap_or(ThemeMode::Light);
        let ui_font_family = resolve_ui_font_family(&cx.text_system().all_font_names());
        let state = OrbynShellState::demo(theme_mode, reduce_motion);

        let (crew_save_tx, mut crew_save_rx) = mpsc::unbounded_channel::<TeamSetupState>();
        let crew_view = cx.new(|_| {
            LivingCrewWorkspace::new().with_on_apply_team_setup(move |setup| {
                let _ = crew_save_tx.send(setup.clone());
            })
        });
        cx.spawn(async move |this, cx| {
            while let Some(setup) = crew_save_rx.recv().await {
                if this
                    .update(cx, |view, cx| view.save_crew_setup(&setup, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        let composer_input = cx.new(|cx| TextInputState::multiline(cx, "Ask Orbyn anything…"));
        let composer_subscription = cx.subscribe(
            &composer_input,
            |this, _input, event: &TextInputEvent, cx| match event {
                TextInputEvent::Change(text) => {
                    this.state.composer.draft = text.clone().into();
                    cx.notify();
                }
                TextInputEvent::Submit(_) => {
                    this.submit_composer(cx);
                }
            },
        );
        let workbench_view = cx.new(|cx| WorkbenchView::new(build_demo_workbench(), cx));
        let prs_issues_view = cx.new(|_| PrsIssuesView::sample());
        let usage_view = cx.new(|_| UsageView::sample());
        let skills_memory_view = cx.new(|_| SkillsMemoryView::sample());
        let settings_view = cx.new(|_| SettingsView::new(theme_mode, reduce_motion));
        let onboarding_view = cx.new(|_| {
            let mut view = SettingsView::new(theme_mode, reduce_motion);
            view.set_show_onboarding(true);
            view
        });
        let tray_popover_view = cx.new(|_| TrayPopoverView::sample(ShortcutPlatform::current()));

        cx.observe_global::<OrbynThemeContext>(|this, cx| {
            let global = OrbynThemeContext::read(cx);
            let (mode, reduce_motion) = (global.mode, global.reduce_motion);
            let mut changed = false;
            if this.state.theme_mode != mode {
                this.state.set_theme_mode(mode);
                changed = true;
            }
            if this.state.reduce_motion != reduce_motion {
                this.state.set_reduce_motion(reduce_motion);
                changed = true;
            }
            if changed {
                this.settings_view.update(cx, |v, cx| {
                    if v.theme() != mode {
                        v.set_theme(mode);
                    }
                    if v.reduce_motion() != reduce_motion {
                        v.set_reduce_motion(reduce_motion);
                    }
                    cx.notify();
                });
                this.onboarding_view.update(cx, |v, cx| {
                    if v.theme() != mode {
                        v.set_theme(mode);
                    }
                    if v.reduce_motion() != reduce_motion {
                        v.set_reduce_motion(reduce_motion);
                    }
                    cx.notify();
                });
                cx.notify();
            }
        })
        .detach();

        let mut view = Self {
            state,
            runtime,
            supervisor,
            chrome_metrics,
            ui_font_family,
            focus_handle: cx.focus_handle(),
            generation: 0,
            daemon_handle: None,
            composer_input,
            _composer_subscription: composer_subscription,
            pending_prompt: None,
            pending_jump: None,
            active_run_id: None,
            live_thread_ids: HashSet::new(),
            crew_view,
            workbench_view,
            prs_issues_view,
            usage_view,
            skills_memory_view,
            settings_view,
            onboarding_view,
            tray_popover_view,
        };
        view.reconnect(cx);
        view
    }

    /// Returns the root shell [`FocusHandle`] so window startup and overlays can bind keyboard focus.
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus_handle
    }

    /// Aborts any prior daemon worker and initiates a fresh `orbynd` loopback connection + SSE stream.
    pub fn reconnect(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.daemon_handle.take() {
            handle.abort();
        }
        self.generation = self.generation.wrapping_add(1);
        let current_gen = self.generation;
        self.state.connection = ConnectionState::Connecting;
        self.state.reconnect_requested = false;
        self.state.offline_banner_dismissed = false;
        cx.notify();

        let (tx, mut rx) = mpsc::unbounded_channel::<LiveDaemonEvent>();
        let handle = spawn_live_daemon_worker(&self.runtime, Arc::clone(&self.supervisor), tx);
        self.daemon_handle = Some(handle);

        cx.spawn(async move |this, cx| {
            while let Some(msg) = rx.recv().await {
                let keep_going = this.update(cx, |view, cx| {
                    if view.generation != current_gen {
                        return false;
                    }
                    view.handle_live_daemon_event(msg, cx);
                    cx.notify();
                    true
                });

                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Updates global GPUI theme tokens and keeps settings/onboarding views synchronized.
    pub fn apply_theme_mode(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        self.state.set_theme_mode(mode);
        OrbynThemeContext::update_mode(cx, mode);
        self.settings_view.update(cx, |v, cx| {
            v.set_theme(mode);
            cx.notify();
        });
        self.onboarding_view.update(cx, |v, cx| {
            v.set_theme(mode);
            cx.notify();
        });
        cx.notify();
    }

    /// Updates global GPUI reduce-motion preference and keeps settings/onboarding views synchronized.
    pub fn apply_reduce_motion(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.state.set_reduce_motion(enabled);
        cx.update_global::<OrbynThemeContext, _>(|theme, _| {
            theme.reduce_motion = enabled;
        });
        self.settings_view.update(cx, |v, cx| {
            v.set_reduce_motion(enabled);
            cx.notify();
        });
        self.onboarding_view.update(cx, |v, cx| {
            v.set_reduce_motion(enabled);
            cx.notify();
        });
        cx.notify();
    }

    /// Opens a validated `path:line` target in both coordinator state and the live [`WorkbenchView`].
    pub fn open_file_target(&mut self, target: &OpenFileTarget, cx: &mut Context<Self>) -> bool {
        let Some((resolved, source)) = self.state.open_file_target_resolved(target) else {
            self.state.push_toast(
                ToastTone::Warning,
                format!("Rejected unsafe file target: {}", target.display_label()),
            );
            cx.notify();
            return false;
        };

        let path = resolved.path.as_ref();
        let spec = resolved.display_label();

        self.workbench_view.update(cx, |wb, cx| {
            if resolved.line.is_some() {
                if !wb.open_jump_target(spec.as_ref(), &source, cx) {
                    wb.open_file(path, &source, cx);
                }
            } else {
                wb.open_file(path, &source, cx);
            }
        });
        cx.notify();
        true
    }

    /// Executes a Command Palette action ID and applies any GPUI/daemon side effects.
    pub fn execute_command(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if !self.state.execute_command(id) {
            return false;
        }
        let mode = self.state.theme_mode;
        let reduce_motion = self.state.reduce_motion;
        if id.starts_with("theme:") {
            self.apply_theme_mode(mode, cx);
        } else if id == "motion:toggle" {
            self.apply_reduce_motion(reduce_motion, cx);
        } else if self.state.reconnect_requested {
            self.reconnect(cx);
        } else {
            cx.notify();
        }
        true
    }

    /// Handles global shell shortcuts (`⌘K`/`Ctrl+K`, `Escape`) and Command Palette keyboard input.
    pub(crate) fn handle_key_down(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let mods = &ev.keystroke.modifiers;

        if (mods.platform || mods.control) && key.eq_ignore_ascii_case("k") {
            self.state.toggle_command_palette();
            cx.notify();
            return;
        }

        if !self.state.command_palette_open {
            return;
        }

        match key {
            "escape" => {
                self.state.command_palette_open = false;
                self.state.command_query.clear();
                self.state.command_selected_index = 0;
                cx.notify();
            }
            "backspace" => {
                self.state.command_query.pop();
                self.state.command_selected_index = 0;
                cx.notify();
            }
            "down" => {
                let count = self.state.filtered_command_indices().len();
                if count > 0 {
                    self.state.command_selected_index =
                        (self.state.command_selected_index + 1).min(count - 1);
                    cx.notify();
                }
            }
            "up" => {
                self.state.command_selected_index =
                    self.state.command_selected_index.saturating_sub(1);
                cx.notify();
            }
            "enter" => {
                let filtered = self.state.filtered_command_indices();
                if let Some(&item_idx) = filtered.get(self.state.command_selected_index)
                    && let Some(item) = self.state.command_items.get(item_idx)
                {
                    let cmd_id = item.id.clone();
                    self.execute_command(cmd_id.as_ref(), cx);
                }
            }
            _ => {
                if !mods.platform
                    && !mods.control
                    && !mods.alt
                    && let Some(ch) = &ev.keystroke.key_char
                    && !ch.is_empty()
                    && !ch.chars().any(char::is_control)
                {
                    self.state.command_query.push_str(ch);
                    self.state.command_selected_index = 0;
                    cx.notify();
                }
            }
        }
    }
}

pub(crate) fn build_demo_sidebar() -> SidebarState {
    let mk = |id: &str, title: &str, status, settled, unread| SidebarThreadItem {
        id: id.into(),
        title: title.into(),
        status,
        settled,
        unread,
    };
    let projects = vec![
        ProjectGroup {
            id: "proj-orbyn-engineering".into(),
            name: "Orbyn Engineering".into(),
            threads: vec![
                mk(
                    "thread-calm-shell",
                    "Calm native GPUI workspace shell",
                    ThreadStatus::Working,
                    false,
                    false,
                ),
                mk(
                    "thread-daemon-sse",
                    "Reconnect orbynd SSE event stream",
                    ThreadStatus::Waiting,
                    false,
                    true,
                ),
                mk(
                    "thread-path-jump",
                    "Workbench path:line jump confinement",
                    ThreadStatus::Done,
                    false,
                    false,
                ),
                mk(
                    "thread-theme-tokens",
                    "Daylight, Dark, and Dim token audit",
                    ThreadStatus::Done,
                    true,
                    false,
                ),
            ],
        },
        ProjectGroup {
            id: "proj-orbyn-docs".into(),
            name: "Orbyn Docs".into(),
            threads: vec![
                mk(
                    "thread-release-notes",
                    "Native desktop architecture notes",
                    ThreadStatus::Idle,
                    false,
                    false,
                ),
                mk(
                    "thread-shortcuts",
                    "Keyboard shortcut reference",
                    ThreadStatus::Done,
                    true,
                    false,
                ),
            ],
        },
    ];
    let mut sidebar = SidebarState::new(projects);
    sidebar.set_nav(SidebarNavItem::Workspace);
    sidebar.select_thread("thread-calm-shell");
    sidebar
}

/// Builds a pre-seeded [`WorkbenchState`] with sample files and a unified diff so clicking
/// `path:line` targets in the Thread canvas opens real code immediately.
pub fn build_demo_workbench() -> WorkbenchState {
    let mut wb = WorkbenchState::new();
    let shell_src = concat!(
        "//! Orbyn Native GPUI root application shell.\n",
        "use orbyn_native_platform::create_platform_shell;\n",
        "use orbyn_native_theme::ThemeMode;\n\n",
        "pub fn boot_shell() {\n",
        "    let platform = create_platform_shell();\n",
        "    let metrics = platform.chrome_metrics();\n",
        "    let reduce_motion = platform.reduce_motion();\n",
        "    let mode = ThemeMode::Light;\n",
        "    tracing::info!(?mode, titlebar = metrics.titlebar_height_px, reduce_motion, \"shell ready\");\n",
        "}\n",
    );
    let viewer_src = concat!(
        "//! Virtualized syntax-highlighted code viewer with path:line jump targets.\n",
        "pub struct CodeJump { pub path: String, pub line: u32 }\n\n",
        "impl CodeJump {\n",
        "    pub fn new(path: impl Into<String>, line: u32) -> Self {\n",
        "        Self { path: path.into(), line }\n",
        "    }\n",
        "    pub fn is_valid(&self, total_lines: usize) -> bool {\n",
        "        self.line > 0 && (self.line as usize) <= total_lines\n",
        "    }\n",
        "}\n",
    );
    wb.register_file_source("src/shell/mod.rs", shell_src);
    wb.register_file_source("src/workbench/code_viewer.rs", viewer_src);

    let mut src_folder = ExplorerNode::folder("src", "src").with_children(vec![
        ExplorerNode::file("src/shell/mod.rs", "mod.rs").with_badge(GitStatusBadge::Modified),
        ExplorerNode::file("src/workbench/code_viewer.rs", "code_viewer.rs")
            .with_badge(GitStatusBadge::Added),
    ]);
    src_folder.expanded = true;
    wb.explorer.roots = vec![src_folder];

    let sample_diff = concat!(
        "diff --git a/src/shell/mod.rs b/src/shell/mod.rs\n",
        "--- a/src/shell/mod.rs\n+++ b/src/shell/mod.rs\n@@ -1,4 +1,6 @@\n",
        " //! Orbyn Native GPUI root application shell.\n",
        "+use orbyn_native_platform::create_platform_shell;\n",
        "+use orbyn_native_theme::ThemeMode;\n \n pub fn boot_shell() {\n",
    );
    wb.diff_viewer.set_diff_text(sample_diff);
    wb.open_file("src/shell/mod.rs", shell_src);
    wb
}

pub(crate) fn build_demo_messages() -> Vec<ThreadMessage> {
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

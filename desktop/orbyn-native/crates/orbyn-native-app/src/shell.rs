//! Phase 0 Orbyn Native GPUI shell view: unified titlebar, theme switcher,
//! live `orbynd` `/api/info` + SSE status, and calm disconnected recovery state.

use std::sync::{Arc, Mutex};

use futures_util::StreamExt;
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_contracts::ServerInfo;
use orbyn_native_client::OrbyndSupervisor;
use orbyn_native_platform::PlatformInfo;
use orbyn_native_theme::ThemeMode;
use orbyn_native_ui::{OrbynThemeContext, to_gpui_hsla};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

use crate::discover_or_spawn_orbynd;

/// Live connection state of the shell toward `orbynd`.
#[derive(Debug, Clone)]
pub enum ConnectionState {
    Connecting,
    Connected {
        endpoint: String,
        info: Box<ServerInfo>,
        sse_events: u64,
        last_event: Option<String>,
    },
    Disconnected {
        reason: String,
    },
}

enum ShellMessage {
    Connected {
        endpoint: String,
        info: Box<ServerInfo>,
    },
    SseEvent {
        label: String,
    },
    Disconnected {
        reason: String,
    },
}

/// Root GPUI view for Phase 0 Orbyn Native.
pub struct OrbynShellView {
    runtime: Arc<Runtime>,
    supervisor: Arc<Mutex<Option<OrbyndSupervisor>>>,
    platform: PlatformInfo,
    connection: ConnectionState,
    generation: u64,
    worker_abort: Option<tokio::task::AbortHandle>,
}

impl Drop for OrbynShellView {
    fn drop(&mut self) {
        if let Some(handle) = self.worker_abort.take() {
            handle.abort();
        }
    }
}

impl OrbynShellView {
    pub fn new(
        runtime: Arc<Runtime>,
        supervisor: Arc<Mutex<Option<OrbyndSupervisor>>>,
        platform: PlatformInfo,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self {
            runtime,
            supervisor,
            platform,
            connection: ConnectionState::Connecting,
            generation: 0,
            worker_abort: None,
        };
        view.reconnect(cx);
        view
    }

    fn reconnect(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.worker_abort.take() {
            handle.abort();
        }
        self.generation = self.generation.wrapping_add(1);
        let current_gen = self.generation;
        self.connection = ConnectionState::Connecting;
        cx.notify();

        let (tx, mut rx) = mpsc::unbounded_channel::<ShellMessage>();
        let runtime = Arc::clone(&self.runtime);
        let supervisor_slot = Arc::clone(&self.supervisor);

        let join_handle = runtime.spawn(async move {
            let client_result = tokio::task::spawn_blocking(move || {
                let mut guard = supervisor_slot
                    .lock()
                    .map_err(|_| "internal supervisor lock poisoned".to_string())?;
                if let Some(mut old) = guard.take() {
                    old.shutdown();
                }
                let sup = discover_or_spawn_orbynd()?;
                let endpoint = sup.startup().url.as_str().trim_end_matches('/').to_owned();
                let client = sup.client().map_err(|err| err.to_string())?;
                *guard = Some(sup);
                Ok::<_, String>((endpoint, client))
            })
            .await
            .map_err(|err| format!("connection worker failed: {err}"))
            .and_then(|res| res);

            let (endpoint, client) = match client_result {
                Ok(pair) => pair,
                Err(reason) => {
                    let _ = tx.send(ShellMessage::Disconnected { reason });
                    return;
                }
            };

            let info = match client.info().await {
                Ok(info) => info,
                Err(err) => {
                    let _ = tx.send(ShellMessage::Disconnected {
                        reason: format!("Failed to reach {endpoint}/api/info: {err}"),
                    });
                    return;
                }
            };

            let _ = tx.send(ShellMessage::Connected {
                endpoint,
                info: Box::new(info),
            });

            match client.stream_events().await {
                Ok(mut stream) => {
                    while let Some(item) = stream.next().await {
                        match item {
                            Ok(event) => {
                                let label = event.event.unwrap_or_else(|| "message".into());
                                if tx.send(ShellMessage::SseEvent { label }).is_err() {
                                    break;
                                }
                            }
                            Err(err) => {
                                let _ = tx.send(ShellMessage::Disconnected {
                                    reason: format!("SSE stream ended: {err}"),
                                });
                                break;
                            }
                        }
                    }
                }
                Err(err) => {
                    tracing::debug!(%err, "SSE stream unavailable after /api/info succeeded");
                }
            }
        });
        self.worker_abort = Some(join_handle.abort_handle());

        cx.spawn(async move |this, cx| {
            while let Some(msg) = rx.recv().await {
                let keep_going = this.update(cx, |view, cx| {
                    if view.generation != current_gen {
                        return false;
                    }
                    match msg {
                        ShellMessage::Connected { endpoint, info } => {
                            view.connection = ConnectionState::Connected {
                                endpoint,
                                info,
                                sse_events: 0,
                                last_event: None,
                            };
                        }
                        ShellMessage::SseEvent { label } => {
                            if let ConnectionState::Connected {
                                sse_events,
                                last_event,
                                ..
                            } = &mut view.connection
                            {
                                *sse_events += 1;
                                *last_event = Some(label);
                            }
                        }
                        ShellMessage::Disconnected { reason } => {
                            view.connection = ConnectionState::Disconnected { reason };
                        }
                    }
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

    fn render_titlebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = OrbynThemeContext::read(cx).clone();
        let c = theme.tokens.colors;
        let leading_inset = self.platform.titlebar_leading_inset_px();

        let (pill_label, pill_dot) = match &self.connection {
            ConnectionState::Connected { .. } => ("Connected", c.success),
            ConnectionState::Connecting => ("Connecting…", c.warning),
            ConnectionState::Disconnected { .. } => ("Disconnected", c.danger),
        };

        let mut theme_buttons = div().flex().items_center().gap(px(4.0));
        for mode in ThemeMode::ALL {
            let active = theme.mode == mode;
            let bg = if active { c.accent } else { c.hover };
            let fg = if active { c.on_accent } else { c.ink_muted };
            let id = SharedString::from(format!("theme-btn-{}", mode.id()));

            theme_buttons = theme_buttons.child(
                div()
                    .id(id)
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(theme.tokens.radii.sm))
                    .bg(to_gpui_hsla(bg))
                    .text_color(to_gpui_hsla(fg))
                    .text_size(px(theme.tokens.typography.meta))
                    .cursor_pointer()
                    .on_click(cx.listener(move |_view, _event, _window, cx| {
                        OrbynThemeContext::update_mode(cx, mode);
                        cx.notify();
                    }))
                    .child(mode.label()),
            );
        }

        div()
            .h(px(theme.tokens.spacing.titlebar_height))
            .w_full()
            .pl(px(leading_inset))
            .pr(px(14.0))
            .flex()
            .items_center()
            .justify_between()
            .bg(to_gpui_hsla(c.surface))
            .border_b_1()
            .border_color(to_gpui_hsla(c.border))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .size(px(10.0))
                            .rounded(px(theme.tokens.radii.pill))
                            .bg(to_gpui_hsla(c.bot.build)),
                    )
                    .child(
                        div()
                            .text_size(px(theme.tokens.typography.body))
                            .text_color(to_gpui_hsla(c.ink))
                            .child("Orbyn Native"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .px(px(10.0))
                            .py(px(3.0))
                            .rounded(px(theme.tokens.radii.pill))
                            .bg(to_gpui_hsla(c.hover))
                            .border_1()
                            .border_color(to_gpui_hsla(c.border))
                            .child(
                                div()
                                    .size(px(7.0))
                                    .rounded(px(theme.tokens.radii.pill))
                                    .bg(to_gpui_hsla(pill_dot)),
                            )
                            .child(
                                div()
                                    .text_size(px(theme.tokens.typography.caption))
                                    .text_color(to_gpui_hsla(c.ink_muted))
                                    .child(pill_label),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(theme_buttons)
                    .child(
                        div()
                            .id("reconnect-titlebar-btn")
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(theme.tokens.radii.sm))
                            .bg(to_gpui_hsla(c.elevated))
                            .border_1()
                            .border_color(to_gpui_hsla(c.border_strong))
                            .text_size(px(theme.tokens.typography.meta))
                            .text_color(to_gpui_hsla(c.ink))
                            .cursor_pointer()
                            .on_click(cx.listener(|view, _event, _window, cx| {
                                view.reconnect(cx);
                            }))
                            .child("Reconnect"),
                    ),
            )
    }

    fn render_main_canvas(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = OrbynThemeContext::read(cx).clone();
        let c = theme.tokens.colors;

        let card = match &self.connection {
            ConnectionState::Connected {
                endpoint,
                info,
                sse_events,
                last_event,
            } => {
                let channel = info
                    .channel
                    .as_ref()
                    .map(|ch| format!("{ch:?}"))
                    .unwrap_or_else(|| "stable".into());
                let stream_ver = info
                    .stream
                    .map(|v| format!("v{v}"))
                    .unwrap_or_else(|| "none".into());
                let sse_summary = match last_event {
                    Some(last) => format!("{sse_events} received (last: {last})"),
                    None => format!("{sse_events} received"),
                };

                div()
                    .w(px(560.0))
                    .p(px(24.0))
                    .rounded(px(theme.tokens.radii.lg))
                    .bg(to_gpui_hsla(c.elevated))
                    .border_1()
                    .border_color(to_gpui_hsla(c.border_strong))
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(
                        div()
                            .text_size(px(theme.tokens.typography.heading))
                            .text_color(to_gpui_hsla(c.ink))
                            .child("Connected to orbynd"),
                    )
                    .child(
                        div()
                            .text_size(px(theme.tokens.typography.body))
                            .text_color(to_gpui_hsla(c.ink_muted))
                            .child(format!("Loopback daemon at {endpoint}")),
                    )
                    .child(meta_row("Version", &info.version, &theme))
                    .child(meta_row("Environment", &info.environment_label, &theme))
                    .child(meta_row("Platform", &info.platform, &theme))
                    .child(meta_row("Channel", &channel, &theme))
                    .child(meta_row("Stream protocol", &stream_ver, &theme))
                    .child(meta_row("SSE events", &sse_summary, &theme))
            }
            ConnectionState::Connecting => div()
                .w(px(520.0))
                .p(px(24.0))
                .rounded(px(theme.tokens.radii.lg))
                .bg(to_gpui_hsla(c.elevated))
                .border_1()
                .border_color(to_gpui_hsla(c.border_strong))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(theme.tokens.typography.heading))
                        .text_color(to_gpui_hsla(c.ink))
                        .child("Connecting to orbynd…"),
                )
                .child(
                    div()
                        .text_size(px(theme.tokens.typography.body))
                        .text_color(to_gpui_hsla(c.ink_muted))
                        .child("Checking local loopback service.json and querying /api/info."),
                ),
            ConnectionState::Disconnected { reason } => div()
                .w(px(540.0))
                .p(px(24.0))
                .rounded(px(theme.tokens.radii.lg))
                .bg(to_gpui_hsla(c.elevated))
                .border_1()
                .border_color(to_gpui_hsla(c.border_strong))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(
                    div()
                        .text_size(px(theme.tokens.typography.heading))
                        .text_color(to_gpui_hsla(c.ink))
                        .child("orbynd is not connected"),
                )
                .child(
                    div()
                        .text_size(px(theme.tokens.typography.body))
                        .text_color(to_gpui_hsla(c.ink_muted))
                        .child(reason.clone()),
                )
                .child(
                    div().pt(px(4.0)).child(
                        div()
                            .id("reconnect-card-btn")
                            .px(px(14.0))
                            .py(px(8.0))
                            .rounded(px(theme.tokens.radii.md))
                            .bg(to_gpui_hsla(c.accent))
                            .text_color(to_gpui_hsla(c.on_accent))
                            .text_size(px(theme.tokens.typography.body))
                            .cursor_pointer()
                            .on_click(cx.listener(|view, _event, _window, cx| {
                                view.reconnect(cx);
                            }))
                            .child("Reconnect to orbynd"),
                    ),
                ),
        };

        div()
            .flex_1()
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.0))
            .child(card)
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = OrbynThemeContext::read(cx);
        let c = theme.tokens.colors;
        let status = format!(
            "OS: {}  •  Backdrop: {}  •  Theme: {}  •  Shortcut: {}",
            self.platform.os_name,
            self.platform.default_backdrop.label(),
            theme.mode.label(),
            self.platform.format_shortcut("K"),
        );

        div()
            .h(px(28.0))
            .w_full()
            .px(px(14.0))
            .flex()
            .items_center()
            .justify_between()
            .bg(to_gpui_hsla(c.surface))
            .border_t_1()
            .border_color(to_gpui_hsla(c.border))
            .text_size(px(theme.tokens.typography.caption))
            .text_color(to_gpui_hsla(c.ink_muted))
            .child(status)
            .child("Phase 0 — Orbyn Native GPUI")
    }
}

fn meta_row(label: &str, value: &str, theme: &OrbynThemeContext) -> impl IntoElement {
    let c = theme.tokens.colors;
    div()
        .w_full()
        .py(px(6.0))
        .border_t_1()
        .border_color(to_gpui_hsla(c.border))
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_size(px(theme.tokens.typography.meta))
                .text_color(to_gpui_hsla(c.ink_muted))
                .child(label.to_owned()),
        )
        .child(
            div()
                .text_size(px(theme.tokens.typography.meta))
                .text_color(to_gpui_hsla(c.ink))
                .child(value.to_owned()),
        )
}

impl Render for OrbynShellView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = OrbynThemeContext::read(cx).tokens.colors;
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(to_gpui_hsla(c.canvas))
            .text_color(to_gpui_hsla(c.ink))
            .child(self.render_titlebar(cx))
            .child(self.render_main_canvas(cx))
            .child(self.render_footer(cx))
    }
}

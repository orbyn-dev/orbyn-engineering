//! Authenticated RPC dispatch and `Hello` handshake validation for `orbyn-computer-helper`.

#![cfg(unix)]

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use orbyn_computer::{
    ComputerError, DesktopDriver, HELPER_PROTOCOL_VERSION, HelperErrorKind, HelperEvent,
    HelperHealth, HelperPayload, HelperRequest, HelperRequestEnvelope, HelperResult,
    ObserveOptions, constant_time_eq,
};
use tokio::sync::{broadcast, watch};

use crate::permissions::{PermissionBackend, current_platform_name};
use crate::safety::SafetyBackend;

pub(crate) struct SharedState {
    pub auth_token: String,
    pub max_frame_bytes: usize,
    pub driver: Arc<dyn DesktopDriver>,
    pub permissions: Arc<dyn PermissionBackend>,
    pub safety: Arc<dyn SafetyBackend>,
    pub events_tx: broadcast::Sender<HelperEvent>,
    pub shutdown_tx: watch::Sender<bool>,
    pub authenticated_connections: AtomicUsize,
}

pub(crate) fn authenticate_hello(
    envelope: &HelperRequestEnvelope,
    expected_token: &str,
) -> (HelperResult, bool) {
    match &envelope.request {
        HelperRequest::Hello {
            protocol_version,
            token,
        } => {
            if *protocol_version != HELPER_PROTOCOL_VERSION {
                return (
                    HelperResult::err(
                        HelperErrorKind::ProtocolMismatch,
                        format!(
                            "unsupported protocol version {protocol_version}; expected {HELPER_PROTOCOL_VERSION}"
                        ),
                    ),
                    false,
                );
            }
            let envelope_token_ok = envelope
                .auth_token
                .as_deref()
                .is_none_or(|t| constant_time_eq(t.as_bytes(), expected_token.as_bytes()));
            if !envelope_token_ok || !constant_time_eq(token.as_bytes(), expected_token.as_bytes())
            {
                return (
                    HelperResult::err(HelperErrorKind::Unauthorized, "invalid helper auth token"),
                    false,
                );
            }
            (
                HelperResult::ok(HelperPayload::Hello {
                    protocol_version: HELPER_PROTOCOL_VERSION,
                    helper_pid: std::process::id(),
                }),
                true,
            )
        }
        _ => (
            HelperResult::err(
                HelperErrorKind::Unauthorized,
                "authentication required: send hello first",
            ),
            false,
        ),
    }
}

pub(crate) async fn dispatch_authenticated(
    envelope: &HelperRequestEnvelope,
    shared: &SharedState,
    input_ticket: Option<u64>,
) -> HelperResult {
    if matches!(
        &envelope.request,
        HelperRequest::ActivateWindow { .. }
            | HelperRequest::Pointer { .. }
            | HelperRequest::Key { .. }
            | HelperRequest::Paste { .. }
            | HelperRequest::AxAction { .. }
            | HelperRequest::LaunchApp { .. }
            | HelperRequest::CloseApp { .. }
    ) && (input_ticket.is_none() || shared.safety.input_ticket() != input_ticket)
    {
        return HelperResult::err(
            HelperErrorKind::Unavailable,
            "Computer Use is paused or unarmed. Check Accessibility and Input Monitoring for Orbyn Computer Use in System Settings, then start a new session.",
        );
    }
    match &envelope.request {
        HelperRequest::Hello { .. } => authenticate_hello(envelope, &shared.auth_token).0,
        HelperRequest::Health => HelperResult::ok(HelperPayload::Health(HelperHealth {
            protocol_version: HELPER_PROTOCOL_VERSION,
            pid: std::process::id(),
            platform: current_platform_name().to_owned(),
        })),
        HelperRequest::Shutdown => HelperResult::ok(HelperPayload::Ack),
        HelperRequest::PermissionsStatus => {
            let status = shared.permissions.status().await;
            HelperResult::ok(HelperPayload::PermissionsStatus(status))
        }
        HelperRequest::PermissionsOpenPane { pane } => {
            match shared.permissions.open_pane(*pane).await {
                Ok(()) => {
                    let updated = shared.permissions.status().await;
                    let _ = shared
                        .events_tx
                        .send(HelperEvent::PermissionsUpdated(updated));
                    HelperResult::ok(HelperPayload::Ack)
                }
                Err(err) => HelperResult::err(HelperErrorKind::Internal, err),
            }
        }
        HelperRequest::DriverPermissions => map_driver(
            shared.driver.permissions().await,
            HelperPayload::DriverPermissions,
        ),
        HelperRequest::ListApps => map_driver(shared.driver.list_apps().await, HelperPayload::Apps),
        HelperRequest::ListWindows { app_id } => match app_id {
            Some(id) => map_driver(shared.driver.list_windows(id).await, HelperPayload::Windows),
            None => match shared.driver.list_apps().await {
                Ok(apps) => {
                    let mut seen_ids = HashSet::new();
                    let mut all_windows = Vec::new();
                    for app in apps {
                        if let Ok(windows) = shared.driver.list_windows(&app.id).await {
                            for window in windows {
                                if seen_ids.insert(window.id) {
                                    all_windows.push(window);
                                }
                            }
                        }
                    }
                    HelperResult::ok(HelperPayload::Windows(all_windows))
                }
                Err(err) => HelperResult::from_computer_error(err),
            },
        },
        HelperRequest::ResolveWindow { window_id } => map_driver(
            shared.driver.resolve_window(*window_id).await,
            HelperPayload::Window,
        ),
        HelperRequest::ListDisplays => {
            map_driver(shared.driver.list_displays().await, HelperPayload::Displays)
        }
        HelperRequest::CaptureDisplay { display_id } => map_driver(
            shared.driver.capture_display(*display_id).await,
            HelperPayload::Screenshot,
        ),
        HelperRequest::ObserveWindow {
            window_id,
            max_elements,
            max_depth,
            include_screenshot,
            include_ocr,
        } => {
            let options = ObserveOptions {
                max_elements: *max_elements,
                max_depth: *max_depth,
                include_screenshot: *include_screenshot,
                include_ocr: *include_ocr,
            };
            map_driver(
                shared.driver.observe_window(*window_id, options).await,
                HelperPayload::Observation,
            )
        }
        HelperRequest::CaptureWindow { window_id } => map_driver(
            shared.driver.capture_window(*window_id).await,
            HelperPayload::Screenshot,
        ),
        HelperRequest::FocusedElement { window_id } => map_driver(
            shared.driver.focused_element(*window_id).await,
            HelperPayload::FocusedElement,
        ),
        HelperRequest::ActivateWindow { window_id } => {
            map_driver(shared.driver.activate_window(*window_id).await, |()| {
                HelperPayload::Ack
            })
        }
        HelperRequest::Pointer { window_id, action } => map_driver(
            shared.driver.pointer(*window_id, action.clone()).await,
            |()| HelperPayload::Ack,
        ),
        HelperRequest::Key { window_id, action } => {
            map_driver(shared.driver.key(*window_id, action.clone()).await, |()| {
                HelperPayload::Ack
            })
        }
        HelperRequest::Paste {
            window_id,
            text,
            options,
        } => map_driver(
            shared.driver.paste(*window_id, text, options.clone()).await,
            HelperPayload::PasteResult,
        ),
        HelperRequest::AxAction {
            window_id,
            snapshot_id,
            element_id,
            action,
        } => map_driver(
            shared
                .driver
                .ax_action(*window_id, snapshot_id, element_id, action.clone())
                .await,
            |()| HelperPayload::Ack,
        ),
        HelperRequest::LaunchApp { bundle_or_name } => map_driver(
            shared.driver.launch_app(bundle_or_name).await,
            HelperPayload::App,
        ),
        HelperRequest::CloseApp { app_id } => {
            map_driver(shared.driver.close_app(app_id).await, |()| {
                HelperPayload::Ack
            })
        }
        HelperRequest::StreamStart { display_id, config } => map_driver(
            shared
                .driver
                .stream_start(*display_id, config.clone())
                .await,
            |display_id| HelperPayload::StreamStarted { display_id },
        ),
        HelperRequest::StreamStop => {
            map_driver(shared.driver.stream_stop().await, |()| HelperPayload::Ack)
        }
        HelperRequest::StreamLatest { since_seq } => map_driver(
            shared.driver.stream_latest(*since_seq).await,
            HelperPayload::StreamFrame,
        ),
        HelperRequest::SafetyStart {
            pointer_pause,
            double_esc_abort,
            initial_anchor,
        } => {
            let status = shared
                .safety
                .start(*pointer_pause, *double_esc_abort, *initial_anchor);
            if !status.active && !status.paused_by_human && !status.aborted_by_esc {
                return HelperResult::err(
                    HelperErrorKind::Unavailable,
                    "Cannot monitor human input. Allow Accessibility and Input Monitoring for Orbyn Computer Use in System Settings, then restart Computer Use.",
                );
            }
            HelperResult::ok(HelperPayload::SafetyStatus(status))
        }
        HelperRequest::SafetyConfigure {
            pointer_pause,
            double_esc_abort,
        } => HelperResult::ok(HelperPayload::SafetyStatus(
            shared.safety.configure(*pointer_pause, *double_esc_abort),
        )),
        HelperRequest::SafetyStop => {
            HelperResult::ok(HelperPayload::SafetyStatus(shared.safety.stop()))
        }
        HelperRequest::SafetyPanicStop => {
            HelperResult::ok(HelperPayload::SafetyStatus(shared.safety.panic_stop()))
        }
        HelperRequest::SafetyStatus => {
            HelperResult::ok(HelperPayload::SafetyStatus(shared.safety.status()))
        }
    }
}

fn map_driver<T, F>(res: Result<T, ComputerError>, wrap: F) -> HelperResult
where
    F: FnOnce(T) -> HelperPayload,
{
    match res {
        Ok(value) => HelperResult::ok(wrap(value)),
        Err(err) => HelperResult::from_computer_error(err),
    }
}

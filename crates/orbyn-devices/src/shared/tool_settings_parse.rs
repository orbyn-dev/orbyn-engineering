//! Read-back, validation, preparation, and tool-output parsing for Device tools
//! settings (`tool_settings.rs`).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use orbyn_contracts::{
    AppearanceMode, Device, DevicePlatform, DeviceToolChange, DeviceToolsState, PermissionDecision,
    ToolsAppearance, ToolsPermission, ToolsPush, ToolsText,
};
use orbyn_util::error::Result;

use super::{PreparedChange, PreparedLocation, table};
use crate::{
    DeviceRef, Devices, STDOUT_CAP, Tool, action_unsupported, invalid_action, tool_failed,
};

impl Devices {
    pub(super) async fn read_tools_state(
        &self,
        reference: &DeviceRef,
        device: &Device,
        tool: &Tool,
        tool_id: &str,
        exit: &mut Option<i32>,
    ) -> DeviceToolsState {
        let platform = device.platform;
        let appearance = table::appearance_read(platform, tool_id);
        let mode = self
            .read_value(tool, &appearance, exit)
            .await
            .and_then(|text| appearance_mode(platform, &text));
        let contrast = table::increase_contrast_read(platform, tool_id);
        let increase_contrast = self
            .read_value(tool, &contrast, exit)
            .await
            .and_then(|text| increase_contrast(platform, &text));
        let reduce_motion = match table::reduce_motion_read(platform, tool_id) {
            Some(argv) => self
                .read_value(tool, &argv, exit)
                .await
                .and_then(|text| reduce_motion(&text)),
            None => None,
        };
        let text_command = table::text_read(platform, tool_id);
        let text = self.read_value(tool, &text_command, exit).await;
        // ToolsText has no null step; the platform's default step is the one
        // representable answer when its value is not readable.
        let step = text
            .as_deref()
            .and_then(|text| text_step(platform, text))
            .unwrap_or_else(|| table::text_default_step(platform));
        let apps = self
            .read_user_apps(platform, tool, tool_id, exit)
            .await
            .unwrap_or_default();
        let decisions = self
            .read_permission_decisions(platform, tool, tool_id, &apps, exit)
            .await;
        let permissions = permission_rows(platform, &apps, &decisions);
        let push_apps = if platform == DevicePlatform::Ios {
            apps
        } else {
            Vec::new()
        };
        DeviceToolsState {
            controls: table::controls(platform).to_vec(),
            appearance: ToolsAppearance {
                mode,
                increase_contrast,
                reduce_motion,
            },
            text: ToolsText {
                step,
                name: table::text_name(platform, step)
                    .unwrap_or("Default")
                    .to_owned(),
                bold: None,
            },
            location: self.location_state(platform, &reference.id),
            permissions,
            push: ToolsPush { apps: push_apps },
        }
    }

    /// One fixed read under the action timeout. A non-zero exit or an error is
    /// `None`: the field is Unknown, never a guess and never a client error.
    pub(super) async fn read_value(
        &self,
        tool: &Tool,
        argv: &[String],
        exit: &mut Option<i32>,
    ) -> Option<String> {
        self.read_value_within(tool, argv, self.timeouts.action, exit)
            .await
    }

    async fn read_value_within(
        &self,
        tool: &Tool,
        argv: &[String],
        timeout: Duration,
        exit: &mut Option<i32>,
    ) -> Option<String> {
        match self.run_tool(tool, argv, timeout, STDOUT_CAP).await {
            Ok(output) => {
                *exit = output.status.code();
                if output.status.success() {
                    Some(String::from_utf8_lossy(&output.stdout).into_owned())
                } else {
                    None
                }
            }
            Err(_) => {
                *exit = None;
                None
            }
        }
    }

    pub(super) async fn read_user_apps(
        &self,
        platform: DevicePlatform,
        tool: &Tool,
        tool_id: &str,
        exit: &mut Option<i32>,
    ) -> Option<Vec<String>> {
        let argv = table::apps_read(platform, tool_id);
        let text = self.read_value(tool, &argv, exit).await?;
        Some(match platform {
            DevicePlatform::Android => android_apps(&text),
            DevicePlatform::Ios => ios_apps(&text),
        })
    }

    /// The runtime decision of each app's permissions, for the first 20 apps. Android reads
    /// `dumpsys package <pkg>` once per app; a failed or unparseable read leaves that app's
    /// decisions out, so its rows stay Unknown. All the reads share one action timeout, so a
    /// hung device costs at most that long (the writer slot is held for the read-back); apps
    /// not reached in time stay Unknown. iOS has no `simctl` read, so it is always empty.
    async fn read_permission_decisions(
        &self,
        platform: DevicePlatform,
        tool: &Tool,
        tool_id: &str,
        apps: &[String],
        exit: &mut Option<i32>,
    ) -> HashMap<String, HashMap<String, PermissionDecision>> {
        let mut decisions = HashMap::new();
        if platform != DevicePlatform::Android {
            return decisions;
        }
        let deadline = Instant::now() + self.timeouts.action;
        for app in apps.iter().take(MAX_PERMISSION_APPS) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let argv = table::permission_read(tool_id, app);
            if let Some(text) = self.read_value_within(tool, &argv, remaining, exit).await {
                let _ = decisions.insert(app.clone(), runtime_decisions(&text));
            }
        }
        decisions
    }

    pub(super) async fn write_change(
        &self,
        reference: &DeviceRef,
        device: &Device,
        tool: &Tool,
        tool_id: &str,
        change: &PreparedChange,
        exit: &mut Option<i32>,
    ) -> Result<()> {
        // The app must be one the platform just reported, not text the client
        // chose. A failed installed-list read is a tool failure, not a refusal of
        // the client's value.
        if let PreparedChange::Permission { app, .. } = change {
            let Some(apps) = self
                .read_user_apps(device.platform, tool, tool_id, exit)
                .await
            else {
                return Err(tool_failed());
            };
            if !apps
                .iter()
                .any(|installed| installed.as_str() == app.as_str())
            {
                return Err(invalid_action());
            }
        }
        let Some(commands) = table::change_commands(device.platform, change, tool_id) else {
            return Err(action_unsupported());
        };
        *exit = None;
        self.execute(
            tool,
            device.platform,
            &commands,
            self.timeouts.action,
            STDOUT_CAP,
            exit,
        )
        .await?;
        if let PreparedChange::Location(location) = change {
            self.remember_location(&reference.id, location);
        }
        Ok(())
    }
}

pub(super) fn validate_common(change: &DeviceToolChange) -> Result<()> {
    match change {
        DeviceToolChange::TextSize { step } if !(1..=12).contains(step) => Err(invalid_action()),
        DeviceToolChange::Location {
            place,
            latitude,
            longitude,
        } => validate_location(place.as_deref(), *latitude, *longitude),
        DeviceToolChange::Permission { app, .. } if !table::valid_app_id(app) => {
            Err(invalid_action())
        }
        _ => Ok(()),
    }
}

fn validate_location(
    place: Option<&str>,
    latitude: Option<f64>,
    longitude: Option<f64>,
) -> Result<()> {
    match (place, latitude, longitude) {
        (Some(name), None, None) => table::find_place(name)
            .map(|_| ())
            .ok_or_else(invalid_action),
        (None, Some(latitude), Some(longitude)) => validate_coordinates(latitude, longitude),
        (None, None, None) => Ok(()),
        _ => Err(invalid_action()),
    }
}

fn validate_coordinates(latitude: f64, longitude: f64) -> Result<()> {
    if latitude.is_finite()
        && longitude.is_finite()
        && (-90.0..=90.0).contains(&latitude)
        && (-180.0..=180.0).contains(&longitude)
    {
        Ok(())
    } else {
        Err(invalid_action())
    }
}

pub(super) fn prepare(
    platform: DevicePlatform,
    change: DeviceToolChange,
) -> Result<PreparedChange> {
    match change {
        DeviceToolChange::Appearance { mode } => Ok(PreparedChange::Appearance(mode)),
        DeviceToolChange::IncreaseContrast { on } => Ok(PreparedChange::IncreaseContrast(on)),
        DeviceToolChange::ReduceMotion { on } => match platform {
            DevicePlatform::Android => Ok(PreparedChange::ReduceMotion(on)),
            DevicePlatform::Ios => Err(action_unsupported()),
        },
        DeviceToolChange::TextSize { step } => {
            if table::text_name(platform, step).is_none() {
                return Err(invalid_action());
            }
            Ok(PreparedChange::TextSize { step })
        }
        DeviceToolChange::Bold { .. } => Err(action_unsupported()),
        DeviceToolChange::Location {
            place,
            latitude,
            longitude,
        } => prepare_location(platform, place, latitude, longitude),
        DeviceToolChange::Permission { app, id, decision } => {
            let permission = table::permission(platform, &id).ok_or_else(invalid_action)?;
            if platform == DevicePlatform::Android && decision == PermissionDecision::Reset {
                return Err(action_unsupported());
            }
            Ok(PreparedChange::Permission {
                permission,
                app,
                decision,
            })
        }
    }
}

fn prepare_location(
    platform: DevicePlatform,
    place: Option<String>,
    latitude: Option<f64>,
    longitude: Option<f64>,
) -> Result<PreparedChange> {
    match (place, latitude, longitude) {
        (Some(name), None, None) => {
            let place = table::find_place(&name).ok_or_else(invalid_action)?;
            Ok(PreparedChange::Location(PreparedLocation::Set {
                place: Some(place.name),
                latitude: place.latitude,
                longitude: place.longitude,
            }))
        }
        (None, Some(latitude), Some(longitude)) => {
            validate_coordinates(latitude, longitude)?;
            Ok(PreparedChange::Location(PreparedLocation::Set {
                place: None,
                latitude,
                longitude,
            }))
        }
        (None, None, None) => match platform {
            DevicePlatform::Ios => Ok(PreparedChange::Location(PreparedLocation::Clear)),
            DevicePlatform::Android => Err(action_unsupported()),
        },
        _ => Err(invalid_action()),
    }
}

pub(super) fn valid_push_payload(payload: &str) -> bool {
    if payload.chars().count() > 4000 {
        return false;
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(payload) else {
        return false;
    };
    value
        .as_object()
        .and_then(|object| object.get("aps"))
        .is_some_and(serde_json::Value::is_object)
}

fn appearance_mode(platform: DevicePlatform, text: &str) -> Option<AppearanceMode> {
    match platform {
        DevicePlatform::Android => {
            let text = text.trim();
            let value = text
                .strip_prefix("Night mode:")
                .map(str::trim)
                .unwrap_or(text);
            match value {
                "yes" => Some(AppearanceMode::Dark),
                "no" => Some(AppearanceMode::Light),
                _ => None,
            }
        }
        DevicePlatform::Ios => match text.trim() {
            "light" => Some(AppearanceMode::Light),
            "dark" => Some(AppearanceMode::Dark),
            _ => None,
        },
    }
}

fn increase_contrast(platform: DevicePlatform, text: &str) -> Option<bool> {
    match platform {
        DevicePlatform::Android => match text.trim() {
            "1" => Some(true),
            "0" | "" | "null" => Some(false),
            _ => None,
        },
        DevicePlatform::Ios => match text.trim() {
            "enabled" => Some(true),
            "disabled" => Some(false),
            _ => None,
        },
    }
}

fn reduce_motion(text: &str) -> Option<bool> {
    let value = text.trim();
    if value.is_empty() || value.eq_ignore_ascii_case("null") {
        return Some(false);
    }
    let scale: f64 = value.parse().ok()?;
    scale.is_finite().then_some(scale == 0.0)
}

fn text_step(platform: DevicePlatform, text: &str) -> Option<u8> {
    match platform {
        DevicePlatform::Android => table::android_text_step(text),
        DevicePlatform::Ios => table::ios_text_step(text),
    }
}

/// Apps whose permission rows are listed, and so read.
const MAX_PERMISSION_APPS: usize = 20;

/// The Android user `pm grant` and `pm revoke` act on: they run without `--user`.
const WRITE_USER: u32 = 0;

/// The `N` of a `User N: ...` heading line in a `dumpsys package` document.
fn user_heading(line: &str) -> Option<u32> {
    let (number, _) = line.strip_prefix("User ")?.split_once(':')?;
    number.parse().ok()
}

/// The decision of each runtime permission in a `dumpsys package` document, by permission constant.
/// Only the `User 0` block counts (the user the writes act on), so another user's decision never
/// overwrites it, whatever the block order. Only the lines directly under a `runtime permissions:` heading count, and a line that is not
/// `<name>: granted=true|false` ends the block, so install permissions and other sections never
/// leak in. `granted=true` is a grant and `granted=false` a revoke; anything else is left out.
fn runtime_decisions(text: &str) -> HashMap<String, PermissionDecision> {
    let mut decisions = HashMap::new();
    let mut inside = false;
    let mut user = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(number) = user_heading(line) {
            user = Some(number);
            inside = false;
            continue;
        }
        if line == "runtime permissions:" {
            inside = user == Some(WRITE_USER);
            continue;
        }
        if !inside {
            continue;
        }
        let Some((name, rest)) = line.split_once(": granted=") else {
            inside = false;
            continue;
        };
        let value = rest.split([',', ' ']).next().unwrap_or_default();
        let decision = match value {
            "true" => PermissionDecision::Grant,
            "false" => PermissionDecision::Revoke,
            _ => continue,
        };
        if !name.contains(char::is_whitespace) {
            let _ = decisions.insert(name.to_owned(), decision);
        }
    }
    decisions
}

fn permission_rows(
    platform: DevicePlatform,
    apps: &[String],
    decisions: &HashMap<String, HashMap<String, PermissionDecision>>,
) -> Vec<ToolsPermission> {
    let fixed = table::permissions(platform);
    let mut rows = Vec::new();
    for app in apps.iter().take(MAX_PERMISSION_APPS) {
        for permission in fixed {
            rows.push(ToolsPermission {
                id: permission.id.to_owned(),
                name: permission.name.to_owned(),
                app: app.as_str().to_owned(),
                asked_once: None,
                decision: decisions
                    .get(app)
                    .and_then(|app| app.get(permission.target))
                    .copied(),
            });
        }
    }
    rows
}

fn android_apps(text: &str) -> Vec<String> {
    sorted_apps(
        text.lines()
            .filter_map(|line| line.trim().strip_prefix("package:"))
            .map(str::to_owned)
            .collect(),
    )
}

fn ios_apps(text: &str) -> Vec<String> {
    let mut apps = Vec::new();
    let mut stack: Vec<Option<String>> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(id) = ios_app_header(line, stack.len() <= 1) {
            stack.push(Some(id));
        } else if line.ends_with('{') {
            stack.push(None);
        }
        if line == "ApplicationType = User;"
            && let Some(id) = stack.last().and_then(|entry| entry.as_ref())
        {
            apps.push(id.as_str().to_owned());
        }
        if line.starts_with('}') {
            let _ = stack.pop();
        }
    }
    sorted_apps(apps)
}

/// `"com.example.app" = {` in `simctl listapps` output. The key is the bundle id
/// at the top of an app's dictionary. Real output quotes it; an unquoted key is
/// accepted only at the first level, so a property list's nested keys never look
/// like another app.
fn ios_app_header(line: &str, top_level: bool) -> Option<String> {
    let rest = line.strip_suffix('{')?.trim_end();
    let (key, _) = rest.rsplit_once('=')?;
    let key = key.trim();
    let quoted = key.strip_prefix('"').and_then(|key| key.strip_suffix('"'));
    let id = match quoted {
        Some(id) => id,
        None if top_level => key,
        None => return None,
    };
    table::valid_app_id(id).then(|| id.to_owned())
}

/// Sort and de-duplicate the ids the platform reported, after the one shape check.
fn sorted_apps(mut apps: Vec<String>) -> Vec<String> {
    apps.retain(|app| table::valid_app_id(app));
    apps.sort();
    apps.dedup();
    apps
}

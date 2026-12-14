//! The Device tools drawer's state, typed changes and iOS push (H26,
//! docs/devices.md). The read, the write and the push all resolve the device the
//! way `act` does and never put a client string in argv: a value fills a validated
//! enum, a bounded step, a finite coordinate formatted here, or an app id looked
//! up in the service's own installed list.
//!
//! **Everything here is UNVERIFIED.** No real `adb` or `simctl` run backs a read
//! or a change. `tool_settings_table.rs` marks every command, with the same note
//! `tools.rs` carries.
//!
//! Two contract limits are recorded here rather than hidden:
//! - `ToolsText` has no null step. A failed text-size read answers the
//!   platform's default step (Android 3, iOS 4), because the contract cannot
//!   express Unknown there; every other unreadable scalar field is `None`.
//! - iOS has twelve content-size categories and its default (`large`) is the
//!   fourth, so iOS names step 3 "Medium" and step 4 "Large (Default)". Each
//!   step still writes and reads back its own category, one to one.
//!
//! `permissions` and `push.apps` have no null either: a failed installed-app read
//! leaves those two lists empty rather than failing or guessing.
//!
//! The text table in `tool_settings_table.rs` was changed from the brief: it
//! listed thirteen names (`3X large` plus `Accessibility 1` to `Accessibility 5`),
//! so `3X large` was removed to leave exactly twelve names and put
//! `Accessibility 1` to `Accessibility 5` at steps 8 to 12.
//!
//! Location has no read-back command on either platform. The service therefore
//! remembers the last place or coordinates it set for each device id in process
//! memory; a restart forgets it, and a device never set answers all three fields
//! `None`. The preset list is the same fixed list for both platforms.
//!
//! A push writes its payload to `<data_dir>/devices/push/<random>.json` (0600 in
//! a 0700 folder), hands that path to `simctl push`, and removes the file with a
//! drop guard on every exit path. The payload is never logged or put in a message.

#[path = "tool_settings_table.rs"]
mod tool_settings_table;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use orbyn_contracts::{
    AppearanceMode, DevicePlatform, DeviceState, DeviceToolChange, DeviceToolsState,
    PermissionDecision, PushOutcome, PushRequest, ToolsAppearance, ToolsLocation, ToolsPermission,
    ToolsPush, ToolsText,
};

use self::tool_settings_table as table;
use crate::devices::{
    Device, DeviceRef, Devices, STDOUT_CAP, Tool, action_error, action_unsupported,
    device_not_booted, device_not_found, invalid_action, log_action, tool_failed, tool_missing,
    unavailable_error,
};
use crate::error::Result;
use crate::util::{new_id, write_private};

/// One remembered location. The service cannot read either platform back, so it
/// owns the last value it set: a preset name, or the free coordinates, never both.
#[derive(Clone, Debug)]
pub(in crate::devices) struct RememberedLocation {
    pub(in crate::devices) place: Option<String>,
    pub(in crate::devices) latitude: Option<f64>,
    pub(in crate::devices) longitude: Option<f64>,
}

/// A change after validation. Every field is either an enum, a checked step, a
/// coordinate from the service's place table or a finite number, or a fixed
/// permission row; the app id is checked against the installed list before it is
/// used.
pub(in crate::devices) enum PreparedChange {
    Appearance(AppearanceMode),
    IncreaseContrast(bool),
    ReduceMotion(bool),
    TextSize {
        step: u8,
    },
    Location(PreparedLocation),
    Permission {
        permission: table::FixedPermission,
        app: String,
        decision: PermissionDecision,
    },
}

pub(in crate::devices) enum PreparedLocation {
    Set {
        place: Option<&'static str>,
        latitude: f64,
        longitude: f64,
    },
    Clear,
}

impl Devices {
    /// The device's tools state. A failed field read is `None`, never an error
    /// and never a guess; only resolving the device can fail.
    pub async fn tools_state(&self, id: &str) -> Result<DeviceToolsState> {
        let started = Instant::now();
        let Some(reference) = DeviceRef::parse(id) else {
            log_action("tools_state", "invalid", None, started.elapsed());
            return Err(device_not_found());
        };
        let (device, tool_id) = match self.resolve_tool_device(&reference).await {
            Ok(found) => found,
            Err(error) => {
                log_action("tools_state", &reference.id, None, started.elapsed());
                return Err(error);
            }
        };
        if device.state != DeviceState::Booted {
            log_action("tools_state", &reference.id, None, started.elapsed());
            return Err(device_not_booted());
        }
        let Some(tool) = self.tool_for(&device) else {
            log_action("tools_state", &reference.id, None, started.elapsed());
            return Err(tool_missing(device.platform));
        };
        let mut exit = None;
        let state = self
            .read_tools_state(&reference, &device, &tool, &tool_id, &mut exit)
            .await;
        log_action("tools_state", &reference.id, exit, started.elapsed());
        Ok(state)
    }

    /// One typed change, written and then read back. A write waits (up to five
    /// seconds, in order) for the frame or action already running on the device,
    /// and a second write queues behind the first; only a wait that runs out
    /// answers `device_busy`. A read does not take the writer slot.
    pub async fn change_tool(
        &self,
        id: &str,
        change: DeviceToolChange,
    ) -> Result<DeviceToolsState> {
        let started = Instant::now();
        let reference = DeviceRef::parse(id);
        if let Err(error) = validate_common(&change) {
            log_action(
                "change_tool",
                reference
                    .as_ref()
                    .map_or("invalid", |reference| reference.id.as_str()),
                None,
                started.elapsed(),
            );
            return Err(error);
        }
        let Some(reference) = reference else {
            log_action("change_tool", "invalid", None, started.elapsed());
            return Err(device_not_found());
        };
        let change = match prepare(reference.platform, change) {
            Ok(change) => change,
            Err(error) => {
                log_action("change_tool", &reference.id, None, started.elapsed());
                return Err(error);
            }
        };
        let (device, tool_id) = match self.resolve_tool_device(&reference).await {
            Ok(found) => found,
            Err(error) => {
                log_action("change_tool", &reference.id, None, started.elapsed());
                return Err(error);
            }
        };
        let busy = match self.write_slot(&tool_id).await {
            Ok(busy) => busy,
            Err(error) => {
                log_action("change_tool", &reference.id, None, started.elapsed());
                return Err(error);
            }
        };
        // The state was read before the wait; a boot that held the slot may have
        // finished since, so an unbooted read is taken again now the slot is ours.
        let (device, tool_id) = match self.refresh_unbooted(&reference, device, tool_id).await {
            Ok(found) => found,
            Err(error) => {
                log_action("change_tool", &reference.id, None, started.elapsed());
                return Err(error);
            }
        };
        if device.state != DeviceState::Booted {
            log_action("change_tool", &reference.id, None, started.elapsed());
            return Err(device_not_booted());
        }
        let Some(tool) = self.tool_for(&device) else {
            log_action("change_tool", &reference.id, None, started.elapsed());
            return Err(tool_missing(device.platform));
        };
        let mut exit = None;
        let result = self
            .write_change(&reference, &device, &tool, &tool_id, &change, &mut exit)
            .await;
        let state = match result {
            Ok(()) => {
                let mut read_exit = None;
                Ok(self
                    .read_tools_state(&reference, &device, &tool, &tool_id, &mut read_exit)
                    .await)
            }
            Err(error) => Err(error),
        };
        log_action("change_tool", &reference.id, exit, started.elapsed());
        drop(busy);
        state
    }

    /// The iOS-only push. A tool that exits non-zero is a refused push answer, not
    /// an error; a timeout stays `tool_timeout`. Android answers
    /// `action_unsupported` without running a tool.
    pub async fn push(&self, id: &str, request: PushRequest) -> Result<PushOutcome> {
        let started = Instant::now();
        let reference = DeviceRef::parse(id);
        if !table::valid_app_id(&request.app) || !valid_push_payload(&request.payload) {
            log_action(
                "push",
                reference
                    .as_ref()
                    .map_or("invalid", |reference| reference.id.as_str()),
                None,
                started.elapsed(),
            );
            return Err(invalid_action());
        }
        let Some(reference) = reference else {
            log_action("push", "invalid", None, started.elapsed());
            return Err(device_not_found());
        };
        if reference.platform != DevicePlatform::Ios {
            log_action("push", &reference.id, None, started.elapsed());
            return Err(action_unsupported());
        }
        let (device, tool_id) = match self.resolve_tool_device(&reference).await {
            Ok(found) => found,
            Err(error) => {
                log_action("push", &reference.id, None, started.elapsed());
                return Err(error);
            }
        };
        let busy = match self.write_slot(&tool_id).await {
            Ok(busy) => busy,
            Err(error) => {
                log_action("push", &reference.id, None, started.elapsed());
                return Err(error);
            }
        };
        let (device, tool_id) = match self.refresh_unbooted(&reference, device, tool_id).await {
            Ok(found) => found,
            Err(error) => {
                log_action("push", &reference.id, None, started.elapsed());
                return Err(error);
            }
        };
        if device.state != DeviceState::Booted {
            log_action("push", &reference.id, None, started.elapsed());
            return Err(device_not_booted());
        }
        let Some(tool) = self.tool_for(&device) else {
            log_action("push", &reference.id, None, started.elapsed());
            return Err(tool_missing(device.platform));
        };
        let mut exit = None;
        let result = self.push_device(&tool, &tool_id, &request, &mut exit).await;
        log_action("push", &reference.id, exit, started.elapsed());
        drop(busy);
        result
    }

    /// A device read before a write waited for its slot, read again when it was
    /// not booted: a boot holds the same slot, so the wait may have outlasted it.
    /// The tool id comes back too: a booted device may list under another one.
    async fn refresh_unbooted(
        &self,
        reference: &DeviceRef,
        device: Device,
        tool_id: String,
    ) -> Result<(Device, String)> {
        if device.state == DeviceState::Booted {
            return Ok((device, tool_id));
        }
        self.resolve_tool_device(reference).await
    }

    pub(in crate::devices) async fn resolve_tool_device(
        &self,
        reference: &DeviceRef,
    ) -> Result<(Device, String)> {
        let listed = self.listed().await;
        if let Some(error) = unavailable_error(&listed.platforms, reference.platform) {
            return Err(error);
        }
        let listed = listed
            .devices
            .into_iter()
            .find(|listed| listed.device.id == reference.id)
            .ok_or_else(device_not_found)?;
        // A serial or UDID the tool reported is a value slot, never an option.
        if listed.tool_id.is_empty() || listed.tool_id.starts_with('-') {
            return Err(device_not_found());
        }
        Ok((listed.device, listed.tool_id))
    }

    pub(in crate::devices) fn tool_for(&self, device: &Device) -> Option<Tool> {
        match device.platform {
            DevicePlatform::Android => self.tools.adb.get(),
            DevicePlatform::Ios => self.tools.xcrun.get(),
        }
    }

    async fn read_tools_state(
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
    async fn read_value(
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

    async fn read_user_apps(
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

    async fn write_change(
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

    fn remember_location(&self, id: &str, location: &PreparedLocation) {
        let mut locations = self
            .locations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match location {
            PreparedLocation::Set {
                place,
                latitude,
                longitude,
            } => {
                let place = *place;
                let remembered = if let Some(place) = place {
                    RememberedLocation {
                        place: Some(place.to_owned()),
                        latitude: None,
                        longitude: None,
                    }
                } else {
                    RememberedLocation {
                        place: None,
                        latitude: Some(*latitude),
                        longitude: Some(*longitude),
                    }
                };
                let _ = locations.insert(id.to_owned(), remembered);
            }
            PreparedLocation::Clear => {
                let _ = locations.remove(id);
            }
        }
    }

    fn location_state(&self, platform: DevicePlatform, id: &str) -> ToolsLocation {
        let remembered = self
            .locations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(id)
            .cloned();
        ToolsLocation {
            place: remembered
                .as_ref()
                .and_then(|location| location.place.clone()),
            latitude: remembered.as_ref().and_then(|location| location.latitude),
            longitude: remembered.as_ref().and_then(|location| location.longitude),
            places: table::places(platform)
                .iter()
                .map(|place| (*place).to_owned())
                .collect(),
        }
    }

    async fn push_device(
        &self,
        tool: &Tool,
        tool_id: &str,
        request: &PushRequest,
        exit: &mut Option<i32>,
    ) -> Result<PushOutcome> {
        let Some(apps) = self
            .read_user_apps(DevicePlatform::Ios, tool, tool_id, exit)
            .await
        else {
            return Err(tool_failed());
        };
        if !apps
            .iter()
            .any(|installed| installed.as_str() == request.app.as_str())
        {
            return Err(invalid_action());
        }
        let path = self.write_push_file(&request.payload)?;
        let _cleanup = PushFile(path.clone());
        // The file is the service's own absolute path; a path that could read as an option is
        // never handed to the tool.
        let Some(file) = path
            .to_str()
            .filter(|file| file.starts_with('/') || path.is_absolute())
        else {
            return Err(tool_failed());
        };
        let argv = table::push_command(tool_id, &request.app, file);
        *exit = None;
        match self
            .run_tool(tool, &argv, self.timeouts.action, STDOUT_CAP)
            .await
        {
            Ok(output) => {
                *exit = output.status.code();
                if output.status.success() {
                    Ok(PushOutcome {
                        ok: true,
                        reason: None,
                    })
                } else {
                    Ok(PushOutcome {
                        ok: false,
                        reason: Some(table::PUSH_REFUSED_MESSAGE.to_owned()),
                    })
                }
            }
            Err(error) => Err(action_error(error, DevicePlatform::Ios)),
        }
    }

    fn write_push_file(&self, payload: &str) -> Result<PathBuf> {
        let directory = self.data_dir.join("devices").join("push");
        std::fs::create_dir_all(&directory).map_err(|_| tool_failed())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))
                .map_err(|_| tool_failed())?;
        }
        let file = directory.join(format!("{}.json", new_id()));
        if write_private(&file, payload.as_bytes()).is_err() {
            let _ = std::fs::remove_file(&file);
            return Err(tool_failed());
        }
        Ok(file)
    }
}

/// Removes the push payload on every exit path, after the tool answered or failed.
struct PushFile(PathBuf);

impl Drop for PushFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn validate_common(change: &DeviceToolChange) -> Result<()> {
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

fn prepare(platform: DevicePlatform, change: DeviceToolChange) -> Result<PreparedChange> {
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

fn valid_push_payload(payload: &str) -> bool {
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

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

#[path = "tool_settings_parse.rs"]
mod tool_settings_parse;
#[path = "tool_settings_table.rs"]
mod tool_settings_table;

use std::path::PathBuf;
use std::time::Instant;

use orbyn_contracts::{
    AppearanceMode, DevicePlatform, DeviceState, DeviceToolChange, DeviceToolsState,
    PermissionDecision, PushOutcome, PushRequest, ToolsLocation,
};

use self::tool_settings_parse::{prepare, valid_push_payload, validate_common};
use self::tool_settings_table as table;
use crate::{
    Device, DeviceRef, Devices, STDOUT_CAP, Tool, action_error, action_unsupported,
    device_not_booted, device_not_found, invalid_action, log_action, tool_failed, tool_missing,
    unavailable_error,
};
use orbyn_util::error::Result;
use orbyn_util::util::{new_id, write_private};

/// One remembered location. The service cannot read either platform back, so it
/// owns the last value it set: a preset name, or the free coordinates, never both.
#[derive(Clone, Debug)]
pub(crate) struct RememberedLocation {
    pub(crate) place: Option<String>,
    pub(crate) latitude: Option<f64>,
    pub(crate) longitude: Option<f64>,
}

/// A change after validation. Every field is either an enum, a checked step, a
/// coordinate from the service's place table or a finite number, or a fixed
/// permission row; the app id is checked against the installed list before it is
/// used.
pub(crate) enum PreparedChange {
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

pub(crate) enum PreparedLocation {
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

    pub(crate) async fn resolve_tool_device(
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

    pub(crate) fn tool_for(&self, device: &Device) -> Option<Tool> {
        match device.platform {
            DevicePlatform::Android => self.tools.adb.get(),
            DevicePlatform::Ios => self.tools.xcrun.get(),
        }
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

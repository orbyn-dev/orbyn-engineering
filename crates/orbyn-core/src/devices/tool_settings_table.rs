//! The fixed tables and argv for the Device tools drawer. A client value only
//! ever fills a validated enum, a bounded step, a finite coordinate formatted
//! here, or an id that was looked up in a service-owned list; it never becomes a
//! program, subcommand or flag.
//!
//! Every command below is marked `UNVERIFIED`. None ran on a real Android
//! emulator or iOS simulator while this service was built. The shape comes from
//! the `adb` and `simctl` documentation, the same stand-in `tools.rs` carries:
//! `simctl ui`, `simctl location`, `simctl privacy`, `simctl push`, the Android
//! `uimode`, `settings` and `pm` shell commands, and `adb emu geo fix`.

use orbyn_contracts::{AppearanceMode, DevicePlatform, PermissionDecision, ToolControl};

use super::{PreparedChange, PreparedLocation};

/// One row of a platform's fixed permission list. `id` and `name` are the
/// service's; `target` is the iOS `simctl privacy` service or the Android
/// permission constant. Neither is ever client text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FixedPermission {
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    pub(crate) target: &'static str,
}

/// One preset location. The coordinates are the service's, never the client's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Place {
    pub(super) name: &'static str,
    pub(super) latitude: f64,
    pub(super) longitude: f64,
}

/// The sentence a refused push answers with. It never carries tool output.
pub(super) const PUSH_REFUSED_MESSAGE: &str = "The simulator did not accept the notification.";

/// The fixed permission rows, in the order a state lists them.
static IOS_PERMISSIONS: [FixedPermission; 8] = [
    FixedPermission {
        id: "photos",
        name: "Photos",
        target: "photos",
    },
    FixedPermission {
        id: "contacts",
        name: "Contacts",
        target: "contacts",
    },
    FixedPermission {
        id: "calendar",
        name: "Calendar",
        target: "calendar",
    },
    FixedPermission {
        id: "location",
        name: "Location",
        target: "location",
    },
    FixedPermission {
        id: "microphone",
        name: "Microphone",
        target: "microphone",
    },
    FixedPermission {
        id: "reminders",
        name: "Reminders",
        target: "reminders",
    },
    FixedPermission {
        id: "media-library",
        name: "Media library",
        target: "media-library",
    },
    FixedPermission {
        id: "motion",
        name: "Motion",
        target: "motion",
    },
];

static ANDROID_PERMISSIONS: [FixedPermission; 7] = [
    FixedPermission {
        id: "camera",
        name: "Camera",
        target: "android.permission.CAMERA",
    },
    FixedPermission {
        id: "microphone",
        name: "Microphone",
        target: "android.permission.RECORD_AUDIO",
    },
    FixedPermission {
        id: "location",
        name: "Location",
        target: "android.permission.ACCESS_FINE_LOCATION",
    },
    FixedPermission {
        id: "contacts",
        name: "Contacts",
        target: "android.permission.READ_CONTACTS",
    },
    FixedPermission {
        id: "calendar",
        name: "Calendar",
        target: "android.permission.READ_CALENDAR",
    },
    FixedPermission {
        id: "photos",
        name: "Photos",
        target: "android.permission.READ_MEDIA_IMAGES",
    },
    FixedPermission {
        id: "notifications",
        name: "Notifications",
        target: "android.permission.POST_NOTIFICATIONS",
    },
];

static PLACE_ROWS: [Place; 5] = [
    Place {
        name: "Cupertino",
        latitude: 37.3349,
        longitude: -122.0090,
    },
    Place {
        name: "San Francisco",
        latitude: 37.7749,
        longitude: -122.4194,
    },
    Place {
        name: "London",
        latitude: 51.5074,
        longitude: -0.1278,
    },
    Place {
        name: "Tokyo",
        latitude: 35.6762,
        longitude: 139.6503,
    },
    Place {
        name: "Sydney",
        latitude: -33.8688,
        longitude: 151.2093,
    },
];

static PLACE_NAMES: [&str; 5] = ["Cupertino", "San Francisco", "London", "Tokyo", "Sydney"];

static IOS_CONTROLS: [ToolControl; 6] = [
    ToolControl::Appearance,
    ToolControl::IncreaseContrast,
    ToolControl::TextSize,
    ToolControl::Location,
    ToolControl::Permissions,
    ToolControl::Push,
];

static ANDROID_CONTROLS: [ToolControl; 6] = [
    ToolControl::Appearance,
    ToolControl::IncreaseContrast,
    ToolControl::ReduceMotion,
    ToolControl::TextSize,
    ToolControl::Location,
    ToolControl::Permissions,
];

/// The one 12-step scale (Android's names). Step 3 is Default, so the index is
/// `step - 1`; iOS renames steps 3 and 4 in `text_name`.
///
/// The brief listed thirteen names (`3X large` plus `Accessibility 1` to
/// `Accessibility 5`). `3X large` was removed so exactly twelve remain and
/// `Accessibility 1` to `Accessibility 5` are steps 8 to 12, as the brief's
/// step mapping says.
pub(super) const TEXT_NAMES: [&str; 12] = [
    "Extra small",
    "Small",
    "Default",
    "Large",
    "Larger",
    "Extra large",
    "2X large",
    "Accessibility 1",
    "Accessibility 2",
    "Accessibility 3",
    "Accessibility 4",
    "Accessibility 5",
];

/// Android's `font_scale` values, one per step.
pub(super) const ANDROID_FONT_SCALES: [&str; 12] = [
    "0.85", "0.92", "1.0", "1.1", "1.2", "1.3", "1.4", "1.5", "1.6", "1.7", "1.85", "2.0",
];

/// The same table as numbers, for reading a value back to its nearest step.
pub(super) const ANDROID_FONT_SCALE_NUMBERS: [f64; 12] = [
    0.85, 0.92, 1.0, 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7, 1.85, 2.0,
];

/// iOS's twelve content-size categories, one per step, in the order the
/// simulator reports them (`extra-small` first, `large` its default).
pub(super) const IOS_CONTENT_SIZES: [&str; 12] = [
    "extra-small",
    "small",
    "medium",
    "large",
    "extra-large",
    "extra-extra-large",
    "extra-extra-extra-large",
    "accessibility-medium",
    "accessibility-large",
    "accessibility-extra-large",
    "accessibility-extra-extra-large",
    "accessibility-extra-extra-extra-large",
];

/// The controls this platform offers, in the drawer's order.
pub(super) fn controls(platform: DevicePlatform) -> &'static [ToolControl] {
    match platform {
        DevicePlatform::Android => &ANDROID_CONTROLS,
        DevicePlatform::Ios => &IOS_CONTROLS,
    }
}

/// The step each platform ships at: Android's `font_scale` 1.0 is step 3, iOS's
/// `large` is step 4.
pub(super) fn text_default_step(platform: DevicePlatform) -> u8 {
    match platform {
        DevicePlatform::Android => 3,
        DevicePlatform::Ios => 4,
    }
}

/// The fixed name of one step on this platform, or `None` outside 1 to 12. The
/// platform's own default step carries "Default": Android's step 3, and on iOS
/// step 4 reads "Large (Default)" with step 3 "Medium".
pub(super) fn text_name(platform: DevicePlatform, step: u8) -> Option<&'static str> {
    let name = TEXT_NAMES.get(usize::from(step).checked_sub(1)?).copied()?;
    Some(match (platform, step) {
        (DevicePlatform::Ios, 3) => "Medium",
        (DevicePlatform::Ios, 4) => "Large (Default)",
        _ => name,
    })
}

/// The platform's value for one step, or `None` outside 1 to 12.
pub(super) fn text_value(platform: DevicePlatform, step: u8) -> Option<&'static str> {
    let index = usize::from(step).checked_sub(1)?;
    match platform {
        DevicePlatform::Android => ANDROID_FONT_SCALES.get(index).copied(),
        DevicePlatform::Ios => IOS_CONTENT_SIZES.get(index).copied(),
    }
}

/// The step an Android `font_scale` reads back to: the nearest table value, a
/// tie going to the lower step. `None` when the value is not a finite number.
pub(super) fn android_text_step(value: &str) -> Option<u8> {
    let value: f64 = value.trim().parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    let mut nearest = 0;
    for (index, scale) in ANDROID_FONT_SCALE_NUMBERS.iter().enumerate() {
        if (value - *scale).abs() < (value - ANDROID_FONT_SCALE_NUMBERS[nearest]).abs() {
            nearest = index;
        }
    }
    Some(nearest as u8 + 1)
}

/// The step an iOS content size reads back to: its own position in the table.
/// Case does not matter: `simctl ui content_size` prints the two smallest as
/// `extra-Small` and `Small` but takes them as `extra-small` and `small`.
pub(super) fn ios_text_step(category: &str) -> Option<u8> {
    let category = category.trim();
    IOS_CONTENT_SIZES
        .iter()
        .position(|known| known.eq_ignore_ascii_case(category))
        .map(|index| index as u8 + 1)
}

/// The fixed permission rows for a platform.
pub(super) fn permissions(platform: DevicePlatform) -> &'static [FixedPermission] {
    match platform {
        DevicePlatform::Android => &ANDROID_PERMISSIONS,
        DevicePlatform::Ios => &IOS_PERMISSIONS,
    }
}

/// One fixed permission row, or `None` for an id the platform does not own.
pub(super) fn permission(platform: DevicePlatform, id: &str) -> Option<FixedPermission> {
    permissions(platform)
        .iter()
        .find(|permission| permission.id == id)
        .copied()
}

/// The preset names this platform offers.
pub(super) fn places(_platform: DevicePlatform) -> &'static [&'static str] {
    &PLACE_NAMES
}

/// One preset, or `None` for a name the service does not own.
pub(super) fn find_place(name: &str) -> Option<Place> {
    PLACE_ROWS.iter().find(|place| place.name == name).copied()
}

/// The one id shape an app may have: a reverse-domain name of dot-separated parts, each
/// starting with a letter or digit and holding only letters, digits, `_` and `-`. It never
/// starts with `-` or `.`, so no id can read as an option to `simctl` or `adb`. It is
/// checked on both the client value and every id read from the platform.
pub(super) fn valid_app_id(id: &str) -> bool {
    id.len() <= 155
        && id.contains('.')
        && id.split('.').all(|part| {
            part.bytes()
                .next()
                .is_some_and(|byte| byte.is_ascii_alphanumeric())
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        })
}

// UNVERIFIED: `xcrun simctl ui <udid> appearance`.
// UNVERIFIED: `xcrun simctl ui <udid> appearance light|dark`.
// UNVERIFIED: `xcrun simctl ui <udid> increase_contrast`.
// UNVERIFIED: `xcrun simctl ui <udid> increase_contrast enabled|disabled`.
// UNVERIFIED: `xcrun simctl ui <udid> content_size`.
// UNVERIFIED: `xcrun simctl ui <udid> content_size <category>`.
// UNVERIFIED: `xcrun simctl location <udid> set <lat>,<lon>`.
// UNVERIFIED: `xcrun simctl location <udid> clear`.
// UNVERIFIED: `xcrun simctl privacy <udid> grant|revoke|reset <service> <bundle>`.
// UNVERIFIED: `xcrun simctl listapps <udid>`.
// UNVERIFIED: `xcrun simctl push <udid> <bundle> <file>`.
fn simctl(rest: &[&str]) -> Vec<String> {
    let mut argv = Vec::with_capacity(rest.len() + 1);
    argv.push("simctl".to_owned());
    argv.extend(rest.iter().map(|part| (*part).to_owned()));
    argv
}

// UNVERIFIED: `adb -s <serial> shell cmd uimode night`.
// UNVERIFIED: `adb -s <serial> shell cmd uimode night yes|no`.
// UNVERIFIED: `adb -s <serial> shell settings get|put secure high_text_contrast_enabled`.
// UNVERIFIED: `adb -s <serial> shell settings get|put global animator_duration_scale`.
// UNVERIFIED: `adb -s <serial> shell settings get|put system font_scale`.
// UNVERIFIED: `adb -s <serial> emu geo fix <lon> <lat>`.
// UNVERIFIED: `adb -s <serial> shell pm list packages -3`.
// UNVERIFIED: `adb -s <serial> shell pm grant|revoke <package> <permission>`.
fn adb(serial: &str, rest: &[&str]) -> Vec<String> {
    let mut argv = vec!["-s".to_owned(), serial.to_owned()];
    argv.extend(rest.iter().map(|part| (*part).to_owned()));
    argv
}

/// The commands one read uses. Each field is a separate fixed command; a failed
/// one leaves its field `None` instead of failing the state read.
pub(super) fn appearance_read(platform: DevicePlatform, tool_id: &str) -> Vec<String> {
    match platform {
        DevicePlatform::Android => adb(tool_id, &["shell", "cmd", "uimode", "night"]),
        DevicePlatform::Ios => simctl(&["ui", tool_id, "appearance"]),
    }
}

pub(super) fn increase_contrast_read(platform: DevicePlatform, tool_id: &str) -> Vec<String> {
    match platform {
        DevicePlatform::Android => adb(
            tool_id,
            &[
                "shell",
                "settings",
                "get",
                "secure",
                "high_text_contrast_enabled",
            ],
        ),
        DevicePlatform::Ios => simctl(&["ui", tool_id, "increase_contrast"]),
    }
}

pub(super) fn reduce_motion_read(platform: DevicePlatform, tool_id: &str) -> Option<Vec<String>> {
    match platform {
        DevicePlatform::Android => Some(adb(
            tool_id,
            &[
                "shell",
                "settings",
                "get",
                "global",
                "animator_duration_scale",
            ],
        )),
        DevicePlatform::Ios => None,
    }
}

pub(super) fn text_read(platform: DevicePlatform, tool_id: &str) -> Vec<String> {
    match platform {
        DevicePlatform::Android => adb(
            tool_id,
            &["shell", "settings", "get", "system", "font_scale"],
        ),
        DevicePlatform::Ios => simctl(&["ui", tool_id, "content_size"]),
    }
}

pub(super) fn apps_read(platform: DevicePlatform, tool_id: &str) -> Vec<String> {
    match platform {
        DevicePlatform::Android => adb(tool_id, &["shell", "pm", "list", "packages", "-3"]),
        DevicePlatform::Ios => simctl(&["listapps", tool_id]),
    }
}

// UNVERIFIED: `adb -s <serial> shell dumpsys package <package>`; `package` is an id from the installed list.
pub(super) fn permission_read(serial: &str, package: &str) -> Vec<String> {
    adb(serial, &["shell", "dumpsys", "package", package])
}

pub(super) fn push_command(udid: &str, bundle: &str, file: &str) -> Vec<String> {
    simctl(&["push", udid, bundle, file])
}

/// The argv for one validated change, or `None` when the platform has no such
/// control. Every value here came from a fixed table, a validated step, a
/// checked app id or a coordinate formatted by the service.
pub(super) fn change_commands(
    platform: DevicePlatform,
    change: &PreparedChange,
    tool_id: &str,
) -> Option<Vec<Vec<String>>> {
    match platform {
        DevicePlatform::Android => android_change(change, tool_id),
        DevicePlatform::Ios => ios_change(change, tool_id),
    }
}

fn ios_change(change: &PreparedChange, udid: &str) -> Option<Vec<Vec<String>>> {
    match change {
        PreparedChange::Appearance(mode) => {
            let mode = match mode {
                AppearanceMode::Light => "light",
                AppearanceMode::Dark => "dark",
            };
            Some(vec![simctl(&["ui", udid, "appearance", mode])])
        }
        PreparedChange::IncreaseContrast(on) => {
            let value = if *on { "enabled" } else { "disabled" };
            Some(vec![simctl(&["ui", udid, "increase_contrast", value])])
        }
        PreparedChange::ReduceMotion(_) => None,
        PreparedChange::TextSize { step } => {
            let category = text_value(DevicePlatform::Ios, *step)?;
            Some(vec![simctl(&["ui", udid, "content_size", category])])
        }
        PreparedChange::Location(PreparedLocation::Set {
            latitude,
            longitude,
            ..
        }) => {
            let point = format!("{latitude},{longitude}");
            Some(vec![simctl(&["location", udid, "set", &point])])
        }
        PreparedChange::Location(PreparedLocation::Clear) => {
            Some(vec![simctl(&["location", udid, "clear"])])
        }
        PreparedChange::Permission {
            permission,
            app,
            decision,
        } => {
            let action = match decision {
                PermissionDecision::Grant => "grant",
                PermissionDecision::Revoke => "revoke",
                PermissionDecision::Reset => "reset",
            };
            Some(vec![simctl(&[
                "privacy",
                udid,
                action,
                permission.target,
                app.as_str(),
            ])])
        }
    }
}

fn android_change(change: &PreparedChange, serial: &str) -> Option<Vec<Vec<String>>> {
    match change {
        PreparedChange::Appearance(mode) => {
            let mode = match mode {
                AppearanceMode::Light => "no",
                AppearanceMode::Dark => "yes",
            };
            Some(vec![adb(
                serial,
                &["shell", "cmd", "uimode", "night", mode],
            )])
        }
        PreparedChange::IncreaseContrast(on) => {
            let value = if *on { "1" } else { "0" };
            Some(vec![adb(
                serial,
                &[
                    "shell",
                    "settings",
                    "put",
                    "secure",
                    "high_text_contrast_enabled",
                    value,
                ],
            )])
        }
        PreparedChange::ReduceMotion(on) => {
            // Reduce motion is on when the animation scale is zero.
            let value = if *on { "0" } else { "1.0" };
            Some(vec![adb(
                serial,
                &[
                    "shell",
                    "settings",
                    "put",
                    "global",
                    "animator_duration_scale",
                    value,
                ],
            )])
        }
        PreparedChange::TextSize { step } => {
            let value = text_value(DevicePlatform::Android, *step)?;
            Some(vec![adb(
                serial,
                &["shell", "settings", "put", "system", "font_scale", value],
            )])
        }
        PreparedChange::Location(PreparedLocation::Set {
            latitude,
            longitude,
            ..
        }) => {
            // The emulator console takes longitude first.
            let latitude = latitude.to_string();
            let longitude = longitude.to_string();
            Some(vec![adb(
                serial,
                &["emu", "geo", "fix", &longitude, &latitude],
            )])
        }
        PreparedChange::Location(PreparedLocation::Clear) => None,
        PreparedChange::Permission {
            permission,
            app,
            decision,
        } => {
            let action = match decision {
                PermissionDecision::Grant => "grant",
                PermissionDecision::Revoke => "revoke",
                // Android has no reset; the platform check refuses it first.
                PermissionDecision::Reset => return None,
            };
            Some(vec![adb(
                serial,
                &["shell", "pm", action, app.as_str(), permission.target],
            )])
        }
    }
}

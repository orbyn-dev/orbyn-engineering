//! The fixed argv table. A client value only ever fills a validated enum or the
//! checked 1-to-179 angle; it never becomes a program, subcommand or flag.
//!
//! Every command below is marked `UNVERIFIED` unless a comment says a real run
//! covered it. T3's device files
//! (`packages/contracts/src/device.ts`, `apps/server/src/device/DeviceActions.ts`,
//! `DeviceHubOperations.ts` at `9168ca73d`) give the shape of the actions; no T3
//! code was copied. The fold, unfold, `hinge-angle0` and `device_state` commands
//! come from the Android emulator/AOSP documentation; a real emulator run on
//! 5 Dec 2026 covered them (see the comment above `android_commands`). The rest
//! was not run on a real AVD, emulator console or simulator while this service
//! was built. The docs carry the same list.

use std::path::Path;

use orbyn_contracts::{DeviceActionInput, DeviceButton, DevicePlatform, HingePreset};

use crate::devices::Screen;

/// The argv for one action.
pub(in crate::devices) struct Commands {
    pub(in crate::devices) argv: Vec<Vec<String>>,
}

/// The only way an action becomes argv. `tool_id` is the stored adb serial or
/// simulator UDID, `screenshot_file` is the service's own temporary path used by
/// `xcrun simctl io`, and `screen` is the current pixel size of a pointer action;
/// none is ever client text.
pub(in crate::devices) fn action_commands(
    platform: DevicePlatform,
    action: &DeviceActionInput,
    tool_id: &str,
    screenshot_file: Option<&Path>,
    screen: Option<Screen>,
) -> Option<Commands> {
    match platform {
        DevicePlatform::Android => android_commands(action, tool_id, screen),
        DevicePlatform::Ios => ios_commands(action, tool_id, screenshot_file),
    }
}

/// `xcrun simctl boot <udid>`; `udid` is the one the live list just reported.
pub(in crate::devices) fn simulator_boot_command(udid: &str) -> Vec<String> {
    vec!["simctl".to_owned(), "boot".to_owned(), udid.to_owned()]
}

/// `xcrun simctl shutdown <udid>`, the first half of a restart.
pub(in crate::devices) fn simulator_shutdown_command(udid: &str) -> Vec<String> {
    vec!["simctl".to_owned(), "shutdown".to_owned(), udid.to_owned()]
}

/// `emulator -avd <name> -no-snapshot-save`: the whole argv of a start. `avd` is a name from the live
/// `emulator -list-avds` that matched `^[A-Za-z0-9_.-]{1,64}$`, never client text.
pub(in crate::devices) fn emulator_start_command(avd: &str) -> Vec<String> {
    vec![
        "-avd".to_owned(),
        avd.to_owned(),
        "-no-snapshot-save".to_owned(),
    ]
}

/// `adb -s <serial> emu kill`, the first half of an Android restart; `serial` is the one `adb devices` just listed.
pub(in crate::devices) fn emulator_kill_command(serial: &str) -> Vec<String> {
    adb(serial, &["emu", "kill"])
}

/// `adb -s <serial> shell wm size`, read once before a pointer action.
pub(in crate::devices) fn screen_size_command(serial: &str) -> Vec<String> {
    adb(serial, &["shell", "wm", "size"])
}

fn adb(serial: &str, rest: &[&str]) -> Vec<String> {
    let mut argv = vec!["-s".to_owned(), serial.to_owned()];
    argv.extend(rest.iter().map(|part| (*part).to_owned()));
    argv
}

// UNVERIFIED: `emulator -list-avds`.
// UNVERIFIED: `emulator -avd <name> -no-snapshot-save`, spawned as a long-running child by `android_start.rs`
// (stdio to a log file, `kill_on_drop(false)`); only ever run against the fake tool, never a real emulator. So are
// the process start-time read (`/proc/<pid>/stat`, else `ps -o lstart= -p <pid>`) that guards pid reuse and the
// SIGTERM/SIGKILL escalation of `emulator.rs`.
// UNVERIFIED: `adb devices`.
// UNVERIFIED: `adb -s <serial> emu avd name`.
// UNVERIFIED: `adb -s <serial> shell getprop ro.build.version.release`.
// UNVERIFIED: `adb -s <serial> shell dumpsys input` for `SurfaceOrientation`.
// Verified 5 Dec 2026 on a real Pixel Fold AVD (android-35 google_apis arm64, emulator 37.3.10, adb 37.0.3):
// `adb -s <serial> shell cmd device_state print-states` and `print-state`, `adb -s <serial> emu sensor get hinge-angle0`,
// `adb -s <serial> emu fold`, `adb -s <serial> emu unfold` and `adb -s <serial> emu sensor set hinge-angle0 <angle>`
// (angles 90, 130 and 180 through the service, the Closed, Half open and Open presets; the service's read-back matched
// the emulator's own). On a plain Pixel AVD the service refuses all four fold actions 422 `not_foldable`.
// UNVERIFIED: `adb -s <serial> exec-out screencap -p`.
// UNVERIFIED: `adb -s <serial> shell settings put system ...`.
// UNVERIFIED: `adb -s <serial> shell input keyevent ...`.
// UNVERIFIED: `adb -s <serial> shell input tap <x> <y>`.
// UNVERIFIED: `adb -s <serial> shell input swipe <x1> <y1> <x2> <y2> <duration>`.
// UNVERIFIED: `adb -s <serial> shell input text <run>`.
// UNVERIFIED: `adb -s <serial> shell wm size`.
// UNVERIFIED: `adb -s <serial> emu kill`.
fn android_commands(
    action: &DeviceActionInput,
    serial: &str,
    screen: Option<Screen>,
) -> Option<Commands> {
    let argv = match action {
        DeviceActionInput::Screenshot { .. } | DeviceActionInput::Frame { .. } => {
            vec![adb(serial, &["exec-out", "screencap", "-p"])]
        }
        DeviceActionInput::Tap { x, y } => {
            let (x, y) = screen?.point(*x, *y);
            let (x, y) = (x.to_string(), y.to_string());
            vec![adb(serial, &["shell", "input", "tap", &x, &y])]
        }
        DeviceActionInput::Swipe {
            x1,
            y1,
            x2,
            y2,
            duration_ms,
        } => {
            let screen = screen?;
            let (x1, y1) = screen.point(*x1, *y1);
            let (x2, y2) = screen.point(*x2, *y2);
            let (x1, y1, x2, y2) = (
                x1.to_string(),
                y1.to_string(),
                x2.to_string(),
                y2.to_string(),
            );
            let duration_ms = duration_ms.to_string();
            vec![adb(
                serial,
                &["shell", "input", "swipe", &x1, &y1, &x2, &y2, &duration_ms],
            )]
        }
        DeviceActionInput::TypeText { text } => typing_commands(text, serial),
        DeviceActionInput::Rotate { value } => {
            // User rotation is locked first, then set; the client owns cycling.
            let rotation = match value {
                orbyn_contracts::DeviceOrientation::Portrait => "0",
                orbyn_contracts::DeviceOrientation::LandscapeLeft => "1",
                orbyn_contracts::DeviceOrientation::PortraitUpsideDown => "2",
                orbyn_contracts::DeviceOrientation::LandscapeRight => "3",
            };
            vec![
                adb(
                    serial,
                    &[
                        "shell",
                        "settings",
                        "put",
                        "system",
                        "accelerometer_rotation",
                        "0",
                    ],
                ),
                adb(
                    serial,
                    &[
                        "shell",
                        "settings",
                        "put",
                        "system",
                        "user_rotation",
                        rotation,
                    ],
                ),
            ]
        }
        DeviceActionInput::Button { value } => {
            let key = match value {
                DeviceButton::Home => "KEYCODE_HOME",
                DeviceButton::Back => "KEYCODE_BACK",
                DeviceButton::Recents => "KEYCODE_APP_SWITCH",
            };
            vec![adb(serial, &["shell", "input", "keyevent", key])]
        }
        DeviceActionInput::PowerOff { .. } => vec![adb(serial, &["emu", "kill"])],
        DeviceActionInput::Fold { .. } => vec![adb(serial, &["emu", "fold"])],
        DeviceActionInput::Unfold { .. } => vec![adb(serial, &["emu", "unfold"])],
        DeviceActionInput::Hinge { angle } => {
            let angle = angle.to_string();
            vec![adb(
                serial,
                &["emu", "sensor", "set", "hinge-angle0", &angle],
            )]
        }
        DeviceActionInput::HingePreset { preset } => match preset {
            HingePreset::Closed => vec![adb(serial, &["emu", "fold"])],
            HingePreset::HalfOpen => vec![adb(
                serial,
                &["emu", "sensor", "set", "hinge-angle0", "130"],
            )],
            HingePreset::Open => vec![adb(serial, &["emu", "unfold"])],
        },
    };
    Some(Commands { argv })
}

/// One `input text` for each non-empty run and one Enter for each newline, in
/// order. A space becomes `%s`, which is how `input text` receives one.
fn typing_commands(text: &str, serial: &str) -> Vec<Vec<String>> {
    let mut commands = Vec::new();
    for (index, run) in text.split('\n').enumerate() {
        if index > 0 {
            commands.push(adb(
                serial,
                &["shell", "input", "keyevent", "KEYCODE_ENTER"],
            ));
        }
        if !run.is_empty() {
            let run = run.replace(' ', "%s");
            commands.push(adb(serial, &["shell", "input", "text", &run]));
        }
    }
    commands
}

// UNVERIFIED: `xcrun simctl list devices --json`.
// UNVERIFIED: `xcrun simctl io <udid> screenshot --type=png <file>`.
// Verified on Xcode 27.2 (iOS 27.2 simulator): `xcrun simctl launch <udid> com.apple.springboard` exits 0 and shows the home
// screen over an open app. `simctl ui` has no `home` there (only appearance, increase_contrast, content_size; it exits 117).
// UNVERIFIED: `xcrun simctl shutdown <udid>`.
// UNVERIFIED: `xcrun simctl boot <udid>`, and its exit 149 when the simulator is
// already booted. Start and restart (`start.rs`) have only run against the fake
// tool, never a real simulator.
fn ios_commands(
    action: &DeviceActionInput,
    udid: &str,
    screenshot_file: Option<&Path>,
) -> Option<Commands> {
    let simctl = |rest: &[&str]| {
        let mut argv = vec!["simctl".to_owned()];
        argv.extend(rest.iter().map(|part| (*part).to_owned()));
        argv
    };
    match action {
        DeviceActionInput::Screenshot { .. } | DeviceActionInput::Frame { .. } => {
            let file = screenshot_file?;
            let file = file.to_str()?;
            Some(Commands {
                argv: vec![simctl(&["io", udid, "screenshot", "--type=png", file])],
            })
        }
        DeviceActionInput::Button {
            value: DeviceButton::Home,
        } => Some(Commands {
            argv: vec![simctl(&["launch", udid, "com.apple.springboard"])],
        }),
        // iOS has no back or recents button in this contract.
        DeviceActionInput::Button { .. } => None,
        DeviceActionInput::PowerOff { .. } => Some(Commands {
            argv: vec![simctl(&["shutdown", udid])],
        }),
        // Pointer, typing, rotate, fold and hinge are Android-only; simctl has no
        // touch or text input and iOS is never foldable.
        DeviceActionInput::Tap { .. }
        | DeviceActionInput::Swipe { .. }
        | DeviceActionInput::TypeText { .. }
        | DeviceActionInput::Rotate { .. }
        | DeviceActionInput::Fold { .. }
        | DeviceActionInput::Unfold { .. }
        | DeviceActionInput::Hinge { .. }
        | DeviceActionInput::HingePreset { .. } => None,
    }
}

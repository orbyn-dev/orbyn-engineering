//! The machine's power state, polled by the macOS shell. The service pauses
//! background work from it: every profile while the screen is locked, and Saver
//! also on battery power or in Low Power Mode.
//!
//! The shell sends a line every tick even when nothing changed: the service can
//! restart underneath it, and the newest reading is never assumed.

#[cfg(target_os = "macos")]
use std::io::Read;
#[cfg(target_os = "macos")]
use std::process::{Command, Stdio};
#[cfg(target_os = "macos")]
use std::time::{Duration, Instant};

use tauri::AppHandle;

/// How often the shell tells the service what it sees.
#[cfg(target_os = "macos")]
const POLL: Duration = Duration::from_secs(30);
/// A command that takes longer than this counts as no answer for its field.
#[cfg(target_os = "macos")]
const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
/// The most output kept from one command. Anything past this is read and dropped.
#[cfg(target_os = "macos")]
const OUTPUT_CAP: usize = 256 * 1024;

/// True when `pmset -g batt` says the machine is drawing from its battery.
// Only the macOS poller calls this in a normal build; the tests on every OS do too.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn battery_from_pmset(text: &str) -> bool {
    text.lines().any(|line| {
        line.trim()
            .strip_prefix("Now drawing from '")
            .is_some_and(|rest| rest.starts_with("Battery Power'"))
    })
}

/// True when the `lowpowermode` line of `pmset -g` is 1.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn low_power_from_pmset(text: &str) -> bool {
    text.lines().any(|line| {
        let mut fields = line.split_whitespace();
        fields.next() == Some("lowpowermode") && fields.next() == Some("1")
    })
}

/// True when `ioreg -n Root -d1` reports `"CGSSessionScreenIsLocked"=Yes`.
/// An absent, malformed or different value reads as unlocked.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn locked_from_ioreg(text: &str) -> bool {
    const KEY: &str = "\"CGSSessionScreenIsLocked\"";
    let Some(at) = text.find(KEY) else {
        return false;
    };
    let Some(rest) = text[at + KEY.len()..].trim_start().strip_prefix('=') else {
        return false;
    };
    let Some(rest) = rest.trim_start().strip_prefix("Yes") else {
        return false;
    };
    // No alphanumeric run-on: `Yes` must be the whole value.
    rest.chars()
        .next()
        .is_none_or(|next| !next.is_ascii_alphanumeric())
}

/// Starts the one thread that polls the machine and tells the service. A restarted
/// service is told again on the next tick, because every tick sends the whole state.
#[cfg(target_os = "macos")]
pub fn start(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(POLL);
            let locked = run("/usr/sbin/ioreg", &["-n", "Root", "-d1"])
                .is_some_and(|text| locked_from_ioreg(&text));
            let on_battery = run("/usr/bin/pmset", &["-g", "batt"])
                .is_some_and(|text| battery_from_pmset(&text));
            let low_power =
                run("/usr/bin/pmset", &["-g"]).is_some_and(|text| low_power_from_pmset(&text));
            crate::tell_core(
                &app,
                serde_json::json!({
                    "type": "power",
                    "locked": locked,
                    "on_battery": on_battery,
                    "low_power": low_power,
                }),
            );
        }
    });
}

/// Windows reports no power state yet, so nothing pauses there.
#[cfg(not(target_os = "macos"))]
pub fn start(_app: &AppHandle) {}

/// Runs one command without a shell and returns its stdout, or none when it fails
/// or outlives [`COMMAND_TIMEOUT`]. Output is kept up to [`OUTPUT_CAP`]; the rest is
/// drained so a talkative command can still finish.
#[cfg(target_os = "macos")]
fn run(path: &str, args: &[&str]) -> Option<String> {
    let mut command = Command::new(path);
    crate::child_env::for_tool(&mut command);
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut pipe = stdout;
        let mut chunk = [0u8; 8192];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    let room = OUTPUT_CAP.saturating_sub(kept.len());
                    let keep = read.min(room);
                    kept.extend_from_slice(&chunk[..keep]);
                }
            }
        }
        kept
    });
    let deadline = Instant::now() + COMMAND_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let output = reader.join().ok()?;
    match status {
        Some(status) if status.success() => Some(String::from_utf8_lossy(&output).into_owned()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This Mac, `pmset -g batt`, drawing from the battery.
    const BATTERY: &str = "Now drawing from 'Battery Power'\n \
        -InternalBattery-0 (id=27590755)\t96%; discharging; 13:01 remaining present: true";

    /// The same output on AC power.
    const AC: &str = "Now drawing from 'AC Power'\n \
        -InternalBattery-0 (id=27590755)\t100%; charged; 0:00 remaining present: true";

    /// This Mac, `pmset -g`, with Low Power Mode off.
    const LOW_POWER_OFF: &str = "System-wide power settings:\n\
        Currently in use:\n \
        standby              1\n \
        lowpowermode         0\n";

    /// An excerpt of this Mac's `ioreg -n Root -d1` while unlocked: it has no
    /// `CGSSessionScreenIsLocked` value at all.
    const UNLOCKED: &str = "+--o Root  <class IORegistryEntry, id 0x100000100, retain 45>\n\
        {\n \
        \"IOKitBuildVersion\" = \"Darwin Kernel Version 27.2.0\"\n \
        \"IOConsoleUsers\" = ({\"kCGSSessionOnConsoleKey\"=Yes,\"kCGSSessionSystemSafeBoot\"=No})\n\
        }";

    #[test]
    fn battery_is_only_when_pmset_says_battery_power() {
        assert!(battery_from_pmset(BATTERY));
        assert!(!battery_from_pmset(AC));
        assert!(!battery_from_pmset("Now drawing from 'UPS Power'"));
        assert!(!battery_from_pmset("garbage"));
        assert!(!battery_from_pmset(""));
    }

    #[test]
    fn low_power_is_only_the_lowpowermode_line_set_to_one() {
        assert!(!low_power_from_pmset(LOW_POWER_OFF));
        // The hand-made on case: a lock or Low Power Mode could not be triggered here.
        assert!(low_power_from_pmset(" lowpowermode         1"));
        assert!(low_power_from_pmset("lowpowermode 1\n"));
        assert!(!low_power_from_pmset(" lowpowermode         0"));
        assert!(!low_power_from_pmset("lowpowermode 10"));
        assert!(!low_power_from_pmset("lowpowermode yes"));
        assert!(!low_power_from_pmset("not lowpowermode 1"));
        assert!(!low_power_from_pmset(""));
    }

    #[test]
    fn a_locked_screen_is_only_the_yes_value() {
        assert!(!locked_from_ioreg(UNLOCKED));
        // The hand-made locked case.
        assert!(locked_from_ioreg(
            r#"      "IOConsoleUsers" = ({"CGSSessionScreenIsLocked"=Yes})"#
        ));
        assert!(locked_from_ioreg(r#""CGSSessionScreenIsLocked" = Yes"#));
        assert!(locked_from_ioreg("\"CGSSessionScreenIsLocked\"=Yes,"));
        assert!(!locked_from_ioreg(r#""CGSSessionScreenIsLocked"=No"#));
        assert!(!locked_from_ioreg(r#""CGSSessionScreenIsLocked"=yes"#));
        assert!(!locked_from_ioreg(r#""CGSSessionScreenIsLocked"="Yes""#));
        assert!(!locked_from_ioreg(
            r#""CGSSessionScreenIsLocked"=Yesterday"#
        ));
        assert!(!locked_from_ioreg("garbage"));
        assert!(!locked_from_ioreg(""));
    }
}

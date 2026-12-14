//! What an Android emulator `adb` lists is doing: answering, still starting up, or not answering.
//!
//! One read of `sys.boot_completed` per listed serial. A `1` is booted and any other answer is booting. No answer
//! (a failed or timed-out read) starts a clock kept in memory per device; once the device has not answered for
//! `unresponsive_after` it reads as frozen with the whole seconds it has been silent, and one answer clears the
//! clock. The first seconds of silence still read as booted, so one slow read never flips a card. Nothing here is
//! stored and nothing here sends `crashed`: the service does not start devices, so it never sees one end.

use std::time::{Duration, Instant};

use crate::devices::{Devices, Tool, owned};

/// How long a device must stay silent before it reads as frozen.
pub(in crate::devices) const UNRESPONSIVE_AFTER: Duration = Duration::from_secs(10);

/// What one serial's probe found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::devices) enum Probe {
    Ready,
    Booting,
    Frozen { secs: u32 },
}

impl Devices {
    /// Probes one emulator serial and keeps the silence clock.
    pub(in crate::devices) async fn boot_probe(&self, adb: &Tool, serial: &str) -> Probe {
        let argv = owned(&["-s", serial, "shell", "getprop", "sys.boot_completed"]);
        let answer = match self
            .run_tool(adb, &argv, self.timeouts.list, crate::devices::STDOUT_CAP)
            .await
        {
            Ok(output) if output.status.success() => {
                Some(String::from_utf8_lossy(&output.stdout).trim().to_owned())
            }
            _ => None,
        };
        let mut silent = self.silent.lock().unwrap();
        match answer {
            Some(text) => {
                silent.remove(serial);
                if text == "1" {
                    Probe::Ready
                } else {
                    Probe::Booting
                }
            }
            None => {
                let since = *silent.entry(serial.to_owned()).or_insert_with(Instant::now);
                let gone = since.elapsed();
                if gone >= self.unresponsive_after {
                    Probe::Frozen {
                        secs: u32::try_from(gone.as_secs()).unwrap_or(u32::MAX),
                    }
                } else {
                    Probe::Ready
                }
            }
        }
    }
}

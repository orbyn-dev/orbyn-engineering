use std::collections::HashMap;

use orbyn_contracts::{Device, DevicePlatform, DeviceState};

use crate::devices::{Devices, ListedDevice, PlatformFailure, Tool, parse, state};

impl Devices {
    pub(in crate::devices) async fn android_devices(
        &self,
    ) -> std::result::Result<Vec<ListedDevice>, PlatformFailure> {
        let Some(adb) = self.tools.adb.get() else {
            return Err(PlatformFailure::Missing);
        };
        let Some(emulator) = self.tools.emulator.get() else {
            return Err(PlatformFailure::Missing);
        };
        match tokio::time::timeout(
            self.timeouts.list,
            self.android_devices_inner(&adb, &emulator),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => Err(PlatformFailure::Failed),
        }
    }

    async fn android_devices_inner(
        &self,
        adb: &Tool,
        emulator: &Tool,
    ) -> std::result::Result<Vec<ListedDevice>, PlatformFailure> {
        let attached = self.required(adb, &["devices"]).await?;
        let listed = self.required(emulator, &["-list-avds"]).await?;
        let avds = parse::avd_names(&listed);
        let serials = parse::adb_emulator_serials(&attached);
        let mut named: Vec<(String, Option<String>)> = Vec::new();
        for serial in serials {
            let name = self
                .text(adb, &["-s", &serial, "emu", "avd", "name"])
                .await
                .and_then(|text| parse::first_line(&text))
                .filter(|name| parse::valid_id(&format!("android:{name}")));
            named.push((serial, name));
        }
        // The AVD list cannot be matched to a running emulator whose name the tool
        // will not report. Showing the shutdown list then would draw the same
        // emulator twice, so the booted serial rows are the whole list instead.
        let unnamed = named.iter().any(|(_, name)| name.is_none());
        let mut devices: Vec<ListedDevice> = Vec::new();
        let mut positions: HashMap<String, usize> = HashMap::new();
        if !unnamed {
            for name in avds {
                let id = format!("android:{name}");
                if !parse::valid_id(&id) {
                    continue;
                }
                positions.insert(name.clone(), devices.len());
                devices.push(ListedDevice {
                    device: Device {
                        id,
                        name: name.clone(),
                        platform: DevicePlatform::Android,
                        state: DeviceState::Shutdown,
                        version: String::new(),
                        foldable: self.avd_foldable(&name),
                        fold: None,
                        orientation: None,
                        unresponsive_secs: None,
                        exit_code: None,
                        ended_secs_ago: None,
                    },
                    // Unused while shutdown; the booted row replaces it with the serial.
                    tool_id: name.clone(),
                });
            }
        }

        for (serial, name) in named {
            let name = name.unwrap_or_else(|| serial.clone());
            let id = format!("android:{name}");
            if !parse::valid_id(&id) {
                continue;
            }
            let probe = self.boot_probe(adb, &serial).await;
            if probe != state::Probe::Ready {
                // A device that is starting or silent answers none of the reads below, so the row says only that.
                let (state, unresponsive_secs) = match probe {
                    state::Probe::Frozen { secs } => (DeviceState::Frozen, Some(secs)),
                    _ => (DeviceState::Booting, None),
                };
                let row = ListedDevice {
                    device: Device {
                        id,
                        name: name.clone(),
                        platform: DevicePlatform::Android,
                        state,
                        version: String::new(),
                        foldable: self.avd_foldable(&name),
                        fold: None,
                        orientation: None,
                        unresponsive_secs,
                        exit_code: None,
                        ended_secs_ago: None,
                    },
                    tool_id: serial.clone(),
                };
                match positions.get(&name).copied() {
                    Some(index) => devices[index] = row,
                    None => {
                        positions.insert(name, devices.len());
                        devices.push(row);
                    }
                }
                continue;
            }
            let version = self
                .text(
                    adb,
                    &[
                        "-s",
                        &serial,
                        "shell",
                        "getprop",
                        "ro.build.version.release",
                    ],
                )
                .await
                .and_then(|text| parse::first_line(&text))
                .unwrap_or_default();
            let orientation = self
                .text(adb, &["-s", &serial, "shell", "dumpsys", "input"])
                .await
                .and_then(|text| parse::surface_orientation(&text));
            let (foldable, fold) = self.android_fold(adb, &serial).await;
            let device = ListedDevice {
                device: Device {
                    id,
                    name: name.clone(),
                    platform: DevicePlatform::Android,
                    state: DeviceState::Booted,
                    version,
                    foldable,
                    fold,
                    orientation,
                    unresponsive_secs: None,
                    exit_code: None,
                    ended_secs_ago: None,
                },
                tool_id: serial.clone(),
            };
            if let Some(index) = positions.get(&name).copied() {
                devices[index] = device;
            } else {
                positions.insert(name, devices.len());
                devices.push(device);
            }
        }
        // Rows `adb` does not list: an emulator we started that is coming up, or one that ended on its own.
        self.emulators.adopt();
        self.emulators.overlay(&mut devices);
        Ok(devices)
    }

    async fn android_fold(
        &self,
        adb: &Tool,
        serial: &str,
    ) -> (bool, Option<orbyn_contracts::DeviceFold>) {
        let Some(states) = self
            .text(
                adb,
                &["-s", serial, "shell", "cmd", "device_state", "print-states"],
            )
            .await
            .map(|text| parse::device_states(&text))
        else {
            return (false, None);
        };
        if !parse::supports_fold(&states) {
            return (false, None);
        }
        let current = self
            .text(
                adb,
                &["-s", serial, "shell", "cmd", "device_state", "print-state"],
            )
            .await
            .and_then(|text| parse::current_state_id(&text));
        let angle = self
            .text(adb, &["-s", serial, "emu", "sensor", "get", "hinge-angle0"])
            .await
            .and_then(|text| parse::hinge_angle(&text));
        (true, parse::fold_from_states(&states, current, angle))
    }

    fn avd_foldable(&self, name: &str) -> bool {
        let Some(avd_home) = &self.avd_home else {
            return false;
        };
        let Some(path) = parse::avd_config_path(avd_home, name) else {
            return false;
        };
        std::fs::read_to_string(path)
            .map(|text| parse::config_declares_foldable(&text))
            .unwrap_or(false)
    }
}

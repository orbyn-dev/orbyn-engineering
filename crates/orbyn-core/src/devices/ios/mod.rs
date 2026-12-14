use std::path::PathBuf;

use crate::devices::{Devices, ListedDevice, PlatformFailure, parse};

impl Devices {
    pub(in crate::devices) async fn ios_devices(
        &self,
    ) -> std::result::Result<Vec<ListedDevice>, PlatformFailure> {
        let Some(xcrun) = self.tools.xcrun.get() else {
            return Err(PlatformFailure::Missing);
        };
        match tokio::time::timeout(self.timeouts.list, async {
            let text = self
                .required(&xcrun, &["simctl", "list", "devices", "--json"])
                .await?;
            parse::simctl_devices(&text)
                .ok_or(PlatformFailure::Failed)
                .map(|devices| {
                    devices
                        .into_iter()
                        .map(|device| {
                            let tool_id = device
                                .id
                                .split_once(':')
                                .map_or_else(|| device.id.clone(), |(_, raw)| raw.to_owned());
                            ListedDevice { device, tool_id }
                        })
                        .collect()
                })
        })
        .await
        {
            Ok(result) => result,
            Err(_) => Err(PlatformFailure::Failed),
        }
    }
}

pub(in crate::devices) fn default_xcode_dir() -> Option<PathBuf> {
    cfg!(target_os = "macos").then(|| PathBuf::from("/Applications/Xcode.app/Contents/Developer"))
}

/// Whether a failed `xcrun` says the active developer folder is not Xcode (the command-line tools, or none), the
/// one failure the Xcode folder fixes. The text is read here and never shown.
pub(in crate::devices) fn command_line_tools_only(stderr: &[u8]) -> bool {
    let text = String::from_utf8_lossy(stderr);
    text.contains("requires Xcode")
        || text.contains("active developer directory")
        || text.contains("unable to find utility")
}

//! The installed platform-tool versions `GET /api/devices/tools` reports (H31).
//!
//! Each platform tool is asked its version with a fixed argv, under the same list
//! timeout and process-group handling as the other device reads. Only a short
//! version token from the tool's own line is kept: a missing program, a failed
//! run, a timeout or output without a recognisable version leaves the row's
//! version absent, and the tool's raw output never reaches a row or a message.

use crate::devices::{Devices, STDOUT_CAP, Tool, owned};

impl Devices {
    /// The version `id`'s program reports, or `None` when it is missing, fails,
    /// exceeds the list timeout or prints nothing Orbyn can read.
    pub(in crate::devices) async fn installed_version(
        &self,
        id: &str,
        tool: &Tool,
    ) -> Option<String> {
        let argv = owned(version_argv(id)?);
        let output = self
            .run_tool(tool, &argv, self.timeouts.list, STDOUT_CAP)
            .await
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        parse_version(id, &text)
    }
}

/// The exact argv each platform tool answers its version with. No client value
/// reaches this table.
fn version_argv(id: &str) -> Option<&'static [&'static str]> {
    // UNVERIFIED: these three argv were not run against real tools while this was built.
    match id {
        "adb" => Some(&["version"]),
        "emulator" => Some(&["-version"]),
        "xcrun" => Some(&["--version"]),
        _ => None,
    }
}

/// The prefix each tool prints its version after, on its own line. adb's first
/// line names the debug bridge's protocol version; its second line this one.
fn version_prefix(id: &str) -> Option<&'static str> {
    match id {
        "adb" => Some("Version "),
        "emulator" => Some("emulator version "),
        "xcrun" => Some("xcrun version "),
        _ => None,
    }
}

/// The first version-shaped token after `id`'s own prefix. The rest of the output
/// is dropped here; `None` means the tool named nothing Orbyn can read.
fn parse_version(id: &str, text: &str) -> Option<String> {
    let prefix = version_prefix(id)?;
    text.lines().find_map(|line| {
        let (_, rest) = line.trim().split_once(prefix)?;
        version_token(rest.split_whitespace().next()?)
    })
}

/// A short token of version characters that holds at least one digit. A trailing
/// sentence mark, as `xcrun version 66.` prints, is not part of the version.
fn version_token(token: &str) -> Option<String> {
    let token = token.trim_end_matches(['.', ',', ';', ':']);
    if token.is_empty()
        || token.len() > 64
        || !token.chars().any(|character| character.is_ascii_digit())
        || !token.chars().all(version_char)
    {
        return None;
    }
    Some(token.to_owned())
}

fn version_char(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_' | '+')
}

//! OS-level Reduce Motion accessibility preference detection.

/// Parses an `ORBYN_REDUCE_MOTION` environment variable value into an explicit override.
pub(crate) fn parse_reduce_motion_env(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" => Some(true),
        "0" | "false" | "no" => Some(false),
        _ => None,
    }
}

/// Detects whether reduced motion is preferred via `ORBYN_REDUCE_MOTION` override
/// or the live OS accessibility setting.
pub fn detect_reduce_motion() -> bool {
    if let Ok(value) = std::env::var("ORBYN_REDUCE_MOTION")
        && let Some(override_pref) = parse_reduce_motion_env(&value)
    {
        return override_pref;
    }
    os_prefers_reduce_motion()
}

/// Queries the host OS accessibility API for the user's Reduce Motion preference.
pub fn os_prefers_reduce_motion() -> bool {
    #[cfg(target_os = "macos")]
    {
        crate::macos::os_prefers_reduce_motion()
    }
    #[cfg(target_os = "windows")]
    {
        crate::windows::os_prefers_reduce_motion()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        false
    }
}

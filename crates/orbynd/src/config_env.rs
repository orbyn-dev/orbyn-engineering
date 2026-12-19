//! Environment-driven local startup configuration for `orbynd`: feature flags, engine and
//! background-listener overrides, and the trusted local Kernel read selector. None of these is a
//! user setting and none is reachable from HTTP or a tool.

use std::time::Duration;

pub(crate) fn env_flag(name: &str) -> bool {
    std::env::var(name).is_ok_and(|value| value == "1" || value == "true")
}

pub(crate) fn parse_default_on_flag(raw: Option<&str>) -> bool {
    !matches!(raw, Some("0" | "false"))
}

pub(crate) fn env_flag_default_on(name: &str) -> bool {
    parse_default_on_flag(std::env::var(name).ok().as_deref())
}

pub(crate) fn known_engine_ids(
    raw: Option<&std::ffi::OsStr>,
) -> Result<Option<Vec<String>>, String> {
    raw.map(|value| {
        let value = value
            .to_str()
            .ok_or_else(|| "ORBYN_KNOWN_ENGINE_IDS must be UTF-8 JSON.".to_owned())?;
        serde_json::from_str(value)
            .map_err(|_| "ORBYN_KNOWN_ENGINE_IDS must be a JSON array of strings.".to_owned())
    })
    .transpose()
}

/// The background listeners' periodic pass, local startup policy only: 60 seconds to 24 hours, or unset for off:
/// with no interval no pass runs at all. Neither HTTP nor a tool can change it.
pub(crate) fn background_watch_interval(
    raw: Option<&std::ffi::OsStr>,
) -> Result<Option<Duration>, String> {
    raw.map(|raw| {
        let seconds = raw
            .to_str()
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|n| (60..=86400).contains(n))
            .ok_or(
                "ORBYN_CREW_BACKGROUND_WATCH_INTERVAL_SECS must be 60 to 86400, or unset for off.",
            )?;
        Ok(Duration::from_secs(seconds))
    })
    .transpose()
}

/// Debug and test builds only: overrides the background listeners' interval down to 50ms,
/// so real-service watch tests can run multi-window transitions in seconds. Release builds
/// do not compile or read this variable.
#[cfg(any(test, debug_assertions))]
pub(crate) fn dev_background_watch_interval(
    preview: bool,
    raw: Option<&std::ffi::OsStr>,
) -> Result<Option<Duration>, String> {
    if !preview {
        return Ok(None);
    }
    raw.map(|raw| {
        let millis = raw
            .to_str()
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|ms| (50..=86_400_000).contains(ms))
            .ok_or("ORBYN_DEV_BACKGROUND_WATCH_INTERVAL_MS must be 50 to 86400000, or unset.")?;
        Ok(Duration::from_millis(millis))
    })
    .transpose()
}

/// Local startup policy only. Neither HTTP nor a tool can change these values.
pub(crate) fn crew_merge_config(
    preview: bool,
    checks: Option<&std::ffi::OsStr>,
    interval: Option<&std::ffi::OsStr>,
) -> Result<(Vec<String>, Option<Duration>), String> {
    if !preview {
        return Ok((Vec::new(), None));
    }
    let required: Vec<String> = match checks {
        None => Vec::new(),
        Some(raw) => serde_json::from_str(
            raw.to_str()
                .ok_or("ORBYN_CREW_REQUIRED_CHECKS must be UTF-8 JSON.")?,
        )
        .map_err(|_| "ORBYN_CREW_REQUIRED_CHECKS must be a JSON array of check names.")?,
    };
    let unique: std::collections::BTreeSet<_> = required.iter().collect();
    if required.len() > 128
        || unique.len() != required.len()
        || required.iter().any(|s| {
            s.is_empty() || s.len() > 200 || s.trim() != s || s.chars().any(char::is_control)
        })
    {
        return Err("ORBYN_CREW_REQUIRED_CHECKS accepts at most 128 unique nonempty check names of at most 200 bytes.".into());
    }
    let every = interval
        .map(|raw| {
            let seconds = raw
                .to_str()
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|n| (60..=86400).contains(n))
                .ok_or(
                    "ORBYN_CREW_WATCH_INTERVAL_SECS must be 60 to 86400, or unset to disable.",
                )?;
            Ok::<_, String>(Duration::from_secs(seconds))
        })
        .transpose()?;
    Ok((required, every))
}

const DEFAULT_KERNEL_READS: [&str; 2] = ["crew.briefing.read.v1", "thread.plan.read.v1"];
const CONTEXT_ASSEMBLE_KEY: &str = "context.assemble.v1";

/// Pure Kernel read-selector parser. `legacy`/`0`/`false`/`off` or an empty value keeps every
/// original path; `registered`/`1`/`true`/`on`/`*` routes every registered pilot read through the
/// Kernel; a comma-separated list selects exact query keys (whitespace trimmed). Keywords are
/// recognized only as the whole value: a mixed list such as `legacy,crew.briefing.read.v1` is
/// treated as exact keys, so do not mix keywords and keys. Unset (`None`) keeps the compiled
/// default (both pilot reads). This is a trusted local recovery control, not a user setting.
pub(crate) fn parse_kernel_reads(raw: Option<&str>) -> Option<Vec<String>> {
    let raw = raw?;
    let trimmed = raw.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "" | "legacy" | "0" | "false" | "off" => Some(Vec::new()),
        "registered" | "1" | "true" | "on" => Some(vec!["*".to_owned()]),
        _ => Some(
            trimmed
                .split(',')
                .map(str::trim)
                .filter(|key| !key.is_empty())
                .map(str::to_owned)
                .collect(),
        ),
    }
}

/// Applies `ORBYN_KERNEL_CONTEXT` (`contributors`/`1`/`true`/`on` appends `context.assemble.v1`;
/// `legacy`/`0`/`false`/`off` strips it; unset preserves `ORBYN_KERNEL_READS`).
pub(crate) fn parse_kernel_reads_with_context(
    reads_raw: Option<&str>,
    context_raw: Option<&str>,
) -> Option<Vec<String>> {
    let base = parse_kernel_reads(reads_raw);
    let ctx = context_raw.map(|s| s.trim().to_ascii_lowercase());
    let enable = match ctx.as_deref() {
        Some("contributors" | "1" | "true" | "on") => true,
        Some("legacy" | "0" | "false" | "off") => false,
        _ => return base,
    };
    let mut keys = match base {
        Some(list) => list,
        None if !enable => return None,
        None => DEFAULT_KERNEL_READS.map(str::to_owned).to_vec(),
    };
    if enable {
        if !keys.iter().any(|k| k == "*" || k == CONTEXT_ASSEMBLE_KEY) {
            keys.push(CONTEXT_ASSEMBLE_KEY.to_owned());
        }
    } else {
        if keys.iter().any(|k| k == "*") {
            keys = DEFAULT_KERNEL_READS.map(str::to_owned).to_vec();
        }
        keys.retain(|k| k != CONTEXT_ASSEMBLE_KEY);
    }
    Some(keys)
}

/// Reads the trusted local Kernel read and context selectors from the service environment.
pub(crate) fn kernel_reads_from_env() -> Option<Vec<String>> {
    parse_kernel_reads_with_context(
        std::env::var("ORBYN_KERNEL_READS").ok().as_deref(),
        std::env::var("ORBYN_KERNEL_CONTEXT").ok().as_deref(),
    )
}

/// Pure Kernel integration-selector parser (`ORBYN_KERNEL_INTEGRATIONS`). Unset, empty, or
/// `legacy`/`0`/`false`/`off` returns an empty list (never auto-enables anything);
/// `registered`/`1`/`true`/`on`/`*` selects all (`["*"]`); a comma-separated list selects
/// trimmed, lowercased integration adapter keys.
pub(crate) fn parse_kernel_integrations(raw: Option<&str>) -> Vec<String> {
    let Some(trimmed) = raw.map(str::trim) else {
        return Vec::new();
    };
    match trimmed.to_ascii_lowercase().as_str() {
        "" | "legacy" | "0" | "false" | "off" => Vec::new(),
        "registered" | "1" | "true" | "on" | "*" => vec!["*".to_owned()],
        _ => trimmed
            .split(',')
            .map(|key| key.trim().to_ascii_lowercase())
            .filter(|key| !key.is_empty())
            .collect(),
    }
}

/// Reads the trusted local Kernel integration selector from `ORBYN_KERNEL_INTEGRATIONS`.
pub(crate) fn kernel_integrations_from_env() -> Vec<String> {
    parse_kernel_integrations(std::env::var("ORBYN_KERNEL_INTEGRATIONS").ok().as_deref())
}

/// Applies trusted local Kernel read, context, and integration selectors to `CoreConfig`.
pub(crate) fn apply_kernel_env(config: &mut orbyn_core::CoreConfig) {
    if let Some(reads) = kernel_reads_from_env() {
        config.kernel_reads = reads;
    }
    config.kernel_integrations = kernel_integrations_from_env();
}

#[cfg(test)]
mod tests {
    use super::{parse_kernel_integrations, parse_kernel_reads, parse_kernel_reads_with_context};

    #[test]
    fn kernel_read_selector_parses_every_documented_form() {
        assert_eq!(
            parse_kernel_reads(None),
            None,
            "unset keeps the compiled default"
        );
        for raw in ["", "   ", "legacy", " LEGACY ", "0", "false", "off"] {
            assert_eq!(parse_kernel_reads(Some(raw)), Some(vec![]), "{raw:?}");
        }
        for raw in ["registered", "1", "true", "on"] {
            assert_eq!(
                parse_kernel_reads(Some(raw)),
                Some(vec!["*".to_owned()]),
                "{raw:?}"
            );
        }
        assert_eq!(
            parse_kernel_reads(Some(" crew.briefing.read.v1 , thread.plan.read.v1 ,")),
            Some(vec![
                "crew.briefing.read.v1".to_owned(),
                "thread.plan.read.v1".to_owned()
            ])
        );
        // A raw `*` selects all registered reads; the full-value keyword path also maps to `*`.
        assert_eq!(parse_kernel_reads(Some("*")), Some(vec!["*".to_owned()]));
        assert_eq!(parse_kernel_reads(Some(" * ")), Some(vec!["*".to_owned()]));
        // An unknown key is passed through; no registered read matches it, so the original path
        // serves. A typo in the recovery variable must not fail reads.
        assert_eq!(
            parse_kernel_reads(Some("crew.unknown.v1")),
            Some(vec!["crew.unknown.v1".to_owned()])
        );
        // Keywords are recognized only as the whole value. A comma list is always exact keys, so a
        // mixed value such as `legacy,crew.briefing.read.v1` selects only that exact key; do not mix
        // keywords with keys (documented in the module comment and docs/architecture.md).
        assert_eq!(
            parse_kernel_reads(Some("legacy,crew.briefing.read.v1")),
            Some(vec![
                "legacy".to_owned(),
                "crew.briefing.read.v1".to_owned()
            ])
        );
    }

    #[test]
    fn kernel_context_selector_appends_strips_and_preserves_defaults() {
        let (p, k) = (parse_kernel_reads_with_context, "context.assemble.v1");
        let def: Vec<String> = ["crew.briefing.read.v1", "thread.plan.read.v1"]
            .map(str::to_owned)
            .to_vec();
        let with_ctx = [def.as_slice(), &[k.into()]].concat();
        for on in ["contributors", "1", "true", "on"] {
            assert_eq!(p(None, Some(on)), Some(with_ctx.clone()));
        }
        for off in ["legacy", "0", "false", "off"] {
            assert_eq!(p(None, Some(off)), None);
        }
        let one = |s: &str| Some(vec![s.to_owned()]);
        assert_eq!(p(None, None), None);
        assert_eq!(p(Some("legacy"), None), Some(vec![]));
        assert_eq!(p(Some("legacy"), Some("contributors")), one(k));
        assert_eq!(p(Some("a,context.assemble.v1"), Some("off")), one("a"));
        assert_eq!(p(Some("*"), Some("legacy")), Some(def));
    }

    #[test]
    fn kernel_integration_selector_defaults_legacy_and_normalizes_keys() {
        assert_eq!(parse_kernel_integrations(None), Vec::<String>::new());
        for raw in ["", "   ", "legacy", " LEGACY ", "off", "OFF", "0", "false"] {
            assert_eq!(parse_kernel_integrations(Some(raw)), Vec::<String>::new());
        }
        for raw in ["registered", "1", "true", "on", "*", " * "] {
            assert_eq!(parse_kernel_integrations(Some(raw)), vec!["*".to_owned()]);
        }
        assert_eq!(
            parse_kernel_integrations(Some(" Browser.Adapter.V1 ,  VOICE.ADAPTER.V1 , ")),
            vec!["browser.adapter.v1", "voice.adapter.v1"]
        );
    }
}
#[cfg(test)]
mod known_engine_config_tests {
    use crate::config_env::known_engine_ids;
    #[test]
    fn known_discovery_config_is_optional_and_rejects_invalid_json() {
        assert_eq!(known_engine_ids(None).unwrap(), None);
        assert_eq!(
            known_engine_ids(Some(std::ffi::OsStr::new("[]"))).unwrap(),
            Some(Vec::new())
        );
        assert_eq!(
            known_engine_ids(Some(std::ffi::OsStr::new(r#"["opencode"]"#))).unwrap(),
            Some(vec!["opencode".into()])
        );
        for value in ["", "broken", "null", "{}", "[1]", r#""opencode""#] {
            assert_eq!(
                known_engine_ids(Some(std::ffi::OsStr::new(value))).unwrap_err(),
                "ORBYN_KNOWN_ENGINE_IDS must be a JSON array of strings.",
                "{value}"
            );
        }
    }
}

#[cfg(test)]
mod crew_merge_config_tests {
    use crate::config_env::crew_merge_config;
    use std::ffi::OsStr;

    #[test]
    fn merge_policy_is_local_bounded_and_off_without_preview() {
        assert_eq!(
            crew_merge_config(false, Some(OsStr::new("bad")), Some(OsStr::new("1"))).unwrap(),
            (Vec::new(), None)
        );
        assert_eq!(
            crew_merge_config(true, None, None).unwrap(),
            (Vec::new(), None)
        );
        let (checks, interval) = crew_merge_config(
            true,
            Some(OsStr::new(r#"["Rust (windows-2022)","Web"]"#)),
            Some(OsStr::new("60")),
        )
        .unwrap();
        assert_eq!(checks, ["Rust (windows-2022)", "Web"]);
        assert_eq!(interval, Some(std::time::Duration::from_secs(60)));
        for bad in ["null", "{}"] {
            assert_eq!(
                crew_merge_config(true, Some(OsStr::new(bad)), None).unwrap_err(),
                "ORBYN_CREW_REQUIRED_CHECKS must be a JSON array of check names.",
                "{bad}"
            );
        }
        for bad in [r#"[""]"#, r#"["ci","ci"]"#, r#"[" ci"]"#] {
            assert_eq!(
                crew_merge_config(true, Some(OsStr::new(bad)), None).unwrap_err(),
                "ORBYN_CREW_REQUIRED_CHECKS accepts at most 128 unique nonempty check names of at most 200 bytes.",
                "{bad}"
            );
        }
        for bad in ["0", "59", "86401", "invalid", "-1"] {
            assert_eq!(
                crew_merge_config(true, None, Some(OsStr::new(bad))).unwrap_err(),
                "ORBYN_CREW_WATCH_INTERVAL_SECS must be 60 to 86400, or unset to disable.",
                "{bad}"
            );
        }
    }
}

#[cfg(test)]
mod background_watch_interval_tests {
    use crate::config_env::{background_watch_interval, dev_background_watch_interval};
    use std::ffi::OsStr;

    #[test]
    fn background_interval_is_off_by_default_and_bounded() {
        assert_eq!(background_watch_interval(None).unwrap(), None);
        assert_eq!(
            background_watch_interval(Some(OsStr::new("60"))).unwrap(),
            Some(std::time::Duration::from_secs(60))
        );
        assert_eq!(
            background_watch_interval(Some(OsStr::new("86400"))).unwrap(),
            Some(std::time::Duration::from_secs(86400))
        );
        for bad in ["0", "59", "86401", "invalid", "-1"] {
            assert_eq!(
                background_watch_interval(Some(OsStr::new(bad))).unwrap_err(),
                "ORBYN_CREW_BACKGROUND_WATCH_INTERVAL_SECS must be 60 to 86400, or unset for off.",
                "{bad}"
            );
        }
    }

    #[test]
    fn dev_background_interval_is_off_without_preview_and_bounded() {
        assert_eq!(
            dev_background_watch_interval(false, Some(OsStr::new("bad"))).unwrap(),
            None
        );
        assert_eq!(dev_background_watch_interval(true, None).unwrap(), None);
        assert_eq!(
            dev_background_watch_interval(true, Some(OsStr::new("50"))).unwrap(),
            Some(std::time::Duration::from_millis(50))
        );
        assert_eq!(
            dev_background_watch_interval(true, Some(OsStr::new("86400000"))).unwrap(),
            Some(std::time::Duration::from_secs(86400))
        );
        for bad in ["0", "49", "86400001", "invalid", "-1"] {
            assert_eq!(
                dev_background_watch_interval(true, Some(OsStr::new(bad))).unwrap_err(),
                "ORBYN_DEV_BACKGROUND_WATCH_INTERVAL_MS must be 50 to 86400000, or unset.",
                "{bad}"
            );
        }
    }
}

#[cfg(test)]
mod default_on_flag_tests {
    use crate::config_env::parse_default_on_flag;

    #[test]
    fn default_on_flags_stay_on_unless_explicitly_disabled() {
        for raw in [None, Some(""), Some("1"), Some("true")] {
            assert!(parse_default_on_flag(raw), "{raw:?}");
        }
        for raw in [Some("0"), Some("false")] {
            assert!(!parse_default_on_flag(raw), "{raw:?}");
        }
    }
}

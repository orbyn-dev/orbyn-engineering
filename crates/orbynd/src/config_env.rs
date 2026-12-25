//! Environment-driven local startup configuration for `orbynd`: feature flags, engine and
//! background-listener overrides, and the trusted local Kernel read selector. None of these is a
//! user setting and none is reachable from HTTP or a tool.

use std::time::Duration;

use orbyn_core::agents::KernelProviderSelector;
use orbyn_core::agents::engines::factory::KernelDriverSelector;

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

fn is_kernel_selector_keyword(token: &str) -> bool {
    matches!(
        token.to_ascii_lowercase().as_str(),
        "legacy" | "0" | "false" | "off" | "registered" | "1" | "true" | "on" | "*"
    )
}

/// Pure Kernel read-selector parser. `legacy`/`0`/`false`/`off` or an empty value keeps every
/// original path; `registered`/`1`/`true`/`on`/`*` routes every registered pilot read through the
/// Kernel; a comma-separated list selects exact query keys (whitespace trimmed). Keywords are
/// recognized only as the whole value, and mixing a keyword with query keys is refused at startup
/// so an operator cannot accidentally select a subset when they meant a rollback (or the reverse).
/// Unset (`None`) keeps the compiled default (both pilot reads). This is a trusted local recovery
/// control, not a user setting.
pub(crate) fn parse_kernel_reads(raw: Option<&str>) -> Result<Option<Vec<String>>, String> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "" | "legacy" | "0" | "false" | "off" => return Ok(Some(Vec::new())),
        "registered" | "1" | "true" | "on" | "*" => {
            return Ok(Some(vec!["*".to_owned()]));
        }
        _ => {}
    }
    let keys: Vec<&str> = trimmed
        .split(',')
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .collect();
    if keys.is_empty() {
        return Ok(Some(Vec::new()));
    }
    if keys.iter().any(|key| is_kernel_selector_keyword(key)) {
        return Err(
            "ORBYN_KERNEL_READS must be one keyword (legacy, registered or *) or a comma list of exact query keys; do not mix keywords and keys."
                .to_owned(),
        );
    }
    Ok(Some(keys.into_iter().map(str::to_owned).collect()))
}

/// Parses `ORBYN_KERNEL_CONTEXT`: `contributors`/`1`/`true`/`on` enables ordered turn
/// context; `legacy`/`0`/`false`/`off` keeps legacy context even under a `*` read wildcard;
/// unset, blank or unrecognized values preserve the read selection (`None`).
pub(crate) fn parse_kernel_context(raw: Option<&str>) -> Option<bool> {
    match raw
        .map(|value| value.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("contributors" | "1" | "true" | "on") => Some(true),
        Some("legacy" | "0" | "false" | "off") => Some(false),
        _ => None,
    }
}

fn parse_kernel_family_selector(
    env_var: &str,
    raw: Option<&str>,
) -> Result<KernelDriverSelector, String> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(KernelDriverSelector::Legacy);
    };
    let lowered = trimmed.to_ascii_lowercase();
    match lowered.as_str() {
        "legacy" | "0" | "false" | "off" => return Ok(KernelDriverSelector::Legacy),
        "registered" | "1" | "true" | "on" | "*" => return Ok(KernelDriverSelector::RegisteredAll),
        _ => {}
    }
    let (mut families, mut seen) = (Vec::new(), std::collections::HashSet::new());
    for family in lowered.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if is_kernel_selector_keyword(family) {
            return Err(format!(
                "{env_var} must be one keyword (legacy, registered or *) or a comma list of exact family keys; do not mix keywords and keys."
            ));
        }
        if seen.insert(family.to_owned()) {
            families.push(family.to_owned());
        }
    }
    if families.is_empty() {
        return Ok(KernelDriverSelector::Legacy);
    }
    Ok(KernelDriverSelector::Only(families))
}

/// Parses `ORBYN_KERNEL_DRIVERS`: unset/empty/`legacy`/`0`/`false`/`off` -> `Legacy`;
/// `registered`/`1`/`true`/`on`/`*` -> `RegisteredAll`; comma list -> `Only`.
/// Keywords are recognized only as the whole value; mixing a keyword with family keys is refused.
pub(crate) fn parse_kernel_drivers(raw: Option<&str>) -> Result<KernelDriverSelector, String> {
    parse_kernel_family_selector("ORBYN_KERNEL_DRIVERS", raw)
}

/// Parses `ORBYN_KERNEL_PROVIDERS` with the same grammar as `ORBYN_KERNEL_DRIVERS`.
pub(crate) fn parse_kernel_providers(raw: Option<&str>) -> Result<KernelProviderSelector, String> {
    Ok(
        match parse_kernel_family_selector("ORBYN_KERNEL_PROVIDERS", raw)? {
            KernelDriverSelector::Legacy => KernelProviderSelector::Legacy,
            KernelDriverSelector::RegisteredAll => KernelProviderSelector::RegisteredAll,
            KernelDriverSelector::Only(families) => KernelProviderSelector::Only(families),
        },
    )
}

/// Applies parsed Kernel selector values to `CoreConfig`; every `ORBYN_KERNEL_*` variable is
/// read and routed here.
pub(crate) fn apply_kernel_values(
    config: &mut orbyn_core::CoreConfig,
    reads: Option<&str>,
    context: Option<&str>,
    drivers: Option<&str>,
    providers: Option<&str>,
) -> Result<(), String> {
    let parsed_reads = parse_kernel_reads(reads)?;
    let parsed_drivers = parse_kernel_drivers(drivers)?;
    let parsed_providers = parse_kernel_providers(providers)?;
    if let Some(reads) = parsed_reads {
        config.kernel_reads = reads;
    }
    config.kernel_context = parse_kernel_context(context);
    config.engines.kernel_drivers = parsed_drivers;
    config.engines.kernel_providers = parsed_providers;
    Ok(())
}

/// Applies trusted local Kernel read, context, driver and provider selectors to `CoreConfig`.
pub(crate) fn apply_kernel_env(config: &mut orbyn_core::CoreConfig) -> Result<(), String> {
    let reads = std::env::var("ORBYN_KERNEL_READS").ok();
    let context = std::env::var("ORBYN_KERNEL_CONTEXT").ok();
    let drivers = std::env::var("ORBYN_KERNEL_DRIVERS").ok();
    let providers = std::env::var("ORBYN_KERNEL_PROVIDERS").ok();
    apply_kernel_values(
        config,
        reads.as_deref(),
        context.as_deref(),
        drivers.as_deref(),
        providers.as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        apply_kernel_values, parse_kernel_context, parse_kernel_drivers, parse_kernel_providers,
        parse_kernel_reads,
    };
    use orbyn_core::CoreConfig;
    use orbyn_core::agents::KernelProviderSelector;
    use orbyn_core::agents::engines::factory::KernelDriverSelector;

    #[test]
    fn kernel_read_selector_parses_every_documented_form() {
        assert_eq!(
            parse_kernel_reads(None).unwrap(),
            None,
            "unset keeps the compiled default"
        );
        for raw in ["", "   ", "legacy", " LEGACY ", "0", "false", "off"] {
            assert_eq!(
                parse_kernel_reads(Some(raw)).unwrap(),
                Some(vec![]),
                "{raw:?}"
            );
        }
        for raw in ["registered", "1", "true", "on", "*", " * "] {
            assert_eq!(
                parse_kernel_reads(Some(raw)).unwrap(),
                Some(vec!["*".to_owned()]),
                "{raw:?}"
            );
        }
        assert_eq!(
            parse_kernel_reads(Some(" crew.briefing.read.v1 , thread.plan.read.v1 ,")).unwrap(),
            Some(vec![
                "crew.briefing.read.v1".to_owned(),
                "thread.plan.read.v1".to_owned()
            ])
        );
        // An unknown key is passed through; no registered read matches it, so the original path
        // serves. A typo in the recovery variable must not fail reads.
        assert_eq!(
            parse_kernel_reads(Some("crew.unknown.v1")).unwrap(),
            Some(vec!["crew.unknown.v1".to_owned()])
        );
        // Keywords are recognized only as the whole value; mixing a keyword with query keys is a
        // startup error instead of silently selecting a partial list.
        for raw in [
            "legacy,crew.briefing.read.v1",
            "registered,crew.briefing.read.v1",
            "*,crew.briefing.read.v1",
            "crew.briefing.read.v1,off",
            "legacy,",
        ] {
            let error = parse_kernel_reads(Some(raw)).unwrap_err();
            assert!(
                error.contains("do not mix keywords and keys"),
                "{raw:?}: {error}"
            );
        }
    }

    #[test]
    fn kernel_context_selector_overrides_context_without_dropping_wildcard_reads() {
        for on in ["contributors", "1", "true", "on", " ON "] {
            assert_eq!(parse_kernel_context(Some(on)), Some(true), "{on:?}");
        }
        for off in ["legacy", "0", "false", "off", " OFF "] {
            assert_eq!(parse_kernel_context(Some(off)), Some(false), "{off:?}");
        }
        for unset in [None, Some(""), Some("   "), Some("other")] {
            assert_eq!(parse_kernel_context(unset), None, "{unset:?}");
        }
        // `*` with explicit legacy context keeps the wildcard instead of swapping in a fixed
        // default list, so future or listed reads stay selected.
        assert_eq!(
            parse_kernel_reads(Some("*")).unwrap(),
            Some(vec!["*".to_owned()])
        );
        assert_eq!(parse_kernel_context(Some("legacy")), Some(false));
    }

    #[test]
    fn kernel_driver_selector_handles_legacy_registered_and_family_lists() {
        let legacy = [None, Some(""), Some(" "), Some("legacy"), Some("LEGACY")];
        let falsy = [Some("0"), Some("false"), Some("off"), Some(" , ")];
        for raw in legacy.into_iter().chain(falsy) {
            assert_eq!(
                parse_kernel_drivers(raw).unwrap(),
                KernelDriverSelector::Legacy
            );
        }
        let reg = [Some("registered"), Some("REGISTERED"), Some("1")];
        let on = [Some("true"), Some("on"), Some("*")];
        for raw in reg.into_iter().chain(on) {
            let parsed = parse_kernel_drivers(raw).unwrap();
            assert_eq!(parsed, KernelDriverSelector::RegisteredAll);
        }
        let only = parse_kernel_drivers(Some(" Claude , CODEX , claude , , ")).unwrap();
        let want = KernelDriverSelector::Only(vec!["claude".into(), "codex".into()]);
        assert_eq!(only, want);
        for raw in MIXED_FAMILIES {
            let err = parse_kernel_drivers(Some(raw)).unwrap_err();
            assert!(
                err.contains("ORBYN_KERNEL_DRIVERS") && err.contains("do not mix"),
                "{raw:?}: {err}"
            );
        }
    }

    const MIXED_FAMILIES: [&str; 6] = [
        "claude,*",
        "claude, *",
        "legacy,claude",
        "registered,codex",
        "codex,off",
        "legacy,",
    ];

    #[test]
    fn kernel_provider_selector_uses_the_driver_grammar() {
        for raw in [None, Some(""), Some("legacy"), Some("0"), Some("false")] {
            assert_eq!(
                parse_kernel_providers(raw).unwrap(),
                KernelProviderSelector::Legacy
            );
        }
        for raw in ["registered", "1", "true", "ON", "*"] {
            assert_eq!(
                parse_kernel_providers(Some(raw)).unwrap(),
                KernelProviderSelector::RegisteredAll
            );
        }
        let only = parse_kernel_providers(Some(" Codex , claude, codex ")).unwrap();
        let want = KernelProviderSelector::Only(vec!["codex".into(), "claude".into()]);
        assert_eq!(only, want);
        for raw in MIXED_FAMILIES {
            let err = parse_kernel_providers(Some(raw)).unwrap_err();
            assert!(
                err.contains("ORBYN_KERNEL_PROVIDERS") && err.contains("do not mix"),
                "{raw:?}: {err}"
            );
        }
    }

    #[test]
    fn kernel_values_apply_wildcard_reads_legacy_context_and_engine_selectors() {
        let mut config = CoreConfig::new(
            std::path::PathBuf::from("/tmp/orbyn-kernel-config-test"),
            "http://127.0.0.1:1".into(),
        );
        apply_kernel_values(
            &mut config,
            Some("*"),
            Some("legacy"),
            Some("registered"),
            Some("codex"),
        )
        .unwrap();
        assert_eq!(config.kernel_reads, vec!["*".to_owned()]);
        assert_eq!(config.kernel_context, Some(false));
        assert_eq!(
            config.engines.kernel_drivers,
            KernelDriverSelector::RegisteredAll
        );
        assert_eq!(
            config.engines.kernel_providers,
            KernelProviderSelector::Only(vec!["codex".to_owned()])
        );

        apply_kernel_values(
            &mut config,
            Some("legacy"),
            Some("contributors"),
            None,
            None,
        )
        .unwrap();
        assert!(config.kernel_reads.is_empty());
        assert_eq!(config.kernel_context, Some(true));
        assert_eq!(config.engines.kernel_drivers, KernelDriverSelector::Legacy);
        assert_eq!(
            config.engines.kernel_providers,
            KernelProviderSelector::Legacy
        );
        let error = apply_kernel_values(
            &mut config,
            Some("legacy,crew.briefing.read.v1"),
            None,
            None,
            None,
        )
        .unwrap_err();
        assert!(error.contains("do not mix keywords and keys"), "{error}");
        assert!(
            config.kernel_reads.is_empty(),
            "a rejected selector must not change the staged config"
        );
        let err =
            apply_kernel_values(&mut config, Some("*"), None, Some("claude,*"), None).unwrap_err();
        assert!(err.contains("ORBYN_KERNEL_DRIVERS"), "{err}");
        assert!(config.kernel_reads.is_empty());
        let err = apply_kernel_values(&mut config, Some("*"), None, None, Some("legacy,codex"))
            .unwrap_err();
        assert!(err.contains("ORBYN_KERNEL_PROVIDERS"), "{err}");
        assert!(config.kernel_reads.is_empty());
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

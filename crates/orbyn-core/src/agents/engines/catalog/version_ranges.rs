//! 10-provider version compatibility policies, semver range evaluation, regex
//! `versionPattern` extraction, and Muse `-R<n>` revision ordering.
//!
//! Aligned with the `2026-12-12` provider compatibility matrix (`codex`,
//! `claude`, `cursor`, `opencode`, `antigravity`, `kiro`, `pi`, `muse`, `fx`,
//! and `acp`).

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

use orbyn_contracts::CompatibilityStatus;
use regex::Regex;

/// Timestamp of the embedded 10-provider compatibility matrix.
pub const COMPATIBILITY_MANIFEST_UPDATED_AT: &str = "2026-12-12T06:30:43Z";

/// Compatibility rating for an installed engine version against a policy range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeStatus {
    Supported,
    Graceful,
    Unsupported,
    Broken,
    Unknown,
}

impl RangeStatus {
    /// Maps non-supported statuses to the wire `CompatibilityStatus`, or `None`
    /// when the version is supported or unknown.
    pub const fn to_problem_status(self) -> Option<CompatibilityStatus> {
        match self {
            Self::Broken => Some(CompatibilityStatus::Broken),
            Self::Unsupported => Some(CompatibilityStatus::Unsupported),
            Self::Graceful => Some(CompatibilityStatus::Graceful),
            Self::Supported | Self::Unknown => None,
        }
    }
}

/// A single semver range and the status it assigns when satisfied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompatibilityRange {
    pub range: &'static str,
    pub status: RangeStatus,
}

/// Compatibility policy for one provider family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderCompatibilityPolicy {
    pub driver: &'static str,
    /// Optional regex matching a non-plain `X.Y.Z` version string; capture
    /// group 1 yields the `X.Y.Z` core version to evaluate.
    pub version_pattern: Option<&'static str>,
    pub recommended_range: Option<&'static str>,
    pub recommended_version: Option<&'static str>,
    pub ranges: &'static [CompatibilityRange],
}

/// Result of evaluating a provider version against its compatibility policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompatibilityEvaluation {
    pub status: RangeStatus,
    pub message: Option<String>,
    pub recommended_version: Option<String>,
    pub recommended_range: Option<String>,
}

impl CompatibilityEvaluation {
    /// Returns the problem status and message when the evaluated status is
    /// `Broken`, `Unsupported`, or `Graceful`.
    pub fn problem(&self) -> Option<(CompatibilityStatus, String)> {
        let status = self.status.to_problem_status()?;
        let text = self
            .message
            .clone()
            .unwrap_or_else(|| super::message(status));
        Some((status, text))
    }
}

const CODEX_POLICY: ProviderCompatibilityPolicy = ProviderCompatibilityPolicy {
    driver: "codex",
    version_pattern: None,
    recommended_range: Some(">=0.159.0"),
    recommended_version: None,
    ranges: &[
        CompatibilityRange {
            range: ">=0.156.0",
            status: RangeStatus::Supported,
        },
        CompatibilityRange {
            range: ">=0.149.0 <0.156.0",
            status: RangeStatus::Unsupported,
        },
        CompatibilityRange {
            range: "<0.149.0",
            status: RangeStatus::Broken,
        },
    ],
};

const CLAUDE_POLICY: ProviderCompatibilityPolicy = ProviderCompatibilityPolicy {
    driver: "claude",
    version_pattern: None,
    recommended_range: Some(">=2.1.301"),
    recommended_version: None,
    ranges: &[
        CompatibilityRange {
            range: ">=2.1.280",
            status: RangeStatus::Supported,
        },
        CompatibilityRange {
            range: ">=2.1.111 <2.1.280",
            status: RangeStatus::Graceful,
        },
        CompatibilityRange {
            range: "<2.1.111",
            status: RangeStatus::Unsupported,
        },
    ],
};

const CURSOR_POLICY: ProviderCompatibilityPolicy = ProviderCompatibilityPolicy {
    driver: "cursor",
    version_pattern: Some(r"^(\d{4}\.\d{2}\.\d{2})-[a-f0-9]+$"),
    recommended_range: Some(">=2026.05.09"),
    recommended_version: None,
    ranges: &[
        CompatibilityRange {
            range: ">=2026.05.09",
            status: RangeStatus::Supported,
        },
        CompatibilityRange {
            range: "<2026.05.09",
            status: RangeStatus::Unknown,
        },
    ],
};

const OPENCODE_POLICY: ProviderCompatibilityPolicy = ProviderCompatibilityPolicy {
    driver: "opencode",
    version_pattern: Some(r"^(\d+\.\d+\.\d+)(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$"),
    recommended_range: Some(">=2.0.18"),
    recommended_version: None,
    ranges: &[
        CompatibilityRange {
            range: ">=2.0.18",
            status: RangeStatus::Supported,
        },
        CompatibilityRange {
            range: ">=2.0.0 <2.0.18",
            status: RangeStatus::Unsupported,
        },
        CompatibilityRange {
            range: ">=1.14.19 <2.0.0",
            status: RangeStatus::Graceful,
        },
        CompatibilityRange {
            range: "<1.14.19",
            status: RangeStatus::Broken,
        },
    ],
};

const ANTIGRAVITY_POLICY: ProviderCompatibilityPolicy = ProviderCompatibilityPolicy {
    driver: "antigravity",
    version_pattern: Some(r"^(?:agy_acp_server_)?(\d+\.\d+\.\d+)(?:-[0-9A-Za-z.-]+)?$"),
    recommended_range: Some(">=1.5.22 <2"),
    recommended_version: None,
    ranges: &[
        CompatibilityRange {
            range: ">=1.5.1 <2",
            status: RangeStatus::Supported,
        },
        CompatibilityRange {
            range: "<1.5.1",
            status: RangeStatus::Broken,
        },
    ],
};

const KIRO_POLICY: ProviderCompatibilityPolicy = ProviderCompatibilityPolicy {
    driver: "kiro",
    version_pattern: None,
    recommended_range: Some(">=2.27.0"),
    recommended_version: None,
    ranges: &[CompatibilityRange {
        range: ">=2.27.0",
        status: RangeStatus::Supported,
    }],
};

const PI_POLICY: ProviderCompatibilityPolicy = ProviderCompatibilityPolicy {
    driver: "pi",
    version_pattern: None,
    recommended_range: Some(">=1.0.0"),
    recommended_version: None,
    ranges: &[
        CompatibilityRange {
            range: ">=0.84.3",
            status: RangeStatus::Supported,
        },
        CompatibilityRange {
            range: "<0.84.3",
            status: RangeStatus::Broken,
        },
    ],
};

const MUSE_POLICY: ProviderCompatibilityPolicy = ProviderCompatibilityPolicy {
    driver: "muse",
    version_pattern: Some(r"^(\d+\.\d+\.\d+)-R\d+(?:\.\d+)?$"),
    recommended_range: Some(">=1.4.2"),
    recommended_version: None,
    ranges: &[
        CompatibilityRange {
            range: ">=1.4.2",
            status: RangeStatus::Supported,
        },
        CompatibilityRange {
            range: "<1.4.2",
            status: RangeStatus::Unknown,
        },
    ],
};

const FX_POLICY: ProviderCompatibilityPolicy = ProviderCompatibilityPolicy {
    driver: "fx",
    version_pattern: None,
    recommended_range: Some(">=0.0.13"),
    recommended_version: None,
    ranges: &[
        CompatibilityRange {
            range: ">=0.0.13",
            status: RangeStatus::Supported,
        },
        CompatibilityRange {
            range: "<0.0.13",
            status: RangeStatus::Unsupported,
        },
    ],
};

/// Returns the built-in compatibility policy for `engine`, if one exists.
///
/// `acp` has no compatibility floor and intentionally returns `None`.
pub fn provider_policy(engine: &str) -> Option<&'static ProviderCompatibilityPolicy> {
    match engine {
        "codex" => Some(&CODEX_POLICY),
        "claude" | "claudeAgent" => Some(&CLAUDE_POLICY),
        "cursor" => Some(&CURSOR_POLICY),
        "opencode" => Some(&OPENCODE_POLICY),
        "antigravity" => Some(&ANTIGRAVITY_POLICY),
        "kiro" => Some(&KIRO_POLICY),
        "pi" => Some(&PI_POLICY),
        "muse" => Some(&MUSE_POLICY),
        "fx" => Some(&FX_POLICY),
        _ => None,
    }
}

/// Returns the recommended semver range for `engine`, if the policy specifies one.
pub fn recommended_range(engine: &str) -> Option<&'static str> {
    provider_policy(engine).and_then(|policy| policy.recommended_range)
}

/// Evaluates `version` against the built-in 10-provider compatibility policy
/// for `engine`.
///
/// Providers without a policy (such as `acp`) or unparseable/missing versions
/// yield `RangeStatus::Unknown` with no problem message.
pub fn evaluate_compatibility(engine: &str, version: Option<&str>) -> CompatibilityEvaluation {
    let Some(policy) = provider_policy(engine) else {
        return CompatibilityEvaluation {
            status: RangeStatus::Unknown,
            message: None,
            recommended_version: None,
            recommended_range: None,
        };
    };

    let status = version
        .and_then(|raw| extract_stable_version(policy, raw))
        .and_then(|stable| {
            policy
                .ranges
                .iter()
                .find(|entry| satisfies_semver_range(&stable, entry.range))
                .map(|entry| entry.status)
        })
        .unwrap_or(RangeStatus::Unknown);

    let recommended_version = policy.recommended_version.map(str::to_owned);
    let recommended_range = policy.recommended_range.map(str::to_owned);
    let recommendation = recommended_version
        .as_deref()
        .or(recommended_range.as_deref());
    let message = status.to_problem_status().map(|problem| {
        let base = super::message(problem);
        match recommendation {
            Some(rec) => format!("{base} Use {rec}."),
            None => base,
        }
    });

    CompatibilityEvaluation {
        status,
        message,
        recommended_version,
        recommended_range,
    }
}

fn compiled_regex(pattern: &str) -> Option<Regex> {
    static CACHE: OnceLock<RwLock<HashMap<String, Option<Regex>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    if let Ok(guard) = cache.read()
        && let Some(cached) = guard.get(pattern)
    {
        return cached.clone();
    }
    let compiled = Regex::new(pattern).ok();
    if let Ok(mut guard) = cache.write() {
        guard.insert(pattern.to_owned(), compiled.clone());
    }
    compiled
}

fn extract_stable_version(policy: &ProviderCompatibilityPolicy, raw: &str) -> Option<String> {
    let unprefixed = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
    let candidate = match policy.version_pattern.and_then(compiled_regex) {
        Some(regex) => regex
            .captures(unprefixed)
            .and_then(|caps| caps.get(1))
            .map(|m| m.as_str())
            .unwrap_or(unprefixed),
        None => unprefixed,
    };
    is_plain_triple(candidate).then(|| candidate.to_owned())
}

fn is_plain_triple(value: &str) -> bool {
    let mut parts = value.split('.');
    let Some(major) = parts.next() else {
        return false;
    };
    let Some(minor) = parts.next() else {
        return false;
    };
    let Some(patch) = parts.next() else {
        return false;
    };
    parts.next().is_none()
        && !major.is_empty()
        && !minor.is_empty()
        && !patch.is_empty()
        && major.bytes().all(|b| b.is_ascii_digit())
        && minor.bytes().all(|b| b.is_ascii_digit())
        && patch.bytes().all(|b| b.is_ascii_digit())
}

/// Evaluates whether `raw_version` satisfies a semver range expression
/// supporting `||` unions, whitespace-separated intersections, and `^`, `>=`,
/// `>`, `<=`, `<`, `=` comparators.
pub fn satisfies_semver_range(raw_version: &str, range: &str) -> bool {
    let Some(version) = parse_version_triple(raw_version) else {
        return false;
    };
    range.split("||").any(|group| {
        let tokens = tokenize_comparators(group);
        !tokens.is_empty()
            && tokens
                .iter()
                .all(|token| matches_comparator(version, token))
    })
}

fn parse_version_triple(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim();
    let stripped = trimmed.strip_prefix('v').unwrap_or(trimmed);
    let without_build = stripped.split('+').next()?;
    let main = without_build.split('-').next()?;
    let (triple, _present) = parse_partial_triple(main)?;
    Some(triple)
}

/// Parses `major[.minor][.patch]`, returning the zero-padded triple and how
/// many numeric components were explicitly present (`1`, `2`, or `3`).
fn parse_partial_triple(raw: &str) -> Option<((u64, u64, u64), u8)> {
    let mut parts = raw.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let (minor, present) = match parts.next() {
        Some(m) => (m.parse::<u64>().ok()?, 2),
        None => return Some(((major, 0, 0), 1)),
    };
    let (patch, present) = match parts.next() {
        Some(p) => (p.parse::<u64>().ok()?, 3),
        None => (0, present),
    };
    if parts.next().is_some() {
        return None;
    }
    Some(((major, minor, patch), present))
}

fn tokenize_comparators(group: &str) -> Vec<String> {
    let mut raw_tokens = group.split_whitespace().peekable();
    let mut out = Vec::new();
    while let Some(tok) = raw_tokens.next() {
        if matches!(tok, "^" | ">=" | ">" | "<=" | "<" | "=")
            && let Some(next) = raw_tokens.next()
        {
            out.push(format!("{tok}{next}"));
        } else {
            out.push(tok.to_owned());
        }
    }
    out
}

fn matches_comparator(version: (u64, u64, u64), token: &str) -> bool {
    let (op, rest) = if let Some(r) = token.strip_prefix(">=") {
        (">=", r)
    } else if let Some(r) = token.strip_prefix("<=") {
        ("<=", r)
    } else if let Some(r) = token.strip_prefix('^') {
        ("^", r)
    } else if let Some(r) = token.strip_prefix('>') {
        (">", r)
    } else if let Some(r) = token.strip_prefix('<') {
        ("<", r)
    } else if let Some(r) = token.strip_prefix('=') {
        ("=", r)
    } else {
        ("=", token)
    };
    let rest = rest.trim().strip_prefix('v').unwrap_or(rest.trim());
    let Some((target, present)) = parse_partial_triple(rest) else {
        return false;
    };
    let cmp = version.cmp(&target);
    match op {
        "^" => {
            if cmp == Ordering::Less {
                return false;
            }
            if target.0 > 0 || present == 1 {
                version.0 == target.0
            } else if target.1 > 0 || present == 2 {
                version.0 == 0 && version.1 == target.1
            } else {
                version == target
            }
        }
        ">=" => cmp != Ordering::Less,
        ">" => cmp == Ordering::Greater,
        "<=" => cmp != Ordering::Greater,
        "<" => cmp == Ordering::Less,
        "=" => cmp == Ordering::Equal,
        _ => false,
    }
}

/// Compares two Muse version strings (`X.Y.Z`, `X.Y.Z-R<n>`, or
/// `X.Y.Z-R<n>.<m>`) numerically by base version and `-R` revision so that
/// `1.4.2-R10 > 1.4.2-R2` and `1.4.2-R2.1 > 1.4.2-R2`.
pub fn compare_muse_versions(left: &str, right: &str) -> Option<Ordering> {
    let parsed_left = parse_muse_version(left)?;
    let parsed_right = parse_muse_version(right)?;
    Some(parsed_left.cmp(&parsed_right))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct MuseVersion {
    core: (u64, u64, u64),
    revision: Option<(u64, Option<u64>)>,
}

fn parse_muse_version(raw: &str) -> Option<MuseVersion> {
    let trimmed = raw.trim();
    let stripped = trimmed.strip_prefix('v').unwrap_or(trimmed);
    let (core_str, rev_str) = match stripped.split_once("-R") {
        Some((core, rev)) => (core, Some(rev)),
        None => (stripped, None),
    };
    let (core, present) = parse_partial_triple(core_str)?;
    if present != 3 {
        return None;
    }
    let revision = match rev_str {
        None => None,
        Some(rev) => {
            let mut parts = rev.split('.');
            let major_rev = parts.next()?.parse::<u64>().ok()?;
            let sub_rev = match parts.next() {
                Some(sub) => Some(sub.parse::<u64>().ok()?),
                None => None,
            };
            if parts.next().is_some() {
                return None;
            }
            Some((major_rev, sub_rev))
        }
    };
    Some(MuseVersion { core, revision })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_ranges_support_intersections_unions_and_carets() {
        assert!(satisfies_semver_range("1.5.22", ">=1.5.1 <2"));
        assert!(!satisfies_semver_range("2.0.0", ">=1.5.1 <2"));
        assert!(!satisfies_semver_range("1.5.0", ">=1.5.1 <2"));
        assert!(satisfies_semver_range("1.4.5", "=1.4.5 || =1.4.1"));
        assert!(satisfies_semver_range("1.4.1", "=1.4.5 || =1.4.1"));
        assert!(!satisfies_semver_range("1.4.2", "=1.4.5 || =1.4.1"));
        assert!(satisfies_semver_range("0.2.9", "^0.2.3"));
        assert!(!satisfies_semver_range("0.3.0", "^0.2.3"));
        assert!(satisfies_semver_range("0.0.3", "^0.0.3"));
        assert!(!satisfies_semver_range("0.0.4", "^0.0.3"));
        assert!(satisfies_semver_range("v2.27.0", ">=2.27.0"));
        assert!(!satisfies_semver_range("not-a-version", ">=0.0.1"));
    }

    #[test]
    fn muse_version_comparison_orders_revisions_numerically() {
        assert_eq!(
            compare_muse_versions("1.4.2-R10", "1.4.2-R2"),
            Some(Ordering::Greater)
        );
        assert_eq!(
            compare_muse_versions("1.4.2-R2.1", "1.4.2-R2"),
            Some(Ordering::Greater)
        );
        assert_eq!(
            compare_muse_versions("1.4.2-R2.10", "1.4.2-R2.2"),
            Some(Ordering::Greater)
        );
        assert_eq!(
            compare_muse_versions("1.4.2-R2", "1.4.2-R2"),
            Some(Ordering::Equal)
        );
        assert_eq!(
            compare_muse_versions("1.4.3-R1", "1.4.2-R99"),
            Some(Ordering::Greater)
        );
        assert_eq!(compare_muse_versions("1.4.2-R2", "invalid"), None);
        assert_eq!(compare_muse_versions("1.4-R2", "1.4.2-R2"), None);
    }

    #[test]
    fn all_policy_version_patterns_compile() {
        for engine in [
            "codex",
            "claude",
            "cursor",
            "opencode",
            "antigravity",
            "kiro",
            "pi",
            "muse",
            "fx",
        ] {
            let policy = provider_policy(engine).expect("policy must exist");
            if let Some(pattern) = policy.version_pattern {
                assert!(
                    compiled_regex(pattern).is_some(),
                    "invalid regex for {engine}: {pattern}"
                );
            }
        }
        assert!(provider_policy("acp").is_none());
    }
}

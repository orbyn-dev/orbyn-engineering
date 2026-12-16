//! The signed list of engine versions Orbyn has tested. The default ships inside
//! the binary with its detached ed25519 signature; a bad signature yields
//! `Unknown`, never a claim of support.

use std::collections::HashMap;

use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use orbyn_contracts::{CompatibilityStatus, VersionSupport};
use serde::Deserialize;

use crate::util::from_hex;

#[path = "version_ranges.rs"]
mod version_ranges;

pub use version_ranges::{
    COMPATIBILITY_MANIFEST_UPDATED_AT, CompatibilityEvaluation, CompatibilityRange,
    ProviderCompatibilityPolicy, RangeStatus, compare_muse_versions, evaluate_compatibility,
    provider_policy, recommended_range, satisfies_semver_range,
};

const MANIFEST: &[u8] = include_bytes!("tested-versions.json");
const SIGNATURE: &str = include_str!("tested-versions.sig");
const PUBLIC_KEY: &str = include_str!("tested-versions.pub");

#[derive(Debug, Deserialize)]
struct KnownProblem {
    version: String,
    status: CompatibilityStatus,
    message: Option<String>,
}

#[derive(Debug, Deserialize)]
struct EngineEntry {
    minimum: String,
    tested: Vec<String>,
    /// The version the owner pins for this engine. Without it the newest tested
    /// version is the recommendation.
    #[serde(default)]
    recommended: Option<String>,
    #[serde(default)]
    known_problems: Vec<KnownProblem>,
}

#[derive(Debug, Default, Deserialize)]
pub struct TestedManifest {
    engines: HashMap<String, EngineEntry>,
}

impl TestedManifest {
    /// The embedded manifest, or an empty one if verification fails.
    pub fn embedded() -> Self {
        let parsed = verified_parse(MANIFEST, SIGNATURE, PUBLIC_KEY);
        if parsed.is_none() {
            tracing::error!("the embedded tested-version manifest failed verification");
        }
        parsed.unwrap_or_default()
    }

    pub fn support(&self, engine: &str, version: Option<&str>) -> VersionSupport {
        let Some(version) = version else {
            return VersionSupport::Unknown;
        };
        if let Some(entry) = self.engines.get(engine) {
            let (Some(found), Some(minimum)) = (numbers(version), numbers(&entry.minimum)) else {
                return VersionSupport::Unknown;
            };
            return if found < minimum {
                VersionSupport::BelowMinimum
            } else if entry.tested.iter().any(|tested| tested == version) {
                VersionSupport::Tested
            } else {
                VersionSupport::Untested
            };
        }
        if let Some(minimum) = minimum_version(engine)
            && let (Some(found), Some(floor)) = (numbers(version), numbers(minimum))
            && found < floor
        {
            return VersionSupport::BelowMinimum;
        }
        VersionSupport::Unknown
    }

    /// The version the owner signed for this engine, or the newest tested one.
    pub fn recommended(&self, engine: &str) -> Option<String> {
        let entry = self.engines.get(engine)?;
        if let Some(pinned) = &entry.recommended {
            return Some(pinned.clone());
        }
        entry
            .tested
            .iter()
            .max_by_key(|version| numbers(version))
            .cloned()
    }

    /// Why this version is outside the manifest's support, and what to do instead.
    /// A version the manifest does not mention produces no claim at all.
    pub fn problem(&self, engine: &str, version: &str) -> Option<(CompatibilityStatus, String)> {
        let entry = self.engines.get(engine)?;
        if let Some(known) = entry
            .known_problems
            .iter()
            .find(|known| known.version == version)
        {
            let status = known.status;
            return Some((
                status,
                known.message.clone().unwrap_or_else(|| message(status)),
            ));
        }
        let (found, minimum) = (numbers(version)?, numbers(&entry.minimum)?);
        (found < minimum).then(|| {
            (
                CompatibilityStatus::Unsupported,
                message(CompatibilityStatus::Unsupported),
            )
        })
    }

    /// Evaluates `version` against the embedded 10-provider compatibility
    /// range matrix (`version_ranges`).
    pub fn evaluate(&self, engine: &str, version: Option<&str>) -> CompatibilityEvaluation {
        evaluate_compatibility(engine, version)
    }
}

/// The wording for each status, before any recommendation is appended.
pub fn message(status: CompatibilityStatus) -> String {
    match status {
        CompatibilityStatus::Broken => {
            "This engine version is known to be incompatible with this Orbyn release.".into()
        }
        CompatibilityStatus::Unsupported => {
            "This engine version is outside the supported range for this Orbyn release.".into()
        }
        CompatibilityStatus::Graceful => {
            "This engine version has limited compatibility with this Orbyn release.".into()
        }
    }
}

fn verified_parse(manifest: &[u8], signature: &str, key: &str) -> Option<TestedManifest> {
    let key: [u8; 32] = from_hex(key.trim())?.try_into().ok()?;
    let signature: [u8; 64] = from_hex(signature.trim())?.try_into().ok()?;
    VerifyingKey::from_bytes(&key)
        .ok()?
        .verify(manifest, &Signature::from_bytes(&signature))
        .ok()?;
    serde_json::from_slice(manifest).ok()
}

/// Unsigned minimum version floors for engines not yet listed in the signed
/// manifest. These only detect `BelowMinimum`; they never claim `Tested` or
/// `Untested` and never produce a signed compatibility notice.
pub fn minimum_version(engine: &str) -> Option<&'static str> {
    match engine {
        "opencode" => Some("1.14.19"),
        "kiro" => Some("2.27.0"),
        "fx" => Some("0.0.13"),
        "antigravity" => Some("1.5.1"),
        "pi" => Some("0.84.3"),
        _ => None,
    }
}

/// True when `latest` is a newer version than `current`.
pub fn is_newer(latest: &str, current: &str) -> bool {
    if latest.contains("-R")
        && current.contains("-R")
        && let Some(ord) = compare_muse_versions(latest, current)
    {
        return ord.is_gt();
    }
    matches!((numbers(latest), numbers(current)), (Some(l), Some(c)) if l > c)
}

/// A comparable version. Pre-release suffixes sort as their release.
fn numbers(version: &str) -> Option<Vec<u64>> {
    let trimmed = version.trim();
    let candidate = if trimmed.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        std::borrow::Cow::Borrowed(trimmed)
    } else {
        std::borrow::Cow::Owned(crate::agents::engines::probe::parse_version(trimmed)?)
    };
    let core = candidate.split(['-', '+']).next()?;
    let mut parts: Vec<u64> = core
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    parts.resize(3, 0);
    Some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_manifest_verifies_and_grades_versions() {
        let manifest = TestedManifest::embedded();
        assert_eq!(
            manifest.support("codex", Some("0.166.0")),
            VersionSupport::Tested
        );
        assert_eq!(
            manifest.support("claude", Some("2.1.150")),
            VersionSupport::Tested
        );
        assert_eq!(
            manifest.support("claude", Some("2.2.0")),
            VersionSupport::Untested
        );
        assert_eq!(
            manifest.support("codex", Some("0.9.0")),
            VersionSupport::BelowMinimum
        );
        assert_eq!(manifest.support("codex", None), VersionSupport::Unknown);
        assert_eq!(
            manifest.support("other", Some("1.0")),
            VersionSupport::Unknown
        );
    }

    #[test]
    fn a_changed_manifest_is_rejected() {
        let mut changed = MANIFEST.to_vec();
        changed[20] ^= 1;
        assert!(verified_parse(&changed, SIGNATURE, PUBLIC_KEY).is_none());
        assert!(verified_parse(MANIFEST, SIGNATURE, PUBLIC_KEY).is_some());
    }

    #[test]
    fn a_different_valid_key_cannot_verify_the_embedded_signature() {
        let other = ed25519_dalek::SigningKey::from_bytes(&[7; 32]).verifying_key();
        let key = crate::util::hex(&other.to_bytes());
        assert!(verified_parse(MANIFEST, SIGNATURE, &key).is_none());
    }

    #[test]
    fn malformed_signature_and_key_encodings_are_rejected() {
        for signature in ["", "zz", &"00".repeat(63), &"00".repeat(65)] {
            assert!(verified_parse(MANIFEST, signature, PUBLIC_KEY).is_none());
        }
        for key in ["", "zz", &"00".repeat(31), &"00".repeat(33)] {
            assert!(verified_parse(MANIFEST, SIGNATURE, key).is_none());
        }
    }

    #[test]
    fn tampered_and_noncanonical_signatures_are_rejected() {
        let mut signature = from_hex(SIGNATURE.trim()).unwrap();
        signature[0] ^= 1;
        assert!(verified_parse(MANIFEST, &crate::util::hex(&signature), PUBLIC_KEY).is_none());

        let mut signature = from_hex(SIGNATURE.trim()).unwrap();
        // The scalar half must be smaller than the Ed25519 subgroup order.
        signature[32..].fill(0xff);
        assert!(verified_parse(MANIFEST, &crate::util::hex(&signature), PUBLIC_KEY).is_none());
    }

    #[test]
    fn numeric_comparison_is_not_lexical() {
        assert!(numbers("0.166.0") > numbers("0.20.0"));
    }

    #[test]
    fn the_recommendation_is_the_signed_pin_or_the_newest_tested() {
        let manifest = TestedManifest::embedded();
        // Nothing is pinned in the signed manifest, so the newest tested version wins.
        assert_eq!(manifest.recommended("codex").as_deref(), Some("0.166.0"));
        assert_eq!(manifest.recommended("claude").as_deref(), Some("2.1.150"));
        assert_eq!(manifest.recommended("other"), None);
        let pinned: TestedManifest = serde_json::from_str(
            r#"{"engines":{"codex":{"minimum":"0.166.0","tested":["0.166.0","0.170.0"],"recommended":"0.166.0"}}}"#,
        )
        .unwrap();
        assert_eq!(pinned.recommended("codex").as_deref(), Some("0.166.0"));
    }

    #[test]
    fn only_the_signed_manifest_can_raise_a_problem() {
        let manifest = TestedManifest::embedded();
        let (status, text) = manifest.problem("codex", "0.160.0").unwrap();
        assert_eq!(status, CompatibilityStatus::Unsupported);
        assert!(text.contains("outside the supported range"));
        assert!(manifest.problem("codex", "0.166.0").is_none());
        // An untested version above the minimum is not a known problem.
        assert!(manifest.problem("claude", "2.1.318").is_none());
        assert!(manifest.problem("other", "1.0.0").is_none());
        assert!(manifest.problem("codex", "not-a-version").is_none());

        let signed: TestedManifest = serde_json::from_str(
            r#"{"engines":{"codex":{"minimum":"0.166.0","tested":["0.166.0"],
                "known_problems":[{"version":"0.165.0","status":"broken"},
                                  {"version":"0.164.0","status":"graceful","message":"Turn limits are wrong."}]}}}"#,
        )
        .unwrap();
        let (status, text) = signed.problem("codex", "0.165.0").unwrap();
        assert_eq!(status, CompatibilityStatus::Broken);
        assert!(text.contains("known to be incompatible"));
        let (status, text) = signed.problem("codex", "0.164.0").unwrap();
        assert_eq!(status, CompatibilityStatus::Graceful);
        assert_eq!(text, "Turn limits are wrong.");
    }

    #[test]
    fn prefixed_versions_parse_numerically() {
        assert_eq!(numbers("v2.27.0"), Some(vec![2, 27, 0]));
        assert_eq!(numbers("1.4.6-R"), Some(vec![1, 4, 6]));
        assert_eq!(numbers("agy_acp_server_1.5.1"), Some(vec![1, 5, 1]));
        assert!(numbers("v2.27.0") > numbers("v2.26.9"));
        assert_eq!(numbers("not-a-version"), None);
    }

    #[test]
    fn unsigned_minimums_flag_below_minimum_without_claiming_tested() {
        let manifest = TestedManifest::embedded();
        assert_eq!(minimum_version("opencode"), Some("1.14.19"));
        assert_eq!(minimum_version("kiro"), Some("2.27.0"));
        assert_eq!(minimum_version("fx"), Some("0.0.13"));
        assert_eq!(minimum_version("antigravity"), Some("1.5.1"));
        assert_eq!(minimum_version("pi"), Some("0.84.3"));
        assert_eq!(minimum_version("unknown"), None);

        assert_eq!(
            manifest.support("opencode", Some("1.14.18")),
            VersionSupport::BelowMinimum
        );
        assert_eq!(
            manifest.support("opencode", Some("1.14.19")),
            VersionSupport::Unknown
        );
        assert_eq!(
            manifest.support("kiro", Some("v2.26.0")),
            VersionSupport::BelowMinimum
        );
        assert_eq!(
            manifest.support("kiro", Some("v2.27.0")),
            VersionSupport::Unknown
        );
        assert_eq!(
            manifest.support("fx", Some("0.0.12")),
            VersionSupport::BelowMinimum
        );
        assert_eq!(
            manifest.support("fx", Some("0.0.18")),
            VersionSupport::Unknown
        );
        assert_eq!(
            manifest.support("antigravity", Some("1.5.0")),
            VersionSupport::BelowMinimum
        );
        assert_eq!(
            manifest.support("antigravity", Some("1.5.1")),
            VersionSupport::Unknown
        );
        assert_eq!(
            manifest.support("pi", Some("0.84.2")),
            VersionSupport::BelowMinimum
        );
        assert_eq!(
            manifest.support("pi", Some("0.84.3")),
            VersionSupport::Unknown
        );
        // Unsigned floors never raise a signed compatibility problem.
        assert!(manifest.problem("fx", "0.0.12").is_none());
        assert!(manifest.problem("kiro", "2.26.0").is_none());
    }

    #[test]
    fn ten_provider_compatibility_matrix_matches_manifest() {
        let manifest = TestedManifest::embedded();

        // 1. codex
        assert_eq!(recommended_range("codex"), Some(">=0.159.0"));
        assert_eq!(
            manifest.evaluate("codex", Some("0.159.0")).status,
            RangeStatus::Supported
        );
        assert_eq!(
            manifest.evaluate("codex", Some("0.156.0")).status,
            RangeStatus::Supported
        );
        let codex_unsup = manifest.evaluate("codex", Some("0.155.9"));
        assert_eq!(codex_unsup.status, RangeStatus::Unsupported);
        assert_eq!(
            codex_unsup.problem().map(|(s, _)| s),
            Some(CompatibilityStatus::Unsupported)
        );
        assert!(
            codex_unsup
                .message
                .as_deref()
                .is_some_and(|m| m.contains(">=0.159.0"))
        );
        assert_eq!(
            manifest.evaluate("codex", Some("0.148.9")).status,
            RangeStatus::Broken
        );
        // Without a versionPattern, prereleases stay unknown.
        assert_eq!(
            manifest.evaluate("codex", Some("0.160.0-alpha.1")).status,
            RangeStatus::Unknown
        );

        // 2. claude (and claudeAgent alias)
        assert_eq!(recommended_range("claude"), Some(">=2.1.301"));
        assert_eq!(
            manifest.evaluate("claude", Some("2.1.280")).status,
            RangeStatus::Supported
        );
        assert_eq!(
            manifest.evaluate("claudeAgent", Some("2.1.150")).status,
            RangeStatus::Graceful
        );
        assert_eq!(
            manifest.evaluate("claude", Some("2.1.110")).status,
            RangeStatus::Unsupported
        );

        // 3. cursor (regex versionPattern)
        assert_eq!(recommended_range("cursor"), Some(">=2026.05.09"));
        assert_eq!(
            manifest
                .evaluate("cursor", Some("2026.05.09-abc1234"))
                .status,
            RangeStatus::Supported
        );
        assert_eq!(
            manifest
                .evaluate("cursor", Some("2026.05.08-abc1234"))
                .status,
            RangeStatus::Unknown
        );
        assert_eq!(
            manifest
                .evaluate("cursor", Some("2026.05.09-nothex!"))
                .status,
            RangeStatus::Unknown
        );

        // 4. opencode (regex versionPattern + 4 bands)
        assert_eq!(recommended_range("opencode"), Some(">=2.0.18"));
        assert_eq!(
            manifest.evaluate("opencode", Some("2.0.18")).status,
            RangeStatus::Supported
        );
        assert_eq!(
            manifest
                .evaluate("opencode", Some("2.0.18-beta.1+build.9"))
                .status,
            RangeStatus::Supported
        );
        assert_eq!(
            manifest.evaluate("opencode", Some("2.0.10")).status,
            RangeStatus::Unsupported
        );
        assert_eq!(
            manifest.evaluate("opencode", Some("1.14.19")).status,
            RangeStatus::Graceful
        );
        assert_eq!(
            manifest.evaluate("opencode", Some("1.14.18")).status,
            RangeStatus::Broken
        );

        // 5. antigravity (regex versionPattern with agy_acp_server_ prefix)
        assert_eq!(recommended_range("antigravity"), Some(">=1.5.22 <2"));
        assert_eq!(
            manifest
                .evaluate("antigravity", Some("agy_acp_server_1.5.22"))
                .status,
            RangeStatus::Supported
        );
        assert_eq!(
            manifest
                .evaluate("antigravity", Some("agy_acp_server_1.5.0"))
                .status,
            RangeStatus::Broken
        );
        assert_eq!(
            manifest
                .evaluate("antigravity", Some("agy_acp_server_2.0.0"))
                .status,
            RangeStatus::Unknown
        );

        // 6. kiro
        assert_eq!(recommended_range("kiro"), Some(">=2.27.0"));
        assert_eq!(
            manifest.evaluate("kiro", Some("v2.27.0")).status,
            RangeStatus::Supported
        );
        assert_eq!(
            manifest.evaluate("kiro", Some("2.26.9")).status,
            RangeStatus::Unknown
        );

        // 7. pi
        assert_eq!(recommended_range("pi"), Some(">=1.0.0"));
        assert_eq!(
            manifest.evaluate("pi", Some("0.84.3")).status,
            RangeStatus::Supported
        );
        assert_eq!(
            manifest.evaluate("pi", Some("0.84.2")).status,
            RangeStatus::Broken
        );

        // 8. muse (regex versionPattern + -R revision ordering)
        assert_eq!(recommended_range("muse"), Some(">=1.4.2"));
        assert_eq!(
            manifest.evaluate("muse", Some("1.4.2-R2")).status,
            RangeStatus::Supported
        );
        assert_eq!(
            manifest.evaluate("muse", Some("1.4.2-R10")).status,
            RangeStatus::Supported
        );
        assert_eq!(
            manifest.evaluate("muse", Some("1.4.1-R9")).status,
            RangeStatus::Unknown
        );
        assert!(is_newer("1.4.2-R10", "1.4.2-R2"));
        assert!(is_newer("1.4.2-R2.1", "1.4.2-R2"));
        assert!(!is_newer("1.4.2-R2", "1.4.2-R10"));

        // 9. fx
        assert_eq!(recommended_range("fx"), Some(">=0.0.13"));
        assert_eq!(
            manifest.evaluate("fx", Some("0.0.13")).status,
            RangeStatus::Supported
        );
        assert_eq!(
            manifest.evaluate("fx", Some("0.0.12")).status,
            RangeStatus::Unsupported
        );

        // 10. acp (no compatibility floor)
        assert_eq!(recommended_range("acp"), None);
        let acp = manifest.evaluate("acp", Some("0.1.0"));
        assert_eq!(acp.status, RangeStatus::Unknown);
        assert!(acp.problem().is_none());
        assert!(acp.message.is_none());
    }
}

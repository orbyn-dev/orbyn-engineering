//! Non-secret credential fingerprinting for limit pooling and last-good retention.
//! Reads only local credential files in-process to compute SHA-256 digests and
//! never logs, stores, or returns raw tokens, emails, or file contents.

#[cfg(test)]
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[cfg(test)]
use orbyn_contracts::EngineLimits;
use serde_json::Value;

use crate::util::{account_home, home_dir, sha256_hex};

/// Returns `Some("<family>:fp:<hex>")` only when `raw` is already in valid `<family>:fp:<hex>` form.
pub(crate) fn validated_fingerprint(family: &str, raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let (prefix, hex) = trimmed.split_once(":fp:")?;
    if prefix != family || hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!("{family}:fp:{}", hex.to_ascii_lowercase()))
}

/// Preserves an existing `<family>:fp:<hex>` string or SHA-256 hashes a non-empty raw value.
pub(crate) fn normalize_fingerprint(family: &str, raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    validated_fingerprint(family, trimmed)
        .or_else(|| Some(format!("{family}:fp:{}", sha256_hex(trimmed.as_bytes()))))
}

fn hash_credential_file(family: &str, path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let trimmed = bytes.trim_ascii();
    if trimmed.is_empty() {
        return None;
    }
    Some(format!("{family}:fp:{}", sha256_hex(trimmed)))
}

fn shared_codex_home() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("CODEX_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(home));
    }
    account_home()
        .or_else(home_dir)
        .map(|home| home.join(".codex"))
}

fn cursor_auth_candidates(
    engine_id: &str,
    data_dir: &Path,
    cursor_auth_dir: Option<&Path>,
) -> Vec<PathBuf> {
    let instance_key = if engine_id == "cursor" {
        "default"
    } else {
        engine_id
    };
    let mut paths = Vec::new();
    if let Some(dir) = cursor_auth_dir {
        paths.push(dir.join("instances").join(instance_key).join("auth.json"));
        if engine_id == "cursor" {
            paths.push(dir.join("auth.json"));
        }
        return paths;
    }
    paths.push(
        data_dir
            .join("cursor-auth")
            .join("instances")
            .join(instance_key)
            .join("auth.json"),
    );
    if let Some(env_dir) = std::env::var_os("ORBYN_CURSOR_AUTH_DIR").filter(|v| !v.is_empty()) {
        paths.push(
            PathBuf::from(env_dir)
                .join("instances")
                .join(instance_key)
                .join("auth.json"),
        );
    }
    if let Some(home) = home_dir() {
        paths.push(
            home.join(".cursor")
                .join("sdk")
                .join("orbyn")
                .join("instances")
                .join(instance_key)
                .join("auth.json"),
        );
    }
    paths
}

/// Resolves a non-secret `<family>:fp:<sha256>` fingerprint for an engine without exposing secrets.
pub(super) fn resolve_engine_fingerprint(
    family: &str,
    engine_id: &str,
    report: Option<&Value>,
    data_dir: &Path,
    codex_shadow_home: Option<&Path>,
    cursor_auth_dir: Option<&Path>,
    instance_config_dir: Option<&Path>,
) -> Option<String> {
    if let Some(fp) = report
        .and_then(|value| {
            value
                .get("credential_fingerprint")
                .or_else(|| value.get("credentialFingerprint"))
        })
        .and_then(Value::as_str)
        .and_then(|raw| normalize_fingerprint(family, raw))
    {
        return Some(fp);
    }

    match family {
        "codex" => {
            let auth_path = if engine_id != "codex" {
                codex_shadow_home
                    .map(|dir| dir.join("auth.json"))
                    .unwrap_or_else(|| {
                        data_dir
                            .join("codex-homes")
                            .join(engine_id)
                            .join("auth.json")
                    })
            } else if let Some(dir) = codex_shadow_home {
                dir.join("auth.json")
            } else {
                shared_codex_home()?.join("auth.json")
            };
            hash_credential_file("codex", &auth_path)
        }
        "claude" => {
            let dir = crate::agents::driver::claude::account::env::effective_config_dir(
                instance_config_dir,
            )?;
            hash_credential_file("claude", &dir.join(".credentials.json"))
        }
        "cursor" => cursor_auth_candidates(engine_id, data_dir, cursor_auth_dir)
            .into_iter()
            .find_map(|path| hash_credential_file("cursor", &path)),
        "antigravity" => super::antigravity::limits::current_fingerprint(engine_id, data_dir),
        _ => None,
    }
}

/// Returns `true` when at least two engines in `engines` share a non-empty `credential_fingerprint`.
#[cfg(test)]
pub(super) fn has_shared_fingerprint_data(engines: &[EngineLimits]) -> bool {
    let mut seen = HashSet::new();
    for engine in engines {
        if let Some(fp) = engine
            .credential_fingerprint
            .as_deref()
            .map(str::trim)
            .filter(|fp| !fp.is_empty())
            && !seen.insert(fp)
        {
            return true;
        }
    }
    false
}

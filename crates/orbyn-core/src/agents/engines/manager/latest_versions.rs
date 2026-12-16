//! Shared in-memory TTL cache for provider latest-version lookups.
//!
//! Matches upstream `t3code`'s `ProviderLatestVersions`:
//! - Found versions cache for 1 hour (`FOUND_TTL`).
//! - Missing / failed lookups cache for 1 minute (`MISSING_TTL`).
//! - Concurrent in-flight lookups for the same key deduplicate onto one fetch.
//! - `last_known` survives expiry and invalidation so transient network errors
//!   can fall back to the last known version without UI flicker.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::watch;
use tokio::time::Instant;

use super::super::maintenance::LatestVersionSource;

pub const FOUND_TTL: Duration = Duration::from_secs(3600);
pub const MISSING_TTL: Duration = Duration::from_secs(60);
pub const LATEST_TIMEOUT: Duration = Duration::from_secs(4);

const CLAUDE_RELEASES_BASE: &str = "https://downloads.claude.ai/claude-code-releases";
const FX_LATEST_RELEASE_URL: &str = "https://releases.fx.sh/latest.txt";
const MUSE_CHANNELS_BASE: &str = "https://api.meta.ai/muse-code/channels";

static GLOBAL_LATEST_VERSIONS: LazyLock<ProviderLatestVersions> =
    LazyLock::new(ProviderLatestVersions::new);

/// Controls cache bypass and stale fallback behavior for a lookup.
#[derive(Clone, Copy, Debug, Default)]
pub struct LookupOptions {
    /// Bypass any non-expired cache entry and start a fresh lookup.
    pub fresh: bool,
    /// When the lookup yields `None`, fall back to `last_known` if present.
    pub fallback_to_stale: bool,
}

enum CacheEntry {
    Resolved {
        version: Option<String>,
        expires_at: Instant,
    },
    InFlight {
        rx: watch::Receiver<Option<Option<String>>>,
        token: u64,
    },
}

#[derive(Default)]
struct CacheState {
    entries: HashMap<String, CacheEntry>,
    last_known: HashMap<String, String>,
    next_token: u64,
}

/// Thread-safe, deduplicating TTL cache for provider latest versions.
#[derive(Default)]
pub struct ProviderLatestVersions {
    state: Mutex<CacheState>,
}

impl ProviderLatestVersions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn global() -> &'static Self {
        &GLOBAL_LATEST_VERSIONS
    }

    /// Returns the cached version for `key`, deduplicating concurrent in-flight
    /// lookups and caching found versions for 1h / missing lookups for 1m.
    pub async fn get_or_fetch<F, Fut>(
        &self,
        key: &str,
        options: LookupOptions,
        fetch: F,
    ) -> Option<String>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Option<String>>,
    {
        enum Action {
            Hit(Option<String>),
            Wait(watch::Receiver<Option<Option<String>>>),
            Run {
                token: u64,
                tx: watch::Sender<Option<Option<String>>>,
            },
        }

        let now = Instant::now();
        let action = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if !options.fresh {
                match state.entries.get(key) {
                    Some(CacheEntry::Resolved {
                        version,
                        expires_at,
                    }) if *expires_at > now => Action::Hit(version.clone()),
                    Some(CacheEntry::InFlight { rx, .. }) => Action::Wait(rx.clone()),
                    _ => {
                        let token = state.next_token;
                        state.next_token = state.next_token.wrapping_add(1);
                        let (tx, rx) = watch::channel(None);
                        state
                            .entries
                            .insert(key.to_owned(), CacheEntry::InFlight { rx, token });
                        Action::Run { token, tx }
                    }
                }
            } else {
                let token = state.next_token;
                state.next_token = state.next_token.wrapping_add(1);
                let (tx, rx) = watch::channel(None);
                state
                    .entries
                    .insert(key.to_owned(), CacheEntry::InFlight { rx, token });
                Action::Run { token, tx }
            }
        };

        let resolved = match action {
            Action::Hit(version) => version,
            Action::Wait(mut rx) => match rx.wait_for(|value| value.is_some()).await {
                Ok(value) => value.clone().flatten(),
                Err(_) => None,
            },
            Action::Run { token, tx } => {
                struct InFlightGuard<'a> {
                    cache: &'a ProviderLatestVersions,
                    key: String,
                    token: u64,
                    settled: bool,
                }
                impl Drop for InFlightGuard<'_> {
                    fn drop(&mut self) {
                        if !self.settled {
                            let mut state = self
                                .cache
                                .state
                                .lock()
                                .unwrap_or_else(|poison| poison.into_inner());
                            if matches!(
                                state.entries.get(&self.key),
                                Some(CacheEntry::InFlight { token, .. }) if *token == self.token
                            ) {
                                state.entries.remove(&self.key);
                            }
                        }
                    }
                }

                let mut guard = InFlightGuard {
                    cache: self,
                    key: key.to_owned(),
                    token,
                    settled: false,
                };
                let version = fetch().await;
                let ttl = if version.is_some() {
                    FOUND_TTL
                } else {
                    MISSING_TTL
                };
                let expires_at = Instant::now() + ttl;
                {
                    let mut state = self
                        .state
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner());
                    if matches!(
                        state.entries.get(key),
                        Some(CacheEntry::InFlight { token: current, .. }) if *current == token
                    ) {
                        state.entries.insert(
                            key.to_owned(),
                            CacheEntry::Resolved {
                                version: version.clone(),
                                expires_at,
                            },
                        );
                        if let Some(ref found) = version {
                            state.last_known.insert(key.to_owned(), found.clone());
                        }
                    }
                }
                guard.settled = true;
                let _ = tx.send(Some(version.clone()));
                version
            }
        };

        if resolved.is_some() || !options.fallback_to_stale {
            return resolved;
        }
        self.last_known(key)
    }

    /// Returns the last non-`None` version observed for `key`, even after expiry or invalidation.
    pub fn last_known(&self, key: &str) -> Option<String> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .last_known
            .get(key)
            .cloned()
    }

    /// Drops the active cache entry for `key` while keeping `last_known`.
    #[allow(dead_code)]
    pub fn invalidate(&self, key: &str) {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .entries
            .remove(key);
    }

    /// Drops all active cache entries while keeping `last_known`.
    pub fn clear(&self) {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .entries
            .clear();
    }

    /// Fetches and caches the latest version for a `LatestVersionSource`.
    pub async fn fetch_latest(
        &self,
        http: &reqwest::Client,
        source: &LatestVersionSource,
        options: LookupOptions,
    ) -> Option<String> {
        let key = cache_key_for(source)?;
        self.get_or_fetch(&key, options, || fetch_uncached(http, source))
            .await
    }
}

pub fn cache_key_for(source: &LatestVersionSource) -> Option<String> {
    match source {
        LatestVersionSource::Npm(pkg) => Some(format!("npm:{pkg}")),
        LatestVersionSource::ClaudeChannel(channel) => {
            Some(format!("claude:{CLAUDE_RELEASES_BASE}/{channel}"))
        }
        LatestVersionSource::FxReleases => Some(format!("fx:{FX_LATEST_RELEASE_URL}")),
        LatestVersionSource::MuseChannel(channel) => {
            matches!(channel.as_str(), "muse-stable" | "muse-canary")
                .then(|| format!("muse:{MUSE_CHANNELS_BASE}/{channel}"))
        }
    }
}

async fn fetch_uncached(http: &reqwest::Client, source: &LatestVersionSource) -> Option<String> {
    match source {
        LatestVersionSource::Npm(package) => {
            let url = format!(
                "https://registry.npmjs.org/{}/latest",
                package.replace('/', "%2f")
            );
            let resp = http.get(url).timeout(LATEST_TIMEOUT).send().await.ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let body: Value = resp.json().await.ok()?;
            body.get("version")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        }
        LatestVersionSource::ClaudeChannel(channel) => {
            let url = format!("{CLAUDE_RELEASES_BASE}/{channel}");
            let resp = http.get(url).timeout(LATEST_TIMEOUT).send().await.ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let text = resp.text().await.ok()?;
            parse_claude_native_version(&text)
        }
        LatestVersionSource::FxReleases => {
            let resp = http
                .get(FX_LATEST_RELEASE_URL)
                .timeout(LATEST_TIMEOUT)
                .send()
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let text = resp.text().await.ok()?;
            parse_fx_latest_version(&text)
        }
        LatestVersionSource::MuseChannel(channel) => {
            if !matches!(channel.as_str(), "muse-stable" | "muse-canary") {
                return None;
            }
            let url = format!("{MUSE_CHANNELS_BASE}/{channel}");
            let resp = http.get(url).timeout(LATEST_TIMEOUT).send().await.ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let body: Value = resp.json().await.ok()?;
            parse_muse_channel_version(&body)
        }
    }
}

fn is_plain_semver(s: &str) -> bool {
    let mut parts = s.split('.');
    matches!(
        (parts.next(), parts.next(), parts.next(), parts.next()),
        (Some(a), Some(b), Some(c), None)
            if !a.is_empty()
                && !b.is_empty()
                && !c.is_empty()
                && a.bytes().all(|x| x.is_ascii_digit())
                && b.bytes().all(|x| x.is_ascii_digit())
                && c.bytes().all(|x| x.is_ascii_digit())
    )
}

/// Parses Claude native channel text (`^\d+\.\d+\.\d+$`).
pub fn parse_claude_native_version(body: &str) -> Option<String> {
    let trimmed = body.trim();
    is_plain_semver(trimmed).then(|| trimmed.to_owned())
}

/// Parses `https://releases.fx.sh/latest.txt` (`^v?(\d+\.\d+\.\d+)$`).
pub fn parse_fx_latest_version(body: &str) -> Option<String> {
    let trimmed = body.trim();
    let stripped = trimmed.strip_prefix('v').unwrap_or(trimmed);
    is_plain_semver(stripped).then(|| stripped.to_owned())
}

/// Parses Muse channel JSON `{ "version": "<major>.<minor>.<patch>-R<rev>[.<subrev>]" }`.
pub fn parse_muse_channel_version(body: &Value) -> Option<String> {
    let raw = body.get("version")?.as_str()?.trim();
    let (semver, rev) = raw.split_once("-R")?;
    if !is_plain_semver(semver) || rev.is_empty() {
        return None;
    }
    let valid_rev = match rev.split_once('.') {
        Some((a, b)) => {
            !a.is_empty()
                && !b.is_empty()
                && a.bytes().all(|x| x.is_ascii_digit())
                && b.bytes().all(|x| x.is_ascii_digit())
        }
        None => rev.bytes().all(|x| x.is_ascii_digit()),
    };
    valid_rev.then(|| raw.to_owned())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::json;
    use tokio::sync::Notify;

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn found_ttl_is_one_hour_and_missing_ttl_is_one_minute() {
        let cache = ProviderLatestVersions::new();
        let calls = Arc::new(AtomicUsize::new(0));

        // Found value caches for 1 hour.
        let c1 = calls.clone();
        let v1 = cache
            .get_or_fetch("npm:pkg", LookupOptions::default(), move || async move {
                c1.fetch_add(1, Ordering::SeqCst);
                Some("1.0.0".into())
            })
            .await;
        assert_eq!(v1.as_deref(), Some("1.0.0"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Advance 59m59s: still cached.
        tokio::time::advance(FOUND_TTL - Duration::from_secs(1)).await;
        let c2 = calls.clone();
        let v2 = cache
            .get_or_fetch("npm:pkg", LookupOptions::default(), move || async move {
                c2.fetch_add(1, Ordering::SeqCst);
                Some("2.0.0".into())
            })
            .await;
        assert_eq!(v2.as_deref(), Some("1.0.0"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Advance past 1 hour: re-fetches.
        tokio::time::advance(Duration::from_secs(2)).await;
        let c3 = calls.clone();
        let v3 = cache
            .get_or_fetch("npm:pkg", LookupOptions::default(), move || async move {
                c3.fetch_add(1, Ordering::SeqCst);
                Some("2.0.0".into())
            })
            .await;
        assert_eq!(v3.as_deref(), Some("2.0.0"));
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        // Missing value caches for 1 minute.
        let missing_calls = Arc::new(AtomicUsize::new(0));
        let m1 = missing_calls.clone();
        assert_eq!(
            cache
                .get_or_fetch("npm:miss", LookupOptions::default(), move || async move {
                    m1.fetch_add(1, Ordering::SeqCst);
                    None
                })
                .await,
            None
        );
        tokio::time::advance(MISSING_TTL - Duration::from_secs(1)).await;
        let m2 = missing_calls.clone();
        assert_eq!(
            cache
                .get_or_fetch("npm:miss", LookupOptions::default(), move || async move {
                    m2.fetch_add(1, Ordering::SeqCst);
                    Some("0.1.0".into())
                })
                .await,
            None
        );
        assert_eq!(missing_calls.load(Ordering::SeqCst), 1);

        tokio::time::advance(Duration::from_secs(2)).await;
        let m3 = missing_calls.clone();
        assert_eq!(
            cache
                .get_or_fetch("npm:miss", LookupOptions::default(), move || async move {
                    m3.fetch_add(1, Ordering::SeqCst);
                    Some("0.1.0".into())
                })
                .await
                .as_deref(),
            Some("0.1.0")
        );
        assert_eq!(missing_calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn stale_last_known_survives_expiry_and_invalidation() {
        let cache = ProviderLatestVersions::new();
        let v = cache
            .get_or_fetch("fx:latest", LookupOptions::default(), || async {
                Some("0.2.0".into())
            })
            .await;
        assert_eq!(v.as_deref(), Some("0.2.0"));

        // Explicit invalidate clears entry, preserves last_known.
        cache.invalidate("fx:latest");
        assert_eq!(cache.last_known("fx:latest").as_deref(), Some("0.2.0"));

        // Transient failure falls back to stale last_known when requested.
        let fallback = cache
            .get_or_fetch(
                "fx:latest",
                LookupOptions {
                    fresh: false,
                    fallback_to_stale: true,
                },
                || async { None },
            )
            .await;
        assert_eq!(fallback.as_deref(), Some("0.2.0"));

        // Without fallback_to_stale, returns None.
        cache.clear();
        assert_eq!(cache.last_known("fx:latest").as_deref(), Some("0.2.0"));
        let strict = cache
            .get_or_fetch(
                "fx:latest",
                LookupOptions {
                    fresh: false,
                    fallback_to_stale: false,
                },
                || async { None },
            )
            .await;
        assert_eq!(strict, None);
    }

    #[tokio::test]
    async fn concurrent_in_flight_lookups_deduplicate() {
        let cache = Arc::new(ProviderLatestVersions::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Notify::new());

        let c1 = cache.clone();
        let calls1 = calls.clone();
        let g1 = gate.clone();
        let first = tokio::spawn(async move {
            c1.get_or_fetch("npm:shared", LookupOptions::default(), move || async move {
                calls1.fetch_add(1, Ordering::SeqCst);
                g1.notified().await;
                Some("3.4.5".into())
            })
            .await
        });

        tokio::task::yield_now().await;

        let c2 = cache.clone();
        let calls2 = calls.clone();
        let second = tokio::spawn(async move {
            c2.get_or_fetch("npm:shared", LookupOptions::default(), move || async move {
                calls2.fetch_add(1, Ordering::SeqCst);
                Some("9.9.9".into())
            })
            .await
        });

        tokio::task::yield_now().await;
        gate.notify_waiters();

        let (r1, r2) = tokio::join!(first, second);
        assert_eq!(r1.unwrap().as_deref(), Some("3.4.5"));
        assert_eq!(r2.unwrap().as_deref(), Some("3.4.5"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn parses_claude_fx_and_muse_versions() {
        assert_eq!(
            parse_claude_native_version("  2.1.42\n").as_deref(),
            Some("2.1.42")
        );
        assert_eq!(parse_claude_native_version("v2.1.42"), None);

        assert_eq!(
            parse_fx_latest_version("v0.0.21\n").as_deref(),
            Some("0.0.21")
        );
        assert_eq!(parse_fx_latest_version("0.0.21").as_deref(), Some("0.0.21"));
        assert_eq!(parse_fx_latest_version("not-a-version"), None);

        assert_eq!(
            parse_muse_channel_version(&json!({"version": "1.2.3-R45.6"})).as_deref(),
            Some("1.2.3-R45.6")
        );
        assert_eq!(
            parse_muse_channel_version(&json!({"version": "1.2.3-R7"})).as_deref(),
            Some("1.2.3-R7")
        );
        assert_eq!(
            parse_muse_channel_version(&json!({"version": "1.2.3"})),
            None
        );
    }
}

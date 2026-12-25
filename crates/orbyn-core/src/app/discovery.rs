//! Short-lived, per-Core discovery reads. Trust boundaries and project identities
//! are part of the key. Never hold a mutex while walking a checkout.
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use crate::util::swr::Swr;
use orbyn_contracts::{PluginDescriptor, Suggestions};

type Stamps = Vec<(PathBuf, Option<SystemTime>)>;
type SkillList = Vec<(String, String)>;

pub(crate) struct Discovery {
    pub plugins: Recent<Stamps, Vec<PluginDescriptor>>,
    pub skills: Recent<(String, PathBuf, bool, Stamps), SkillList>,
    pub suggestions: Swr<Suggestions>,
}

impl Default for Discovery {
    fn default() -> Self {
        Self {
            plugins: Recent::default(),
            skills: Recent::default(),
            suggestions: Swr::new(Duration::from_secs(30), Duration::from_secs(60), 8),
        }
    }
}

pub(crate) fn stamps(paths: impl IntoIterator<Item = PathBuf>) -> Stamps {
    paths
        .into_iter()
        .map(|p| {
            let time = p.metadata().and_then(|m| m.modified()).ok();
            (p, time)
        })
        .collect()
}

pub(crate) struct Recent<K, V>(Mutex<Option<(Instant, K, V)>>);
impl<K, V> Default for Recent<K, V> {
    fn default() -> Self {
        Self(Mutex::new(None))
    }
}

impl<K: Eq, V: Clone> Recent<K, V> {
    pub fn read(&self, key: K, load: impl FnOnce() -> V) -> V {
        if let Some((at, prior, value)) = &*self.0.lock().unwrap_or_else(|p| p.into_inner())
            && *prior == key
            && at.elapsed() < Duration::from_millis(500)
        {
            return value.clone();
        }
        let value = load();
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) =
            Some((Instant::now(), key, value.clone()));
        value
    }
}

#[cfg(test)]
#[test]
fn repeated_discovery_reuses_only_the_same_key_and_timestamp() {
    let cache = Recent::default();
    assert_eq!(cache.read(("project", true), || 1), 1);
    assert_eq!(cache.read(("project", true), || 2), 1);
    assert_eq!(cache.read(("project", false), || 3), 3);
    cache.0.lock().unwrap().as_mut().unwrap().0 -= Duration::from_secs(1);
    assert_eq!(cache.read(("project", false), || 4), 4);
}

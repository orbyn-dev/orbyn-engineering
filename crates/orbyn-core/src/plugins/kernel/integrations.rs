//! Compiled Kernel integration adapter registry and `ORBYN_KERNEL_INTEGRATIONS` selector.
//!
//! Typed compiled metadata only — holds ZERO `&Core` or `&Store` write handles, defaults to
//! `Legacy` (never auto-enables adapters), and supports instant per-key and global rollback.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{PoisonError, RwLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct IntegrationDescriptor {
    pub(crate) id: &'static str,
    pub(crate) key: &'static str,
    pub(crate) domain: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum KernelIntegrationSelector {
    #[default]
    Legacy,
    Selected(BTreeSet<String>),
    All,
}

impl KernelIntegrationSelector {
    pub(crate) fn from_keys(keys: &[String]) -> Self {
        let mut selected = BTreeSet::new();
        for key in keys {
            let normalized = key.trim().to_ascii_lowercase();
            if normalized == "*" {
                return Self::All;
            }
            if !normalized.is_empty() {
                selected.insert(normalized);
            }
        }
        if selected.is_empty() {
            Self::Legacy
        } else {
            Self::Selected(selected)
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn parse(raw: Option<&str>) -> Self {
        let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            return Self::Legacy;
        };
        let lowered = trimmed.to_ascii_lowercase();
        match lowered.as_str() {
            "legacy" | "0" | "false" | "off" => Self::Legacy,
            "registered" | "1" | "true" | "on" | "*" => Self::All,
            _ => Self::from_keys(&lowered.split(',').map(str::to_owned).collect::<Vec<_>>()),
        }
    }

    pub(crate) fn selects(&self, key: &str) -> bool {
        match self {
            Self::Legacy => false,
            Self::All => true,
            Self::Selected(keys) => keys.contains(key),
        }
    }
}

#[derive(Debug)]
pub(crate) struct IntegrationRegistry {
    selector: KernelIntegrationSelector,
    descriptors: BTreeMap<String, IntegrationDescriptor>,
    forced_legacy: RwLock<HashSet<String>>,
    all_legacy: AtomicBool,
    shut_down: AtomicBool,
}

impl IntegrationRegistry {
    pub(crate) fn new(selector: KernelIntegrationSelector) -> Self {
        Self {
            selector,
            descriptors: BTreeMap::new(),
            forced_legacy: RwLock::new(HashSet::new()),
            all_legacy: AtomicBool::new(false),
            shut_down: AtomicBool::new(false),
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn register(&mut self, descriptor: IntegrationDescriptor) -> Result<(), String> {
        let empty = descriptor.id.trim().is_empty()
            || descriptor.key.trim().is_empty()
            || descriptor.domain.trim().is_empty();
        if empty {
            return Err("integration descriptor fields must be non-empty".to_owned());
        }
        if self.descriptors.contains_key(descriptor.key)
            || self.descriptors.values().any(|d| d.id == descriptor.id)
        {
            return Err(format!("duplicate integration `{}`", descriptor.key));
        }
        self.descriptors
            .insert(descriptor.key.to_owned(), descriptor);
        Ok(())
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn force_legacy(&self, key: &str) {
        self.forced_legacy
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.to_owned());
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn force_all_legacy(&self) {
        self.all_legacy.store(true, Ordering::Release);
    }

    pub(crate) fn shutdown(&self) {
        self.shut_down.store(true, Ordering::Release);
        self.all_legacy.store(true, Ordering::Release);
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_active(&self, key: &str) -> bool {
        if self.shut_down.load(Ordering::Acquire)
            || self.all_legacy.load(Ordering::Acquire)
            || !self.selector.selects(key)
            || !self.descriptors.contains_key(key)
        {
            return false;
        }
        !self
            .forced_legacy
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(key)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_shutdown(&self) -> bool {
        self.shut_down.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: IntegrationDescriptor = IntegrationDescriptor {
        id: "orbyn.integration.browser",
        key: "browser.adapter.v1",
        domain: "browser",
    };
    const B: IntegrationDescriptor = IntegrationDescriptor {
        id: "orbyn.integration.voice",
        key: "voice.adapter.v1",
        domain: "voice",
    };

    #[test]
    fn rejects_duplicates_and_defaults_legacy() {
        let mut reg = IntegrationRegistry::new(KernelIntegrationSelector::default());
        reg.register(A).unwrap();
        assert!(!reg.is_active(A.key));
        let (dk, di) = (
            IntegrationDescriptor { id: "x", ..A },
            IntegrationDescriptor { key: "x", ..A },
        );
        assert!(reg.register(dk).is_err() && reg.register(di).is_err());
        for raw in [
            None,
            Some(""),
            Some("  "),
            Some("legacy"),
            Some("OFF"),
            Some("0"),
            Some("false"),
        ] {
            assert_eq!(
                KernelIntegrationSelector::parse(raw),
                KernelIntegrationSelector::Legacy
            );
        }
    }

    #[test]
    fn selective_activation_per_key_rollback_force_all_and_shutdown() {
        let sel = KernelIntegrationSelector::parse(Some(" browser.adapter.v1 , VOICE.ADAPTER.V1 "));
        let mut reg = IntegrationRegistry::new(sel);
        reg.register(A).unwrap();
        reg.register(B).unwrap();
        assert!(reg.is_active(A.key) && reg.is_active(B.key) && !reg.is_active("unknown"));

        reg.force_legacy(A.key);
        assert!(!reg.is_active(A.key) && reg.is_active(B.key));

        reg.shutdown();
        assert!(reg.is_shutdown() && !reg.is_active(B.key));

        let mut all = IntegrationRegistry::new(KernelIntegrationSelector::parse(Some("*")));
        all.register(A).unwrap();
        assert!(all.is_active(A.key));
        all.force_all_legacy();
        assert!(!all.is_active(A.key) && !all.is_shutdown());
    }
}

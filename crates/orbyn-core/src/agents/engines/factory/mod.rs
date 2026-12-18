//! Compiled driver-factory registry seam and `ORBYN_KERNEL_DRIVERS` rollback control.

pub mod claude;
pub mod codex;
pub mod cursor;
pub mod custom;
pub mod known_acp;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use orbyn_contracts::ProviderInstance;

use super::EngineConfig;
use super::known::KnownEngine;
use crate::agents::driver::{EngineDriver, InstanceEnv};
use crate::credentials::Credentials;
use crate::error::{CoreError, Result};
use crate::host::terminal::TerminalManager;
use crate::store::Store;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum KernelDriverSelector {
    #[default]
    Legacy,
    RegisteredAll,
    Only(Vec<String>),
}

impl KernelDriverSelector {
    pub fn from_env() -> Self {
        parse_kernel_drivers(std::env::var("ORBYN_KERNEL_DRIVERS").ok().as_deref())
    }

    pub fn selects(&self, family: &str) -> bool {
        match self {
            Self::Legacy => false,
            Self::RegisteredAll => true,
            Self::Only(families) => families.iter().any(|item| item == family),
        }
    }
}

/// Parses `ORBYN_KERNEL_DRIVERS`: unset/empty/`legacy`/`0`/`false`/`off` -> `Legacy`;
/// `registered`/`1`/`true`/`on`/`*` -> `RegisteredAll`; comma list -> `Only`.
pub fn parse_kernel_drivers(raw: Option<&str>) -> KernelDriverSelector {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return KernelDriverSelector::Legacy;
    };
    let lowered = trimmed.to_ascii_lowercase();
    match lowered.as_str() {
        "legacy" | "0" | "false" | "off" => return KernelDriverSelector::Legacy,
        "registered" | "1" | "true" | "on" | "*" => return KernelDriverSelector::RegisteredAll,
        _ => {}
    }
    let (mut families, mut seen) = (Vec::new(), HashSet::new());
    for family in lowered.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if family == "*" {
            return KernelDriverSelector::RegisteredAll;
        }
        if seen.insert(family.to_owned()) {
            families.push(family.to_owned());
        }
    }
    if families.is_empty() {
        return KernelDriverSelector::Legacy;
    }
    KernelDriverSelector::Only(families)
}

/// Narrow config/deps snapshot passed to compiled driver factories.
pub struct DriverFactoryContext<'a> {
    pub config: &'a EngineConfig,
    pub host: Option<&'a crate::agents::driver::host::HostHub>,
    pub terminals: &'a Arc<TerminalManager>,
    pub http: &'a reqwest::Client,
    pub store: &'a Arc<Store>,
    pub credentials: Credentials,
}

pub trait DriverFactory: Send + Sync {
    fn id(&self) -> &'static str;
    fn family(&self) -> &'static str;
    fn include_in_base_listing(
        &self,
        _ctx: &DriverFactoryContext<'_>,
        _overridden: bool,
        _custom_ids: &HashSet<String>,
        _is_installed: &mut dyn FnMut(&KnownEngine) -> bool,
    ) -> bool {
        true
    }
    fn build_base(
        &self,
        ctx: &DriverFactoryContext<'_>,
        program_override: Option<&str>,
    ) -> Result<Option<Arc<dyn EngineDriver>>>;
    fn build_instance(
        &self,
        ctx: &DriverFactoryContext<'_>,
        instance: &ProviderInstance,
        program_override: Option<&str>,
        launch_env: &InstanceEnv,
    ) -> Result<Option<Arc<dyn EngineDriver>>>;
}

#[derive(Default)]
pub struct DriverFactoryBuilder {
    ids: HashSet<&'static str>,
    by_family: HashMap<&'static str, Arc<dyn DriverFactory>>,
    order: Vec<&'static str>,
}

impl DriverFactoryBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, factory: Arc<dyn DriverFactory>) -> Result<&mut Self> {
        let (id, family) = (factory.id(), factory.family());
        if id.trim().is_empty() || family.trim().is_empty() {
            return Err(CoreError::Invalid("Empty driver factory id/family.".into()));
        }
        if self.ids.contains(id) {
            return Err(CoreError::Invalid(format!("Duplicate factory id: {id}")));
        }
        if self.by_family.contains_key(family) {
            return Err(CoreError::Invalid(format!("Duplicate family: {family}")));
        }
        self.ids.insert(id);
        self.order.push(family);
        self.by_family.insert(family, factory);
        Ok(self)
    }

    pub fn build(self, selector: KernelDriverSelector) -> DriverFactoryRegistry {
        DriverFactoryRegistry {
            selector,
            legacy_forced: AtomicBool::new(false),
            by_family: self.by_family,
            order: self.order,
        }
    }
}

pub struct DriverFactoryRegistry {
    selector: KernelDriverSelector,
    legacy_forced: AtomicBool,
    by_family: HashMap<&'static str, Arc<dyn DriverFactory>>,
    order: Vec<&'static str>,
}

impl DriverFactoryRegistry {
    pub fn empty(selector: KernelDriverSelector) -> Self {
        DriverFactoryBuilder::new().build(selector)
    }

    /// Default compiled driver registry shipped with Orbyn Core.
    /// Keeps `Legacy` selector zero-cost by never invoking factory builders while inactive.
    pub fn shipped(selector: KernelDriverSelector) -> Self {
        let mut builder = DriverFactoryBuilder::new();
        type Register = fn(&mut DriverFactoryBuilder) -> Result<()>;
        for (name, reg) in [
            ("Claude", claude::register as Register),
            ("Codex", codex::register as Register),
            ("Cursor", cursor::register as Register),
            ("KnownAcp", known_acp::register as Register),
            ("Custom", custom::register as Register),
        ] {
            if let Err(err) = reg(&mut builder) {
                tracing::error!(%err, family = name, "failed to register shipped driver factory");
            }
        }
        builder.build(selector)
    }

    pub(crate) fn selector(&self) -> &KernelDriverSelector {
        &self.selector
    }

    pub fn is_legacy_forced(&self) -> bool {
        self.legacy_forced.load(Ordering::Acquire)
    }

    pub fn force_legacy_for_new_sessions(&self) {
        self.legacy_forced.store(true, Ordering::Release);
    }

    fn normalize_family(family: &str) -> &str {
        match family {
            super::instances::LOCAL_ACP_DRIVER => custom::CUSTOM_FAMILY,
            _ => family,
        }
    }

    pub fn is_active_for(&self, family: &str) -> bool {
        let family = Self::normalize_family(family);
        !self.is_legacy_forced()
            && self.selector.selects(family)
            && self.by_family.contains_key(family)
    }

    pub fn active_families(&self) -> Vec<&'static str> {
        if self.is_legacy_forced() {
            return Vec::new();
        }
        self.order
            .iter()
            .copied()
            .filter(|f| self.selector.selects(f))
            .collect()
    }

    pub fn include_in_base_listing(
        &self,
        family: &str,
        ctx: &DriverFactoryContext<'_>,
        overridden: bool,
        custom_ids: &HashSet<String>,
        is_installed: &mut dyn FnMut(&KnownEngine) -> bool,
    ) -> bool {
        let family = Self::normalize_family(family);
        if !self.is_active_for(family) {
            return false;
        }
        self.by_family[family].include_in_base_listing(ctx, overridden, custom_ids, is_installed)
    }

    pub fn resolve_base(
        &self,
        family: &str,
        ctx: &DriverFactoryContext<'_>,
        program_override: Option<&str>,
    ) -> Result<Option<Arc<dyn EngineDriver>>> {
        let family = Self::normalize_family(family);
        if !self.is_active_for(family) {
            return Ok(None);
        }
        self.by_family[family].build_base(ctx, program_override)
    }

    pub fn resolve_instance(
        &self,
        instance: &ProviderInstance,
        ctx: &DriverFactoryContext<'_>,
        program_override: Option<&str>,
        launch_env: &InstanceEnv,
    ) -> Result<Option<Arc<dyn EngineDriver>>> {
        let family = Self::normalize_family(&instance.driver);
        if !self.is_active_for(family) {
            return Ok(None);
        }
        self.by_family[family].build_instance(ctx, instance, program_override, launch_env)
    }

    pub fn resolve_custom_instance(
        &self,
        inst: &ProviderInstance,
        ctx: &DriverFactoryContext<'_>,
        prog: Option<&str>,
        env: &InstanceEnv,
    ) -> Result<Option<Arc<dyn EngineDriver>>> {
        if !self.is_active_for(custom::CUSTOM_FAMILY) {
            return Ok(None);
        }
        self.by_family[custom::CUSTOM_FAMILY].build_instance(ctx, inst, prog, env)
    }
}

#[cfg(test)]
mod tests;

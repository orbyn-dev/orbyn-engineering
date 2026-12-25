pub(super) mod connection_env;
pub(super) mod drivers;
pub(super) mod executables;
pub(super) mod gates;
pub(super) mod latest_versions;
pub(super) mod models;
pub(super) mod status;
pub(super) mod updates;

use std::collections::HashSet;
use std::sync::Arc;

use super::{DriverSlot, EngineManager, known, lock};
use crate::agents::driver::EngineDriver;

impl EngineManager {
    /// Wires persistent harness profiles and credentials into `orbyn-harness` when opted in.
    pub(crate) fn with_harness_connections(
        self,
        connections: Arc<crate::agents::driver::harness::HarnessConnectionsManager>,
        credentials: Arc<dyn crate::agents::driver::harness::HarnessCredentialResolver>,
    ) -> Self {
        self.set_harness_connections(connections, credentials);
        self
    }

    /// Replaces the `orbyn-harness` driver's connections and credential resolver in place.
    pub(crate) fn set_harness_connections(
        &self,
        connections: Arc<crate::agents::driver::harness::HarnessConnectionsManager>,
        credentials: Arc<dyn crate::agents::driver::harness::HarnessCredentialResolver>,
    ) {
        if !self.config.harness_beta && self.config.harness_readonly_beta.is_none() {
            return;
        }
        let id = crate::agents::driver::harness::ORBYN_HARNESS_ENGINE_ID;
        let custom_collides = match self.store.list_custom_engines() {
            Ok(rows) => rows.iter().any(|row| row.id == id),
            Err(error) => {
                tracing::warn!(
                    engine_id = id,
                    %error,
                    "failed to check custom engines for '{id}' collision; skipping Orbyn Harness wiring"
                );
                return;
            }
        };
        if custom_collides {
            tracing::warn!(
                engine_id = id,
                "custom engine already uses '{id}'; skipping Orbyn Harness wiring"
            );
            return;
        }
        let driver = match crate::agents::driver::harness::OrbynHarnessDriver::with_connections(
            Arc::clone(&self.store),
            connections,
            credentials,
            self.config.harness_readonly_beta.clone(),
        ) {
            Ok(driver) => driver,
            Err(error) => {
                tracing::warn!(
                    engine_id = id,
                    %error,
                    "invalid Orbyn Harness configuration; skipping connection wiring"
                );
                return;
            }
        };
        let coding = self.config.harness_coding_mode
            || self
                .config
                .harness_readonly_beta
                .as_ref()
                .is_some_and(|cfg| cfg.coding_enabled);
        let mut profiles = self
            .config
            .harness_readonly_beta
            .as_ref()
            .map(|cfg| cfg.verification_profiles.clone())
            .unwrap_or_default();
        if profiles.is_empty() {
            profiles = self.config.harness_verification_profiles.clone();
        }
        let crew = self
            .config
            .harness_readonly_beta
            .as_ref()
            .and_then(|cfg| cfg.crew_delegation.clone())
            .or_else(|| self.config.harness_crew_delegation.clone());
        let driver = driver
            .with_coding_enabled(coding)
            .with_verification_profiles(profiles)
            .with_crew_delegation(crew);
        let mut slots = lock(&self.drivers);
        slots.retain(|slot| slot.current.descriptor().id != id);
        slots.push(DriverSlot {
            current: Arc::new(driver),
            legacy: None,
            registered: true,
        });
    }

    pub(in crate::agents::engines) fn active_factory_drivers_with(
        &self,
        custom_ids: &HashSet<String>,
        is_installed: &mut dyn FnMut(&known::KnownEngine) -> bool,
    ) -> crate::error::Result<Vec<Arc<dyn EngineDriver>>> {
        let mut drivers: Vec<Arc<dyn EngineDriver>> = lock(&self.drivers)
            .iter()
            .filter(|slot| slot.registered)
            .map(|slot| Arc::clone(&slot.current))
            .collect();
        let ctx = self.factory_context();
        for family in self.driver_registry.active_families() {
            if drivers.iter().any(|d| d.descriptor().id == family) {
                continue;
            }
            let prog = self.executable_override_for(family, family)?;
            if !self.driver_registry.include_in_base_listing(
                family,
                &ctx,
                prog.is_some(),
                custom_ids,
                is_installed,
            ) {
                continue;
            }
            match self
                .driver_registry
                .resolve_base(family, &ctx, prog.as_deref())
            {
                Ok(Some(driver)) => drivers.push(driver),
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(
                        %error,
                        engine_id = family,
                        "skipping engine whose driver could not be constructed during listing"
                    );
                }
            }
        }
        Ok(drivers)
    }
}

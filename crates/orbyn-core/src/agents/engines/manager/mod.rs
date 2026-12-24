pub(super) mod connection_env;
pub(super) mod drivers;
pub(super) mod executables;
pub(super) mod gates;
pub(super) mod latest_versions;
pub(super) mod models;
pub(super) mod status;
pub(super) mod updates;

use std::sync::Arc;

use super::{DriverSlot, EngineManager, lock};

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
        let custom_collides = self
            .store
            .list_custom_engines()
            .map_or(true, |rows| rows.iter().any(|row| row.id == id));
        if custom_collides {
            return;
        }
        if let Ok(driver) = crate::agents::driver::harness::OrbynHarnessDriver::with_connections(
            Arc::clone(&self.store),
            connections,
            credentials,
            self.config.harness_readonly_beta.clone(),
        ) {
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
    }
}

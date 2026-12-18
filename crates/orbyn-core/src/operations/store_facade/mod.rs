//! Thin `Core` facade methods over `Store` so `orbynd` stays transport-only
//! and never reaches through `core.store.*` directly.

mod governance;
mod threads;
mod workspace;

use orbyn_contracts::{
    AgentUsagePage, CustomEngine, DatabaseUpgrade, ServerSettings, SkillProfile, UsageReport,
    UsageRequestPage, UsageSessionPage,
};

use crate::Core;
use crate::error::Result;

impl Core {
    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        self.store.setting(key)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.store.set_setting(key, value)
    }

    pub fn settings(&self) -> Result<ServerSettings> {
        self.store.settings()
    }

    pub fn save_settings(&self, settings: &ServerSettings, actor: &str) -> Result<()> {
        self.store.save_settings(settings, actor)
    }

    pub fn database_upgrade(&self) -> Option<DatabaseUpgrade> {
        self.store.upgrade()
    }

    pub fn store_epoch(&self) -> &str {
        self.store.epoch()
    }

    pub fn save_custom_engine(&self, engine: &CustomEngine, actor: &str) -> Result<()> {
        self.store.save_custom_engine(engine, actor)
    }

    pub fn save_skill_profile(&self, profile: &SkillProfile) -> Result<()> {
        self.store.save_profile(profile)
    }

    pub fn delete_skill_profile(&self, id: &str) -> Result<()> {
        self.store.delete_profile(id)
    }

    pub async fn usage_report_for_device(
        &self,
        settings: &ServerSettings,
        days: Option<u32>,
        device: Option<&str>,
    ) -> Result<UsageReport> {
        self.usage
            .report_for_device(Some(&self.store), settings, days, device)
            .await
    }

    /// Request-level usage rows for reconciliation, newest first.
    pub fn usage_request_page(
        &self,
        settings: &ServerSettings,
        days: Option<u32>,
        before: Option<i64>,
        limit: Option<u32>,
    ) -> Result<UsageRequestPage> {
        self.usage
            .request_page(&self.store, settings, days, before, limit)
    }

    /// Per-session cumulative usage, context occupancy and timing over effective request rows.
    pub fn usage_session_page(
        &self,
        days: Option<u32>,
        thread: Option<&str>,
    ) -> Result<UsageSessionPage> {
        self.usage.session_page(&self.store, days, thread)
    }

    /// Per-agent totals over effective local request rows, local only.
    pub async fn usage_agent_page(
        &self,
        settings: &ServerSettings,
        days: Option<u32>,
        engine: Option<&str>,
    ) -> Result<AgentUsagePage> {
        self.usage
            .agent_page(&self.store, settings, days, engine)
            .await
    }
}

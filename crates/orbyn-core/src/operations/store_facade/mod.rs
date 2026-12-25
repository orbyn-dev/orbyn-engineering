//! Thin `Core` facade methods over `Store` so `orbynd` stays transport-only
//! and never reaches through `core.store.*` directly.

mod governance;
mod threads;
mod workspace;

use orbyn_contracts::{
    AgentUsagePage, CustomEngine, DatabaseUpgrade, OrgBillingConnectRequest, OrgBillingConnection,
    OrgBillingDisconnectResponse, OrgBillingOverview, OrgBillingReconciliationReport,
    ServerSettings, SkillProfile, UsageReport, UsageRequestPage, UsageSessionPage,
};

use crate::Core;
use crate::agents::usage::billing::org::{
    self as org_billing, OrgBillingError, default_org_billing_service,
};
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

    pub fn database_quarantine(&self) -> Option<String> {
        self.store.quarantined_database().map(str::to_owned)
    }

    pub fn store_epoch(&self) -> &str {
        self.store.epoch()
    }

    pub fn store_write_revision(&self) -> u64 {
        self.store.write_revision()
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

    /// Lists optional organization billing connections (no secrets) and provider support declarations.
    pub fn org_billing_overview(&self) -> std::result::Result<OrgBillingOverview, OrgBillingError> {
        org_billing::list_overview(
            self.org_billing_credentials.backend(),
            default_org_billing_service(),
            &self.store,
        )
    }

    /// Connects or updates an optional organization billing admin credential for a supported provider.
    pub fn connect_org_billing(
        &self,
        provider: &str,
        request: &OrgBillingConnectRequest,
    ) -> std::result::Result<OrgBillingConnection, OrgBillingError> {
        org_billing::connect(
            self.org_billing_credentials.backend(),
            default_org_billing_service(),
            &self.store,
            provider,
            request,
        )
    }

    /// Disconnects an organization billing provider and removes its admin key from the OS keychain.
    pub fn disconnect_org_billing(
        &self,
        provider: &str,
    ) -> std::result::Result<OrgBillingDisconnectResponse, OrgBillingError> {
        org_billing::disconnect(
            self.org_billing_credentials.backend(),
            default_org_billing_service(),
            &self.store,
            provider,
        )
    }

    /// Fetches paginated organization billing statements and reconciles them against local measured rows.
    pub async fn reconcile_org_billing(
        &self,
        settings: &ServerSettings,
        provider: &str,
        since: Option<&str>,
        until: Option<&str>,
    ) -> std::result::Result<OrgBillingReconciliationReport, OrgBillingError> {
        org_billing::reconcile_provider(
            self.org_billing_credentials.backend(),
            default_org_billing_service(),
            &self.store,
            settings,
            provider,
            since,
            until,
        )
        .await
    }
}

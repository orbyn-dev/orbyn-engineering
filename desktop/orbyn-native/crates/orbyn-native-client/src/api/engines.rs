//! Engines, model catalog, skills, usage/limits, and memory endpoints.

use orbyn_contracts::{
    CreateMemoryInput, EngineLimits, EngineModels, LimitsOverview, MemoryEntry, MemoryList,
    SkillPackStatus, SkillProfile, ThreadUsage, UpdateMemoryInput, UsageReport,
};

use crate::api::{
    CrossProviderModelCatalog, EngineStatusWire, ModelCatalogEntry, ProviderListWire,
    ProviderModelsGroup,
};
use crate::client::{ClientError, OrbyndClient};

impl OrbyndClient {
    /// `GET /api/engines`
    pub async fn list_engines(&self) -> Result<Vec<EngineStatusWire>, ClientError> {
        let url = self.endpoint("/api/engines")?;
        self.get_json(url).await
    }

    /// `POST /api/engines/refresh`
    pub async fn refresh_engines(&self) -> Result<Vec<EngineStatusWire>, ClientError> {
        let url = self.endpoint("/api/engines/refresh")?;
        self.post_empty(url).await
    }

    /// `GET /api/providers`
    pub async fn list_providers(&self) -> Result<ProviderListWire, ClientError> {
        let url = self.endpoint("/api/providers")?;
        self.get_json(url).await
    }

    /// `GET /api/engines/{id}/models`
    pub async fn engine_models(
        &self,
        engine_id: &str,
        refresh: bool,
    ) -> Result<EngineModels, ClientError> {
        let mut url = self.endpoint_segments("/api/engines", &[engine_id, "models"])?;
        if refresh {
            url.query_pairs_mut().append_pair("refresh", "true");
        }
        self.get_json(url).await
    }

    /// Fetches `/api/engines` and resolves models for every installed engine, capturing
    /// per-engine errors in [`ProviderModelsGroup::error`] without failing the whole catalog.
    pub async fn cross_provider_model_catalog(
        &self,
        refresh: bool,
    ) -> Result<CrossProviderModelCatalog, ClientError> {
        let engines = self.list_engines().await?;
        let mut groups = Vec::new();
        let mut entries = Vec::new();

        for engine in engines {
            if !engine.status.installed {
                continue;
            }
            let engine_id = engine.status.id.clone();
            let engine_name = engine.status.name.clone();
            match self.engine_models(&engine_id, refresh).await {
                Ok(em) => {
                    for model in &em.models {
                        entries.push(ModelCatalogEntry {
                            engine_id: engine_id.clone(),
                            engine_name: engine_name.clone(),
                            model: model.clone(),
                        });
                    }
                    groups.push(ProviderModelsGroup {
                        engine,
                        source: em.source,
                        models: em.models,
                        options: em.options,
                        remembered: em.remembered,
                        error: em.error,
                        fallback: em.fallback,
                    });
                }
                Err(err) => {
                    groups.push(ProviderModelsGroup {
                        engine,
                        source: "none".to_owned(),
                        models: Vec::new(),
                        options: Vec::new(),
                        remembered: None,
                        error: Some(err.to_string()),
                        fallback: false,
                    });
                }
            }
        }

        Ok(CrossProviderModelCatalog { groups, entries })
    }

    /// `GET /api/skills`
    pub async fn skills_status(&self) -> Result<SkillPackStatus, ClientError> {
        let url = self.endpoint("/api/skills")?;
        self.get_json(url).await
    }

    /// `GET /api/skills/profiles`
    pub async fn list_skill_profiles(&self) -> Result<Vec<SkillProfile>, ClientError> {
        let url = self.endpoint("/api/skills/profiles")?;
        self.get_json(url).await
    }

    /// `POST /api/skills/profiles`
    pub async fn save_skill_profile(
        &self,
        body: &SkillProfile,
    ) -> Result<SkillProfile, ClientError> {
        let url = self.endpoint("/api/skills/profiles")?;
        self.post_json(url, body).await
    }

    /// `DELETE /api/skills/profiles/{id}`
    pub async fn delete_skill_profile(&self, profile_id: &str) -> Result<(), ClientError> {
        let url = self.endpoint_segments("/api/skills/profiles", &[profile_id])?;
        self.delete_no_content(url).await
    }

    /// `GET /api/usage`
    pub async fn usage_report(
        &self,
        days: Option<u32>,
        device: Option<&str>,
    ) -> Result<UsageReport, ClientError> {
        let mut url = self.endpoint("/api/usage")?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(days) = days {
                pairs.append_pair("days", &days.to_string());
            }
            if let Some(device) = device {
                pairs.append_pair("device", device);
            }
        }
        self.get_json(url).await
    }

    /// `GET /api/limits`
    pub async fn limits_overview(&self, force: bool) -> Result<LimitsOverview, ClientError> {
        let mut url = self.endpoint("/api/limits")?;
        if force {
            url.query_pairs_mut().append_pair("force", "true");
        }
        self.get_json(url).await
    }

    /// `GET /api/threads/{id}/limits`
    pub async fn thread_limits(
        &self,
        thread_id: &str,
        force: bool,
    ) -> Result<EngineLimits, ClientError> {
        let mut url = self.endpoint_segments("/api/threads", &[thread_id, "limits"])?;
        if force {
            url.query_pairs_mut().append_pair("force", "true");
        }
        self.get_json(url).await
    }

    /// `GET /api/threads/{id}/usage`
    pub async fn thread_usage(&self, thread_id: &str) -> Result<Option<ThreadUsage>, ClientError> {
        let url = self.endpoint_segments("/api/threads", &[thread_id, "usage"])?;
        self.get_json(url).await
    }

    /// `GET /api/memory`
    pub async fn list_memory(
        &self,
        scope: Option<&str>,
        project_id: Option<&str>,
        q: Option<&str>,
    ) -> Result<MemoryList, ClientError> {
        let mut url = self.endpoint("/api/memory")?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(scope) = scope {
                pairs.append_pair("scope", scope);
            }
            if let Some(project_id) = project_id {
                pairs.append_pair("project_id", project_id);
            }
            if let Some(q) = q {
                pairs.append_pair("q", q);
            }
        }
        self.get_json(url).await
    }

    /// `POST /api/memory`
    pub async fn create_memory(
        &self,
        body: &CreateMemoryInput,
    ) -> Result<MemoryEntry, ClientError> {
        let url = self.endpoint("/api/memory")?;
        self.post_json(url, body).await
    }

    /// `PATCH /api/memory/{id}`
    pub async fn update_memory(
        &self,
        id: &str,
        body: &UpdateMemoryInput,
    ) -> Result<MemoryEntry, ClientError> {
        let url = self.endpoint_segments("/api/memory", &[id])?;
        self.patch_json(url, body).await
    }

    /// `DELETE /api/memory/{id}`
    pub async fn delete_memory(&self, id: &str) -> Result<(), ClientError> {
        let url = self.endpoint_segments("/api/memory", &[id])?;
        self.delete_no_content(url).await
    }
}

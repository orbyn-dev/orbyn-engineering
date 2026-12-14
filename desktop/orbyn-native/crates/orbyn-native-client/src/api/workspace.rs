//! Workspace, health, settings, preferences, and project management endpoints.

use orbyn_contracts::{
    AddProject, CloneProject, DependencyHealth, NewProject, PreferenceView, Project,
    ProjectRemoval, RenameProject, ServerSettings, SetPreferences, WorkspaceStatus,
};

use crate::client::{ClientError, OrbyndClient};

impl OrbyndClient {
    /// `GET /api/health/dependencies`
    pub async fn health_dependencies(
        &self,
        refresh: bool,
    ) -> Result<DependencyHealth, ClientError> {
        let mut url = self.endpoint("/api/health/dependencies")?;
        if refresh {
            url.query_pairs_mut().append_pair("refresh", "true");
        }
        self.get_json(url).await
    }

    /// `GET /api/settings`
    pub async fn get_settings(&self) -> Result<ServerSettings, ClientError> {
        let url = self.endpoint("/api/settings")?;
        self.get_json(url).await
    }

    /// `PUT /api/settings`
    pub async fn update_settings(
        &self,
        settings: &ServerSettings,
    ) -> Result<ServerSettings, ClientError> {
        let url = self.endpoint("/api/settings")?;
        self.put_json(url, settings).await
    }

    /// `GET /api/preferences`
    pub async fn list_preferences(
        &self,
        project_id: Option<&str>,
    ) -> Result<Vec<PreferenceView>, ClientError> {
        let mut url = self.endpoint("/api/preferences")?;
        if let Some(project_id) = project_id {
            url.query_pairs_mut().append_pair("project_id", project_id);
        }
        self.get_json(url).await
    }

    /// `PUT /api/preferences`
    pub async fn set_preferences(
        &self,
        body: &SetPreferences,
    ) -> Result<Vec<PreferenceView>, ClientError> {
        let url = self.endpoint("/api/preferences")?;
        self.put_json(url, body).await
    }

    /// `GET /api/workspace`
    pub async fn workspace_status(&self) -> Result<WorkspaceStatus, ClientError> {
        let url = self.endpoint("/api/workspace")?;
        self.get_json(url).await
    }

    /// `POST /api/projects/add`
    pub async fn add_project(&self, body: &AddProject) -> Result<Project, ClientError> {
        let url = self.endpoint("/api/projects/add")?;
        self.post_json(url, body).await
    }

    /// `POST /api/projects/create`
    pub async fn create_project(&self, body: &NewProject) -> Result<Project, ClientError> {
        let url = self.endpoint("/api/projects/create")?;
        self.post_json(url, body).await
    }

    /// `POST /api/projects/clone`
    pub async fn clone_project(&self, body: &CloneProject) -> Result<Project, ClientError> {
        let url = self.endpoint("/api/projects/clone")?;
        self.post_json(url, body).await
    }

    /// `PATCH /api/projects/{project_id}`
    pub async fn rename_project(
        &self,
        project_id: &str,
        body: &RenameProject,
    ) -> Result<Project, ClientError> {
        let url = self.endpoint_segments("/api/projects", &[project_id])?;
        self.patch_json(url, body).await
    }

    /// `DELETE /api/projects/{project_id}`
    pub async fn delete_project(
        &self,
        project_id: &str,
        confirm: bool,
        delete_files: bool,
    ) -> Result<ProjectRemoval, ClientError> {
        let mut url = self.endpoint_segments("/api/projects", &[project_id])?;
        {
            let mut pairs = url.query_pairs_mut();
            if confirm {
                pairs.append_pair("confirm", "true");
            }
            if delete_files {
                pairs.append_pair("delete_files", "true");
            }
        }
        self.delete_json(url).await
    }

    /// `POST /api/projects/{project_id}/trust`
    pub async fn trust_project(&self, project_id: &str) -> Result<Project, ClientError> {
        let url = self.endpoint_segments("/api/projects", &[project_id, "trust"])?;
        self.post_empty(url).await
    }
}

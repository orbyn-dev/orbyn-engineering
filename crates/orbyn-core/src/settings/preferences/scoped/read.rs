//! Offload settings snapshots and retain the bounded JSON for HTTP clients.
use super::*;

impl Core {
    pub(super) async fn preference_snapshot(
        &self,
        ids: &[String],
    ) -> Result<(SettingsSnapshot, Files)> {
        let store = self.store.clone();
        let ids = ids.to_vec();
        tokio::task::spawn_blocking(move || {
            let snapshot = store.settings_snapshot()?;
            let files = observe_files(&snapshot, ids.iter().map(String::as_str))?;
            Ok((snapshot, files))
        })
        .await
        .map_err(|error| CoreError::Internal(error.to_string()))?
    }

    pub async fn scoped_preferences(
        &self,
        query: &ScopedPreferencesQuery,
    ) -> Result<ScopedPreferencesResult> {
        self.scoped_preferences_encoded(query)
            .await
            .map(|(value, _)| value)
    }

    pub async fn change_scoped_preferences(
        &self,
        change: &ScopedPreferencesChange,
    ) -> Result<ScopedPreferencesResult> {
        self.change_scoped_preferences_encoded(change)
            .await
            .map(|(value, _)| value)
    }

    pub async fn scoped_preferences_encoded(
        &self,
        query: &ScopedPreferencesQuery,
    ) -> Result<(ScopedPreferencesResult, Vec<u8>)> {
        let requested = keys(&query.keys)?;
        let catalog = self.read_project_scope(&query.scope, false).await?;
        let ids = crate::project::project_scopes::selected_members(&catalog)?;
        let (snapshot, files) = self.preference_snapshot(&ids).await?;
        crate::project::project_scopes::fence_members(
            &snapshot.projects,
            &catalog,
            &self.workspace.root()?,
        )?;

        let result = ScopedPreferencesResult {
            rows: rows(&snapshot, &files, &catalog, &requested)?,
            catalog,
        };
        let encoded = serde_json::to_vec(&result)?;
        if encoded.len() > MAX_RESPONSE_BYTES {
            return Err(CoreError::Invalid(
                "This settings scope is too large.".into(),
            ));
        }
        Ok((result, encoded))
    }
}

//! A local read scoped to the account that requested it. A Hub error never signs a user out.

use orbyn_contracts::AccountCompute;

use super::{AccountCenter, CoreError, Result, SessionInfo, refusal};

impl AccountCenter {
    pub async fn compute(&self) -> Result<AccountCompute> {
        let backend = self.backend()?;
        let session = self.compute_session().await?;
        let snapshot = backend
            .account
            .compute(&session)
            .await
            .map_err(|err| refusal(&err))?;
        if self.compute_session().await? != session {
            return Err(CoreError::ReauthRequired);
        }
        Ok(snapshot)
    }

    async fn compute_session(&self) -> Result<SessionInfo> {
        let inner = self.inner.lock().await;
        if matches!(
            self.status.current().state,
            super::SyncState::SignedOut { reason: Some(_) }
        ) || inner.approval.is_some()
            || inner.second_factor.is_some()
            || inner.deletion_scheduled
        {
            return Err(CoreError::ReauthRequired);
        }
        inner.session.clone().ok_or(CoreError::ReauthRequired)
    }
}

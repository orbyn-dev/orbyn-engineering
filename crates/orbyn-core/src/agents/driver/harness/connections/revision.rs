//! Keep the high water mark outside the profiles JSON. Older writers may
//! rewrite that JSON without retaining fields they do not recognize.
use super::{HarnessConnectionError, HarnessConnectionsManager, ManagedProviderProfile};

const RETIRED: &str = "harness_connections:retired_revision";

pub(super) fn next(revision: u64) -> Result<u64, HarnessConnectionError> {
    revision
        .checked_add(1)
        .ok_or_else(|| HarnessConnectionError::Storage("Harness profile revision exhausted".into()))
}

pub(super) fn check(
    id: &str,
    expected: Option<u64>,
    current_revision: u64,
) -> Result<(), HarnessConnectionError> {
    if let Some(session_revision) = expected
        && session_revision != current_revision
    {
        return Err(HarnessConnectionError::EndpointChangedRebindRequired {
            profile_id: id.to_owned(),
            session_revision,
            current_revision,
        });
    }
    Ok(())
}

impl HarnessConnectionsManager {
    pub fn delete_profile(&self, profile_id: &str) -> Result<(), HarnessConnectionError> {
        self.delete_profile_if_revision(profile_id, None)
    }

    pub fn revoke_profile_credential(
        &self,
        profile_id: &str,
    ) -> Result<ManagedProviderProfile, HarnessConnectionError> {
        self.revoke_profile_credential_if_revision(profile_id, None)
    }

    pub(super) fn retired_revision(&self) -> Result<u64, HarnessConnectionError> {
        self.store
            .setting(RETIRED)
            .map_err(|e| HarnessConnectionError::Storage(e.to_string()))?
            .map(|v| {
                v.parse::<u64>().map_err(|_| {
                    HarnessConnectionError::Storage("Invalid retired harness revision".into())
                })
            })
            .unwrap_or(Ok(0))
    }

    // Called under the manager write lock, before removing the saved profile.
    // If the later write fails, skipping a number is safe. Reuse is not.
    pub(super) fn retire_revision(&self, revision: u64) -> Result<(), HarnessConnectionError> {
        if revision > self.retired_revision()? {
            self.store
                .set_setting(RETIRED, &revision.to_string())
                .map_err(|e| HarnessConnectionError::Storage(e.to_string()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{local_spec, open_mgr};
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn reusing_profile_id_after_restart_never_rebinds_a_retired_session() {
        let dir = TempDir::new();
        let mgr = open_mgr(&dir);
        let first = local_spec("a", "First", "http://127.0.0.1:8090/v1");
        let other = local_spec("b", "Second", "http://127.0.0.1:8091/v1");
        mgr.upsert_profile(other).unwrap();
        mgr.upsert_profile(first.clone()).unwrap();
        let changed = mgr
            .upsert_profile(local_spec("a", "Moved", "http://127.0.0.1:8092/v1"))
            .unwrap();
        mgr.delete_profile("a").unwrap();
        mgr.delete_profile("b").unwrap();
        // Simulate a legacy writer rewriting the profiles without any new fields.
        mgr.store
            .set_setting(
                super::super::STORAGE_KEY,
                r#"{"profiles":{},"selections":{}}"#,
            )
            .unwrap();
        drop(mgr);
        let restarted = open_mgr(&dir);
        let new = restarted.upsert_profile(first.clone()).unwrap();
        assert!(new.revision > changed.revision);
        for stale in [1, changed.revision] {
            assert!(matches!(
                restarted.validate_session_binding("a", stale),
                Err(HarnessConnectionError::EndpointChangedRebindRequired { .. })
            ));
        }
        restarted
            .validate_session_binding("a", new.revision)
            .unwrap();
        restarted.delete_profile("a").unwrap();
        assert!(restarted.upsert_profile(first).unwrap().revision > new.revision);
    }

    #[test]
    fn invalid_or_exhausted_watermark_fails_closed() {
        let dir = TempDir::new();
        let mgr = open_mgr(&dir);
        for value in ["bad", &u64::MAX.to_string()] {
            mgr.store.set_setting(RETIRED, value).unwrap();
            assert!(
                mgr.upsert_profile(local_spec("a", "Name", "http://127.0.0.1:8090/v1"))
                    .is_err()
            );
            assert!(mgr.get_profile("a").is_err());
        }
    }
}

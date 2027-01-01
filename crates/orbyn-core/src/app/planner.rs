//! Planner holds one revocable bearer. The data folder's owner lock excludes
//! other writers. Serialize access within this service, including publication.
use crate::{
    Core,
    error::Result,
    util::{now, random_token, secrets_match, sha256_hex, write_private_atomic},
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::sync::Mutex;

const TOKEN: &str = "planner-token.json";
const LINK: &str = "planner-link.json";

#[derive(Serialize, Deserialize)]
struct Grant {
    sha256: String,
    created_at: String,
}

#[derive(Default)]
pub(crate) struct Planner(Mutex<Option<Grant>>);

impl Core {
    // Register a background read under the same lock as grant replacement.
    pub(crate) fn with_planner_grant<T>(&self, read: impl FnOnce() -> T) -> Option<T> {
        self.planner.0.lock().unwrap().as_ref().map(|_| read())
    }

    /// Called before readiness. A corrupt grant must never authorize a request.
    pub fn start_planner(&self) -> Result<()> {
        let mut grant = self.planner.0.lock().unwrap();
        match fs::read(self.config.data_dir.join(TOKEN)) {
            Ok(bytes) => {
                *grant = Some(serde_json::from_slice(&bytes)?);
                self.publish_planner()
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    fn publish_planner(&self) -> Result<()> {
        let bytes = serde_json::to_vec(&serde_json::json!({"url":self.config.base_url}))?;
        write_private_atomic(&self.config.data_dir.join(LINK), &bytes)?;
        Ok(())
    }

    pub fn remove_planner_link(&self) -> Result<()> {
        let path = self.config.data_dir.join(LINK);
        if let Ok(bytes) = fs::read(&path)
            && let Ok(link) = serde_json::from_slice::<serde_json::Value>(&bytes)
            && link["url"] == self.config.base_url
        {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    pub fn planner_created_at(&self) -> Option<String> {
        self.planner
            .0
            .lock()
            .unwrap()
            .as_ref()
            .map(|g| g.created_at.clone())
    }

    pub fn planner_matches(&self, candidate: &str) -> bool {
        candidate.starts_with("orbyn_planner_")
            && self
                .planner
                .0
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|g| secrets_match(candidate, &g.sha256))
    }

    pub fn issue_planner(&self) -> Result<String> {
        let token = format!("orbyn_planner_{}", random_token()?);
        let next = Grant {
            sha256: sha256_hex(token.as_bytes()),
            created_at: now(),
        };
        let mut grant = self.planner.0.lock().unwrap();
        write_private_atomic(
            &self.config.data_dir.join(TOKEN),
            &serde_json::to_vec(&next)?,
        )?;
        *grant = Some(next);
        self.clear_planner_pulls();
        if let Err(error) = self.publish_planner() {
            *grant = None;
            fs::remove_file(self.config.data_dir.join(TOKEN))?;
            return Err(error);
        }
        Ok(token)
    }

    pub fn revoke_planner(&self) -> Result<()> {
        let mut grant = self.planner.0.lock().unwrap();
        match fs::remove_file(self.config.data_dir.join(TOKEN)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        *grant = None;
        self.clear_planner_pulls();
        self.remove_planner_link()
    }
}

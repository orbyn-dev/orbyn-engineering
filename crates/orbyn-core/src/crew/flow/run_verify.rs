//! Local Ed25519 signing and verification of finished Crew run proofs (`docs/crew-run-page.md`, frame `runpage-verify`).
//!
//! When a work task ends with a final `CrewResult`, the core signs a canonical SHA-256 digest of the task's
//! content-addressed proof objects (`brief`, `result`, cited `evidence`) with this device's private signing key
//! (`<data_dir>/crew-signing.key`, protected from workers). `Core::crew_flow_run_verify` checks the stored signature
//! and re-hashes the underlying objects on demand, returning `verified` with the signed timestamp, `mismatch` when any
//! hash or signature fails, or `unsigned` when this device never signed the run.

use std::io::ErrorKind;
use std::path::PathBuf;

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use orbyn_contracts as wire;
use orbyn_contracts::{Brief, CrewObject, CrewResult};

use crate::app::Core;
use crate::crew::{valid_id, wire_name};
use crate::error::{CoreError, Result};
use crate::store::{CrewRunSignature, CrewTask};
use crate::util::{from_hex, hex, now, random_bytes, sha256_hex, write_private_atomic};

const SIGNING_KEY_FILE: &str = "crew-signing.key";
const PROOF_DOMAIN: &str = "orbyn-run-proof-v1:";

fn unsigned() -> wire::FlowRunVerifyResult {
    wire::FlowRunVerifyResult {
        status: wire::FlowRunVerifyStatus::Unsigned,
        signed_at: None,
    }
}

fn mismatch() -> wire::FlowRunVerifyResult {
    wire::FlowRunVerifyResult {
        status: wire::FlowRunVerifyStatus::Mismatch,
        signed_at: None,
    }
}

enum LocalKey {
    Present(VerifyingKey),
    Absent,
    Damaged,
}

impl Core {
    fn signing_key_path(&self) -> PathBuf {
        self.config.data_dir.join(SIGNING_KEY_FILE)
    }

    fn load_or_create_signing_key(&self) -> Result<SigningKey> {
        let _guard = self
            .crew
            .run_signing_lock
            .lock()
            .map_err(|_| CoreError::Internal("run signing lock poisoned".into()))?;
        let path = self.signing_key_path();
        match std::fs::read_to_string(&path) {
            Ok(text) => parse_signing_key(&text),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                let seed = random_bytes::<32>()?;
                write_private_atomic(&path, hex(&seed).as_bytes())?;
                Ok(SigningKey::from_bytes(&seed))
            }
            Err(error) => Err(error.into()),
        }
    }

    fn load_verifying_key(&self) -> Result<LocalKey> {
        let _guard = self
            .crew
            .run_signing_lock
            .lock()
            .map_err(|_| CoreError::Internal("run signing lock poisoned".into()))?;
        let path = self.signing_key_path();
        match std::fs::read_to_string(&path) {
            Ok(text) => match parse_signing_key(&text) {
                Ok(key) => Ok(LocalKey::Present(key.verifying_key())),
                Err(_) => Ok(LocalKey::Damaged),
            },
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(LocalKey::Absent),
            Err(error) => Err(error.into()),
        }
    }

    /// Signs a finished work task's final `CrewResult` with this device's Ed25519 signing key.
    pub(crate) fn sign_run_proof(&self, task: &CrewTask, result: &CrewResult) -> Result<()> {
        if !result.r#final || !self.store.crew_task_is_work(&task.id)? {
            return Ok(());
        }
        let brief = self
            .store
            .crew_brief(&task.id)?
            .ok_or_else(|| CoreError::Internal("final crew task has no brief to sign".into()))?;
        let digest = proof_digest(task, &brief, result)?;
        let signing_key = self.load_or_create_signing_key()?;
        let message = format!("{PROOF_DOMAIN}{digest}");
        let signature = signing_key.sign(message.as_bytes());
        self.store.record_crew_run_signature(&CrewRunSignature {
            task_id: task.id.clone(),
            result_id: result.id.as_str().to_owned(),
            digest,
            signature: hex(&signature.to_bytes()),
            public_key: hex(&signing_key.verifying_key().to_bytes()),
            signed_at: now(),
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn sign_run_proof_for_test(&self, task: &CrewTask, result: &CrewResult) -> Result<()> {
        self.sign_run_proof(task, result)
    }

    /// Verifies a Crew run's signed proof on this device (`POST /api/crew/flow/runs/{id}/verify`).
    /// Never modifies state or starts a process.
    pub fn crew_flow_run_verify(&self, id: &str) -> Result<wire::FlowRunVerifyResult> {
        self.crew_preview_only()?;
        valid_id(id)?;
        let task = match self.store.crew_task(id)? {
            Some(task) => task,
            None => self
                .store
                .crew_task_by_run_id(id)?
                .ok_or_else(|| CoreError::NotFound("task".into()))?,
        };
        if !self.store.crew_task_is_work(&task.id)? {
            return Err(CoreError::NotFound("task".into()));
        }
        let Some(stored) = self.store.crew_run_signature(&task.id)? else {
            return Ok(unsigned());
        };
        let verifying_key = match self.load_verifying_key()? {
            LocalKey::Present(key) => key,
            LocalKey::Absent => return Ok(unsigned()),
            LocalKey::Damaged => return Ok(mismatch()),
        };
        let Some(stored_key_bytes) =
            from_hex(&stored.public_key).and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
        else {
            return Ok(mismatch());
        };
        if stored_key_bytes != verifying_key.to_bytes() {
            return Ok(unsigned());
        }

        let Ok(Some(brief)) = self.store.crew_brief(&task.id) else {
            return Ok(mismatch());
        };
        if brief.validate().is_err()
            || CrewObject::Brief(brief.clone()).computed_id().ok().as_ref() != Some(&brief.id)
            || brief.id.as_str() != task.id
        {
            return Ok(mismatch());
        }

        let Ok(results) = self.store.crew_results(&task.id) else {
            return Ok(mismatch());
        };
        let Some(result) = results
            .iter()
            .find(|result| result.id.as_str() == stored.result_id)
        else {
            return Ok(mismatch());
        };
        if result.validate().is_err()
            || CrewObject::Result(result.clone())
                .computed_id()
                .ok()
                .as_ref()
                != Some(&result.id)
            || !result.r#final
            || wire_name(&result.state) != task.state
        {
            return Ok(mismatch());
        }

        let Ok(evidence) = self.store.crew_evidence(&task.id) else {
            return Ok(mismatch());
        };
        for check in &result.checks {
            let Some(item) = evidence.iter().find(|item| item.id == check.evidence) else {
                return Ok(mismatch());
            };
            if item.validate().is_err()
                || CrewObject::Evidence(item.clone())
                    .computed_id()
                    .ok()
                    .as_ref()
                    != Some(&item.id)
            {
                return Ok(mismatch());
            }
        }

        let Ok(expected_digest) = proof_digest(&task, &brief, result) else {
            return Ok(mismatch());
        };
        if expected_digest != stored.digest {
            return Ok(mismatch());
        }
        let Some(sig_bytes) =
            from_hex(&stored.signature).and_then(|bytes| <[u8; 64]>::try_from(bytes).ok())
        else {
            return Ok(mismatch());
        };
        let message = format!("{PROOF_DOMAIN}{}", stored.digest);
        if verifying_key
            .verify(message.as_bytes(), &Signature::from_bytes(&sig_bytes))
            .is_err()
        {
            return Ok(mismatch());
        }
        if stored.signed_at.trim().is_empty() {
            return Ok(mismatch());
        }
        Ok(wire::FlowRunVerifyResult {
            status: wire::FlowRunVerifyStatus::Verified,
            signed_at: Some(stored.signed_at),
        })
    }
}

fn parse_signing_key(text: &str) -> Result<SigningKey> {
    let seed = from_hex(text.trim())
        .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
        .ok_or_else(|| CoreError::StoredDataDamaged("crew signing key is damaged".into()))?;
    Ok(SigningKey::from_bytes(&seed))
}

fn proof_digest(task: &CrewTask, brief: &Brief, result: &CrewResult) -> Result<String> {
    let mut evidence_ids: Vec<&str> = result
        .checks
        .iter()
        .map(|check| check.evidence.as_str())
        .collect();
    evidence_ids.sort_unstable();
    let payload = serde_json::json!({
        "v": 1,
        "task": task.id,
        "crew": task.crew_id,
        "run_id": task.run_id,
        "state": task.state,
        "brief": brief.id.as_str(),
        "result": result.id.as_str(),
        "commit": result.commit.as_ref().map(|commit| commit.as_str()),
        "evidence": evidence_ids,
    });
    let canonical = orbyn_contracts::canonical_json(&payload)
        .map_err(|error| CoreError::Internal(format!("canonical proof payload failed: {error}")))?;
    Ok(format!("sha256:{}", sha256_hex(canonical.as_bytes())))
}

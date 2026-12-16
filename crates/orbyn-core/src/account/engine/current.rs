//! The pinned SDK's pending_approval() drops the device half of this response.
//! Keep both halves from one authenticated read so an absent approval is unambiguous.
use orbyn_device_client as dc;
use sha2::{Digest, Sha256};

use super::account::EngineAccount;
use super::errors::map;
use crate::account::api::{PendingApproval, SessionInfo, SignInOutcome};
use crate::account::device_api::DeviceError;

#[derive(serde::Deserialize)]
pub(super) struct Current {
    pub device: dc::Device,
    deletion_scheduled_at: Option<String>,
    pub approval: Option<dc::PendingApproval>,
}

/// Never persist a second bearer. A new login on the same device invalidates the old poll.
#[derive(PartialEq, Eq)]
pub(super) struct Binding {
    account: String,
    device: String,
    email: String,
    digest: [u8; 32],
}

impl Binding {
    pub(super) fn load(store: &impl dc::KeyStore) -> Result<Option<Self>, DeviceError> {
        let Some(identity) = store
            .load()
            .map_err(|_| DeviceError::Server { retryable: true })?
        else {
            return Ok(None);
        };
        Ok(identity.session.as_ref().map(|session| Self {
            account: identity.account_id.clone(),
            device: identity.device_id.clone(),
            email: identity.email.clone(),
            digest: Sha256::digest(session.token.as_bytes()).into(),
        }))
    }

    pub(super) fn check(&self, store: &impl dc::KeyStore) -> Result<(), DeviceError> {
        if Self::load(store)?.as_ref() == Some(self) {
            Ok(())
        } else {
            Err(DeviceError::RequestGone)
        }
    }

    pub(super) fn session(&self, name: &str) -> SessionInfo {
        SessionInfo {
            email: self.email.clone(),
            device_id: self.device.clone(),
            device_name: name.to_owned(),
        }
    }
}

impl<T: dc::DeviceApi + 'static, S: dc::KeyStore + 'static, C: dc::Clock + 'static>
    EngineAccount<T, S, C>
{
    pub(super) async fn current(&self, binding: &Binding) -> Result<Current, DeviceError> {
        let client = &self.shared.client;
        let bearer = client
            .store()
            .load()
            .map_err(|_| DeviceError::Server { retryable: true })?
            .and_then(|identity| identity.session.as_ref().map(|s| s.token.clone()))
            .filter(|token| Sha256::digest(token.as_bytes())[..] == binding.digest)
            .ok_or(DeviceError::RequestGone)?;
        let response = client
            .api()
            .send(dc::Request {
                method: dc::Method::Get,
                path: "/v1/devices/current".into(),
                bearer: Some(bearer),
                body: None,
            })
            .await
            .map_err(map)?;
        binding.check(client.store())?;
        match response.status {
            200 => {}
            401 => return Err(DeviceError::Unauthorized),
            410 => return Err(DeviceError::ApprovalExpired),
            429 => {
                return Err(map(dc::DeviceError::RateLimited {
                    retry_after: response.retry_after.map(std::time::Duration::from_secs),
                }));
            }
            status => {
                return Err(DeviceError::Server {
                    retryable: status >= 500,
                });
            }
        }
        let current: Current = serde_json::from_slice(&response.body)
            .map_err(|_| DeviceError::Server { retryable: false })?;
        if !current.device.current
            || current.device.id != binding.device
            || current
                .approval
                .as_ref()
                .is_some_and(|a| a.device_id != binding.device)
        {
            return Err(DeviceError::RequestGone);
        }
        if current.deletion_scheduled_at.is_some() {
            return Err(DeviceError::DeletionScheduled);
        }
        Ok(current)
    }

    pub(super) async fn restored(&self) -> Result<Option<SignInOutcome>, DeviceError> {
        let Some(binding) = Binding::load(self.shared.client.store())? else {
            return Ok(None);
        };
        let current = self.current(&binding).await?;
        drop(self.shared.engine().await?);
        binding.check(self.shared.client.store())?;
        match current.device.state {
            dc::DeviceState::Trusted => Ok(Some(SignInOutcome::Signed(
                binding.session(&self.device_name),
            ))),
            dc::DeviceState::Pending => {
                let created = time::OffsetDateTime::parse(
                    &current.device.created_at,
                    &time::format_description::well_known::Rfc3339,
                )
                .map_err(|_| DeviceError::ApprovalExpired)?;
                let age = crate::util::unix_now().saturating_sub(created.unix_timestamp());
                let elapsed = std::time::Duration::from_secs(age.try_into().unwrap_or(0));
                if elapsed >= crate::account::APPROVAL_LIFETIME {
                    return Err(DeviceError::ApprovalExpired);
                }
                let request_id = current.device.id;
                *self.joining.lock().await =
                    Some(super::approval::Joining::new(request_id.clone(), binding));
                Ok(Some(SignInOutcome::AwaitingApproval(PendingApproval {
                    request_id,
                    elapsed,
                })))
            }
        }
    }
}

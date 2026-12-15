//! The approval flow over the real client, mapped to the app's request and digits screens.
//!
//! **Trusted device.** The Engine has no "approve this request": the trusted device starts an
//! approval itself (`start_approval`), waits until the new device joined and the digits exist
//! (`approval_state`: `Waiting`, then `Digits`), and confirms (`confirm_approval`) or denies
//! (`deny_approval`). The request in the list is an untrusted entry of `devices()`; its id is that
//! device's id. Allow does all of that and answers with the digits; Cancel on the digits removes
//! the device, which is the only way left to close an approval that was confirmed.
//!
//! **New device.** `pending_approval` shows an approval once a trusted device started one,
//! `join_approval` answers it, `device_digits` yields the digits, and `finish_approval` takes the
//! person's typed digits: the two-way check. It is never called without typed digits. The typed
//! digits are compared here first, with the app's three tries, because the Engine cancels the
//! approval on any one mismatch.
//!
//! No digit is formatted, logged or put in an error. The trusted side's digits reach the screen
//! only through the approve answer; the new device's are kept in a redacting holder.

use std::sync::atomic::{AtomicBool, Ordering};

use orbyn_device_client as dc;

use super::account::EngineAccount;
use super::current::Binding;
use super::errors::map;
use crate::account::api::{ApprovalDigits, ApprovalStatus, IncomingApproval, SessionInfo};
use crate::account::device_api::DeviceError;
use crate::account::digits::{self, Check, Issued};

/// A request older than this is not listed: the new device gave up on its own clock.
const LISTED_FOR: std::time::Duration = crate::account::APPROVAL_LIFETIME;

/// This computer's own request to sign in, as the new device.
pub(super) struct Joining {
    request_id: String,
    pub(super) binding: Binding,
    approval_id: Option<String>,
    joined: Option<dc::JoinedApproval>,
    /// What the trusted device shows, with the tries left for the typed check.
    digits: Option<Issued>,
    /// The text the Engine gave, passed back to its own check once ours has passed.
    engine_text: Option<ApprovalDigits>,
    /// Where a cancel on its way leaves its mark, so a cancel that is dropped can release it
    /// without taking the slot's lock.
    cancel: std::sync::Arc<CancelFlags>,
    /// Tells this request from a later one that reuses the id.
    serial: u64,
}

static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Joining {
    pub(super) fn new(request_id: String, binding: Binding) -> Self {
        Self {
            request_id,
            binding,
            approval_id: None,
            joined: None,
            digits: None,
            engine_text: None,
            cancel: std::sync::Arc::default(),
            serial: SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
    }
}

/// What is known about a cancel of this request. Both marks are atomics rather than fields
/// behind the slot's lock: a cancel future can be dropped while a poll holds that lock, and the
/// request must not stay marked as cancelling until the ten-minute expiry because of it.
#[derive(Default)]
struct CancelFlags {
    /// A cancel is on its way to the Engine: the slot stays, so nothing else reads the request
    /// as gone, and polls and digits wait for the answer.
    on_its_way: AtomicBool,
    /// The Engine did not take a cancel and its handle is spent: the approval ends on its own
    /// clock, so nothing is joined again and the next cancel only lets go.
    not_sent: AtomicBool,
}

impl CancelFlags {
    /// Polls and typed digits find the request neither finished nor gone.
    fn waiting(&self) -> bool {
        self.on_its_way.load(Ordering::SeqCst) || self.not_sent.load(Ordering::SeqCst)
    }

    /// The cancel is over without the Engine taking it: its handle is spent, so the request
    /// waits out its clock instead of being read as gone or as finished.
    fn release(&self) {
        self.not_sent.store(true, Ordering::SeqCst);
        self.on_its_way.store(false, Ordering::SeqCst);
    }
}

/// If a cancel is dropped while the Engine is asked, its answer is unknown and its handle is
/// spent: the request is marked as a cancel that was not sent, rather than as one on its way.
struct CancelGuard {
    flags: std::sync::Arc<CancelFlags>,
    armed: bool,
}

impl Drop for CancelGuard {
    fn drop(&mut self) {
        if self.armed {
            // No lock is taken here: one held by a poll right now must not leave the mark set.
            self.flags.release();
        }
    }
}

fn only_digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

impl<T, S, C> EngineAccount<T, S, C>
where
    T: dc::DeviceApi + 'static,
    S: dc::KeyStore + 'static,
    C: dc::Clock + 'static,
{
    // ---- the new device ----

    /// A test plays the sign-in that left this device pending: the request is its own id.
    #[cfg(test)]
    pub(crate) async fn expect_approval(&self, request_id: &str) {
        *self.joining.lock().await = Some(Joining::new(
            request_id.to_owned(),
            Binding::load(self.shared.client.store()).unwrap().unwrap(),
        ));
    }

    pub(super) async fn poll_joined(
        &self,
        request_id: &str,
    ) -> Result<ApprovalStatus, DeviceError> {
        let mut slot = self.joining.lock().await;
        let Some(joining) = slot.as_mut().filter(|j| j.request_id == request_id) else {
            return Err(DeviceError::RequestGone);
        };
        if joining.cancel.waiting() {
            return Ok(ApprovalStatus::Waiting);
        }
        let client = &self.shared.client;
        let current = match self.current(&joining.binding).await {
            Err(DeviceError::Unauthorized) => return Err(DeviceError::RequestGone),
            result => result?,
        };
        if current.device.id != request_id {
            return Err(DeviceError::RequestGone);
        }
        if current.device.state == dc::DeviceState::Trusted {
            return Ok(ApprovalStatus::Trusted(
                joining.binding.session(&self.device_name),
            ));
        }
        let Some(view) = current.approval else {
            // Nothing is started yet, or it was cancelled, answered or timed out after we joined.
            return if joining.approval_id.is_some() {
                Err(DeviceError::RequestGone)
            } else {
                Ok(ApprovalStatus::Waiting)
            };
        };
        if joining
            .approval_id
            .as_ref()
            .is_some_and(|id| *id != view.id)
        {
            return Err(DeviceError::RequestGone);
        }
        if joining.approval_id.is_some() && joining.joined.is_none() {
            return Err(DeviceError::RequestGone);
        }
        if joining.joined.is_none() {
            let guard = self.shared.engine().await?;
            let Some(engine) = guard.as_ref() else {
                return Err(DeviceError::Unauthorized);
            };
            match client.join_approval(engine).await.map_err(map)? {
                Some(joined) => {
                    if joined.id() != view.id {
                        return Err(DeviceError::RequestGone);
                    }
                    joining.approval_id = Some(view.id.clone());
                    joining.joined = Some(joined);
                }
                None => return Ok(ApprovalStatus::Waiting),
            }
        }
        // The digits are asked for only once the approver revealed and signed: typing them before
        // that would have the Engine cancel the approval.
        if view.signature.is_none() || view.approver_nonce.is_none() {
            return Ok(ApprovalStatus::Waiting);
        }
        if joining.digits.is_none() {
            let Some(joined) = joining.joined.as_ref() else {
                return Ok(ApprovalStatus::Waiting);
            };
            match client.device_digits(joined).await.map_err(map)? {
                Some(text) => {
                    joining.digits = Some(Issued::new(only_digits(&text), digits::LIFETIME));
                    joining.engine_text = Some(ApprovalDigits::new(text));
                }
                None => return Ok(ApprovalStatus::Waiting),
            }
        }
        joining.binding.check(client.store())?;
        let locked = joining.digits.as_ref().is_some_and(|d| d.tries_left() == 0);
        Ok(if locked {
            ApprovalStatus::Locked
        } else {
            ApprovalStatus::Allowed
        })
    }

    pub(super) async fn cancel_joined(&self, request_id: &str) -> Result<(), DeviceError> {
        let mut slot = self.joining.lock().await;
        let Some(joining) = slot.as_mut().filter(|j| j.request_id == request_id) else {
            return Ok(());
        };
        // Another cancel is on its way: its answer is not known yet.
        if joining.cancel.on_its_way.load(Ordering::SeqCst) {
            return Err(DeviceError::Server { retryable: true });
        }
        // Before the Engine's approval was joined there is nothing on the server to cancel;
        // after a cancel it did not take, the handle is spent and the approval ends on its own.
        let Some(joined) = joining.joined.take() else {
            if joining.binding.check(self.shared.client.store()).is_ok() {
                let _ = self.shared.forget().await;
            }
            *slot = None;
            return Ok(());
        };
        // The slot stays while the Engine is asked: a poll or the digits find the request
        // still there and wait, instead of reading it as gone.
        joining.cancel.on_its_way.store(true, Ordering::SeqCst);
        let flags = std::sync::Arc::clone(&joining.cancel);
        let serial = joining.serial;
        drop(slot);
        let mut guard = CancelGuard { flags, armed: true };
        let result = self.shared.client.deny_joined(joined).await.map_err(map);
        guard.armed = false;
        let mut slot = self.joining.lock().await;
        // Only the entry this cancel started is touched: a later request may hold the slot.
        if let Some(joining) = slot.as_mut().filter(|j| j.serial == serial) {
            match &result {
                // An approval that is over needs nothing more.
                Ok(()) | Err(DeviceError::RequestGone | DeviceError::ApprovalRefused) => {
                    if joining.binding.check(self.shared.client.store()).is_ok() {
                        let _ = self.shared.forget().await;
                    }
                    *slot = None;
                }
                // Told to the caller, and kept so the person is not shown it as cancelled.
                Err(_) => joining.cancel.release(),
            }
        }
        result
    }

    pub(super) async fn finish_joined(
        &self,
        request_id: &str,
        typed: &ApprovalDigits,
    ) -> Result<SessionInfo, DeviceError> {
        let mut slot = self.joining.lock().await;
        let Some(joining) = slot.as_mut().filter(|j| j.request_id == request_id) else {
            return Err(DeviceError::RequestGone);
        };
        // A cancel is on its way, or the Engine did not take it: the request is neither
        // finished nor gone, so these digits are not spent on it.
        if joining.cancel.waiting() {
            return Err(DeviceError::Server { retryable: true });
        }
        joining.binding.check(self.shared.client.store())?;
        let Some(issued) = joining.digits.as_mut() else {
            return Err(DeviceError::RequestGone);
        };
        // Our own check comes first: a wrong entry here costs one of three tries and leaves the
        // approval open, where the Engine would cancel it.
        match issued.check(&only_digits(typed.expose())) {
            Check::Accepted => {}
            Check::Wrong { tries_left } => return Err(DeviceError::WrongDigits { tries_left }),
            Check::Locked | Check::Expired => {
                let joined = joining.joined.take();
                drop(slot);
                if let Some(joined) = joined {
                    let _ = self.shared.client.deny_joined(joined).await;
                }
                return Err(DeviceError::DigitsLocked);
            }
        }
        joining.digits = None;
        // Keep the binding for reconciliation if the code was accepted but the response
        // was lost. Never submit the spent comparison or its digits twice.
        let (Some(joined), Some(text)) = (joining.joined.take(), joining.engine_text.take()) else {
            return Err(DeviceError::RequestGone);
        };
        let mut guard = self.shared.engine().await?;
        let Some(engine) = guard.as_mut() else {
            return Err(DeviceError::Unauthorized);
        };
        // The Engine checks the typed digits against its own, the age, the approver's signature
        // and its endorsement, and only then sends the digits, once. Any failure closes it: an
        // approver that cannot sign what this device accepts ends here too, as a refusal.
        self.shared
            .client
            .finish_approval(engine, joined, Some(text.expose()))
            .await
            .map_err(map)?;
        self.shared.save(engine);
        drop(guard);
        joining.binding.check(self.shared.client.store())?;
        Ok(joining.binding.session(&self.device_name))
    }

    // ---- the trusted device ----

    pub(super) async fn pending_requests(&self) -> Result<Vec<IncomingApproval>, DeviceError> {
        let list = self.shared.client.devices().await.map_err(map)?;
        let now = crate::util::unix_now();
        let mut trusted = self.trusted();
        // An approval that ended leaves nothing behind: what is kept for a device is dropped once
        // the Engine no longer lists it as waiting (trusted, removed or gone).
        let waiting: std::collections::HashSet<&str> = list
            .devices
            .iter()
            .filter(|device| device.state == dc::DeviceState::Pending)
            .map(|device| device.id.as_str())
            .collect();
        let in_flight = trusted.approving.clone();
        trusted
            .dismissed
            .retain(|id| waiting.contains(id.as_str()) || in_flight.contains(id));
        trusted.confirmed.retain(|id| waiting.contains(id.as_str()));
        trusted.left.retain(|id, _| waiting.contains(id.as_str()));
        Ok(list
            .devices
            .iter()
            .filter(|device| device.state == dc::DeviceState::Pending && !device.current)
            .filter(|device| !trusted.dismissed.contains(&device.id))
            .filter(|device| recent(&device.created_at, now))
            .map(|device| IncomingApproval {
                id: device.id.clone(),
                device_name: device.name.clone(),
                // The device's own claim, a hint and never proof.
                app: device.app.map_or("", dc::DeviceApp::as_str).to_owned(),
                near: None,
                asked_at: device.created_at.clone(),
                allowed: trusted.confirmed.contains(&device.id),
                // No time left is shown until the Engine says it.
                expires_in_secs: 0,
            })
            .collect())
    }

    /// Allow: start, wait for the digits, confirm, hand the zone keys over, answer with the digits.
    /// A Don't allow that arrives at any point wins: it is checked before the signature is made and
    /// again after it, and either undoes what was done.
    pub(super) async fn allow(&self, id: &str) -> Result<ApprovalDigits, DeviceError> {
        {
            let mut trusted = self.trusted();
            if trusted.dismissed.contains(id) || !trusted.approving.insert(id.to_owned()) {
                return Err(DeviceError::RequestGone);
            }
        }
        let result = self.allow_inner(id).await;
        let mut trusted = self.trusted();
        trusted.approving.remove(id);
        if result.is_err() {
            trusted.left.remove(id);
            trusted.confirmed.remove(id);
        }
        result
    }

    fn refused(&self, id: &str) -> bool {
        self.trusted().dismissed.contains(id)
    }

    async fn allow_inner(&self, id: &str) -> Result<ApprovalDigits, DeviceError> {
        let client = &self.shared.client;
        let mut approval = {
            let guard = self.shared.engine().await?;
            let Some(engine) = guard.as_ref() else {
                return Err(DeviceError::Unauthorized);
            };
            client
                .start_approval(engine, id)
                .await
                .map_err(|error| match error {
                    // Not in the account any more, or not one this device may approve.
                    dc::DeviceError::InvalidInput(_) => DeviceError::RequestGone,
                    other => map(other),
                })?
        };
        let deadline = tokio::time::Instant::now() + self.wait;
        let digits = loop {
            match client.approval_state(&mut approval).await {
                Ok(dc::ApproverState::Digits { digits, .. }) => break digits,
                Ok(dc::ApproverState::Waiting) => {
                    if self.refused(id) || tokio::time::Instant::now() >= deadline {
                        let _ = client.deny_approval(approval).await;
                        return Err(DeviceError::RequestGone);
                    }
                    tokio::time::sleep(self.step).await;
                }
                Err(error) => return Err(map(error)),
            }
        };
        #[cfg(test)]
        self.run_hook(0);
        // Right before signing: a Don't allow that came while the digits were being fetched wins.
        if self.refused(id) {
            let _ = client.deny_approval(approval).await;
            return Err(DeviceError::RequestGone);
        }
        let mut guard = self.shared.engine().await?;
        let Some(engine) = guard.as_mut() else {
            return Err(DeviceError::Unauthorized);
        };
        // Allow, behind the password, is the person's confirmation. The new device types these
        // digits, and its Engine refuses anything else; it needs this signature to do that.
        // Display only: the Engine's count, kept for the answer, never used to decide.
        let left = client.time_left(&approval);
        client
            .confirm_approval(engine, approval)
            .await
            .map_err(map)?;
        #[cfg(test)]
        self.run_hook(1);
        // And right after: one that came while the signature was going out removes the device,
        // the only way left to close a confirmed approval.
        if self.refused(id) {
            let _ = client.remove_device(&*engine, id).await;
            return Err(DeviceError::RequestGone);
        }
        {
            let mut trusted = self.trusted();
            trusted.confirmed.insert(id.to_owned());
            match left {
                Some(left) => trusted.left.insert(id.to_owned(), left),
                None => trusted.left.remove(id),
            };
        }
        // The new device can read nothing until it holds the zone keys, and the Engine seals them
        // only to a device it lists as trusted, which is after the digits are typed: they go on
        // the next pass.
        self.shared.owe_keys(id);
        self.shared.save(engine);
        Ok(ApprovalDigits::new(digits))
    }

    /// Don't allow. An approval being started is given up by the Allow that runs it. Otherwise the
    /// approver starts one and denies it at once, which closes it on the new device immediately
    /// and needs no recent sign-in. If one cannot be started the request stays listed and the
    /// error is returned, so the screen shows it and the person can try again. After an Allow was
    /// confirmed, Cancel removes the device, so the digits finish nothing.
    pub(super) async fn refuse(&self, id: &str) -> Result<(), DeviceError> {
        let (running, confirmed) = {
            let mut trusted = self.trusted();
            trusted.dismissed.insert(id.to_owned());
            (
                trusted.approving.contains(id),
                trusted.confirmed.contains(id),
            )
        };
        if running {
            return Ok(());
        }
        let result = self.close(id, confirmed).await;
        let mut trusted = self.trusted();
        if result.is_err() {
            // Not closed: it stays on the list so Don't allow can be tried again.
            trusted.dismissed.remove(id);
        } else {
            trusted.confirmed.remove(id);
            trusted.left.remove(id);
        }
        result
    }

    async fn close(&self, id: &str, confirmed: bool) -> Result<(), DeviceError> {
        let client = &self.shared.client;
        let guard = self.shared.engine().await?;
        let Some(engine) = guard.as_ref() else {
            return Err(DeviceError::Unauthorized);
        };
        let gone = |error| match error {
            // The request's own clock ended it: `map` keeps that apart from one a person ended.
            dc::DeviceError::InvalidInput(_) => DeviceError::RequestGone,
            other => map(other),
        };
        if confirmed {
            return client.remove_device(engine, id).await.map_err(gone);
        }
        match client.start_approval(engine, id).await {
            Ok(approval) => client.deny_approval(approval).await.map_err(gone),
            // Nothing to close: the device is not in the account any more.
            Err(dc::DeviceError::InvalidInput(_)) => Ok(()),
            Err(error) => Err(map(error)),
        }
    }

    /// A test plays a Don't allow arriving at a chosen point of an Allow.
    #[cfg(test)]
    fn run_hook(&self, at: usize) {
        let hook = self
            .hooks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)[at]
            .take();
        if let Some(hook) = hook {
            hook(&mut self.trusted());
        }
    }
}

/// Whether a device asked less than ten minutes ago. A time that cannot be read is kept.
fn recent(created_at: &str, now: i64) -> bool {
    time::OffsetDateTime::parse(created_at, &time::format_description::well_known::Rfc3339).map_or(
        true,
        |at| {
            now.saturating_sub(at.unix_timestamp())
                <= i64::try_from(LISTED_FOR.as_secs()).unwrap_or(600)
        },
    )
}

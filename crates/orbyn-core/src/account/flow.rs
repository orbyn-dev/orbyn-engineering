//! The account's actions: sign-up, sign-in, "Confirm it's you", devices, sync control
//! and sign-out. Every call goes to the [`Backend`]; under the `Off` gate, or with no
//! backend, each answers `account_disabled` before anything else happens.

use std::time::{Duration, Instant};

use orbyn_contracts::{
    AccountConnectState, AccountConnectSummary, AccountDevice, AccountReason, AccountSessionView,
    AccountSignInOutcome, AccountSyncKind, AccountSyncView, AccountView,
};

use super::api::{Backend, Password, SessionInfo, SignInOutcome, refusal};
use super::codes::{normalize_email_code, normalize_invite};
use super::device_api::DeviceError;
use super::status::{PauseReason, SignOutReason, SyncState};
use super::sync::{SyncHandle, SyncTiming};
use super::{AccountCenter, AccountGate, FirstSync, settings_record};

mod approval;
mod compute;
mod confirm;
use crate::error::{CoreError, Result};
pub use approval::APPROVAL_LIFETIME;
use approval::{Approval, Connect};
pub(in crate::account) use confirm::Grant;

/// How long a typed password counts for the sensitive actions.
pub const CONFIRM_WINDOW: Duration = Duration::from_secs(10 * 60);
/// Wrong two-factor codes in a row that close the sign-in.
pub const SECOND_FACTOR_TRIES: u8 = 5;
/// Wrong emailed codes in a row after which the core refuses every code until a new one is
/// sent. The Engine counts too; this keeps the app bounded whatever the server does.
pub const EMAIL_CODE_TRIES: u8 = 5;
/// The shortest password a new account takes. Nothing else about it is checked.
pub const PASSWORD_MIN_CHARS: usize = 12;

/// The action a "Confirm it's you" confirmation is for. One confirmation is for exactly one
/// action, and for one device when it removes a device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfirmFor {
    RemoveDevice(String),
    SignOutEverywhere,
    /// Let the new device with this request id sign in.
    ApproveDevice(String),
    /// Join this computer's settings to the account's by this choice (never `Combine`, which
    /// needs no password).
    ConnectSettings(FirstSync),
}

/// Proof that the password was typed again, in the last ten minutes, for this one action.
/// Only [`AccountCenter::require_confirmed`] makes one, and it uses the confirmation up. Every
/// account action that removes a device or ends other sessions takes one, so no route can
/// skip it.
#[derive(Debug)]
pub struct Confirmed {
    action: ConfirmFor,
}

/// What the person knows about their session having ended.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Ended {
    /// They were told, or dismissed the notice.
    seen: bool,
    /// They ended every session themselves, so there is nothing to tell them.
    own: bool,
}

#[derive(Default)]
pub(super) struct Inner {
    session: Option<SessionInfo>,
    approval: Option<Approval>,
    connect: Connect,
    /// The first sync of a joined computer ended, and its summary has not been closed yet.
    summary_pending: bool,
    /// Wrong codes so far, while a sign-in waits for its second factor.
    second_factor: Option<u8>,
    /// Wrong emailed codes since the last code was sent, while a sign-up waits for its code.
    email_code_wrong: u8,
    sync: Option<SyncHandle>,
    paused: bool,
    deletion_scheduled: bool,
    /// A late answer for an older request left a session in the Engine while a newer request
    /// still needed its state: that session is ended once the newer request ends unsigned.
    owed_sign_out: bool,
}

fn invalid(code: &'static str, message: &str) -> CoreError {
    CoreError::Account {
        code,
        message: message.to_owned(),
        retry_after_secs: None,
        tries_left: None,
    }
}

impl AccountCenter {
    fn backend(&self) -> Result<&Backend> {
        match (self.gate, &self.backend) {
            (AccountGate::Off, _) | (_, None) => Err(CoreError::AccountDisabled),
            (_, Some(backend)) => Ok(backend),
        }
    }

    /// The gate is on and a backend answers. Nothing of the account shows otherwise.
    pub fn available(&self) -> bool {
        self.backend().is_ok()
    }

    /// An error from an authenticated call; a session the server ended signs out here.
    async fn guard<T>(&self, result: std::result::Result<T, DeviceError>) -> Result<T> {
        match result {
            Ok(value) => Ok(value),
            Err(error) => {
                match error {
                    DeviceError::Unauthorized => {
                        self.end_session(SignOutReason::SessionEnded).await
                    }
                    DeviceError::AccountGone => self.end_session(SignOutReason::AccountGone).await,
                    DeviceError::DeletionScheduled => {
                        self.inner.lock().await.deletion_scheduled = true;
                    }
                    _ => {}
                }
                Err(refusal(&error))
            }
        }
    }

    fn ended_lock(&self) -> std::sync::MutexGuard<'_, Ended> {
        self.ended
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The person was told, or dismissed it: it is not said again for this ended session.
    pub async fn ended_seen(&self) -> Result<()> {
        self.backend()?;
        // Only an ended session can be dismissed: a call while signed in, from a stale tab or an
        // engine, must not hide the next real notice.
        let ended = matches!(
            self.status.current().state,
            SyncState::SignedOut {
                reason: Some(SignOutReason::SessionEnded)
            }
        );
        if ended {
            self.ended_lock().seen = true;
        }
        Ok(())
    }

    async fn end_session(&self, reason: SignOutReason) {
        // The service ended the session or the account is gone: the keys go too.
        if let Ok(backend) = self.backend() {
            backend.account.wipe_keys().await;
        }
        let mut inner = self.inner.lock().await;
        self.forget(&mut inner).await;
        let _ = self.store.clear_peer_usage_snapshots();
        self.status.update(|status| {
            status.state = SyncState::SignedOut {
                reason: Some(reason),
            }
        });
    }

    /// Stops sync and forgets the session. Settings and the outbox stay.
    async fn forget(&self, inner: &mut Inner) {
        if let Some(handle) = inner.sync.take() {
            handle.stop().await;
        }
        *self
            .active_api
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        *inner = Inner::default();
        self.forget_confirmation();
    }

    /// Only an enabled backend may resume. A live sign-in, including MFA, always wins.
    async fn restore_on_startup(&self, backend: &Backend) {
        if self.startup_checked.get().is_some() {
            return;
        }
        let Ok(_gate) = self.cancelling.try_lock() else {
            return;
        };
        if self.startup_checked.get().is_some() {
            return;
        }
        match backend.account.restore_session().await {
            Ok(Some(SignInOutcome::Signed(session))) => {
                if self.established(session, true).await.is_err() {
                    return;
                }
            }
            Ok(Some(SignInOutcome::AwaitingApproval(pending))) => {
                self.status.update(|s| s.state = SyncState::SigningIn);
                self.await_approval(pending).await;
            }
            Err(DeviceError::Unauthorized | DeviceError::ApprovalExpired) => {
                self.end_session(SignOutReason::SessionEnded).await;
            }
            Err(DeviceError::AccountGone) => self.end_session(SignOutReason::AccountGone).await,
            Err(DeviceError::DeletionScheduled) => {
                self.inner.lock().await.deletion_scheduled = true;
                self.status.update(|status| {
                    status.state = SyncState::Paused {
                        reason: PauseReason::DeletionScheduled,
                    };
                });
            }
            Err(_) => return,
            Ok(None | Some(SignInOutcome::SecondFactor)) => {}
        }
        let _ = self.startup_checked.set(());
    }

    pub async fn view(&self, platform: &str) -> AccountView {
        if let Ok(backend) = self.backend() {
            self.restore_on_startup(backend).await;
        }
        let backend = self.backend().ok();
        let mut inner = self.inner.lock().await;
        let status = self.status.current();
        // The sync worker already wiped the revoked keys. Drop its cached identity too.
        if inner.session.is_some()
            && matches!(status.state, SyncState::SignedOut { reason: Some(_) })
        {
            self.forget(&mut inner).await;
        }
        let (kind, reason, offline_since, retry) = match &status.state {
            SyncState::SignedOut { reason } => (
                AccountSyncKind::SignedOut,
                reason.map(|reason| match reason {
                    SignOutReason::SessionEnded => AccountReason::SessionEnded,
                    SignOutReason::AccountGone => AccountReason::AccountGone,
                }),
                None,
                None,
            ),
            SyncState::SigningIn => (AccountSyncKind::SigningIn, None, None, None),
            SyncState::NotConnected => (AccountSyncKind::NotConnected, None, None, None),
            SyncState::Online => (AccountSyncKind::Online, None, None, None),
            SyncState::Syncing => (AccountSyncKind::Syncing, None, None, None),
            SyncState::Offline { since_unix } => {
                (AccountSyncKind::Offline, None, Some(*since_unix), None)
            }
            SyncState::Throttled { retry_after_secs } => (
                AccountSyncKind::Throttled,
                None,
                None,
                Some(*retry_after_secs),
            ),
            SyncState::Paused { reason } => (
                AccountSyncKind::Paused,
                Some(match reason {
                    PauseReason::ByPerson => AccountReason::ByPerson,
                    PauseReason::ProtectionAdvanced => AccountReason::ProtectionAdvanced,
                    PauseReason::DeletionScheduled => AccountReason::DeletionScheduled,
                    PauseReason::InvalidKeyboardFile => AccountReason::InvalidKeyboardFile,
                    PauseReason::ZoneFailed => AccountReason::ZoneFailed,
                    PauseReason::TooLarge => AccountReason::TooLarge,
                }),
                None,
                None,
            ),
        };
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        AccountView {
            available: backend.is_some(),
            invite_required: backend.is_some_and(|b| b.account.invite_required()),
            platform: platform.to_owned(),
            session: inner.session.as_ref().map(|session| AccountSessionView {
                email: session.email.clone(),
                device_name: session.device_name.clone(),
            }),
            needs_second_factor: inner.second_factor.is_some(),
            approval: inner
                .approval
                .as_ref()
                .map(|approval| self.approval_view(approval)),
            ended_notice: matches!(
                status.state,
                SyncState::SignedOut {
                    reason: Some(SignOutReason::SessionEnded)
                }
            ) && {
                let ended = self.ended_lock();
                !ended.seen && !ended.own
            },
            connect: match inner.connect {
                Connect::Connected => AccountConnectState::Connected,
                Connect::Needed => AccountConnectState::Needed,
                Connect::Declined => AccountConnectState::Declined,
            },
            connect_summary: (inner.summary_pending
                && matches!(status.state, SyncState::Online)
                && status.waiting == 0)
                .then(|| AccountConnectSummary {
                    synced: u32::try_from(
                        self.store
                            .account_field_count(settings_record::ZONE)
                            .unwrap_or(0),
                    )
                    .unwrap_or(u32::MAX),
                }),
            deletion_scheduled: inner.deletion_scheduled
                || reason == Some(AccountReason::DeletionScheduled),
            sync: AccountSyncView {
                kind,
                reason,
                offline_since,
                retry_after_secs: retry,
                waiting: count(status.waiting),
                not_synced: count(status.not_synced),
                conflicts: count(status.conflicts),
                last_synced: status.last_synced,
            },
        }
    }

    // Sign-up: the invite, the email, the password, the emailed code, done. The invite is checked
    // alone; the email step sends nothing; the password step creates the account and emails the
    // code; the code signs it in.

    pub async fn check_invite(&self, invite: &str) -> Result<()> {
        let backend = self.backend()?;
        let invite = normalize_invite(invite)
            .ok_or_else(|| invalid("invalid_invite", "That invite code isn't right."))?;
        backend
            .account
            .check_invite(&invite)
            .await
            .map_err(|e| refusal(&e))
    }

    /// The password step. `invite` may be empty only while sign-up is open; the server decides.
    /// The password is checked for its length only, passes through once and is never stored.
    pub async fn start_sign_up(&self, invite: &str, email: &str, password: Password) -> Result<()> {
        let backend = self.backend()?;
        let invite = if invite.trim().is_empty() && !backend.account.invite_required() {
            String::new()
        } else {
            normalize_invite(invite)
                .ok_or_else(|| invalid("invalid_invite", "That invite code isn't right."))?
        };
        let email = clean_email(email)?;
        if password.expose().chars().count() < PASSWORD_MIN_CHARS {
            return Err(invalid(
                "weak_password",
                "Use at least 12 characters for the password.",
            ));
        }
        backend
            .account
            .start_sign_up(&invite, &email, &password)
            .await
            .map_err(|e| refusal(&e))?;
        self.inner.lock().await.email_code_wrong = 0;
        Ok(())
    }

    pub async fn resend_code(&self) -> Result<()> {
        self.backend()?
            .account
            .resend_code()
            .await
            .map_err(|e| refusal(&e))?;
        self.inner.lock().await.email_code_wrong = 0;
        Ok(())
    }

    /// The emailed code, the last step: it signs the new account in. Every failure of the code
    /// answers `invalid_code` and never says why. After five wrong codes in a row none is tried
    /// until a new one is sent.
    pub async fn verify_email_code(&self, code: &str) -> Result<()> {
        let backend = self.backend()?;
        let _gate = self.cancelling.lock().await;
        let _ = self.startup_checked.set(());
        let code = normalize_email_code(code)
            .ok_or_else(|| invalid("invalid_code", "That code isn't right."))?;
        // The try is reserved under the lock that enforces the limit, as a digits entry is
        // ([`super::AccountCenter::submit_digits`]): two codes entered at once cannot both read a
        // free try and both spend the last one. A reserve that is refused takes nothing, so a
        // failed reserve leaves no try behind, and the code below gives a reserved try back only
        // once and only when the code never left this computer.
        {
            let mut inner = self.inner.lock().await;
            if inner.email_code_wrong >= EMAIL_CODE_TRIES {
                return Err(invalid("invalid_code", "That code isn't right."));
            }
            inner.email_code_wrong = inner.email_code_wrong.saturating_add(1);
        }
        match backend.account.verify_email_code(&code).await {
            Ok(session) => {
                self.inner.lock().await.email_code_wrong = 0;
                // A computer that has settings is asked how to join them, as after a sign-in: the done
                // step leads to "Connect this computer's settings" (acct-signup-done).
                self.established(session, true).await
            }
            Err(error) => {
                // A wrong code was counted by the server, and a 5xx or a rate limit reached it, so
                // those keep the try they reserved: the server's count is the one that applies.
                if !error.reached_the_server() {
                    let mut inner = self.inner.lock().await;
                    inner.email_code_wrong = inner.email_code_wrong.saturating_sub(1);
                }
                Err(refusal(&error))
            }
        }
    }

    // Sign-in

    pub async fn sign_in(&self, email: &str, password: Password) -> Result<AccountSignInOutcome> {
        let backend = self.backend()?;
        let email = clean_email(email)?;
        // Not while a cancel is on its way: it must not meet the request this one starts.
        let _one_at_a_time = self.cancelling.lock().await;
        let _ = self.startup_checked.set(());
        self.status.update(|s| s.state = SyncState::SigningIn);
        let outcome = backend.account.sign_in(&email, &password).await;
        match outcome {
            Ok(SignInOutcome::Signed(session)) => {
                self.established(session, true).await?;
                Ok(AccountSignInOutcome::Signed)
            }
            Ok(SignInOutcome::SecondFactor) => {
                let mut inner = self.inner.lock().await;
                inner.approval = None;
                inner.second_factor = Some(0);
                Ok(AccountSignInOutcome::SecondFactor)
            }
            Ok(SignInOutcome::AwaitingApproval(pending)) => {
                self.await_approval(pending).await;
                Ok(AccountSignInOutcome::AwaitingApproval)
            }
            Err(error) => {
                self.status
                    .update(|s| s.state = SyncState::SignedOut { reason: None });
                Err(refusal(&error))
            }
        }
    }

    /// This computer's own request to sign in now waits for a trusted device.
    async fn await_approval(&self, pending: super::api::PendingApproval) {
        static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let mut inner = self.inner.lock().await;
        inner.second_factor = None;
        inner.approval = Some(Approval {
            request_id: pending.request_id,
            serial: SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            asked: Instant::now() - pending.elapsed,
            allowed: false,
            tries_left: None,
            spent_tries: 0,
            answer: None,
        });
    }

    /// A six-digit authenticator code or a recovery code. The fifth wrong one in a row
    /// closes the sign-in, which starts again from the password.
    pub async fn second_factor(&self, code: &str) -> Result<()> {
        let backend = self.backend()?;
        // The closed check comes after the cancel gate: a cancel either cleared the sign-in
        // before this read (refused here), or waits until this answer is in, so the backend is
        // never asked to finish a challenge the person already ended.
        let _one_at_a_time = self.cancelling.lock().await;
        if self.inner.lock().await.second_factor.is_none() {
            return Err(invalid("sign_in_closed", "Start signing in again."));
        }
        match backend.account.second_factor(code).await {
            Ok(SignInOutcome::Signed(session)) => self.established(session, true).await,
            Ok(SignInOutcome::AwaitingApproval(pending)) => {
                // A new device is still sent to a trusted one; the page follows the view.
                self.inner.lock().await.second_factor = None;
                self.await_approval(pending).await;
                Ok(())
            }
            // The factor is asked once.
            Ok(SignInOutcome::SecondFactor) => {
                Err(invalid("sign_in_closed", "Start signing in again."))
            }
            Err(DeviceError::InvalidCode) => {
                let mut inner = self.inner.lock().await;
                // A cancel that ran while the backend answered cleared the sign-in: its answer is
                // not a wrong code, and it must not reopen the sign-in (which the old
                // `map_or(1, ...)` did).
                let Some(wrong_so_far) = inner.second_factor else {
                    return Err(invalid("sign_in_closed", "Start signing in again."));
                };
                let wrong = wrong_so_far + 1;
                if wrong >= SECOND_FACTOR_TRIES {
                    inner.second_factor = None;
                    drop(inner);
                    self.status
                        .update(|s| s.state = SyncState::SignedOut { reason: None });
                    return Err(invalid("sign_in_closed", "Too many wrong codes."));
                }
                inner.second_factor = Some(wrong);
                Err(CoreError::Account {
                    code: "invalid_code",
                    message: format!(
                        "That code isn't right. {} tries left.",
                        SECOND_FACTOR_TRIES - wrong
                    ),
                    retry_after_secs: None,
                    tries_left: Some(SECOND_FACTOR_TRIES - wrong),
                })
            }
            Err(error) => Err(refusal(&error)),
        }
    }

    /// Gives up the sign-in that waits for its code or for a trusted device: the person is
    /// back at the password, or at the Account page. A request still waiting on a trusted
    /// device is ended on the service too. The sign-in stays in place while the service is
    /// asked, so it still shows as waiting; when the service does not take the cancel that
    /// is answered instead of a silent 204, and the sign-in stays open. Cancels run one at
    /// a time, so a second one is answered from what the first left.
    pub async fn cancel_second_factor(&self) -> Result<()> {
        let backend = self.backend()?.clone();
        let _one_at_a_time = self.cancelling.lock().await;
        let (factor_open, open) = {
            let inner = self.inner.lock().await;
            if inner.second_factor.is_none() && inner.approval.is_none() {
                return Ok(());
            }
            // Only a request that is still open needs the service's help to end; a sign-in
            // waiting for its code, or a request that already has its answer, is ours alone.
            (
                inner.second_factor.is_some(),
                inner
                    .approval
                    .as_ref()
                    .filter(|approval| approval.answer.is_none())
                    .map(|approval| (approval.request_id.clone(), approval.serial)),
            )
        };
        if let Some((id, _)) = &open {
            match backend.account.cancel_approval(id).await {
                Ok(()) => {}
                // The request is already over: there is nothing left to cancel.
                Err(DeviceError::RequestGone | DeviceError::ApprovalRefused) => {}
                Err(error) => return Err(refusal(&error)),
            }
        }
        // A code challenge is the service's too: clear it here so a code typed after this cancel
        // cannot finish a sign-in the person ended (the engine keeps its handle in the client).
        if factor_open {
            backend.account.cancel_second_factor().await;
        }
        let mut inner = self.inner.lock().await;
        // Only the request that was cancelled is cleared: a sign-in started meanwhile stays,
        // even when it reuses the id.
        let cleared = match (&open, &inner.approval) {
            (Some((_, serial)), Some(approval)) => approval.serial == *serial,
            // Someone else ended the request meanwhile: this cancel cleared nothing.
            (Some(_), None) => false,
            (None, _) => true,
        };
        if cleared {
            inner.approval = None;
            inner.second_factor = None;
        }
        // The request this cancel ended was the last that needed the Engine's state: a session a
        // late answer left there is ended now.
        let owed = cleared && std::mem::take(&mut inner.owed_sign_out);
        let signed_out = cleared && inner.session.is_none();
        drop(inner);
        if owed {
            let _ = backend.account.sign_out().await;
        }
        if signed_out {
            backend.account.discard_pending().await;
            self.status
                .update(|s| s.state = SyncState::SignedOut { reason: None });
        }
        Ok(())
    }

    /// Signed in: keep what the session knows and start the settings worker. Signing in is
    /// not a confirmation: each sensitive action asks for the password on its own.
    ///
    /// `ask` is true for a sign-in: on a computer that has settings and never joined this account
    /// before, sync waits until the person says how to join them. A new account has nothing to
    /// join, and a computer that joined before simply carries on.
    async fn established(&self, session: SessionInfo, ask: bool) -> Result<()> {
        let mut inner = self.inner.lock().await;
        self.established_in(&mut inner, session, ask).await
    }

    async fn established_in(
        &self,
        inner: &mut Inner,
        session: SessionInfo,
        ask: bool,
    ) -> Result<()> {
        let backend = self.backend()?.clone();
        let zone = settings_record::ZONE;
        // This data folder joined another account before: that account's record and unsent
        // changes must not follow the person into this one.
        // The key is the email, compared without case or edge spaces, until the real client
        // gives an account id (`SessionInfo` has none yet). A row from before the owner was
        // recorded belongs to whoever signs in now.
        if self.store.account_known(zone)? {
            match self.store.account_owner(zone)? {
                Some(owner) if owner.trim().eq_ignore_ascii_case(session.email.trim()) => {}
                Some(_) => self.store.account_reset(zone)?,
                None => self.store.account_claim(zone, &session.email)?,
            }
        }
        *self.ended_lock() = Ended::default();
        let ask = ask && !self.store.account_known(zone)? && self.has_settings()?;
        if let Some(old) = inner.sync.take() {
            old.stop().await;
        }
        let email = session.email.clone();
        inner.session = Some(session);
        inner.second_factor = None;
        inner.approval = None;
        inner.owed_sign_out = false;
        inner.paused = false;
        inner.deletion_scheduled = false;
        if ask {
            inner.connect = Connect::Needed;
            self.status.update(|s| s.state = SyncState::NotConnected);
        } else {
            inner.connect = Connect::Connected;
            inner.sync = Some(self.start_settings_sync(backend.device, SyncTiming::default())?);
            self.store.account_claim(zone, &email)?;
        }
        Ok(())
    }

    // Devices

    pub async fn devices(&self) -> Result<Vec<AccountDevice>> {
        let backend = self.backend()?;
        if self.inner.lock().await.session.is_none() {
            return Err(CoreError::ReauthRequired);
        }
        let list = backend.account.devices().await;
        self.guard(list).await
    }

    pub async fn remove_device(&self, confirmed: Confirmed, id: &str) -> Result<()> {
        if confirmed.action != ConfirmFor::RemoveDevice(id.to_owned()) {
            return Err(CoreError::ReauthRequired);
        }
        let result = self.backend()?.account.remove_device(id).await;
        self.guard(result).await
    }

    /// Ends every session of the account, this one too. The Engine refuses while
    /// deletion is scheduled.
    pub async fn sign_out_everywhere(&self, confirmed: Confirmed) -> Result<()> {
        if confirmed.action != ConfirmFor::SignOutEverywhere {
            return Err(CoreError::ReauthRequired);
        }
        let result = self.backend()?.account.sign_out_everywhere().await;
        self.guard(result).await?;
        // The person did this: no "you were signed out" for it.
        self.ended_lock().own = true;
        self.end_session(SignOutReason::SessionEnded).await;
        let _ = self.store.clear_peer_usage_snapshots();
        Ok(())
    }

    /// Signs out of this computer only. The session ends here first, so a failure changes nothing
    /// on this computer; the server is told once, under the same one-at-a-time gate as a cancel,
    /// so this can wait behind one. With no session there is nothing to wait for.
    pub async fn sign_out(&self, discard_unsynced: bool) -> Result<()> {
        let backend = self.backend()?.clone();
        // Nothing to end: answering at once keeps a stuck cancel from holding the person up.
        if self.inner.lock().await.session.is_none() {
            let _ = self.store.clear_peer_usage_snapshots();
            return Ok(());
        }
        let _one_at_a_time = self.cancelling.lock().await;
        let mut inner = self.inner.lock().await;
        if inner.session.is_none() {
            let _ = self.store.clear_peer_usage_snapshots();
            return Ok(());
        }
        self.forget(&mut inner).await;
        drop(inner);
        let _ = self.store.clear_peer_usage_snapshots();
        if discard_unsynced {
            self.store.account_discard_outbox(settings_record::ZONE)?;
        }
        let _ = backend.account.sign_out().await;
        self.status.publish(super::AccountStatus::default());
        Ok(())
    }

    // Sync control

    /// Sends and fetches at once: wakes the worker.
    pub async fn sync_now(&self) -> Result<()> {
        self.backend()?;
        if self.inner.lock().await.sync.is_some() {
            self.store.account_poke();
        }
        Ok(())
    }

    pub async fn pause_sync(&self) -> Result<()> {
        self.backend()?;
        let mut inner = self.inner.lock().await;
        if let Some(handle) = inner.sync.take() {
            handle.stop().await;
            *self
                .active_api
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            inner.paused = true;
            self.status.update(|s| {
                s.state = SyncState::Paused {
                    reason: PauseReason::ByPerson,
                }
            });
        }
        Ok(())
    }

    pub async fn resume_sync(&self) -> Result<()> {
        let _gate = self.cancelling.lock().await;
        let backend = self.backend()?.clone();
        let mut inner = self.inner.lock().await;
        if inner.paused
            && let Some(session) = inner.session.clone()
        {
            drop(inner);
            self.guard(backend.account.validate_session(&session).await)
                .await?;
            inner = self.inner.lock().await;
            if !inner.paused || inner.session.as_ref() != Some(&session) {
                return Err(CoreError::ReauthRequired);
            }
            inner.paused = false;
            inner.sync = Some(self.start_settings_sync(backend.device, SyncTiming::default())?);
        }
        Ok(())
    }
}

fn clean_email(email: &str) -> Result<String> {
    let email = email.trim();
    let sane = email.len() <= 254
        && email.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty() && domain.contains('.') && !email.contains(char::is_whitespace)
        });
    if sane {
        Ok(email.to_owned())
    } else {
        Err(CoreError::Invalid("Enter a valid email address.".into()))
    }
}

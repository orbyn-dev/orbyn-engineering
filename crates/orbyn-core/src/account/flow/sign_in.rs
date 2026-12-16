//! Sign-up, password and second-factor challenges, and pending sign-in cancellation.
use super::{
    AccountCenter, Approval, CoreError, DeviceError, EMAIL_CODE_TRIES, PASSWORD_MIN_CHARS, Result,
    SECOND_FACTOR_TRIES, SignInOutcome, SyncState, refusal,
};
use crate::account::api::{Password, PendingApproval};
use crate::account::codes::{normalize_email_code, normalize_invite};
use orbyn_contracts::AccountSignInOutcome;
use std::time::Instant;

fn invalid(code: &'static str, message: &str) -> CoreError {
    CoreError::Account {
        code,
        message: message.to_owned(),
        retry_after_secs: None,
        tries_left: None,
    }
}

impl AccountCenter {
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
    pub(super) async fn await_approval(&self, pending: PendingApproval) {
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

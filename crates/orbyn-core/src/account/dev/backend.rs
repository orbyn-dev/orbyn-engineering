//! In-memory account API for the local development backend.
use super::*;
use crate::account::digits::Check;
use async_trait::async_trait;
use orbyn_contracts::AccountDevice;

#[async_trait]
impl AccountApi for DevAccount {
    #[cfg(test)]
    async fn wipe_keys(&self) {
        self.wipes.fetch_add(1, Ordering::SeqCst);
    }

    fn invite_required(&self) -> bool {
        true
    }

    async fn check_invite(&self, invite: &str) -> Result<(), DeviceError> {
        if invite == INVITE_LIMITED {
            return Err(DeviceError::RateLimited {
                retry_after: Duration::from_secs(90),
            });
        }
        // Checking uses nothing up: the same good code passes any number of times.
        if invite == INVITE {
            Ok(())
        } else {
            Err(DeviceError::InviteRequired)
        }
    }

    async fn start_sign_up(
        &self,
        invite: &str,
        email: &str,
        password: &Password,
    ) -> Result<(), DeviceError> {
        self.check_invite(invite).await?;
        // The Engine answers 428 when one network starts too many sign-ups in an hour, and
        // the client then does a short proof of work. The stand-in only takes its time.
        match email {
            "busy@example.com" => tokio::time::sleep(Duration::from_millis(1500)).await,
            "hard@example.com" => {
                tokio::time::sleep(Duration::from_millis(300)).await;
                return Err(DeviceError::ProofFailed);
            }
            _ => {}
        }
        // The account is made here and the code is emailed; the sign-in waits for the code.
        self.lock().signup = Some(SignUp {
            email: email.to_owned(),
            password: password.expose().to_owned(),
            wrong_codes: 0,
        });
        Ok(())
    }

    async fn resend_code(&self) -> Result<(), DeviceError> {
        match self.lock().signup.as_mut() {
            Some(signup) => {
                // A new code replaces the old one, so the wrong tries start again.
                signup.wrong_codes = 0;
                Ok(())
            }
            None => Err(DeviceError::InvalidCode),
        }
    }

    async fn verify_email_code(&self, code: &str) -> Result<SessionInfo, DeviceError> {
        // The Engine is asked over the network: the answer is never there before another entry
        // could be made.
        tokio::task::yield_now().await;
        let mut state = self.lock();
        #[cfg(test)]
        {
            state.code_calls += 1;
        }
        let Some(signup) = state.signup.as_mut() else {
            return Err(DeviceError::InvalidCode);
        };
        // Every failure answers the same way: a wrong code, a spent limit, no code at all.
        if signup.wrong_codes >= EMAIL_CODE_TRIES {
            return Err(DeviceError::InvalidCode);
        }
        if code != EMAIL_CODE {
            signup.wrong_codes += 1;
            return Err(DeviceError::InvalidCode);
        }
        let Some(signup) = state.signup.take() else {
            return Err(DeviceError::InvalidCode);
        };
        let email = signup.email.clone();
        // The Engine makes no live account before the code, and never replaces one that exists: a
        // sign-up for an address that has an account ends here, with the same answer as a wrong
        // code, and the account it met is untouched (issue 489, item 5).
        if state
            .accounts
            .iter()
            .any(|account| account.email.eq_ignore_ascii_case(&email))
        {
            return Err(DeviceError::InvalidCode);
        }
        state.accounts.push(Account {
            email: email.clone(),
            password: signup.password.clone(),
        });
        state.session = Some(email.clone());
        Ok(session(&email))
    }

    async fn sign_in(
        &self,
        email: &str,
        password: &Password,
    ) -> Result<SignInOutcome, DeviceError> {
        match email {
            "slow@example.com" => {
                return Err(DeviceError::RateLimited {
                    retry_after: Duration::from_secs(90),
                });
            }
            "down@example.com" => return Err(DeviceError::Offline),
            _ => {}
        }
        let mut state = self.lock();
        let known = state
            .accounts
            .iter()
            .any(|a| a.email.eq_ignore_ascii_case(email.trim()) && a.password == password.expose());
        if !known {
            return Err(DeviceError::WrongPassword);
        }
        if email == "two@example.com" {
            state.pending_second_factor = Some(email.to_owned());
            return Ok(SignInOutcome::SecondFactor);
        }
        let canned = match email {
            "approve@example.com" => Some(Some(Answer::Allow)),
            "deny@example.com" => Some(Some(Answer::Deny)),
            "late@example.com" => Some(None),
            BLIP_EMAIL => Some(None),
            _ => None,
        };
        if let Some(canned) = canned {
            let delay = *self
                .auto_delay
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.mine = Some(Mine {
                id: "req-mine".to_owned(),
                email: email.to_owned(),
                asked: Instant::now(),
                #[cfg(test)]
                asked_extra: Duration::ZERO,
                answer: None,
                issued: None,
                #[cfg(test)]
                issued_life: None,
                auto: canned.map(|answer| (Instant::now() + delay, answer)),
            });
            return Ok(SignInOutcome::AwaitingApproval(PendingApproval {
                elapsed: Duration::ZERO,
                request_id: "req-mine".to_owned(),
            }));
        }
        state.session = Some(email.to_owned());
        Ok(SignInOutcome::Signed(session(email)))
    }

    async fn second_factor(&self, code: &str) -> Result<SignInOutcome, DeviceError> {
        let mut state = self.lock();
        let normalized = code.replace('-', "").to_ascii_uppercase();
        if state.pending_second_factor.is_some() && SECOND_FACTOR.contains(&normalized.as_str()) {
            let email = state.pending_second_factor.take().unwrap_or_default();
            state.session = Some(email.clone());
            Ok(SignInOutcome::Signed(session(&email)))
        } else {
            Err(DeviceError::InvalidCode)
        }
    }

    async fn cancel_second_factor(&self) {
        self.lock().pending_second_factor = None;
    }

    async fn approval_status(&self, request_id: &str) -> Result<ApprovalStatus, DeviceError> {
        let life = self.incoming_life();
        let mut state = self.lock();
        let Some(mine) = state.mine.as_mut().filter(|m| m.id == request_id) else {
            return Err(DeviceError::RequestGone);
        };
        if let (None, Some((at, answer))) = (mine.answer, mine.auto)
            && Instant::now() >= at
        {
            decide(mine, answer, life);
        }
        // Allowing never signs the new device in: only the right digits do.
        let locked = mine
            .issued
            .as_ref()
            .is_some_and(|issued| issued.tries_left() == 0);
        match mine.answer {
            None => Ok(ApprovalStatus::Waiting),
            Some(Answer::Deny) => Ok(ApprovalStatus::Denied),
            Some(Answer::Allow) if locked => Ok(ApprovalStatus::Locked),
            Some(Answer::Allow) => Ok(ApprovalStatus::Allowed),
        }
    }

    async fn cancel_approval(&self, request_id: &str) -> Result<(), DeviceError> {
        // The request is still there while the Engine is asked, as it is over the network.
        tokio::task::yield_now().await;
        let mut state = self.lock();
        let Some(mine) = state.mine.as_ref().filter(|m| m.id == request_id) else {
            return Ok(());
        };
        // The Engine is unreachable, once: a cancel that did not reach it can be answered
        // and retried, and the retry goes through.
        if mine.email == BLIP_EMAIL && !state.cancel_blips.contains(&mine.id) {
            state.cancel_blips.push(request_id.to_owned());
            return Err(DeviceError::Offline);
        }
        state.mine = None;
        state.cancelled.push(request_id.to_owned());
        Ok(())
    }

    async fn approval_requests(&self) -> Result<Vec<IncomingApproval>, DeviceError> {
        self.email()?;
        let life = self.incoming_life();
        Ok(self
            .lock()
            .incoming
            .iter()
            .filter(|(_, asked)| asked.elapsed() < life)
            // No time left is reported: the Engine does not expose one yet.
            .map(|(request, _)| IncomingApproval {
                expires_in_secs: 0,
                ..request.clone()
            })
            .collect())
    }

    async fn approve(&self, request_id: &str) -> Result<ApprovalDigits, DeviceError> {
        self.email()?;
        self.allow_incoming(request_id)
    }

    async fn deny(&self, request_id: &str) -> Result<(), DeviceError> {
        self.email()?;
        self.deny_incoming(request_id)
    }

    async fn finish_approval(
        &self,
        request_id: &str,
        digits: &ApprovalDigits,
    ) -> Result<SessionInfo, DeviceError> {
        #[cfg(test)]
        if let Some(error) = self.lock().digits_failure.take() {
            return Err(error);
        }
        let mut state = self.lock();
        let Some(mine) = state.mine.as_mut().filter(|m| m.id == request_id) else {
            return Err(DeviceError::RequestGone);
        };
        // Only a request a trusted device allowed has digits; nothing signs in without them.
        let (Some(Answer::Allow), Some(issued)) = (mine.answer, mine.issued.as_mut()) else {
            return Err(DeviceError::RequestGone);
        };
        match issued.check(digits.expose()) {
            Check::Accepted => {
                let email = mine.email.clone();
                state.mine = None;
                state.session = Some(email.clone());
                Ok(session(&email))
            }
            Check::Wrong { tries_left } => Err(DeviceError::WrongDigits { tries_left }),
            Check::Locked => Err(DeviceError::DigitsLocked),
            // The request's own clock ended it, which the new device shows as expired rather than
            // as one a person or a trusted device ended.
            Check::Expired => Err(DeviceError::ApprovalExpired),
        }
    }

    async fn verify_password(&self, password: &Password) -> Result<(), DeviceError> {
        let email = self.email()?;
        let mut state = self.lock();
        if state.wrong_passwords >= WRONG_PASSWORDS_BEFORE_LIMIT {
            return Err(DeviceError::RateLimited {
                retry_after: Duration::from_secs(600),
            });
        }
        let right = state
            .accounts
            .iter()
            .any(|a| a.email == email && a.password == password.expose());
        if right {
            state.wrong_passwords = 0;
            Ok(())
        } else {
            state.wrong_passwords += 1;
            Err(DeviceError::WrongPassword)
        }
    }

    async fn devices(&self) -> Result<Vec<AccountDevice>, DeviceError> {
        self.email()?;
        let removed = self.lock().removed.clone();
        Ok(CANNED_DEVICES
            .lines()
            .filter_map(|line| {
                let [id, name, os, app, since, cur] =
                    line.split('|').collect::<Vec<_>>().try_into().ok()?;
                let current = cur == "1";
                (current || !removed.iter().any(|r| r == id)).then(|| AccountDevice {
                    id: id.into(),
                    name: name.into(),
                    platform: os.into(),
                    app: app.into(),
                    trusted_since: since.into(),
                    current,
                })
            })
            .collect())
    }

    async fn remove_device(&self, id: &str) -> Result<(), DeviceError> {
        self.email()?;
        if id == "dev-this" {
            return Err(DeviceError::Server { retryable: false });
        }
        self.lock().removed.push(id.to_owned());
        Ok(())
    }

    async fn sign_out_everywhere(&self) -> Result<(), DeviceError> {
        let email = self.email()?;
        if email == "delete@example.com" {
            return Err(DeviceError::DeletionScheduled);
        }
        self.lock().session = None;
        Ok(())
    }

    async fn sign_out(&self) -> Result<(), DeviceError> {
        let mut state = self.lock();
        state.session = None;
        #[cfg(test)]
        {
            state.sign_outs += 1;
        }
        Ok(())
    }
}

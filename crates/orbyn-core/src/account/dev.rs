//! A development stand-in for the Engine's account calls, in memory, for debug builds
//! and tests. It exists so the screens can be built and driven before the real device
//! client does. It is compiled out of release builds, answers only under the
//! `LocalOnly` gate, and its accounts are throwaway: never use a real password here.
//!
//! Known values, so a developer or an end-to-end spec can reach each state:
//!
//! | Input | Answer |
//! | --- | --- |
//! | invite `K7QM-2XWH-9QXA-3C2D` | accepted; any other well-formed invite is refused |
//! | invite `K7QM-2XWH-9QXA-3C2E` | the check is `RateLimited` for 90 seconds |
//! | emailed code `ABCD-EFGH` | accepted, after the password step, for an address with no account; any other is `InvalidCode`, the fifth wrong one in a row refuses every code until a new one is sent, and an address that already has an account is `InvalidCode` too and keeps its account |
//! | `dev@example.com` and the password below | signed in |
//! | `two@example.com` | asks for a code: `123456` or the recovery code `ABCDE-FGH23` |
//! | `slow@example.com` | `RateLimited` for 90 seconds |
//! | `down@example.com` | `Offline` |
//! | `busy@example.com` | the sign-up password step asks for a visible check first (1.5 s), then goes on |
//! | `hard@example.com` | the sign-up password step's check fails (`ProofFailed`) |
//! | `delete@example.com` | signs in; Sign out everywhere says deletion is scheduled |
//! | `approve@example.com` | asks a trusted device, which allows it 3 s later and shows the digits `418 207`; this device types them |
//! | `deny@example.com` | the same, and the trusted device refuses |
//! | `late@example.com` | the same, and nobody ever answers |
//! | `blip@example.com` | the same as `late@example.com`, and this device's first cancel of it is a network blip (`Offline`); the next one goes through |
//!
//! Signed in, one request from an iPad waits for this device to answer (`approval_requests`).
//! Allowing it answers with six random digits that the stand-in keeps under the rule in
//! [`super::digits`]: three tries, single use, ten minutes.

#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

mod backend;

use super::api::*;
use super::device_api::DeviceError;
use super::digits::Issued;
use super::fake::FakeDeviceApi;

pub const INVITE: &str = "K7QM2XWH9QXA3C2D";
/// A well-formed invite whose check is rate limited, as the Engine does after too many wrong tries.
pub const INVITE_LIMITED: &str = "K7QM2XWH9QXA3C2E";
pub const EMAIL_CODE: &str = "ABCDEFGH";
/// The digits a canned trusted device shows for the new device's own request.
pub const DEV_DIGITS: &str = "418207";
/// Wrong emailed codes in a row after which every code is refused until a new one is sent.
const EMAIL_CODE_TRIES: u8 = 5;
pub const PASSWORD: &str = "correct horse battery";
/// A sign-in that waits like `late@example.com`, whose first cancel is a network blip.
const BLIP_EMAIL: &str = "blip@example.com";
const SECOND_FACTOR: [&str; 2] = ["123456", "ABCDEFGH23"];
const WRONG_PASSWORDS_BEFORE_LIMIT: u8 = 5;

struct Account {
    email: String,
    password: String,
}

/// What a trusted device answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Allow,
    Deny,
}

/// This stand-in's own request to sign in, as the new device made it.
struct Mine {
    id: String,
    email: String,
    /// When the new device made the request. Its digits die with the request, so their clock starts
    /// here rather than when a trusted device answers.
    asked: Instant,
    #[cfg(test)]
    asked_extra: Duration,
    answer: Option<Answer>,
    /// The digits the trusted device showed, once it allowed the request.
    issued: Option<Issued>,
    #[cfg(test)]
    issued_life: Option<(Instant, Duration, Duration)>,
    /// A canned answer that arrives by itself, for a developer driving the screens by hand.
    auto: Option<(Instant, Answer)>,
}

#[derive(Default)]
struct State {
    mine: Option<Mine>,
    /// Requests from other devices, waiting for this one (as a trusted device) to answer.
    incoming: Vec<(IncomingApproval, Instant)>,
    /// What this device answered, newest last: the request id and whether it allowed it.
    decided: Vec<(String, bool)>,
    /// The digits this device showed for requests it allowed, by request id.
    shown: Vec<(String, Issued)>,
    cancelled: Vec<String>,
    /// Requests whose first cancel was the canned network blip, so the next one goes through.
    cancel_blips: Vec<String>,
    accounts: Vec<Account>,
    signup: Option<SignUp>,
    pending_second_factor: Option<String>,
    session: Option<String>,
    removed: Vec<String>,
    wrong_passwords: u8,
    /// Makes the next digits check fail with this error, so a test can tell one the server answered
    /// from one that never reached it.
    #[cfg(test)]
    digits_failure: Option<DeviceError>,
    /// How many emailed codes reached the stand-in, so a test can see what the app refused to send.
    #[cfg(test)]
    code_calls: u32,
    /// How many times the Engine was told to end this device's session.
    #[cfg(test)]
    sign_outs: usize,
}

/// An account created at the password step, waiting for its emailed code.
struct SignUp {
    email: String,
    password: String,
    wrong_codes: u8,
}

impl Drop for SignUp {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.password);
    }
}

pub struct DevAccount {
    state: Mutex<State>,
    /// How long a canned answer takes to arrive.
    auto_delay: Mutex<Duration>,
    /// How long a request from another device waits for an answer: ten minutes, as the Engine's.
    incoming_life: Mutex<Duration>,
    #[cfg(test)]
    zones: Arc<FakeDeviceApi>,
    /// How many times the account was told to destroy its keys.
    #[cfg(test)]
    wipes: AtomicUsize,
}

/// The backend, and the stand-in itself so a test can play the trusted device.
pub fn handle() -> (Backend, Arc<DevAccount>) {
    let accounts: Vec<Account> = "dev two slow down delete approve deny late blip"
        .split_whitespace()
        .map(|user| Account {
            email: format!("{user}@example.com"),
            password: PASSWORD.to_owned(),
        })
        .collect();
    let zones = Arc::new(FakeDeviceApi::new());
    let account = Arc::new(DevAccount {
        state: Mutex::new(State {
            accounts,
            incoming: vec![(
                IncomingApproval {
                    id: "req-ipad".to_owned(),
                    device_name: "iPad".to_owned(),
                    app: "planner".to_owned(),
                    near: Some("Near Melbourne".to_owned()),
                    asked_at: "2026-11-11T09:40:00Z".to_owned(),
                    allowed: false,
                    expires_in_secs: 0,
                },
                Instant::now(),
            )],
            ..State::default()
        }),
        auto_delay: Mutex::new(Duration::from_secs(3)),
        incoming_life: Mutex::new(Duration::from_secs(10 * 60)),
        #[cfg(test)]
        zones: zones.clone(),
        #[cfg(test)]
        wipes: AtomicUsize::new(0),
    });
    (
        Backend {
            account: account.clone(),
            device: zones,
        },
        account,
    )
}

/// A trusted device answering: allowing shows the canned digits for this device's own request.
/// The digits last as long as the request they were issued for (`life` from when it was made), not
/// `life` from the allowance: a trusted device that answers late does not lengthen them.
fn decide(mine: &mut Mine, answer: Answer, life: Duration) {
    mine.answer = Some(answer);
    if answer == Answer::Allow && mine.issued.is_none() {
        #[cfg(test)]
        let elapsed = mine.asked.elapsed().saturating_add(mine.asked_extra);
        #[cfg(not(test))]
        let elapsed = mine.asked.elapsed();
        let left = life.saturating_sub(elapsed);
        mine.issued = Some(Issued::new(DEV_DIGITS.to_owned(), left));
        #[cfg(test)]
        {
            mine.issued_life = Some((Instant::now(), left, Duration::ZERO));
        }
    }
}

fn session(email: &str) -> SessionInfo {
    SessionInfo {
        email: email.to_owned(),
        device_id: "dev-this".to_owned(),
        device_name: "This computer".to_owned(),
    }
}

const CANNED_DEVICES: &str = "\
dev-this|This computer|macOS 15|engineering|2026-07-12T09:00:00Z|1
dev-phone|iPhone|iOS 18|planner|2026-08-08T09:00:00Z|0
dev-mini|Mac mini|macOS 15|engineering|2026-09-26T09:00:00Z|0";

impl DevAccount {
    /// Makes a request from another device last only this long.
    #[cfg(test)]
    pub fn set_incoming_life(&self, life: Duration) {
        *self
            .incoming_life
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = life;
    }

    /// The other device gave its request up.
    #[cfg(test)]
    pub fn cancel_incoming(&self, id: &str) {
        self.lock().incoming.retain(|(request, _)| request.id != id);
    }

    /// The Engine ends this device's session without the person doing it.
    #[cfg(test)]
    pub fn sign_out_elsewhere(&self) {
        self.lock().session = None;
    }

    /// How many times the account was told to destroy its keys.
    #[cfg(test)]
    pub fn wipes(&self) -> usize {
        self.wipes.load(Ordering::SeqCst)
    }

    /// Whether the stand-in still holds a session for this device.
    #[cfg(test)]
    pub fn signed_in(&self) -> bool {
        self.lock().session.is_some()
    }

    /// How many times the Engine was told to end this device's session.
    #[cfg(test)]
    pub fn sign_outs(&self) -> usize {
        self.lock().sign_outs
    }

    #[cfg(test)]
    pub fn zones(&self) -> Arc<FakeDeviceApi> {
        self.zones.clone()
    }

    /// Plays the trusted device answering this device's own request. Allowing shows
    /// [`DEV_DIGITS`], as a test reads them with [`Self::shown_digits`].
    #[cfg(test)]
    pub fn answer(&self, answer: Answer) {
        let life = self.incoming_life();
        if let Some(mine) = self.lock().mine.as_mut() {
            decide(mine, answer, life);
        }
    }

    /// The digits the trusted device shows for this device's request, as a person reads them off
    /// that screen. `None` before it allowed, and after the digits are spent or locked.
    #[cfg(test)]
    pub fn shown_digits(&self) -> Option<String> {
        let state = self.lock();
        let issued = state.mine.as_ref()?.issued.as_ref()?;
        issued.shown().map(str::to_owned)
    }

    /// Tries left on the digits of this device's request, as the server counts them.
    #[cfg(test)]
    pub fn digit_tries_left(&self) -> Option<u8> {
        let state = self.lock();
        Some(state.mine.as_ref()?.issued.as_ref()?.tries_left())
    }

    /// Plays a server that never locks: the digits of this device's request get their tries back.
    #[cfg(test)]
    pub fn refresh_digit_tries(&self) {
        self.reissue_digits(super::digits::LIFETIME);
    }

    /// Whether the digits of this device's request have run out, on the life it was made with.
    #[cfg(test)]
    pub fn digits_expired(&self) -> bool {
        self.lock()
            .mine
            .as_ref()
            .and_then(|mine| mine.issued.as_ref())
            .is_some_and(Issued::is_expired)
    }

    /// Plays digits that ran out on the server's clock: the next entry finds them expired rather
    /// than wrong, so the new device has to close the request as expired.
    #[cfg(test)]
    pub fn expire_digits(&self) {
        self.reissue_digits(Duration::ZERO);
    }

    #[cfg(test)]
    fn reissue_digits(&self, life: Duration) {
        if let Some(mine) = self.lock().mine.as_mut()
            && let Some(old) = mine.issued.take()
        {
            mine.issued = Some(Issued::new(
                old.shown().map(str::to_owned).unwrap_or_default(),
                life,
            ));
        }
    }

    /// Advances the test clock for the active sign-in request and any digits already issued for it.
    #[cfg(test)]
    pub fn advance_clock(&self, by: Duration) {
        if let Some(mine) = self.lock().mine.as_mut() {
            mine.asked_extra = mine.asked_extra.saturating_add(by);
            if let (Some(old), Some((at, life, extra))) =
                (mine.issued.take(), mine.issued_life.as_mut())
            {
                *extra = extra.saturating_add(by);
                let remaining = life.saturating_sub(at.elapsed().saturating_add(*extra));
                mine.issued = Some(Issued::new(
                    old.shown().map(str::to_owned).unwrap_or_default(),
                    remaining,
                ));
            }
        }
    }

    /// Makes the next digits check fail with `error`: something the server answered, or a request
    /// that never reached it, so a test can see which one gives its try back.
    #[cfg(test)]
    pub fn fail_next_digits_with(&self, error: DeviceError) {
        self.lock().digits_failure = Some(error);
    }

    /// How many emailed codes reached the stand-in.
    #[cfg(test)]
    pub fn code_calls(&self) -> u32 {
        self.lock().code_calls
    }

    /// The digits this device showed as a trusted one when it allowed `id`.
    #[cfg(test)]
    pub fn digits_shown_for(&self, id: &str) -> Option<String> {
        let state = self.lock();
        let (_, issued) = state.shown.iter().find(|(request, _)| request == id)?;
        issued.shown().map(str::to_owned)
    }

    /// The requests this device gave up.
    #[cfg(test)]
    pub fn cancelled(&self) -> Vec<String> {
        self.lock().cancelled.clone()
    }

    /// What this device answered as a trusted one: the request id, and whether it allowed it.
    #[cfg(test)]
    pub fn decided(&self) -> Vec<(String, bool)> {
        self.lock().decided.clone()
    }

    fn incoming_life(&self) -> Duration {
        *self
            .incoming_life
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A request is allowed once, while it lasts: an expired, answered or given-up one is gone.
    /// It stays listed, as allowed, until it is closed, so the dialog can cancel it.
    fn allow_incoming(&self, id: &str) -> Result<ApprovalDigits, DeviceError> {
        let life = self.incoming_life();
        let mut state = self.lock();
        let live = state
            .incoming
            .iter()
            .any(|(request, asked)| request.id == id && asked.elapsed() < life && !request.allowed);
        if !live {
            return Err(DeviceError::RequestGone);
        }
        let digits = Issued::random_digits();
        if digits.is_empty() {
            return Err(DeviceError::Server { retryable: true });
        }
        if let Some((request, _)) = state.incoming.iter_mut().find(|(r, _)| r.id == id) {
            request.allowed = true;
        }
        let elapsed = state
            .incoming
            .iter()
            .find(|(request, _)| request.id == id)
            .map_or(Duration::ZERO, |(_, asked)| asked.elapsed());
        let left = life.saturating_sub(elapsed);
        state
            .shown
            .push((id.to_owned(), Issued::new(digits.clone(), left)));
        state.decided.push((id.to_owned(), true));
        Ok(ApprovalDigits::new(digits))
    }

    fn deny_incoming(&self, id: &str) -> Result<(), DeviceError> {
        let life = self.incoming_life();
        let mut state = self.lock();
        let live = state
            .incoming
            .iter()
            .any(|(request, asked)| request.id == id && asked.elapsed() < life);
        if !live {
            return Err(DeviceError::RequestGone);
        }
        state.incoming.retain(|(request, _)| request.id != id);
        state.shown.retain(|(request, _)| request != id);
        state.decided.push((id.to_owned(), false));
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn email(&self) -> Result<String, DeviceError> {
        self.lock().session.clone().ok_or(DeviceError::Unauthorized)
    }
}

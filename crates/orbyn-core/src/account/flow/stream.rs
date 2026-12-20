//! The `account-approval` and `account-approvals` streams: each answer now, then every change.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{Stream, StreamExt, stream};
use orbyn_contracts::{AccountApprovalRequest, AccountApprovalView};

use super::super::AccountCenter;
use crate::error::Result;

/// How often the `account-approval` stream asks the Engine how this computer's sign-in stands.
pub const APPROVAL_POLL: Duration = Duration::from_secs(2);
/// How often the `account-approvals` stream asks the Engine which new devices wait on this one.
pub const APPROVAL_REQUESTS_POLL: Duration = Duration::from_secs(5);

impl AccountCenter {
    /// The `account-approval` stream: the current answer now, then each change of state or tries
    /// left. The caller makes the first look, so a refused subscribe answers like the route.
    pub fn approval_stream(
        self: &Arc<Self>,
        initial: Option<AccountApprovalView>,
        interval: Duration,
    ) -> impl Stream<Item = Result<Option<AccountApprovalView>>> + use<> {
        let account = Arc::clone(self);
        follow(initial, interval, same_approval, move || {
            let account = Arc::clone(&account);
            async move { account.poll_approval().await }
        })
    }

    /// The `account-approvals` stream: the waiting list now, then each change.
    pub fn approval_requests_stream(
        self: &Arc<Self>,
        initial: Vec<AccountApprovalRequest>,
        interval: Duration,
    ) -> impl Stream<Item = Result<Vec<AccountApprovalRequest>>> + use<> {
        let account = Arc::clone(self);
        follow(
            initial,
            interval,
            |left, right| same_requests(left, right),
            move || {
                let account = Arc::clone(&account);
                async move { account.approval_requests().await }
            },
        )
    }
}

/// Sends `first` now, then looks every `interval` and sends each answer that is not equal to the last.
fn follow<T, F, Fut>(
    first: T,
    interval: Duration,
    same: fn(&T, &T) -> bool,
    look: F,
) -> impl Stream<Item = Result<T>>
where
    T: Clone + Send + 'static,
    F: FnMut() -> Fut + Send + 'static,
    Fut: Future<Output = Result<T>> + Send + 'static,
{
    let initial = first.clone();
    let ticker = tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
    let rest = stream::unfold(
        (first, ticker, look),
        move |(last, mut ticker, mut look)| async move {
            loop {
                ticker.tick().await;
                match look().await {
                    Ok(next) if same(&last, &next) => continue,
                    Ok(next) => return Some((Ok(next.clone()), (next, ticker, look))),
                    Err(error) => return Some((Err(error), (last, ticker, look))),
                }
            }
        },
    );
    stream::once(async move { Ok(initial) }).chain(rest)
}

/// Same answer: `expires_in_secs` counts down on every look and is not a change.
fn same_approval(left: &Option<AccountApprovalView>, right: &Option<AccountApprovalView>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => {
            left.state == right.state && left.tries_left == right.tries_left
        }
        (None, None) => true,
        _ => false,
    }
}

/// Same list: `expires_in_secs` counts down on every look and is not a change.
fn same_requests(left: &[AccountApprovalRequest], right: &[AccountApprovalRequest]) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(left, right)| {
            left.id == right.id
                && left.device_name == right.device_name
                && left.app == right.app
                && left.near == right.near
                && left.asked_at == right.asked_at
                && left.allowed == right.allowed
        })
}

//! Resilient multiplexed SSE connection with exponential backoff, topic auto-subscription,
//! `Last-Event-ID` + `last_seq` resume, `resync` handling, and clean drop cancellation.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use futures_util::StreamExt;
use tokio::sync::{mpsc, watch};

use crate::api::SubscribeTopicRequest;
use crate::client::{ClientError, OrbyndClient};
use crate::sse::events::{StreamControlKind, StreamEvent, decode_sse_event};

/// Exponential saturating backoff configuration for SSE reconnects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackoffConfig {
    pub initial: Duration,
    pub max: Duration,
    pub multiplier: u32,
}

impl Default for BackoffConfig {
    fn default() -> Self {
        Self {
            initial: Duration::from_millis(250),
            max: Duration::from_secs(30),
            multiplier: 2,
        }
    }
}

impl BackoffConfig {
    /// Computes the saturating backoff delay for zero-based `attempt`.
    pub fn delay_for_attempt(&self, attempt: u32) -> Duration {
        let mut delay = self.initial.min(self.max);
        let mult = self.multiplier.max(1);
        for _ in 0..attempt {
            delay = delay.saturating_mul(mult).min(self.max);
            if delay >= self.max {
                break;
            }
        }
        delay
    }
}

/// Lifecycle status of [`ResilientSseStream`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamStatus {
    Connecting,
    Connected {
        stream_id: String,
        epoch: String,
    },
    Reconnecting {
        attempt: u32,
        delay: Duration,
        reason: String,
    },
    Closed,
    Fatal {
        reason: String,
    },
}

/// Items yielded by [`ResilientSseStream::next_event`].
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum ResilientEvent {
    Status(StreamStatus),
    Event(StreamEvent),
    Fatal {
        status: Option<u16>,
        message: String,
    },
}

/// Configuration for [`ResilientSseStream::connect`].
#[derive(Debug, Clone)]
pub struct ResilientSseConfig {
    pub path: String,
    pub initial_topics: Vec<String>,
    pub backoff: BackoffConfig,
}

impl Default for ResilientSseConfig {
    fn default() -> Self {
        Self {
            path: "/api/stream".to_owned(),
            initial_topics: Vec::new(),
            backoff: BackoffConfig::default(),
        }
    }
}

/// Reconnecting SSE client for `/api/stream` (or standalone SSE paths) that stops cleanly on
/// [`Self::close`] or [`Drop`].
pub struct ResilientSseStream {
    rx: mpsc::Receiver<ResilientEvent>,
    close_tx: watch::Sender<bool>,
}

impl ResilientSseStream {
    /// Spawns a resilient SSE loop against `client` using `config`.
    pub fn connect(client: OrbyndClient, config: ResilientSseConfig) -> Self {
        let (tx, rx) = mpsc::channel(256);
        let (close_tx, close_rx) = watch::channel(false);
        tokio::spawn(run_resilient_loop(client, config, tx, close_rx));
        Self { rx, close_tx }
    }

    /// Receives the next status transition, decoded stream event, or fatal error.
    pub async fn next_event(&mut self) -> Option<ResilientEvent> {
        self.rx.recv().await
    }

    /// Requests graceful shutdown of the background connection loop.
    pub fn close(&self) {
        let _ = self.close_tx.send(true);
    }
}

impl Drop for ResilientSseStream {
    fn drop(&mut self) {
        self.close();
    }
}

struct LoopState {
    active_topics: Vec<String>,
    topic_set: HashSet<String>,
    topic_seq: HashMap<String, Option<i64>>,
    tracked_epoch: Option<String>,
    last_event_id: Option<String>,
    attempt: u32,
}

impl LoopState {
    fn new(initial_topics: Vec<String>) -> Self {
        let mut active_topics = Vec::new();
        let mut topic_set = HashSet::new();
        for topic in initial_topics {
            if topic_set.insert(topic.clone()) {
                active_topics.push(topic);
            }
        }
        Self {
            active_topics,
            topic_set,
            topic_seq: HashMap::new(),
            tracked_epoch: None,
            last_event_id: None,
            attempt: 0,
        }
    }
}

enum StepOutcome {
    Closed,
    Fatal {
        status: Option<u16>,
        message: String,
    },
    Reconnect(String),
}

async fn run_resilient_loop(
    client: OrbyndClient,
    config: ResilientSseConfig,
    tx: mpsc::Sender<ResilientEvent>,
    mut close_rx: watch::Receiver<bool>,
) {
    let mut state = LoopState::new(config.initial_topics.clone());

    loop {
        if *close_rx.borrow() {
            let _ = tx.send(ResilientEvent::Status(StreamStatus::Closed)).await;
            break;
        }

        if tx
            .send(ResilientEvent::Status(StreamStatus::Connecting))
            .await
            .is_err()
        {
            break;
        }

        let outcome =
            run_single_connection(&client, &config.path, &mut state, &tx, &mut close_rx).await;
        match outcome {
            StepOutcome::Closed => {
                let _ = tx.send(ResilientEvent::Status(StreamStatus::Closed)).await;
                break;
            }
            StepOutcome::Fatal { status, message } => {
                let _ = tx
                    .send(ResilientEvent::Status(StreamStatus::Fatal {
                        reason: message.clone(),
                    }))
                    .await;
                let _ = tx.send(ResilientEvent::Fatal { status, message }).await;
                break;
            }
            StepOutcome::Reconnect(reason) => {
                let delay = config.backoff.delay_for_attempt(state.attempt);
                state.attempt = state.attempt.saturating_add(1);
                if tx
                    .send(ResilientEvent::Status(StreamStatus::Reconnecting {
                        attempt: state.attempt,
                        delay,
                        reason,
                    }))
                    .await
                    .is_err()
                {
                    break;
                }
                tokio::select! {
                    biased;
                    changed = close_rx.changed() => {
                        if changed.is_err() || *close_rx.borrow() {
                            let _ = tx.send(ResilientEvent::Status(StreamStatus::Closed)).await;
                            break;
                        }
                    }
                    () = tokio::time::sleep(delay) => {}
                }
            }
        }
    }
}

async fn run_single_connection(
    client: &OrbyndClient,
    path: &str,
    state: &mut LoopState,
    tx: &mpsc::Sender<ResilientEvent>,
    close_rx: &mut watch::Receiver<bool>,
) -> StepOutcome {
    let stream_res = tokio::select! {
        biased;
        changed = close_rx.changed() => {
            if changed.is_err() || *close_rx.borrow() {
                return StepOutcome::Closed;
            }
            return StepOutcome::Closed;
        }
        res = client.stream_sse_path(path, state.last_event_id.as_deref()) => res,
    };

    let mut stream = match stream_res {
        Ok(stream) => stream,
        Err(err) => return classify_client_error(err),
    };

    let mut current_stream_id: Option<String> = None;
    let mut current_stream_epoch: Option<String> = None;

    loop {
        let next_item = tokio::select! {
            biased;
            changed = close_rx.changed() => {
                if changed.is_err() || *close_rx.borrow() {
                    return StepOutcome::Closed;
                }
                continue;
            }
            item = stream.next() => item,
        };

        let raw = match next_item {
            Some(Ok(raw)) => raw,
            Some(Err(err)) => return classify_client_error(err),
            None => return StepOutcome::Reconnect("EOF".to_owned()),
        };

        if let Some(id) = raw.id.as_ref() {
            state.last_event_id = Some(id.clone());
        }

        let decoded = match decode_sse_event(&raw) {
            Ok(evt) => evt,
            Err(err) => {
                tracing::warn!(%err, event = ?raw.event, "ignoring undecodable SSE frame");
                continue;
            }
        };

        match &decoded {
            StreamEvent::Hello(hello) => {
                current_stream_id = Some(hello.stream_id.clone());
                current_stream_epoch = Some(hello.epoch.clone());
                if state.tracked_epoch.is_none() {
                    state.tracked_epoch = Some(hello.epoch.clone());
                }
                if tx
                    .send(ResilientEvent::Status(StreamStatus::Connected {
                        stream_id: hello.stream_id.clone(),
                        epoch: hello.epoch.clone(),
                    }))
                    .await
                    .is_err()
                {
                    return StepOutcome::Closed;
                }
                if tx
                    .send(ResilientEvent::Event(decoded.clone()))
                    .await
                    .is_err()
                {
                    return StepOutcome::Closed;
                }
                for topic in state.active_topics.clone() {
                    let req = SubscribeTopicRequest {
                        topic: topic.clone(),
                        last_seq: state.topic_seq.get(&topic).copied().flatten(),
                        epoch: state.tracked_epoch.clone(),
                    };
                    if let Err(err) = client.subscribe_stream_topic(&hello.stream_id, &req).await {
                        return classify_client_error(err);
                    }
                }
                state.attempt = 0;
                continue;
            }
            StreamEvent::Thread { topic, seq, .. }
            | StreamEvent::CrewChannel { topic, seq, .. } => {
                if let Some(s) = seq {
                    state.topic_seq.insert(topic.clone(), Some(*s));
                }
            }
            StreamEvent::Control(ctrl) => {
                let topic_key = ctrl.topic.as_topic_str();
                match ctrl.kind {
                    StreamControlKind::Resync => {
                        state.topic_seq.insert(topic_key.clone(), None);
                        if let Some(ep) = current_stream_epoch.as_ref() {
                            state.tracked_epoch = Some(ep.clone());
                        }
                        if tx
                            .send(ResilientEvent::Event(decoded.clone()))
                            .await
                            .is_err()
                        {
                            return StepOutcome::Closed;
                        }
                        if let Some(sid) = current_stream_id.as_ref()
                            && state.topic_set.contains(&topic_key)
                        {
                            let req = SubscribeTopicRequest {
                                topic: topic_key,
                                last_seq: None,
                                epoch: state.tracked_epoch.clone(),
                            };
                            if let Err(err) = client.subscribe_stream_topic(sid, &req).await {
                                return classify_client_error(err);
                            }
                        }
                        continue;
                    }
                    StreamControlKind::Closed => {
                        state.topic_set.remove(&topic_key);
                        state.active_topics.retain(|t| t != &topic_key);
                    }
                    StreamControlKind::Unknown => {}
                }
            }
            _ => {}
        }

        if tx.send(ResilientEvent::Event(decoded)).await.is_err() {
            return StepOutcome::Closed;
        }
    }
}

fn classify_client_error(err: ClientError) -> StepOutcome {
    match err {
        ClientError::InvalidOrigin(e) => StepOutcome::Fatal {
            status: None,
            message: e.to_string(),
        },
        ClientError::InvalidUrl(e) => StepOutcome::Fatal {
            status: None,
            message: e.to_string(),
        },
        ClientError::UnexpectedStatus {
            status: s @ (401 | 403),
            body,
        } => StepOutcome::Fatal {
            status: Some(s),
            message: body,
        },
        other => StepOutcome::Reconnect(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_saturates_cleanly() {
        let cfg = BackoffConfig {
            initial: Duration::from_millis(100),
            max: Duration::from_secs(1),
            multiplier: 2,
        };
        assert_eq!(cfg.delay_for_attempt(0), Duration::from_millis(100));
        assert_eq!(cfg.delay_for_attempt(1), Duration::from_millis(200));
        assert_eq!(cfg.delay_for_attempt(2), Duration::from_millis(400));
        assert_eq!(cfg.delay_for_attempt(3), Duration::from_millis(800));
        assert_eq!(cfg.delay_for_attempt(4), Duration::from_secs(1));
        assert_eq!(cfg.delay_for_attempt(100), Duration::from_secs(1));
    }
}

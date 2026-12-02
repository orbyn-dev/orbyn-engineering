//! Sends the signals the service already keeps to the collector a person set up in
//! Settings: warnings and errors as OTLP logs, the memory and process samples as OTLP
//! gauges, and the service's own request timings as OTLP spans. Endpoints are read once
//! at startup, as the Settings page says. Nothing is sent, queued or retained for a
//! signal whose URL is empty, and a collector that is down or refuses a batch costs a
//! bounded queue, never the service's work.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbyn_contracts::{ResourceSample, ResourceTelemetryHistory, TelemetryExportAttempt};
use serde_json::{Value, json};

use crate::app::Core;
use crate::error::Result;
use crate::operations::local_trace::Outcome;
use crate::util::{hex, random_bytes};

pub const DEFAULT_INTERVAL: Duration = Duration::from_secs(15);
const QUEUE_LIMIT: usize = 256;
const SEND_TIMEOUT: Duration = Duration::from_secs(5);
const FINAL_FLUSH: Duration = Duration::from_secs(2);
const ATTEMPTS_KEPT: usize = 50;
const OWN_TARGET: &str = module_path!();

static ACTIVE: Mutex<Option<Arc<Exporter>>> = Mutex::new(None);
static ATTEMPTS: Mutex<VecDeque<TelemetryExportAttempt>> = Mutex::new(VecDeque::new());

/// Notes whether the collector took a batch. Counts only; no payload is kept.
fn note_attempt(signal: &str, accepted: bool, records: usize) {
    let mut attempts = lock(&ATTEMPTS);
    if attempts.len() == ATTEMPTS_KEPT {
        attempts.pop_back();
    }
    attempts.push_front(TelemetryExportAttempt {
        at: crate::util::now(),
        signal: signal.to_owned(),
        accepted,
        records,
    });
}

/// What this service has tried to send to the person's own collector since it started.
pub fn export_history() -> ResourceTelemetryHistory {
    ResourceTelemetryHistory {
        active: lock(&ACTIVE).is_some(),
        attempts: lock(&ATTEMPTS).iter().cloned().collect(),
    }
}

/// Sends what is waiting to the person's own collector now, instead of at the next pass, and answers what this service has
/// tried since it started. With no exporter running (no endpoint was saved when the service started) nothing is sent and the
/// answer says so; the attempts of an earlier exporter stay as they were. Bounded by the send timeout of each signal.
pub async fn retry_now() -> ResourceTelemetryHistory {
    let active = lock(&ACTIVE).clone();
    if let Some(exporter) = active {
        exporter.flush().await;
    }
    export_history()
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The endpoints that are usable. Anything that is not an absolute http or https URL
/// is ignored rather than guessed at. An `http` URL that carries a user name or password
/// is ignored too: the HTTP client would send it as a Basic Authorization header in clear
/// text. `https` URLs may keep their user information.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Endpoints {
    pub logs: Option<String>,
    pub metrics: Option<String>,
    pub traces: Option<String>,
}

impl Endpoints {
    pub fn from_preference(value: &Value) -> Self {
        let read = |key: &str| {
            let text = value.get(key)?.as_str()?.trim();
            let url = reqwest::Url::parse(text).ok()?;
            let cleartext_login =
                url.scheme() == "http" && (!url.username().is_empty() || url.password().is_some());
            (matches!(url.scheme(), "http" | "https")
                && !cleartext_login
                && url.host_str().is_some())
            .then(|| text.to_owned())
        };
        Self {
            logs: read("logs_url"),
            metrics: read("metrics_url"),
            traces: read("traces_url"),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.logs.is_none() && self.metrics.is_none() && self.traces.is_none()
    }
}

struct LogRecord {
    nanos: i128,
    level: &'static str,
    target: String,
    message: String,
}

/// One finished local operation timing, still only its route label and numbers.
struct QueuedSpan {
    /// Made once when the span is queued, so a resend after a lost response repeats them.
    trace_id: String,
    span_id: String,
    name: String,
    duration_ms: f64,
    end_time_unix_nano: String,
    outcome: Outcome,
}

pub struct Exporter {
    endpoints: Endpoints,
    client: reqwest::Client,
    logs: Mutex<VecDeque<LogRecord>>,
    spans: Mutex<VecDeque<QueuedSpan>>,
    last_sample: Mutex<Option<String>>,
}

fn nanos(at: &str) -> i128 {
    time::OffsetDateTime::parse(at, &time::format_description::well_known::Rfc3339)
        .map(time::OffsetDateTime::unix_timestamp_nanos)
        .unwrap_or(0)
}

fn attribute(key: &str, value: &str) -> Value {
    json!({ "key": key, "value": { "stringValue": value } })
}

fn resource() -> Value {
    json!({ "attributes": [
        attribute("service.name", "orbynd"),
        attribute("service.version", env!("CARGO_PKG_VERSION")),
    ] })
}

impl Exporter {
    pub fn new(endpoints: Endpoints) -> Result<Arc<Self>> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(SEND_TIMEOUT)
            .build()
            .map_err(|error| crate::error::CoreError::Internal(error.without_url().to_string()))?;
        Ok(Arc::new(Self {
            endpoints,
            client,
            logs: Mutex::new(VecDeque::new()),
            spans: Mutex::new(VecDeque::new()),
            last_sample: Mutex::new(None),
        }))
    }

    /// Keeps a warning or error for the next batch. The oldest is dropped at the limit.
    pub fn offer(&self, at: &str, level: &str, target: &str, message: &str) {
        if self.endpoints.logs.is_none() || target.starts_with(OWN_TARGET) {
            return;
        }
        let level = match level {
            "ERROR" => "ERROR",
            "WARN" => "WARN",
            _ => return,
        };
        let mut queue = lock(&self.logs);
        if queue.len() == QUEUE_LIMIT {
            queue.pop_front();
        }
        queue.push_back(LogRecord {
            nanos: nanos(at),
            level,
            target: target.to_owned(),
            message: message.to_owned(),
        });
    }

    /// Keeps one finished operation timing for the next batch. The oldest is dropped at
    /// the limit. Nothing is allocated when no traces URL is set or the timing is unusable.
    pub fn offer_span(
        &self,
        name: &str,
        duration_ms: f64,
        end_time_unix_nano: &str,
        outcome: Outcome,
    ) {
        if self.endpoints.traces.is_none()
            || !duration_ms.is_finite()
            || duration_ms < 0.0
            || !end_time_unix_nano
                .parse::<i128>()
                .is_ok_and(|nanos| nanos >= 0)
        {
            return;
        }
        let (Ok(trace_id), Ok(span_id)) = (random_bytes::<16>(), random_bytes::<8>()) else {
            return;
        };
        let mut queue = lock(&self.spans);
        if queue.len() == QUEUE_LIMIT {
            queue.pop_front();
        }
        queue.push_back(QueuedSpan {
            trace_id: hex(&trace_id),
            span_id: hex(&span_id),
            name: name.to_owned(),
            duration_ms,
            end_time_unix_nano: end_time_unix_nano.to_owned(),
            outcome,
        });
    }

    fn logs_body(records: &[LogRecord]) -> Value {
        let rows: Vec<Value> = records
            .iter()
            .map(|record| {
                json!({
                    "timeUnixNano": record.nanos.to_string(),
                    "severityNumber": if record.level == "ERROR" { 17 } else { 13 },
                    "severityText": record.level,
                    "body": { "stringValue": record.message },
                    "attributes": [attribute("target", &record.target)],
                })
            })
            .collect();
        json!({ "resourceLogs": [{
            "resource": resource(),
            "scopeLogs": [{ "scope": { "name": "orbynd" }, "logRecords": rows }],
        }] })
    }

    fn metrics_body(sample: &ResourceSample) -> Value {
        let point = |value: u64| json!([{ "timeUnixNano": nanos(&sample.at).to_string(), "asInt": value.to_string() }]);
        json!({ "resourceMetrics": [{
            "resource": resource(),
            "scopeMetrics": [{ "scope": { "name": "orbynd" }, "metrics": [
                { "name": "orbyn.service.memory", "unit": "By",
                  "gauge": { "dataPoints": point(sample.memory_bytes) } },
                { "name": "orbyn.service.processes", "unit": "{process}",
                  "gauge": { "dataPoints": point(sample.processes as u64) } },
            ] }],
        }] })
    }

    /// One root trace per span, with the ids made at queue time and no attributes beyond the resource's.
    fn spans_body(spans: &[QueuedSpan]) -> Option<Value> {
        let mut rows = Vec::with_capacity(spans.len());
        for span in spans {
            let end: i128 = span.end_time_unix_nano.parse().ok()?;
            let duration_nanos = (span.duration_ms * 1_000_000.0).round() as i128;
            let start = end.saturating_sub(duration_nanos).max(0);
            let mut row = json!({
                "traceId": span.trace_id,
                "spanId": span.span_id,
                "name": span.name,
                "kind": 2,
                "startTimeUnixNano": start.to_string(),
                "endTimeUnixNano": end.to_string(),
            });
            match span.outcome {
                Outcome::Succeeded => row["status"] = json!({ "code": 1 }),
                Outcome::Failed => row["status"] = json!({ "code": 2 }),
                Outcome::Interrupted => {}
            }
            rows.push(row);
        }
        Some(json!({ "resourceSpans": [{
            "resource": resource(),
            "scopeSpans": [{ "scope": { "name": "orbynd" }, "spans": rows }],
        }] }))
    }

    async fn post(&self, url: &str, body: &Value) -> bool {
        match self.client.post(url).json(body).send().await {
            Ok(response) if response.status().is_success() => true,
            Ok(response) => {
                tracing::debug!(
                    status = response.status().as_u16(),
                    "collector refused a batch"
                );
                false
            }
            Err(error) => {
                tracing::debug!(%error, "collector could not be reached");
                false
            }
        }
    }

    /// Sends what is waiting. A batch the collector did not accept goes back to the
    /// front of the queue, within the limit, and is tried again on the next pass.
    pub async fn flush(&self) {
        self.flush_with(crate::operations::diagnostics::resource_history().pop())
            .await;
    }

    async fn flush_with(&self, sample: Option<ResourceSample>) {
        if let Some(url) = &self.endpoints.logs {
            let batch: Vec<LogRecord> = lock(&self.logs).drain(..).collect();
            let sent = if batch.is_empty() {
                true
            } else {
                let accepted = self.post(url, &Self::logs_body(&batch)).await;
                note_attempt("logs", accepted, batch.len());
                accepted
            };
            if !sent {
                let mut queue = lock(&self.logs);
                for record in batch.into_iter().rev() {
                    if queue.len() == QUEUE_LIMIT {
                        break;
                    }
                    queue.push_front(record);
                }
            }
        }
        if let (Some(url), Some(sample)) = (&self.endpoints.metrics, sample) {
            let fresh = lock(&self.last_sample).as_deref() != Some(sample.at.as_str());
            if fresh {
                let accepted = self.post(url, &Self::metrics_body(&sample)).await;
                note_attempt("metrics", accepted, 1);
                if accepted {
                    *lock(&self.last_sample) = Some(sample.at);
                }
            }
        }
        if let Some(url) = &self.endpoints.traces {
            let batch: Vec<QueuedSpan> = lock(&self.spans).drain(..).collect();
            if !batch.is_empty() {
                let sent = match Self::spans_body(&batch) {
                    Some(body) => {
                        let accepted = self.post(url, &body).await;
                        note_attempt("traces", accepted, batch.len());
                        accepted
                    }
                    None => false,
                };
                if !sent {
                    let mut queue = lock(&self.spans);
                    for span in batch.into_iter().rev() {
                        if queue.len() == QUEUE_LIMIT {
                            break;
                        }
                        queue.push_front(span);
                    }
                }
            }
        }
    }
}

/// Sends one warning or error to the running exporter, if any.
pub fn offer_log(at: &str, level: &str, target: &str, message: &str) {
    let active = lock(&ACTIVE).clone();
    if let Some(exporter) = active {
        exporter.offer(at, level, target, message);
    }
}

/// Sends one finished operation timing to the running exporter, if any.
pub fn offer_span(name: &str, duration_ms: f64, end_time_unix_nano: &str, outcome: Outcome) {
    let active = lock(&ACTIVE).clone();
    if let Some(exporter) = active {
        exporter.offer_span(name, duration_ms, end_time_unix_nano, outcome);
    }
}

impl Core {
    /// Starts exporting to the endpoints saved at this moment. Later edits apply on
    /// the next start. With none saved, nothing runs and nothing is queued.
    pub fn start_telemetry_export(&self, interval: Duration) -> Result<()> {
        let endpoints = Endpoints::from_preference(&self.preference("observability", None)?);
        if endpoints.is_empty() {
            return Ok(());
        }
        let exporter = Exporter::new(endpoints)?;
        *lock(&ACTIVE) = Some(exporter.clone());
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(interval);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            tick.tick().await;
            loop {
                tick.tick().await;
                exporter.flush().await;
            }
        });
        Ok(())
    }

    /// Whether an endpoint is saved; the network list reports it.
    pub fn telemetry_export_configured(&self) -> Result<bool> {
        Ok(!Endpoints::from_preference(&self.preference("observability", None)?).is_empty())
    }
}

/// One last, bounded attempt so a stopping service still reports its last warnings.
pub async fn finish() {
    let active = lock(&ACTIVE).take();
    if let Some(exporter) = active {
        let _ = tokio::time::timeout(FINAL_FLUSH, exporter.flush()).await;
    }
}

#[cfg(test)]
mod tests;

use super::*;

const OWN: &str = "com.example.own";
type Seen = Arc<SeenEvents>;
/// A capture outcome a case runs, and the failure reason it must report.
type Case = (fn() -> Result<Captured, Failure>, &'static str);

#[derive(Default)]
struct SeenEvents {
    events: Mutex<Vec<(String, Value)>>,
    changed: std::sync::Condvar,
}

struct FakeEvents(Seen);

impl Events for FakeEvents {
    fn emit(&self, name: &str, payload: Value) {
        self.0
            .events
            .lock()
            .unwrap()
            .push((name.to_owned(), payload));
        self.0.changed.notify_all();
    }
}

struct Signal(Mutex<bool>, std::sync::Condvar);

impl Signal {
    fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new(false), std::sync::Condvar::new()))
    }

    fn open(&self) {
        *self.0.lock().unwrap() = true;
        self.1.notify_all();
    }

    fn wait_timeout(&self, timeout: Duration) -> bool {
        let guard = self.0.lock().unwrap();
        let (_guard, result) = self
            .1
            .wait_timeout_while(guard, timeout, |open| !*open)
            .unwrap();
        !result.timed_out()
    }
}

struct OpenOnDrop(Arc<Signal>);

impl Drop for OpenOnDrop {
    fn drop(&mut self) {
        self.0.open();
    }
}

struct Fake(fn() -> Result<Captured, Failure>, Option<Arc<Signal>>);

impl Capturer for Fake {
    fn capture_frontmost(
        &self,
        _is_excluded: &dyn Fn(&str, &str) -> bool,
    ) -> Result<Captured, Failure> {
        if let Some(hold) = &self.1 {
            let guard = hold.0.lock().unwrap();
            let _guard = hold.1.wait_while(guard, |open| !*open).unwrap();
        }
        (self.0)()
    }
}

fn sample(accessible_text: Option<&str>) -> Result<Captured, Failure> {
    Ok(Captured {
        selection: None,
        png: b"png bytes".to_vec(),
        app_name: "Notes".to_owned(),
        window_title: "Weekly plan".to_owned(),
        app_id: "com.apple.Notes".to_owned(),
        width: Some(1440),
        height: Some(900),
        accessible_text: accessible_text.map(str::to_owned),
    })
}

fn ready() -> Result<Captured, Failure> {
    sample(None)
}

fn ready_with_text() -> Result<Captured, Failure> {
    sample(Some("Line one\nLine two"))
}

fn excluded() -> Result<Captured, Failure> {
    Err(Failure::Excluded {
        app_name: "1Password".to_owned(),
    })
}

fn cancelled_by_user() -> Result<Captured, Failure> {
    Err(Failure::Cancelled)
}

fn oversized() -> Result<Captured, Failure> {
    Ok(Captured {
        selection: None,
        png: vec![0; MAX_PNG_BYTES + 1],
        app_name: String::new(),
        window_title: String::new(),
        app_id: String::new(),
        width: None,
        height: None,
        accessible_text: None,
    })
}

fn failure(kind: u8) -> Result<Captured, Failure> {
    Err(match kind {
        0 => Failure::permission(Some("Screen Recording denied".to_owned())),
        1 => Failure::NoWindow,
        _ => Failure::capture_error("SCScreenshotManager failed: stream busy"),
    })
}

fn set_up(limit: Duration) -> (Seen, Flow) {
    let seen: Seen = Arc::new(SeenEvents::default());
    let mut flow = Flow::new(
        Arc::new(Mutex::new(Pending::default())),
        Arc::new(Gate::default()),
        Arc::new(FakeEvents(seen.clone())),
    );
    flow.limit = limit;
    (seen, flow)
}

fn names(seen: &Seen) -> String {
    seen.events
        .lock()
        .unwrap()
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(",")
}

fn run_with(flow: &Flow, id: String, cancelled: Arc<AtomicBool>, capturer: Box<dyn Capturer>) {
    let settings = Settings {
        snapshot_enabled: true,
        ..Settings::default()
    };
    flow.run(id, cancelled, capturer, settings, OWN.to_owned());
}

fn start_held(
    flow: &Flow,
    outcome: fn() -> Result<Captured, Failure>,
    hold: Option<Arc<Signal>>,
) -> String {
    let (id, cancelled) = flow.begin().unwrap();
    run_with(
        flow,
        id.clone(),
        cancelled.unwrap(),
        Box::new(Fake(outcome, hold)),
    );
    id
}

fn start(flow: &Flow, outcome: fn() -> Result<Captured, Failure>) -> String {
    start_held(flow, outcome, None)
}

fn spawn_held(flow: &Flow) -> (OpenOnDrop, std::thread::JoinHandle<String>) {
    let hold = Signal::new();
    let release = OpenOnDrop(Arc::clone(&hold));
    let flow = flow.clone();
    let join = std::thread::spawn(move || start_held(&flow, ready, Some(hold)));
    (release, join)
}

fn wait_for_id(seen: &Seen) -> String {
    let events = seen.events.lock().unwrap();
    let (events, result) = seen
        .changed
        .wait_timeout_while(events, Duration::from_secs(5), |events| events.is_empty())
        .unwrap();
    assert!(!result.timed_out(), "no started event");
    events[0].1["id"].as_str().unwrap().to_owned()
}

#[test]
fn ready_is_stored_once_and_excluded_keeps_nothing() {
    let (seen, flow) = set_up(Duration::from_secs(1));
    let id = start(&flow, ready);
    assert_eq!(names(&seen), "snapshot://started,snapshot://ready");
    let mut pending = flow.pending.lock().unwrap();
    let capture = pending.take(&id).unwrap();
    assert_eq!(capture.png(), b"png bytes");
    assert_eq!(capture.width(), Some(1440));
    assert_eq!(capture.height(), Some(900));
    assert!(pending.take(&id).is_none());

    let (seen, flow) = set_up(Duration::from_secs(1));
    let id = start(&flow, excluded);
    assert_eq!(names(&seen), "snapshot://started,snapshot://excluded");
    assert_eq!(
        seen.events.lock().unwrap()[1].1,
        json!({ "id": id, "app_name": "1Password" })
    );
    assert!(flow.pending.lock().unwrap().is_empty());
}

#[test]
fn accessible_text_reaches_the_pending_capture() {
    let (seen, flow) = set_up(Duration::from_secs(1));
    let id = start(&flow, ready_with_text);
    assert_eq!(names(&seen), "snapshot://started,snapshot://ready");
    let mut pending = flow.pending.lock().unwrap();
    let capture = pending.take(&id).unwrap();
    assert_eq!(capture.accessible_text(), Some("Line one\nLine two"));
}

#[test]
fn every_failure_reports_its_reason() {
    let cases: [Case; 9] = [
        (
            || Err(Failure::Region(RegionFailure::Empty)),
            "region_empty",
        ),
        (
            || Err(Failure::Region(RegionFailure::Unverified)),
            "region_unverified",
        ),
        (
            || Err(Failure::Region(RegionFailure::Display)),
            "region_display",
        ),
        (
            || Err(Failure::Region(RegionFailure::Capture)),
            "region_capture",
        ),
        (|| Err(Failure::Region(RegionFailure::Crop)), "region_crop"),
        (|| failure(0), "permission"),
        (|| failure(1), "no_window"),
        (oversized, "too_large"),
        (|| failure(2), "capture_error"),
    ];
    for (outcome, reason) in cases {
        let (seen, flow) = set_up(Duration::from_secs(1));
        let _ = start(&flow, outcome);
        assert_eq!(names(&seen), "snapshot://started,snapshot://failed");
        assert_eq!(seen.events.lock().unwrap()[1].1["reason"], reason);
        assert!(flow.pending.lock().unwrap().is_empty());
    }
}

#[test]
fn a_discard_during_the_capture_emits_nothing_more() {
    let (seen, flow) = set_up(Duration::from_secs(1));
    let (hold, running) = spawn_held(&flow);
    let id = wait_for_id(&seen);
    assert!(flow.gate.cancel(&id));
    hold.0.open();
    running.join().unwrap();
    assert_eq!(names(&seen), "snapshot://started");
    assert!(flow.pending.lock().unwrap().is_empty());
}

#[test]
fn a_capture_can_start_right_after_a_discard() {
    let (seen, flow) = set_up(Duration::from_secs(1));
    let (hold, running) = spawn_held(&flow);
    let first = wait_for_id(&seen);
    assert!(flow.gate.cancel(&first));
    hold.0.open();

    let (second, cancelled) = flow.begin().unwrap();
    assert_ne!(second, first);
    let cancelled = cancelled.expect("a discard releases the slot");
    run_with(
        &flow,
        second.clone(),
        cancelled,
        Box::new(Fake(ready, None)),
    );
    running.join().unwrap();

    assert_eq!(
        names(&seen),
        "snapshot://started,snapshot://started,snapshot://ready"
    );
    let mut pending = flow.pending.lock().unwrap();
    assert!(pending.take(&second).is_some());
    assert!(pending.take(&first).is_none());
}

#[test]
fn a_second_start_is_ignored() {
    let (seen, flow) = set_up(Duration::from_secs(1));
    let (hold, running) = spawn_held(&flow);
    let id = wait_for_id(&seen);
    let (second, cancelled) = flow.begin().unwrap();
    assert_eq!(second, id);
    assert!(cancelled.is_none());
    hold.0.open();
    running.join().unwrap();
    assert_eq!(names(&seen), "snapshot://started,snapshot://ready");
    assert_eq!(flow.pending.lock().unwrap().len(), 1);
}

#[test]
fn a_slow_capture_times_out() {
    let (seen, flow) = set_up(Duration::from_millis(20));
    let hold = Signal::new();
    let _release = OpenOnDrop(Arc::clone(&hold));
    let _ = start_held(&flow, ready, Some(hold));
    assert_eq!(names(&seen), "snapshot://started,snapshot://failed");
    assert_eq!(seen.events.lock().unwrap()[1].1["reason"], "timeout");
    assert!(flow.pending.lock().unwrap().is_empty());
}

/// A capturer that keeps reading until either its own five seconds run out or the flow cancels
/// it, and records that it ended. Like the macOS capturer, it only stops when asked.
struct Stoppable {
    stop: Arc<AtomicBool>,
    ended: Arc<AtomicBool>,
    stop_sig: Arc<Signal>,
    ended_sig: Arc<Signal>,
}

impl Capturer for Stoppable {
    fn capture_frontmost(
        &self,
        _is_excluded: &dyn Fn(&str, &str) -> bool,
    ) -> Result<Captured, Failure> {
        self.stop_sig.wait_timeout(Duration::from_secs(5));
        self.ended.store(true, Ordering::SeqCst);
        self.ended_sig.open();
        (ready)()
    }

    fn cancel(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.stop_sig.open();
    }
}

#[test]
fn a_capture_over_the_limit_is_asked_to_stop() {
    let (seen, flow) = set_up(Duration::from_millis(20));
    let stop = Arc::new(AtomicBool::new(false));
    let ended = Arc::new(AtomicBool::new(false));
    let stop_sig = Signal::new();
    let ended_sig = Signal::new();
    let (id, cancelled) = flow.begin().unwrap();
    run_with(
        &flow,
        id,
        cancelled.unwrap(),
        Box::new(Stoppable {
            stop: Arc::clone(&stop),
            ended: Arc::clone(&ended),
            stop_sig,
            ended_sig: Arc::clone(&ended_sig),
        }),
    );
    assert_eq!(names(&seen), "snapshot://started,snapshot://failed");
    assert_eq!(seen.events.lock().unwrap()[1].1["reason"], "timeout");
    assert!(stop.load(Ordering::SeqCst), "the flow asked it to stop");
    assert!(
        ended_sig.wait_timeout(Duration::from_secs(1)),
        "the capture thread ended"
    );
    assert!(ended.load(Ordering::SeqCst), "the capture thread ended");
    assert!(flow.pending.lock().unwrap().is_empty());
}

#[test]
fn interactive_cancellation_emits_cancelled_without_error_and_releases_gate() {
    let (seen, flow) = set_up(Duration::from_secs(1));
    let id = start(&flow, cancelled_by_user);
    assert_eq!(names(&seen), "snapshot://started,snapshot://cancelled");
    assert_eq!(seen.events.lock().unwrap()[1].1, json!({ "id": id }));
    assert!(flow.pending.lock().unwrap().is_empty());

    // Gate is immediately unlocked for a fresh capture right after Esc cancellation.
    let next = start(&flow, ready);
    assert_eq!(
        names(&seen),
        "snapshot://started,snapshot://cancelled,snapshot://started,snapshot://ready"
    );
    assert!(flow.pending.lock().unwrap().take(&next).is_some());
}

#[test]
fn structured_capture_diagnostic_is_included_on_failed_event() {
    let (seen, flow) = set_up(Duration::from_secs(1));
    let _ = start(&flow, || failure(2));
    assert_eq!(names(&seen), "snapshot://started,snapshot://failed");
    let payload = seen.events.lock().unwrap()[1].1.clone();
    assert_eq!(payload["reason"], "capture_error");
    assert_eq!(
        payload["message"],
        "SCScreenshotManager failed: stream busy"
    );
}

struct OverrideTimeout(Duration, Arc<Signal>);

impl Capturer for OverrideTimeout {
    fn capture_frontmost(&self, _: &dyn Fn(&str, &str) -> bool) -> Result<Captured, Failure> {
        self.1.wait_timeout(Duration::from_secs(5));
        ready()
    }
    fn timeout_override(&self) -> Option<Duration> {
        Some(self.0)
    }
    fn cancel(&self) {
        self.1.open();
    }
}

#[test]
fn capturer_timeout_override_applies_to_default_limit_only() {
    let seen: Seen = Arc::new(SeenEvents::default());
    let flow = Flow::new(
        Arc::new(Mutex::new(Pending::default())),
        Arc::new(Gate::default()),
        Arc::new(FakeEvents(seen.clone())),
    );
    let (id, cancelled) = flow.begin().unwrap();
    run_with(
        &flow,
        id,
        cancelled.unwrap(),
        Box::new(OverrideTimeout(Duration::from_millis(20), Signal::new())),
    );
    assert_eq!(names(&seen), "snapshot://started,snapshot://failed");
    assert_eq!(seen.events.lock().unwrap()[1].1["reason"], "timeout");
}

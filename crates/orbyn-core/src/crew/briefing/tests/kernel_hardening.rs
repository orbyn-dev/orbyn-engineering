//! Briefing in-flight cancellation and shutdown coverage through the Kernel query.

use std::sync::Arc;
use std::sync::{Mutex, mpsc};
use std::thread;
use std::time::Duration;

use orbyn_contracts::CrewReturnBriefing;

use super::super::kernel::{BRIEFING_PLUGIN, BriefingQuery, BriefingReader, load_snapshot};
use super::kernel::{
    fake_briefing, installed_registry, normalized, open_with, seed_decision,
    trusted_project_with_record,
};
use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    AvailabilityState, Call, CallCancel, CancelToken, Outcome, QueryHandler,
};

#[test]
fn load_snapshot_stops_between_reads_when_cancelled() {
    let (core, dir) = open_with(&["crew.briefing.read.v1"]);
    let project_id = trusted_project_with_record(&core, &dir);
    seed_decision(&core, &project_id);
    let mut reader = BriefingReader::for_project(&core.store, &project_id).unwrap();
    let cancel = CancelToken::new();
    let canceller = cancel.clone();
    let groups = Arc::new(Mutex::new(Vec::<&'static str>::new()));
    let seen = Arc::clone(&groups);
    reader.set_read_hook_for_test(move |group| {
        seen.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(group);
        if group == "decisions" {
            canceller.cancel();
        }
    });
    assert!(matches!(
        load_snapshot(
            &reader,
            "2026-12-17T00:00:00Z",
            CallCancel::from_token(&cancel)
        ),
        Err(CoreError::Internal(_))
    ));
    assert_eq!(
        groups
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_slice(),
        &["decisions"],
        "cancellation after the first read must stop before the next group"
    );
}

struct BlockingBriefingHandler {
    entered: Arc<Mutex<mpsc::Sender<()>>>,
}

impl QueryHandler<BriefingQuery> for BlockingBriefingHandler {
    fn read(&self, call: Call<'_, BriefingQuery>) -> Result<CrewReturnBriefing> {
        let _ = self
            .entered
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .send(());
        while !call.cancel.is_cancelled() {
            thread::yield_now();
        }
        Ok(fake_briefing(call.reader.project_id()))
    }
}

#[test]
fn briefing_in_flight_shutdown_cancels_the_read_and_falls_back() {
    let (mut core, dir) = open_with(&["crew.briefing.read.v1"]);
    let project_id = trusted_project_with_record(&core, &dir);
    let expected = normalized(core.crew_return_briefing_original(&project_id).unwrap());
    let (entered_tx, entered_rx) = mpsc::channel();
    let entered = Arc::new(Mutex::new(entered_tx));
    let factory_entered = Arc::clone(&entered);
    core.kernel = installed_registry(|builder| {
        builder
            .register_query::<BriefingQuery>(BRIEFING_PLUGIN, move |_deps| {
                Ok(Box::new(BlockingBriefingHandler {
                    entered: Arc::clone(&factory_entered),
                }) as Box<dyn QueryHandler<BriefingQuery>>)
            })
            .unwrap();
    });
    let core = Arc::new(core);
    let worker = {
        let core = Arc::clone(&core);
        let project_id = project_id.clone();
        thread::spawn(move || core.crew_return_briefing(&project_id))
    };
    entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the registered briefing handler started");
    core.kernel.shutdown();
    let actual = worker.join().unwrap().unwrap();
    assert_eq!(normalized(actual), expected);
    let observations = core.kernel.observations();
    assert_eq!(observations.len(), 1);
    assert_eq!(observations[0].outcome, Outcome::Cancelled);
    assert_eq!(
        core.kernel.read_availability::<BriefingQuery>().state,
        AvailabilityState::Stopped
    );
}

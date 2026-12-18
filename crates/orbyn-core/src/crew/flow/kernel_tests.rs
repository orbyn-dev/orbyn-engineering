//! Kernel query tests for `crew.flow_board.read.v1` and `crew.flow_run.read.v1`.

use std::sync::{Arc, Mutex, mpsc};
use std::{thread, time::Duration};

use orbyn_contracts::*;
use serde_json::json;

use super::kernel::*;
use crate::app::{Core, CoreConfig};
use crate::crew::Page;
use crate::error::{CoreError, Result};
use crate::plugins::kernel::*;
use crate::store::{CrewReview, FindingRepro};

const LIVE: &str = "echo SECRET_SIBLING_ANSWER_KEY_9911";
const REPRO: &str = "echo SECRET_REPRO_COMMAND_7733";
const PG: Page = Page {
    limit: 50,
    offset: 0,
};

macro_rules! obj {
    ($v:ident, $($t:tt)+) => {{
        let mut x: $v = serde_json::from_value(json!($($t)+)).unwrap();
        x.id = CrewObject::$v(x.clone()).computed_id().unwrap();
        x
    }};
}

fn seed(core: &Core) -> (String, String, String) {
    let (crew, s) = ("crew-h5-test".to_owned(), &core.store);
    let zh = format!("sha256:{}", "0".repeat(64));
    let (cm, ts) = ("a".repeat(40), "2026-12-18T00:00:00Z");
    let make = |out: &str, cmd: &str, run: &str| {
        let b = obj! {Brief, {"v":0,"id":zh,"crew_id":crew,"author":{"role":"lead","engine":"codex","member":"lead-1"},"created_at":ts,"kind":"implement","outcome":out,"inputs":[],"files":[{"path":"src/**","mode":"write"}],"allowed_effects":["read_repo","write_leased","run_checks"],"stop_when":["Done."],"budget":{"turns":10,"minutes":15}}};
        let k = obj! {AnswerKey, {"v":0,"id":zh,"crew_id":crew,"author":{"role":"lead","engine":"codex","member":"lead-1"},"created_at":ts,"brief":b.id,"checks":[{"id":"chk-1","kind":"command","params":{"run":cmd},"proves":"Exits 0."}],"protected_paths":["tests/**"]}};
        let id = s.create_crew_task(&b, &k, run).unwrap().id;
        s.add_crew_run(&id, "lead-1", "worker-1").unwrap();
        (id, b.id)
    };
    let (done, bid) = make(&format!("Ship without {LIVE}"), "echo ok", "run-1");
    let _live = make("Live", LIVE, "run-2");
    let (rev, _) = make("Review", "echo rev", "run-rev");
    s.add_crew_review(&CrewReview {
        task_id: rev.clone(),
        subject_id: done.clone(),
        lane: "code".into(),
        role: "review".into(),
        round: 1,
        commit: cm.clone(),
        check_of: None,
    })
    .unwrap();
    let f = obj! {Finding, {"v":0,"id":zh,"crew_id":crew,"author":{"role":"reviewer","engine":"codex","member":"lead-1"},"created_at":ts,"run_id":"run-rev","lane":"code","commit":cm,"severity":"high","path":"src/a.rs","line":1,"claim":"Bug.","evidence":"Seen.","repro":"Run."}};
    s.add_crew_finding(&rev, &f, "fp-1", 10).unwrap();
    let rp = json!({"id":"repro-1","kind":"command","params":{"run":REPRO},"proves":"Repro."});
    s.add_finding_repro(&FindingRepro {
        finding_id: f.id.as_str().into(),
        subject_id: done.clone(),
        repro: rp.to_string(),
    })
    .unwrap();
    let ev = |chk: &str, cmd: &str, p: &str| {
        let e = obj! {Evidence, {"v":0,"id":zh,"crew_id":crew,"author":{"role":"core","engine":"core"},"created_at":ts,"run_id":"run-1","check":chk,"command":cmd,"outcome":"pass","exit_code":0,"duration_ms":5,"commit":cm,"log_hash":zh,"excerpt":"","artifacts":[],"proves":p,"does_not_prove":"Else."}};
        let obj = CrewObject::Evidence(e.clone());
        s.add_crew_object(&done, &obj).unwrap();
        e.id
    };
    let e1 = ev("chk-1", &format!("echo ok && {LIVE}"), "Exits 0.");
    let e2 = ev("repro-1", REPRO, "Repro.");
    let g = obj! {Gate, {"v":0,"id":zh,"crew_id":crew,"author":{"role":"core","engine":"core"},"created_at":ts,"run_id":"run-1","stage":"checks","subject":bid,"decision":"pass","decided_by":"code","evidence":[e1,e2],"reason":"Passed."}};
    s.add_crew_object(&done, &CrewObject::Gate(g)).unwrap();
    for st in ["routed", "running", "verifying"] {
        s.move_crew_task(&done, st, None).unwrap();
    }
    s.pass_crew_task(&done, &[e1.as_str().into()]).unwrap();
    (crew, done, rev)
}

#[tokio::test]
async fn crew_flow_kernel_e2e() {
    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    (cfg.crew_preview, cfg.crew_confine_workers) = (true, false);
    let mut c = Core::open(cfg).unwrap();
    let (crew, tid, rev) = seed(&c);
    let brd = |c: &Core| c.crew_flow_board(&crew, None, None, None, None, None, PG);
    let bo = c
        .crew_flow_board_original(&crew, None, None, None, None, None, PG)
        .unwrap();
    let ro = c.crew_flow_run_original(&tid).unwrap();
    assert!(brd(&c).unwrap() == bo && c.crew_flow_run(&tid).unwrap() == ro);
    assert!(c.kernel.observations().is_empty());
    c.config.kernel_reads = vec![FLOW_BOARD_QUERY_KEY.into(), FLOW_RUN_QUERY_KEY.into()];
    c.config.crew_preview = false;
    assert!(matches!(brd(&c), Err(CoreError::NotFound(_))));
    assert!(matches!(c.crew_flow_run(&tid), Err(CoreError::NotFound(_))));
    assert!(c.kernel.observations().is_empty());
    c.config.crew_preview = true;
    let (bk, rk) = (brd(&c).unwrap(), c.crew_flow_run(&tid).unwrap());
    let bs = serde_json::to_string(&bk).unwrap();
    let rs = serde_json::to_string(&rk).unwrap();
    assert_eq!(bs, serde_json::to_string(&bo).unwrap());
    assert_eq!(rs, serde_json::to_string(&ro).unwrap());
    assert!(!bs.contains(LIVE) && !bs.contains(REPRO));
    assert!(!rs.contains(LIVE) && !rs.contains(REPRO) && rk.checks.len() == 1);
    let bad = c.crew_flow_board(&crew, None, None, None, Some("bogus"), None, PG);
    assert!(matches!(bad, Err(CoreError::Invalid(_))));
    assert!(matches!(c.crew_flow_run(&rev), Err(CoreError::NotFound(_))));
    let o = c.kernel.observations();
    assert_eq!((o.len(), o[2].outcome), (3, Outcome::Refused));
    c.config.kernel_reads.retain(|k| k != FLOW_BOARD_QUERY_KEY);
    assert!(brd(&c).unwrap() == bk && c.kernel.observations().len() == 3);
    assert!(c.crew_flow_run(&tid).unwrap() == rk && c.kernel.observations().len() == 4);
    c.config.kernel_reads.push(FLOW_BOARD_QUERY_KEY.into());
    let cancel = CancelToken::new();
    cancel.cancel();
    let bi = (
        crew.clone(),
        Default::default(),
        None,
        8,
        PG,
        Arc::default(),
    );
    let r = FlowBoardReader::for_device(&c.store).read(&bi, CallCancel::from_token(&cancel));
    assert!(matches!(r, Err(CoreError::Internal(_))));
    let opts = CallOptions {
        cancel: Some(&cancel),
        deadline: None,
    };
    let rr = FlowRunReader::for_device(&c.store);
    let k = &c.kernel;
    let res = k.invoke_with::<FlowRunReadQuery>(rr, tid.clone(), opts);
    assert!(matches!(res, Err(KernelError::Cancelled { .. })));
    struct FailBoard;
    impl QueryHandler<FlowBoardReadQuery> for FailBoard {
        fn read(&self, _: Call<'_, FlowBoardReadQuery>) -> Result<FlowBoard> {
            Err(CoreError::Internal("boom".into()))
        }
    }
    struct BlockRun(Arc<Mutex<mpsc::Sender<()>>>);
    impl QueryHandler<FlowRunReadQuery> for BlockRun {
        fn read(&self, call: Call<'_, FlowRunReadQuery>) -> Result<FlowRunPage> {
            let _ = self.0.lock().unwrap().send(());
            while !call.cancel.is_cancelled() {
                thread::yield_now();
            }
            Err(CoreError::Internal("cancelled".into()))
        }
    }
    let (etx, erx) = mpsc::channel();
    let ent = Arc::new(Mutex::new(etx));
    let mut b = RegistryBuilder::new();
    b.register_query::<FlowBoardReadQuery>(FLOW_BOARD_PLUGIN, |_| Ok(Box::new(FailBoard)))
        .unwrap();
    b.register_query::<FlowRunReadQuery>(FLOW_RUN_PLUGIN, move |_| {
        Ok(Box::new(BlockRun(Arc::clone(&ent))))
    })
    .unwrap();
    c.kernel = b.build().unwrap();
    assert_eq!(brd(&c).unwrap(), bo);
    assert_eq!(c.kernel.observations()[0].outcome, Outcome::Failed);
    let c = Arc::new(c);
    let (c2, id) = (Arc::clone(&c), tid.clone());
    let w = thread::spawn(move || c2.crew_flow_run(&id));
    erx.recv_timeout(Duration::from_secs(10)).unwrap();
    c.shutdown().await;
    assert_eq!(w.join().unwrap().unwrap(), ro);
    assert_eq!(c.kernel.observations()[1].outcome, Outcome::Cancelled);
    let st = c.kernel.read_availability::<FlowRunReadQuery>().state;
    assert_eq!(st, AvailabilityState::Stopped);
    assert_eq!(c.crew_flow_run(&tid).unwrap(), ro);
}

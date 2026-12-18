//! Release-profile performance matrix for the two Kernel pilot reads (maintainer benchmark).
//!
//! Run via the repository's remote Cargo policy, for example:
//! `KERNEL_PERF_OUT=/tmp/perf-a.json cargo run --release -p orbyn-core --example kernel_perf`
//!
//! The harness seeds one temporary data directory and compares the two selector states on identical
//! data with balanced, randomly started pair order:
//! legacy vs registered by default, or legacy:legacy / registered:registered for A/A noise controls.
//! It measures repeated `Core::open`, warm briefing and session-plan reads, repeated
//! registration/disposal cycles, concurrent reads, process RSS, and parity of both reads across arms.
//! Open/cycle arms reflect the hardened behaviour: a `legacy` selection skips registry construction
//! (so legacy open is the pre-Kernel read path and registered open pays registry build). Warm reads
//! are a dispatch comparison: the Core is opened with a registered selection (as a production
//! registered start would) and each timed call sets the selector, so both arms exercise the same
//! already-built registry; production selection is startup-only (`ORBYN_KERNEL_READS` is read at
//! `Core::open`). The in-crate `app::kernel` tests assert which observations the selector produced.
//! No model, network, or subscription is involved.
//!
//! Environment: `KERNEL_PERF_ARMS` (default `legacy:registered`), `KERNEL_PERF_COLD` (default 100 open pairs),
//! `KERNEL_PERF_WARM` (default 100 pairs), `KERNEL_PERF_CYCLES` (default 50), `KERNEL_PERF_THREADS`
//! (default `1,2,4,8`), `KERNEL_PERF_READS` (default 50 per thread), `KERNEL_PERF_OUT` (JSON path),
//! `KERNEL_PERF_SHA` (candidate commit), `KERNEL_PERF_SEED` (order seed), `KERNEL_PERF_ROOT` (temp parent).

use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use orbyn_contracts::{
    AlwaysOnObservationKind, RecordObservationRequest, SessionPlan, SessionPlanStep,
    UpdateSessionPlan,
};
use orbyn_core::{Core, CoreConfig};
use orbyn_store::{NewProject, NewThread};
use serde_json::{Value, json};

const PILOT_READS: [&str; 2] = ["crew.briefing.read.v1", "thread.plan.read.v1"];
const DEFAULT_THREADS: &str = "1,2,4,8";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Selection {
    Legacy,
    Registered,
}

impl Selection {
    fn parse(label: &str) -> Result<Self, String> {
        match label {
            "legacy" | "0" | "false" | "off" => Ok(Self::Legacy),
            "registered" | "1" | "true" | "on" | "*" | "all" => Ok(Self::Registered),
            other => Err(format!(
                "unknown arm selection {other:?} (use legacy or registered)"
            )),
        }
    }

    fn keys(self) -> Vec<String> {
        match self {
            Self::Legacy => Vec::new(),
            Self::Registered => PILOT_READS.iter().map(|key| (*key).to_owned()).collect(),
        }
    }
}

struct Settings {
    arms: [Selection; 2],
    labels: [String; 2],
    open_pairs: usize,
    warm_pairs: usize,
    cycles: usize,
    threads: Vec<usize>,
    reads_per_thread: usize,
    seed: u64,
}

impl Settings {
    fn from_env() -> Result<Self, String> {
        let arms_text =
            std::env::var("KERNEL_PERF_ARMS").unwrap_or_else(|_| "legacy:registered".into());
        let parts: Vec<&str> = arms_text.split(':').collect();
        if parts.len() != 2 {
            return Err(format!("KERNEL_PERF_ARMS must be A:B, got {arms_text:?}"));
        }
        let arms = [Selection::parse(parts[0])?, Selection::parse(parts[1])?];
        let number = |name: &str, default: usize| -> Result<usize, String> {
            match std::env::var(name) {
                Ok(value) => value
                    .parse::<usize>()
                    .map_err(|_| format!("{name} must be a positive integer, got {value:?}")),
                Err(_) => Ok(default),
            }
        };
        let open_pairs = number("KERNEL_PERF_COLD", 100)?;
        let warm_pairs = number("KERNEL_PERF_WARM", 100)?;
        let cycles = number("KERNEL_PERF_CYCLES", 50)?;
        let reads_per_thread = number("KERNEL_PERF_READS", 50)?;
        if open_pairs == 0 || warm_pairs == 0 || cycles == 0 || reads_per_thread == 0 {
            return Err("sample counts must be positive".into());
        }
        let threads_text =
            std::env::var("KERNEL_PERF_THREADS").unwrap_or_else(|_| DEFAULT_THREADS.into());
        let mut threads = Vec::new();
        for value in threads_text.split(',') {
            threads.push(
                value
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| format!("KERNEL_PERF_THREADS has bad value {value:?}"))?,
            );
        }
        if threads.is_empty() || threads.contains(&0) {
            return Err("KERNEL_PERF_THREADS must list positive thread counts".into());
        }
        let seed = std::env::var("KERNEL_PERF_SEED")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0x9e37_79b9_7f4a_7c15);
        Ok(Self {
            arms,
            labels: [parts[0].to_owned(), parts[1].to_owned()],
            open_pairs,
            warm_pairs,
            cycles,
            threads,
            reads_per_thread,
            seed,
        })
    }
}

fn next_random(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

/// Balanced pair order with a random start: `true` means arm A first, `false` arm B first.
fn a_first(invert: bool, index: usize) -> bool {
    index.is_multiple_of(2) ^ invert
}

fn stats_us(mut samples: Vec<Duration>) -> Value {
    samples.sort();
    let n = samples.len();
    let micros = |d: Duration| d.as_secs_f64() * 1e6;
    let median = if n % 2 == 1 {
        micros(samples[n / 2])
    } else {
        (micros(samples[n / 2 - 1]) + micros(samples[n / 2])) / 2.0
    };
    let p95 = micros(samples[((n * 95).div_ceil(100)).saturating_sub(1).min(n - 1)]);
    let mean = samples.iter().map(|d| micros(*d)).sum::<f64>() / n as f64;
    json!({
        "n": n,
        "p50_us": round(median),
        "p95_us": round(p95),
        "mean_us": round(mean),
        "min_us": round(micros(samples[0])),
        "max_us": round(micros(samples[n - 1])),
    })
}

fn round(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn raw_us(samples: &[Duration]) -> Vec<f64> {
    samples
        .iter()
        .map(|d| round(d.as_secs_f64() * 1e6))
        .collect()
}

fn delta_pct(a: &Value, b: &Value) -> Value {
    let pct = |key: &str| {
        let base = a[key].as_f64().unwrap_or(0.0);
        let other = b[key].as_f64().unwrap_or(0.0);
        if base == 0.0 {
            0.0
        } else {
            round((other - base) / base * 100.0)
        }
    };
    json!({ "p50_pct": pct("p50_us"), "p95_pct": pct("p95_us"), "mean_pct": pct("mean_us") })
}

fn read_trim(path: &str) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_owned())
}

fn rss_kib() -> Option<u64> {
    std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|text| {
            text.split_whitespace()
                .nth(1)
                .and_then(|value| value.parse::<u64>().ok())
        })
        .map(|pages| pages * 4)
}

fn rss_mb() -> Value {
    match rss_kib() {
        Some(kib) => json!(round(kib as f64 / 1024.0)),
        None => Value::Null,
    }
}

fn config_for(dir: &Path, selection: Selection) -> CoreConfig {
    let mut config = CoreConfig::new(dir.to_path_buf(), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    config.kernel_reads = selection.keys();
    config
}

struct Fixture {
    project_id: String,
    first_thread: String,
    second_thread: String,
}

fn seed(dir: &Path) -> Result<Fixture, String> {
    let core = Core::open(config_for(dir, Selection::Legacy)).map_err(|error| error.to_string())?;
    let path_str = dir.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &path_str,
            name: "KernelPerf",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .map_err(|error| error.to_string())?;
    core.store
        .trust_project(&project.id, "perf")
        .map_err(|error| error.to_string())?;
    core.record_always_on_observation(
        &project.id,
        RecordObservationRequest {
            kind: AlwaysOnObservationKind::CiFailure,
            source_key: "github:ci".into(),
            revision: "rev-2".into(),
            dedup_key: "ci:main:unit".into(),
            summary: "Unit suite failed".into(),
            owned_paths: vec![],
            evidence_uri: None,
            status: None,
        },
        None,
    )
    .map_err(|error| error.to_string())?;
    let make_thread = |title: &str| -> Result<String, String> {
        core.store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: title.to_owned(),
                engine: "codex".into(),
                model: None,
                cwd: path_str.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .map(|thread| thread.id)
            .map_err(|error| error.to_string())
    };
    let first_thread = make_thread("Chief A")?;
    let second_thread = make_thread("Chief B")?;
    for (thread_id, title) in [(&first_thread, "Plan A"), (&second_thread, "Plan B")] {
        core.update_session_plan(
            thread_id,
            &UpdateSessionPlan {
                expected_revision: 0,
                plan: Some(SessionPlan {
                    id: String::new(),
                    title: title.into(),
                    markdown: "Local plan body".into(),
                    constraints: String::new(),
                    steps: vec![SessionPlanStep {
                        id: "s1".into(),
                        title: "Step".into(),
                        completed: false,
                        ..Default::default()
                    }],
                }),
            },
        )
        .map_err(|error| error.to_string())?;
    }
    drop(core);
    Ok(Fixture {
        project_id: project.id,
        first_thread,
        second_thread,
    })
}

fn main() {
    if let Err(error) = run() {
        eprintln!("kernel_perf failed: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let settings = Settings::from_env()?;
    // KERNEL_PERF_ROOT is an optional parent directory; only this process's own managed subdirectory
    // is ever removed, so a mistyped value cannot delete unrelated data.
    let parent: PathBuf = match std::env::var("KERNEL_PERF_ROOT") {
        Ok(value) => PathBuf::from(value),
        Err(_) => std::env::temp_dir(),
    };
    let temp_root = parent.join(format!("orbyn-kernel-perf-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_root);
    let seed_dir = temp_root.join("data");
    std::fs::create_dir_all(&seed_dir).map_err(|error| error.to_string())?;
    let fixture = seed(&seed_dir)?;
    let rss_after_seed = rss_mb();
    let [label_a, label_b] = &settings.labels;
    let mut seed = settings.seed;
    let invert = next_random(&mut seed) & 1 == 1;

    // 1. Repeated open/drop pairs on the same data (selection is the only difference: legacy skips
    // registry construction, registered builds it; the first pair includes first-touch opens).
    let mut opens = [Vec::new(), Vec::new()];
    for index in 0..settings.open_pairs {
        let a = a_first(invert, index);
        let order = if a { [0usize, 1] } else { [1, 0] };
        for side in order {
            opens[side].push(time_open(&seed_dir, settings.arms[side])?);
        }
    }

    // 3. Warm reads on one Core, selector set before every call, plus parity validation. This is a
    // dispatch comparison, not production selection: open registered so the registry exists (legacy
    // startup would skip construction); the legacy arm then clears the selector and takes the original
    // path. In production the selector is only read when `Core::open` builds the registry.
    let mut core = Core::open(config_for(&seed_dir, Selection::Registered))
        .map_err(|error| error.to_string())?;
    let _ = core
        .crew_return_briefing(&fixture.project_id)
        .map_err(|error| error.to_string())?;
    let _ = core
        .session_plan(&fixture.first_thread)
        .map_err(|error| error.to_string())?;
    let p = fixture.project_id.clone();
    let t0 = fixture.first_thread.clone();
    let t1 = fixture.second_thread.clone();
    let mut briefing = [Vec::new(), Vec::new()];
    let mut plan = [Vec::new(), Vec::new()];
    let mut briefing_samples: [Option<Value>; 2] = [None, None];
    let mut plan_samples: [Option<Value>; 2] = [None, None];
    for index in 0..settings.warm_pairs {
        let a = a_first(invert, index);
        let order = if a { [0usize, 1] } else { [1, 0] };
        for side in order {
            core.config.kernel_reads = settings.arms[side].keys();
            let started = Instant::now();
            let value = black_box(
                core.crew_return_briefing(&p)
                    .map_err(|error| error.to_string())?,
            );
            briefing[side].push(started.elapsed());
            if briefing_samples[side].is_none() {
                let mut json_value =
                    serde_json::to_value(&value).map_err(|error| error.to_string())?;
                if let Some(object) = json_value.as_object_mut() {
                    object.remove("generatedAt");
                    object.remove("generated_at");
                }
                briefing_samples[side] = Some(json_value);
            }
            let thread = if index % 2 == 0 { &t0 } else { &t1 };
            let started = Instant::now();
            let value = black_box(
                core.session_plan(thread)
                    .map_err(|error| error.to_string())?,
            );
            plan[side].push(started.elapsed());
            if plan_samples[side].is_none() {
                plan_samples[side] =
                    Some(serde_json::to_value(&value).map_err(|error| error.to_string())?);
            }
        }
    }
    let briefing_parity = briefing_samples[0] == briefing_samples[1];
    let plan_parity = plan_samples[0] == plan_samples[1];
    let rss_after_reads = rss_mb();
    drop(core);

    // 4. Repeated registration + disposal cycles (Core open builds and drops the Kernel registry).
    let mut cycles = [Vec::new(), Vec::new()];
    for index in 0..settings.cycles {
        let a = a_first(invert, index);
        let order = if a { [0usize, 1] } else { [1, 0] };
        for side in order {
            let started = Instant::now();
            let core = Core::open(config_for(&seed_dir, settings.arms[side]))
                .map_err(|error| error.to_string())?;
            black_box(&core);
            drop(core);
            cycles[side].push(started.elapsed());
        }
    }
    let rss_after_cycles = rss_mb();

    // 5. Concurrent reads per arm on separate warmed copies, alternating briefing and plan calls.
    // The arm order is randomized per run so the second arm never always benefits from cache warmth.
    let mut concurrent = Vec::new();
    let concurrent_first = a_first(invert, 9000);
    let concurrent_order = if concurrent_first {
        [0usize, 1]
    } else {
        [1, 0]
    };
    for side in concurrent_order {
        let arm = settings.arms[side];
        let core =
            Arc::new(Core::open(config_for(&seed_dir, arm)).map_err(|error| error.to_string())?);
        let _ = core
            .crew_return_briefing(&fixture.project_id)
            .map_err(|error| error.to_string())?;
        let _ = core
            .session_plan(&fixture.first_thread)
            .map_err(|error| error.to_string())?;
        let mut rows = Vec::new();
        for &threads in &settings.threads {
            let barrier = Arc::new(std::sync::Barrier::new(threads + 1));
            let mut workers = Vec::new();
            for _ in 0..threads {
                let core = Arc::clone(&core);
                let barrier = Arc::clone(&barrier);
                let p = fixture.project_id.clone();
                let t0 = fixture.first_thread.clone();
                let t1 = fixture.second_thread.clone();
                workers.push(thread::spawn(move || -> Vec<Duration> {
                    let mut samples = Vec::with_capacity(settings.reads_per_thread);
                    barrier.wait();
                    for read in 0..settings.reads_per_thread {
                        let started = Instant::now();
                        if read % 2 == 0 {
                            black_box(core.crew_return_briefing(&p).unwrap());
                        } else {
                            black_box(
                                core.session_plan(if read % 4 == 1 { &t0 } else { &t1 })
                                    .unwrap(),
                            );
                        }
                        samples.push(started.elapsed());
                    }
                    samples
                }));
            }
            barrier.wait();
            let started = Instant::now();
            let mut samples = Vec::new();
            for worker in workers {
                samples.extend(worker.join().map_err(|_| "worker panicked".to_owned())?);
            }
            let elapsed = started.elapsed();
            let total = threads * settings.reads_per_thread;
            rows.push(json!({
                "threads": threads,
                "reads_per_thread": settings.reads_per_thread,
                "reads": stats_us(samples),
                "throughput_reads_per_s": round(total as f64 / elapsed.as_secs_f64()),
            }));
        }
        concurrent.push(json!({ "arm": if side == 0 { label_a } else { label_b }, "runs": rows }));
    }
    let rss_end = rss_mb();

    let report = json!({
        "meta": {
            "sha": std::env::var("KERNEL_PERF_SHA").ok(),
            "profile": if cfg!(debug_assertions) { "debug test/example" } else { "release" },
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "available_parallelism": thread::available_parallelism().map(|n| n.get()).ok(),
            "cpu_model": cpu_model(),
            "loadavg": read_trim("/proc/loadavg"),
            "timestamp_unix": SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).ok(),
            "arms": [label_a, label_b],
            "seed": settings.seed,
            "order": "balanced alternating arm order with a random start; concurrent-arm order randomized",
            "legacy_open_skips_registry": true,
            "counts": {
                "open_pairs": settings.open_pairs,
                "warm_read_pairs": settings.warm_pairs,
                "cycles_per_arm": settings.cycles,
                "threads": settings.threads,
                "reads_per_thread": settings.reads_per_thread,
            },
            "fixture": { "projects": 1, "threads": 2, "observation": 1, "plans": 2, "plan_steps": 1 },
            "concurrent_first_arm": if concurrent_first { label_a } else { label_b },
            "routing_proof": "selection-only timing; routing/observations are asserted by the in-crate app::kernel tests and route selector tests",
        },
        "parity": { "briefing_equal": briefing_parity, "plan_equal": plan_parity },
        "open_pairs": {
            "a": stats_us(opens[0].clone()),
            "b": stats_us(opens[1].clone()),
            "delta": delta_pct(&stats_us(opens[0].clone()), &stats_us(opens[1].clone())),
        },
        "warm_reads": {
            "briefing": {
                "a": stats_us(briefing[0].clone()),
                "b": stats_us(briefing[1].clone()),
                "delta": delta_pct(&stats_us(briefing[0].clone()), &stats_us(briefing[1].clone())),
            },
            "session_plan": {
                "a": stats_us(plan[0].clone()),
                "b": stats_us(plan[1].clone()),
                "delta": delta_pct(&stats_us(plan[0].clone()), &stats_us(plan[1].clone())),
            },
        },
        "register_dispose_cycles": {
            "a": stats_us(cycles[0].clone()),
            "b": stats_us(cycles[1].clone()),
            "delta": delta_pct(&stats_us(cycles[0].clone()), &stats_us(cycles[1].clone())),
        },
        "concurrent": concurrent,
        "raw_us": {
            "open_a": raw_us(&opens[0]),
            "open_b": raw_us(&opens[1]),
            "briefing_a": raw_us(&briefing[0]),
            "briefing_b": raw_us(&briefing[1]),
            "plan_a": raw_us(&plan[0]),
            "plan_b": raw_us(&plan[1]),
            "cycles_a": raw_us(&cycles[0]),
            "cycles_b": raw_us(&cycles[1]),
        },
        "memory": {
            "rss_mb_after_seed": rss_after_seed,
            "rss_mb_after_reads": rss_after_reads,
            "rss_mb_after_cycles": rss_after_cycles,
            "rss_mb_end": rss_end,
            "note": "process RSS (Linux /proc/self/statm), indicative only; allocator retention is not separated",
        },
    });

    println!(
        "arms: A={label_a} B={label_b}; seed={}; parity: briefing={briefing_parity} plan={plan_parity}; open p50 delta={}%, briefing p95 delta={}%, plan p95 delta={}%; cycles p50 delta={}%",
        settings.seed,
        report["open_pairs"]["delta"]["p50_pct"],
        report["warm_reads"]["briefing"]["delta"]["p95_pct"],
        report["warm_reads"]["session_plan"]["delta"]["p95_pct"],
        report["register_dispose_cycles"]["delta"]["p50_pct"],
    );
    if let Ok(path) = std::env::var("KERNEL_PERF_OUT") {
        std::fs::write(
            &path,
            serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
    }
    let _ = std::fs::remove_dir_all(&temp_root);
    Ok(())
}

fn time_open(dir: &Path, selection: Selection) -> Result<Duration, String> {
    let started = Instant::now();
    let core = Core::open(config_for(dir, selection)).map_err(|error| error.to_string())?;
    black_box(&core);
    let elapsed = started.elapsed();
    drop(core);
    Ok(elapsed)
}

fn cpu_model() -> Option<String> {
    let text = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    text.lines()
        .find(|line| line.starts_with("model name"))
        .and_then(|line| {
            line.split_once(':')
                .map(|(_, value)| value.trim().to_owned())
        })
}

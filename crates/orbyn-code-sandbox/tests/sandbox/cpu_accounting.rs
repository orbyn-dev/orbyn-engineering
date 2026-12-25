use super::{done, failed, finish};
use orbyn_code_sandbox::{ErrorKind, Limits};
use serde_json::json;
use std::time::{Duration, Instant};

#[tokio::test]
async fn concurrent_tool_calls_preserve_cpu_accounting() {
    // Staggered concurrent calls whose combined wait exceeds the CPU budget must not charge
    // the second call's wait time after the first call completes.
    let limits = Limits {
        cpu: Duration::from_millis(150),
        ..Limits::default()
    };
    let step = finish(
        "return await Promise.all([tools.slow({ ms: 30 }), tools.slow({ ms: 400 })]);",
        limits,
    )
    .await;
    assert_eq!(done(step), json!(["slept", "slept"]));

    // An unawaited slow call still in flight must not pause CPU accounting while JS spins.
    let limits = Limits {
        cpu: Duration::from_millis(120),
        wall: Duration::from_secs(3),
        ..Limits::default()
    };
    let code = "const pending = tools.slow({ ms: 2000 });\n\
        await tools.slow({ ms: 20 });\n\
        while (true) {}";
    let began = Instant::now();
    let error = failed(finish(code, limits).await);
    assert_eq!(error.kind, ErrorKind::Limit);
    assert!(error.message.contains("CPU"), "{}", error.message);
    assert!(began.elapsed() < Duration::from_secs(2));
}

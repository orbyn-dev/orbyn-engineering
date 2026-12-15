//! The data-class routes over HTTP: they are reads, they sit behind the Preview flag, and they refuse what is not a thread, a
//! task or a path. The table test in `crew_tests.rs` checks that all three are listed as reads for the marker Autopilot refuses by,
//! and the core tests (`crew::tests::classes`) check what each view holds.

use orbyn_core::crew::changes::changes_crew_state;

use super::fixture;

#[tokio::test]
async fn the_class_routes_refuse_what_names_nothing_and_change_nothing() {
    let app = fixture::serve_crew("orbynd-classes-on", true, false);
    // No thread named, and a thread that does not exist.
    assert_eq!(app.get("/api/crew/classes").await.0, 400);
    // Either id, never both and never neither; a malformed id is refused; an unknown project is not found.
    assert_eq!(app.get("/api/crew/classes?project=nope").await.0, 404);
    // A repeated id key is refused the same way by both routes.
    for path in [
        "/api/crew/classes?thread=a&thread=b",
        "/api/crew/classes?project=a&project=b",
        "/api/crew/classes/test?thread=a&thread=b&path=x",
        "/api/crew/classes/test?project=a&project=b&path=x",
    ] {
        assert_eq!(app.get(path).await.0, 400, "{path}");
    }
    assert_eq!(app.get("/api/crew/classes?project=a%20b").await.0, 400);
    assert_eq!(app.get("/api/crew/classes?thread=a%20b").await.0, 400);
    let (status, body) = app.get("/api/crew/classes?thread=t&project=p").await;
    assert_eq!(status, 400);
    assert!(
        body.to_string()
            .contains("give thread or project, not both")
    );
    let (status, body) = app.get("/api/crew/classes/test?path=a").await;
    assert_eq!(status, 400);
    assert!(body.to_string().contains("thread or project is required"));
    assert_eq!(
        app.get("/api/crew/classes/test?project=nope&path=a")
            .await
            .0,
        404
    );
    assert_eq!(
        app.get("/api/crew/classes/test?thread=t&project=p&path=a")
            .await
            .0,
        400
    );
    assert_eq!(app.get("/api/crew/classes?thread=nope").await.0, 404);
    assert_eq!(app.get("/api/crew/classes/test?path=a").await.0, 400);
    assert_eq!(
        app.get("/api/crew/classes/test?thread=nope&path=a").await.0,
        404
    );
    // A malformed query answers in the app's error shape, not plain text.
    let (status, body) = app
        .get("/api/crew/classes/test?thread=t&path=%FF%FE&x=%")
        .await;
    assert!(status == 400 || status == 404, "{status}");
    assert!(body.get("code").is_some() || status == 404, "{body}");
    // A task that does not exist, and an id that is not one.
    assert_eq!(app.get("/api/crew/route/nope").await.0, 404);
    assert_eq!(app.get("/api/crew/route/a%20b").await.0, 400);
    // All three are reads for the marker Autopilot refuses by: an agent may look and cannot be mistaken for a change.
    for path in [
        "/api/crew/classes",
        "/api/crew/classes/test",
        "/api/crew/route/t1",
    ] {
        assert!(!changes_crew_state(path), "{path}");
    }
    // There is no write route here: any other method is refused.
    for method in ["POST", "PUT", "PATCH", "DELETE"] {
        let (status, _) = app.call(method, "/api/crew/classes", None).await;
        assert_eq!(status, 405, "{method}");
    }
}

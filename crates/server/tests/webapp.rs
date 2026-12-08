//! FireDrone: the web app router (`webapp::router`): nav links, vehicle
//! names, the static files with their fallback to index.html, and the cache
//! headers; and the AI notes on flights (`webapp::notes_router`).

use flight_review_server::webapp::{self, NavLink};

async fn serve(app: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

async fn start(static_dir: &std::path::Path, links: Vec<NavLink>) -> String {
    serve(webapp::router(Some(static_dir), links, None)).await
}

fn cache_control(res: &reqwest::Response) -> &str {
    res.headers()
        .get("cache-control")
        .map(|v| v.to_str().unwrap())
        .unwrap_or("")
}

#[tokio::test]
async fn test_web_app_files_and_nav_links() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("index.html"), "<!doctype html>app").unwrap();
    std::fs::write(dir.path().join("favicon.svg"), "<svg/>").unwrap();
    let immutable = dir.path().join("_app/immutable");
    std::fs::create_dir_all(&immutable).unwrap();
    std::fs::write(immutable.join("start.abc123.js"), "export {}").unwrap();

    let links = vec!["Fleet=https://fleet.example.com".parse().unwrap()];
    let base = start(dir.path(), links).await;
    let get = |path: &str| reqwest::get(format!("{base}{path}"));

    let res = get("/api/nav-links").await.unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(cache_control(&res), "no-cache");
    let body: serde_json::Value = res.json().await.unwrap();
    assert_eq!(
        body,
        serde_json::json!([{"name": "Fleet", "url": "https://fleet.example.com"}])
    );

    // Client-side route: index.html, revalidated on every load.
    let res = get("/browse").await.unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(cache_control(&res), "no-cache");
    assert_eq!(res.text().await.unwrap(), "<!doctype html>app");

    let res = get("/favicon.svg").await.unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(cache_control(&res), "no-cache");

    // Hashed build output: cached for good.
    let res = get("/_app/immutable/start.abc123.js").await.unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(cache_control(&res), "public, max-age=31536000, immutable");
    assert_eq!(res.text().await.unwrap(), "export {}");

    // A missing asset (e.g. from an older version) is a 404, not a cached index.html.
    let res = get("/_app/immutable/start.old456.js").await.unwrap();
    assert_eq!(res.status(), 404);
    assert_eq!(cache_control(&res), "no-cache");
}

#[tokio::test]
async fn test_no_nav_links() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("index.html"), "app").unwrap();
    let base = start(dir.path(), vec![]).await;
    let body: serde_json::Value = reqwest::get(format!("{base}/api/nav-links"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body, serde_json::json!([]));
}

#[tokio::test]
async fn test_vehicle_names() {
    // stands in for FireDrone Fleet's /api/drone-names
    let fleet = serve(axum::Router::new().route(
        "/api/drone-names",
        axum::routing::get(|| async {
            axum::Json(serde_json::json!({"fd-0003": "Dev Drone 1", "fd-0004": 7}))
        }),
    ))
    .await;
    let names = |app| async {
        let base = serve(app).await;
        reqwest::get(format!("{base}/api/vehicle-names"))
            .await
            .unwrap()
            .json::<serde_json::Value>()
            .await
            .unwrap()
    };

    let app = webapp::router(None, vec![], Some(format!("{fleet}/api/drone-names")));
    // text names only
    assert_eq!(
        names(app).await,
        serde_json::json!({"fd-0003": "Dev Drone 1"})
    );
    // not configured, or fleet not answering: no names, the page shows IDs
    assert_eq!(
        names(webapp::router(None, vec![], None)).await,
        serde_json::json!({})
    );
    let gone = webapp::router(None, vec![], Some(format!("{fleet}/nothing-here")));
    assert_eq!(names(gone).await, serde_json::json!({}));
}

#[tokio::test]
async fn test_flight_notes() {
    const LOG: &str = "0b9a4f0e-1f0e-4c56-9d3a-2f6f1c1d7a10";
    const OTHER: &str = "0b9a4f0e-1f0e-4c56-9d3a-2f6f1c1d7a11";
    const BROKEN: &str = "0b9a4f0e-1f0e-4c56-9d3a-2f6f1c1d7a12";
    // stands in for FireDrone Fleet's /api/flight-notes/<log id>
    let fleet = serve(axum::Router::new().route(
        "/api/flight-notes/{id}",
        axum::routing::get(|axum::extract::Path(id): axum::extract::Path<String>| async move {
            use axum::response::IntoResponse;
            match id.as_str() {
                LOG => axum::Json(serde_json::json!({
                    "verdict": "problem", "verdict_text": "problem",
                    "headline": "Visual odometry stopped and the failsafe fired.",
                    "findings": [{
                        "title": "VIO dropout", "severity": "problem", "confidence": "high",
                        "explanation": "The gap was longer than the timeout.", "check": "",
                        "evidence": [{"label": "Longest gap in visual odometry", "value": "8198 ms", "more": ""}],
                        "what_claude_was_sent": "not for the page"
                    }],
                    "suggestions": [{"parameter": "COM_LOW_BAT_ACT", "current": "0", "suggested": "2",
                                     "reason": "Land on a low battery.", "confidence": "medium"}],
                    "model": "claude-opus-5-5", "written_at": 1796700000,
                    "url": "javascript:alert(1)", "input_tokens": 12706
                }))
                .into_response(),
                BROKEN => axum::Json(serde_json::json!({"headline": 7})).into_response(),
                _ => axum::http::StatusCode::NOT_FOUND.into_response(),
            }
        }),
    ))
    .await;
    let note = |url: Option<String>, id: &'static str| async move {
        let base = serve(webapp::notes_router(std::sync::Arc::new(
            webapp::FlightNotes::new(url),
        )))
        .await;
        let res = reqwest::get(format!("{base}/api/logs/{id}/note"))
            .await
            .unwrap();
        assert_eq!(cache_control(&res), "no-cache");
        (
            res.status().as_u16(),
            res.json::<serde_json::Value>().await.ok(),
        )
    };
    let url = Some(format!("{fleet}/api/flight-notes/"));

    // the fields the page shows, and no others; a URL that isn't a web link is left out
    let (status, body) = note(url.clone(), LOG).await;
    assert_eq!(status, 200);
    assert_eq!(
        body.unwrap(),
        serde_json::json!({
            "verdict": "problem", "verdict_text": "problem",
            "headline": "Visual odometry stopped and the failsafe fired.",
            "findings": [{
                "title": "VIO dropout", "severity": "problem", "confidence": "high",
                "explanation": "The gap was longer than the timeout.", "check": "",
                "evidence": [{"label": "Longest gap in visual odometry", "value": "8198 ms", "more": ""}]
            }],
            "suggestions": [{"parameter": "COM_LOW_BAT_ACT", "current": "0", "suggested": "2",
                             "reason": "Land on a low battery.", "confidence": "medium"}],
            "model": "claude-opus-5-5", "written_at": 1796700000, "url": null
        })
    );
    // no note on the log, an answer that isn't a note, fleet not answering, not configured: null
    for (url, id) in [
        (url.clone(), OTHER),
        (url.clone(), BROKEN),
        (Some("http://127.0.0.1:9/api/flight-notes".to_string()), LOG),
        (None, LOG),
    ] {
        assert_eq!(note(url, id).await, (200, Some(serde_json::Value::Null)));
    }
    // only log IDs reach fleet
    assert_eq!(note(url, "..%2Fdrone-names").await.0, 400);
}

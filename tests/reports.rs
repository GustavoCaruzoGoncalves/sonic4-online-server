mod common;
use common::*;
use sea_orm::ConnectionTrait;
use serde_json::{json, Value};
use sonic4_online_server::services::maintenance;
use uuid::Uuid;

fn report() -> Value {
    json!({
        "title": "Black screen on start", "description": "The screen stays black after the logo.",
        "category": "graphics", "severity": "high", "install_id": Uuid::new_v4(),
        "consent": {"accepted": true, "policy_version": 1},
        "technical": {"platform": "android", "os_version": "Android 14", "arch": "aarch64", "game_version": "NPEB00153",
            "launcher_version": "0.9.0", "details": {"soc": "SM6225", "gpu": "Adreno 610", "vulkan_version": "1.1.128"}},
        "logs": [{"name": "launcher.log", "content": "start\ntoken=abc123secret\nopen /home/maria/game\nend"}]
    })
}

fn changed(path: &str, value: Value) -> Value {
    let mut r = report();
    *r.pointer_mut(path).unwrap() = value;
    r
}

#[tokio::test]
async fn consent_is_mandatory() {
    let app = TestApp::new().await;
    assert_eq!(
        app.post("/reports", None, changed("/consent/accepted", json!(false)))
            .await
            .1["code"],
        json!("consent_required")
    );
    assert_eq!(
        app.post(
            "/reports",
            None,
            changed("/consent/policy_version", json!(0))
        )
        .await
        .1["code"],
        json!("consent_outdated")
    );
    let mut missing = report();
    missing.as_object_mut().unwrap().remove("consent");
    assert_eq!(app.post("/reports", None, missing).await.0, 400);
    let mut missing = report();
    missing.as_object_mut().unwrap().remove("technical");
    assert_eq!(app.post("/reports", None, missing).await.0, 400);
    assert_eq!(app.files(), 0, "nothing was stored");
}

#[tokio::test]
async fn technical_data_and_logs_are_validated() {
    let app = TestApp::new().await;
    let log = |name: &str, content: &str| json!([{"name": name, "content": content}]);
    let cases = [
        changed("/technical/os_version", json!("")),
        changed("/technical/arch", json!("x".repeat(100))),
        changed("/technical/details", json!({"imei": "123"})),
        changed("/logs", log("../../etc/passwd.log", "x")),
        changed("/logs", log("run.exe", "x")),
        changed("/logs", log("a.log", "MZ\u{0}\u{0}")),
        changed("/logs", log("a.log", &"x".repeat(257 * 1024))),
        changed(
            "/logs",
            json!(vec![json!({"name": "a.log", "content": "x"}); 5]),
        ),
        changed("/title", json!("x")),
        changed("/description", json!("short")),
    ];
    for (i, body) in cases.into_iter().enumerate() {
        assert_eq!(app.post("/reports", None, body).await.0, 422, "case {i}");
    }
    assert_eq!(
        app.post("/reports", None, changed("/category", json!("other-thing")))
            .await
            .0,
        400
    );
    assert_eq!(
        app.post(
            "/reports",
            None,
            changed("/description", json!("x".repeat(4 << 20)))
        )
        .await
        .0,
        413
    );
    assert_eq!(app.files(), 0);
}

#[tokio::test]
async fn owner_and_staff_only() {
    let app = TestApp::new().await;
    let (a, b, m) = (
        app.user("Sonic").await,
        app.user("Tails").await,
        app.staff("Mod", "moderator").await,
    );
    let (s, r) = app.post("/reports", Some(&a.token), report()).await;
    assert_eq!(s, 200, "{r}");
    let id = r["id"].as_str().unwrap();
    assert_eq!(
        app.get(&format!("/reports/{id}"), Some(&b.token)).await.0,
        404
    );
    assert_eq!(
        app.delete(&format!("/reports/{id}"), Some(&b.token))
            .await
            .0,
        404
    );
    assert_eq!(
        app.get(&format!("/admin/reports/{id}"), Some(&b.token))
            .await
            .0,
        403
    );
    let (_, d) = app
        .get(&format!("/admin/reports/{id}"), Some(&m.token))
        .await;
    assert_eq!(
        (
            &d["technical"]["details"]["soc"],
            &d["reporter"]["username"]
        ),
        (&json!("SM6225"), &json!("Sonic"))
    );
    let file = d["attachments"][0]["id"].as_str().unwrap();
    let req = axum::http::Request::get(format!("/api/v1/admin/reports/{id}/attachments/{file}"))
        .header("authorization", format!("Bearer {}", m.token))
        .body(axum::body::Body::empty())
        .unwrap();
    let (s, headers, text) = app.send(req).await;
    let text = String::from_utf8(text).unwrap();
    assert!(
        s == 200
            && headers["content-type"]
                .to_str()
                .unwrap()
                .starts_with("text/plain")
    );
    assert!(
        !text.contains("abc123secret") && !text.contains("maria") && text.contains("end"),
        "{text}"
    );
    assert_eq!(
        app.put(
            &format!("/admin/reports/{id}/status"),
            Some(&m.token),
            json!({"status": "resolved"})
        )
        .await
        .0,
        200
    );
    let (_, n) = app.get("/notifications", Some(&a.token)).await;
    assert_eq!(
        n["items"][0]["body"],
        json!("\"Black screen on start\" is now: resolved")
    );
    assert_eq!(
        app.delete(&format!("/reports/{id}"), Some(&a.token))
            .await
            .0,
        204
    );
    assert_eq!(app.files(), 0, "logs go with the report");
}

#[tokio::test]
async fn anonymous_report_can_be_deleted_with_its_code() {
    let app = TestApp::new().await;
    let (_, r) = app.post("/reports", None, report()).await;
    let path = format!("/reports/{}/delete", r["id"].as_str().unwrap());
    assert_eq!(
        app.post(&path, None, json!({"deletion_code": "guess"}))
            .await
            .0,
        404
    );
    assert_eq!(app.files(), 1);
    assert_eq!(
        app.post(&path, None, json!({"deletion_code": r["deletion_code"]}))
            .await
            .0,
        204
    );
    assert_eq!(app.files(), 0);
}

#[tokio::test]
async fn expired_reports_are_purged() {
    let app = TestApp::new().await;
    app.post("/reports", None, report()).await;
    assert_eq!(maintenance::purge(&app.state).await.unwrap(), 0);
    app.db()
        .execute_unprepared("UPDATE reports SET expires_at = now() - interval '1 day'")
        .await
        .unwrap();
    assert_eq!(maintenance::purge(&app.state).await.unwrap(), 1);
    assert_eq!(app.files(), 0);
}

#[tokio::test]
async fn reports_are_rate_limited() {
    let app = TestApp::with(|c| c.rate_limits = true).await;
    for _ in 0..5 {
        assert_eq!(app.post("/reports", None, report()).await.0, 200);
    }
    assert_eq!(app.post("/reports", None, report()).await.0, 429);
}

//! Migrations, roles, health, headers, documentation and the proxy rules.
mod common;
use axum::body::Body;
use axum::http::Request;
use common::*;
use migration::{Migrator, MigratorTrait};
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde_json::{json, Value};
use sonic4_online_contracts::api::*;
use sonic4_online_server::config::Environment;
use sonic4_online_server::{database, routes};

async fn count(app: &TestApp, sql: &str) -> i64 {
    app.db()
        .query_one_raw(Statement::from_string(DbBackend::Postgres, sql))
        .await
        .unwrap()
        .unwrap()
        .try_get("", "n")
        .unwrap()
}

#[tokio::test]
async fn migrations_go_down_and_up() {
    let app = TestApp::unmigrated(|_| {}).await;
    let health = || app.send(Request::get("/health/ready").body(Body::empty()).unwrap());
    assert_eq!(health().await.0, 503);
    database::migrate(app.db()).await.unwrap();
    database::migrate(app.db()).await.unwrap();
    assert_eq!(health().await.0, 200);
    let tables = "SELECT count(*) AS n FROM pg_tables WHERE schemaname = 'public' AND tablename <> 'seaql_migrations'";
    assert_eq!(count(&app, tables).await, 30);
    assert_eq!(
        count(&app, "SELECT count(*) AS n FROM achievement_definitions").await,
        12
    );
    Migrator::down(app.db(), None).await.unwrap();
    assert_eq!(count(&app, tables).await, 0);
    database::migrate(app.db()).await.unwrap();
    assert_eq!(count(&app, tables).await, 30);
}

#[tokio::test]
async fn database_constraints_hold_without_the_api() {
    let app = TestApp::new().await;
    app.user("Sonic").await;
    for bad in [
        "UPDATE users SET role = 'root'",
        "UPDATE users SET email = 'UPPER@x.y'",
        "INSERT INTO reviews (id, user_id, game_id, stars) SELECT gen_random_uuid(), u.id, g.id, 6 FROM users u, games g",
        "INSERT INTO saves (id, user_id, game_id) SELECT gen_random_uuid(), gen_random_uuid(), id FROM games",
        "INSERT INTO users (id, username, email, password_hash) VALUES (gen_random_uuid(), 'SONIC', 'z@x.y', 'h')",
    ] {
        assert!(app.db().execute_unprepared(bad).await.is_err(), "{bad}");
    }
}

#[tokio::test]
async fn roles_are_enforced() {
    let app = TestApp::new().await;
    let (u, m, a) = (
        app.user("Sonic").await,
        app.staff("Mod", "moderator").await,
        app.staff("Boss", "admin").await,
    );
    for path in [
        "/admin/users",
        "/admin/audit-log",
        "/admin/metrics",
        "/admin/reports",
        "/admin/comments",
        "/admin/reviews",
        "/admin/results",
    ] {
        assert_eq!(app.get(path, None).await.0, 401, "{path}");
        assert_eq!(app.get(path, Some(&u.token)).await.0, 403, "{path}");
        assert_eq!(app.get(path, Some(&a.token)).await.0, 200, "{path}");
    }
    for path in ["/admin/users", "/admin/audit-log"] {
        assert_eq!(app.get(path, Some(&m.token)).await.0, 403, "{path}");
    }
    let (_, found) = app.get("/admin/users?search=son", Some(&a.token)).await;
    let id = found["items"][0]["id"].as_str().unwrap().to_string();
    let mod_id = app.get("/admin/users?search=mod", Some(&a.token)).await.1["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let boss_id = app.get("/admin/users?search=boss", Some(&a.token)).await.1["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let role = |r: &str| json!({"role": r});
    assert_eq!(
        app.put(
            &format!("/admin/users/{id}/role"),
            Some(&m.token),
            role("moderator")
        )
        .await
        .0,
        403
    );
    assert_eq!(
        app.put(
            &format!("/admin/users/{id}/role"),
            Some(&a.token),
            role("admin")
        )
        .await
        .0,
        403
    );
    assert_eq!(
        app.put(
            &format!("/admin/users/{boss_id}/role"),
            Some(&a.token),
            role("user")
        )
        .await
        .0,
        403
    );
    assert_eq!(
        app.put(
            &format!("/admin/users/{mod_id}/role"),
            Some(&a.token),
            role("user")
        )
        .await
        .0,
        200
    );
    assert_eq!(
        app.get("/admin/metrics", Some(&m.token)).await.0,
        403,
        "takes effect at once"
    );
    let why = json!({"reason": "spam account"});
    assert_eq!(
        app.post(
            &format!("/admin/users/{id}/suspend"),
            Some(&a.token),
            why.clone()
        )
        .await
        .0,
        200
    );
    assert_eq!(app.get("/users/me", Some(&u.token)).await.0, 401);
    assert_eq!(
        app.login("sonic", PASSWORD, uuid::Uuid::new_v4()).await.1["code"],
        json!("account_suspended")
    );
    assert_eq!(
        app.post("/auth/refresh", None, json!({"refresh_token": u.refresh}))
            .await
            .0,
        401
    );
    app.post(
        &format!("/admin/users/{id}/reactivate"),
        Some(&a.token),
        why,
    )
    .await;
    assert_eq!(
        app.login("sonic", PASSWORD, uuid::Uuid::new_v4()).await.0,
        200
    );
}

#[tokio::test]
async fn announcements_and_versions() {
    let app = TestApp::new().await;
    let a = app.staff("Boss", "admin").await;
    let news = json!({"kind": "news", "title": "Hello", "body": "The platform is open."});
    let (_, n) = app.post("/admin/announcements", Some(&a.token), news).await;
    assert_eq!(
        app.get("/announcements", None).await.1["items"][0]["title"],
        json!("Hello")
    );
    assert_eq!(
        app.delete(
            &format!("/admin/announcements/{}", n["id"].as_str().unwrap()),
            Some(&a.token)
        )
        .await
        .0,
        204
    );
    assert_eq!(
        app.get("/announcements", None).await.1["page"]["total"],
        json!(0)
    );
    let version = |ok: bool| json!({"version": "0.9.0", "platform": "linux", "notes": "Beta", "released_at": "2026-12-20T00:00:00Z", "available": ok});
    assert_eq!(
        app.put(
            "/admin/game/sonic4-ep1/versions",
            Some(&a.token),
            version(true)
        )
        .await
        .0,
        200
    );
    assert_eq!(
        app.get("/game/sonic4-ep1", None).await.1["versions"][0]["version"],
        json!("0.9.0")
    );
    app.put(
        "/admin/game/sonic4-ep1/versions",
        Some(&a.token),
        version(false),
    )
    .await;
    assert_eq!(
        app.get("/game/sonic4-ep1", None).await.1["versions"],
        json!([])
    );
}

#[tokio::test]
async fn errors_and_headers_are_consistent() {
    let app = TestApp::new().await;
    for (method, path, status) in [
        ("GET", "/nope", 404),
        ("PATCH", "/api/v1/auth/login", 405),
        ("GET", "/api/v1/notifications?page=x", 401),
    ] {
        let (s, h, body) = app
            .send(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert!(
            s == status && body["code"].is_string() && body["message"].is_string(),
            "{path}: {s} {body}"
        );
        assert_eq!(h["x-content-type-options"], "nosniff");
        assert!(h.contains_key("x-request-id"));
    }
    let cors = |origin: &str| {
        Request::get("/health/live")
            .header("origin", origin)
            .body(Body::empty())
            .unwrap()
    };
    assert!(app
        .send(cors("https://sonic4.example"))
        .await
        .1
        .contains_key("access-control-allow-origin"));
    assert!(!app
        .send(cors("https://evil.example"))
        .await
        .1
        .contains_key("access-control-allow-origin"));
}

#[tokio::test]
async fn behind_a_proxy_only_https_and_the_real_address_count() {
    let app = TestApp::with(|c| {
        c.env = Environment::Production;
        c.trust_proxy = true;
        c.rate_limits = true;
    })
    .await;
    let get = |proto: &str, forwarded: &str| {
        Request::get("/api/v1/announcements")
            .header("x-forwarded-proto", proto)
            .header("x-forwarded-for", forwarded)
            .body(Body::empty())
            .unwrap()
    };
    assert_eq!(app.send(get("http", "198.51.100.1")).await.0, 403);
    let (s, h, _) = app.send(get("https", "198.51.100.1")).await;
    assert!(s == 200 && h.contains_key("strict-transport-security"));
    // Inventing earlier hops does not give a client a fresh allowance.
    let mut last = 0;
    for i in 0..301 {
        last = app
            .send(get(
                "https",
                &format!("10.0.{}.{}, 198.51.100.9", i / 250, i % 250),
            ))
            .await
            .0
            .as_u16();
    }
    assert_eq!(last, 429);
    assert_eq!(app.send(get("https", "198.51.100.10")).await.0, 200);
}

#[tokio::test]
async fn every_endpoint_is_documented() {
    let doc: Value = serde_json::to_value(routes::openapi()).unwrap();
    let mut n = 0;
    for (path, item) in doc["paths"].as_object().unwrap() {
        for (method, op) in item.as_object().unwrap() {
            n += 1;
            assert!(
                op["summary"].is_string() || op["description"].is_string(),
                "{method} {path}"
            );
            assert!(op["responses"].is_object());
        }
    }
    assert!(n >= 65, "{n}");
    let app = TestApp::new().await;
    assert_eq!(
        app.send(Request::get("/docs/").body(Body::empty()).unwrap())
            .await
            .0,
        200
    );
    assert_eq!(
        app.send(Request::get("/openapi.json").body(Body::empty()).unwrap())
            .await
            .0,
        200
    );
}

/// The documented values of every closed set are the ones the API reads and writes.
#[test]
fn documented_words_match_the_wire() {
    let doc: Value = serde_json::to_value(routes::openapi()).unwrap();
    let mut known: Vec<(&str, Vec<Value>)> = Vec::new();
    macro_rules! check {
        ($($name:ident),*) => {$(
            let wire: Vec<Value> = $name::ALL.iter().map(|v| serde_json::to_value(v).unwrap()).collect();
            for (value, word) in $name::ALL.iter().zip(&wire) {
                assert_eq!(word, value.as_str());
                assert_eq!(serde_json::from_value::<$name>(word.clone()).unwrap(), *value);
            }
            known.push((stringify!($name), wire));
        )*};
    }
    check!(
        Role,
        AccountStatus,
        Visibility,
        Platform,
        ContentStatus,
        ReactionKind,
        FlagReason,
        ReportCategory,
        Severity,
        ReportStatus,
        NotificationKind,
        AnnouncementKind,
        UnlockEvidence,
        ReviewSort,
        CommentSort,
        SaveSource,
        Metric,
        RecordForm,
        ResultSource,
        ResultStatus,
        Activity,
        FriendState
    );
    let mut found = Vec::new();
    documented_enums(&doc, "", &mut found);
    assert!(found.len() >= 23, "{}", found.len());
    for (place, values) in found {
        // Named schemas must match their own type; query parameters, any of them.
        let named = place.strip_prefix("/components/schemas/");
        assert!(
            known
                .iter()
                .any(|(name, wire)| *wire == values && named.is_none_or(|n| n == *name)),
            "{place}: {values:?}"
        );
    }
}

fn documented_enums(node: &Value, place: &str, found: &mut Vec<(String, Vec<Value>)>) {
    match node {
        Value::Object(map) => {
            if let Some(Value::Array(values)) = map.get("enum") {
                found.push((place.into(), values.clone()));
            }
            for (key, child) in map {
                documented_enums(child, &format!("{place}/{key}"), found);
            }
        }
        Value::Array(items) => items.iter().for_each(|i| documented_enums(i, place, found)),
        _ => {}
    }
}

#[tokio::test]
async fn recovers_when_connections_are_cut() {
    let app = TestApp::new().await;
    assert_eq!(app.get("/announcements", None).await.0, 200);
    let kill = "SELECT count(pg_terminate_backend(pid)) AS n FROM pg_stat_activity WHERE datname = current_database() AND pid <> pg_backend_pid()";
    let _ = app
        .db()
        .query_one_raw(Statement::from_string(DbBackend::Postgres, kill))
        .await;
    let mut ok = false;
    for _ in 0..5 {
        ok = app.get("/announcements", None).await.0 == 200;
        if ok {
            break;
        }
    }
    assert!(ok, "the pool replaces dead connections");
}

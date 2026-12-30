//! Friends: requests, blocks, the friends' board, presence and what privacy hides of it.
mod common;
use common::*;
use sea_orm::ConnectionTrait;
use serde_json::{json, Value};
use uuid::Uuid;

async fn ok(result: (axum::http::StatusCode, Value)) -> Value {
    assert!(result.0.is_success(), "{} {}", result.0, result.1);
    result.1
}

async fn ask(app: &TestApp, from: &User, to: &str) -> (axum::http::StatusCode, Value) {
    let body = json!({ "username": to });
    app.post("/friends/requests", Some(&from.token), body).await
}

async fn list(app: &TestApp, user: &User) -> Value {
    ok(app.get("/friends", Some(&user.token)).await).await
}

async fn befriend(app: &TestApp, a: &User, b: &User) {
    ok(ask(app, a, &b.name).await).await;
    assert_eq!(ok(ask(app, b, &a.name).await).await["accepted"], true);
}

async fn doing(app: &TestApp, token: &str, activity: &str, stage: Option<u8>, secs: u32) -> bool {
    let body = json!({"activity": activity, "stage": stage, "seconds": secs});
    ok(app.put("/presence", Some(token), body).await).await["shared"] == true
}

fn names(list: &Value) -> Vec<&str> {
    let name = |v: &Value| v["player"]["username"].as_str().map(str::len);
    assert!(list.as_array().unwrap().iter().all(|v| name(v).is_some()));
    list.as_array()
        .unwrap()
        .iter()
        .map(|v| v["player"]["username"].as_str().unwrap())
        .collect()
}

async fn notes(app: &TestApp, user: &User) -> Vec<(String, String)> {
    let page = ok(app.get("/notifications", Some(&user.token)).await).await;
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (text(&n["kind"]), text(&n["detail"])))
        .filter(|(_, d)| d.starts_with("friend_"))
        .collect()
}

#[tokio::test]
async fn both_players_have_to_agree() {
    let app = TestApp::new().await;
    let (a, b) = (app.user("Sonic").await, app.user("Tails").await);
    assert_eq!(ok(ask(&app, &a, "tails").await).await["accepted"], false);
    assert_eq!(ok(ask(&app, &a, "Tails").await).await["accepted"], false);
    assert_eq!(names(&list(&app, &a).await["outgoing"]), ["Tails"]);
    let seen = list(&app, &b).await;
    assert_eq!(names(&seen["incoming"]), ["Sonic"]);
    assert!(names(&seen["friends"]).is_empty());
    // One note, of a kind that launchers already out can read.
    let note = ("account".to_string(), "friend_request:Sonic".to_string());
    assert_eq!(notes(&app, &b).await, [note]);
    // Whoever asked cannot accept for the other.
    let path = |n: &str| format!("/friends/requests/{n}/accept");
    let own = app
        .post(&path("Tails"), Some(&a.token), Value::Null)
        .await
        .0;
    assert_eq!(own, 404);
    let (server, token) = (&app, b.token.as_str());
    let accept = |path| async move {
        server
            .call(axum::http::Method::POST, path, Some(token), None)
            .await
    };
    assert_eq!(accept("/friends/requests/Sonic/accept").await.0, 204);
    assert_eq!(accept("/friends/requests/Sonic/accept").await.0, 204);
    assert_eq!(names(&list(&app, &a).await["friends"]), ["Tails"]);
    assert_eq!(names(&list(&app, &b).await["friends"]), ["Sonic"]);
    assert_eq!(notes(&app, &a).await[0].1, "friend_accepted:Tails");
    // Ending it ends it for both.
    ok(app.delete("/friends/by-name/Sonic", Some(&b.token)).await).await;
    assert!(names(&list(&app, &a).await["friends"]).is_empty());
}

#[tokio::test]
async fn requests_that_cannot_be() {
    let app = TestApp::new().await;
    let (a, b) = (app.user("Sonic").await, app.user("Tails").await);
    let code = |r: (axum::http::StatusCode, Value)| (r.0.as_u16(), r.1["code"].clone());
    assert_eq!(
        code(ask(&app, &a, "sonic").await),
        (400, json!("friend_self"))
    );
    let unknown = code(ask(&app, &a, "Nobody").await);
    assert_eq!(unknown, (404, json!("unknown_player")));
    let new = app.unverified("Knuckles").await;
    let unverified = code(ask(&app, &new, "Sonic").await);
    assert_eq!(unverified, (403, json!("email_not_verified")));
    assert_eq!(app.get("/friends", None).await.0, 401);

    // Declined, and taken back.
    ok(ask(&app, &a, "Tails").await).await;
    ok(app.delete("/friends/requests/Sonic", Some(&b.token)).await).await;
    assert!(names(&list(&app, &a).await["outgoing"]).is_empty());
    ok(ask(&app, &a, "Tails").await).await;
    ok(app.delete("/friends/requests/Tails", Some(&a.token)).await).await;
    assert!(names(&list(&app, &b).await["incoming"]).is_empty());

    // Blocked and closed look the same from outside, and a block ends the friendship.
    befriend(&app, &a, &b).await;
    ok(app
        .put("/friends/blocks/Sonic", Some(&b.token), Value::Null)
        .await)
    .await;
    assert!(names(&list(&app, &a).await["friends"]).is_empty());
    assert_eq!(list(&app, &a).await["blocked"], json!([]));
    assert_eq!(list(&app, &b).await["blocked"][0]["username"], "Sonic");
    let blocked = ask(&app, &a, "Tails").await;
    ok(app.delete("/friends/blocks/Sonic", Some(&b.token)).await).await;
    let mut closed = list(&app, &b).await["settings"].clone();
    closed["allow_requests"] = json!(false);
    ok(app.put("/friends/settings", Some(&b.token), closed).await).await;
    assert_eq!(blocked, ask(&app, &a, "Tails").await);
    assert_eq!(code(blocked), (403, json!("requests_closed")));
    // The one who closed the door can still ask.
    ok(ask(&app, &b, "Sonic").await).await;
}

#[tokio::test]
async fn two_requests_at_once_are_one_friendship() {
    let app = TestApp::new().await;
    let (a, b) = (app.user("Sonic").await, app.user("Tails").await);
    let (one, two) = tokio::join!(ask(&app, &a, "Tails"), ask(&app, &b, "Sonic"));
    let (one, two) = (ok(one).await, ok(two).await);
    assert_ne!(one["accepted"], two["accepted"]);
    assert_eq!(names(&list(&app, &a).await["friends"]), ["Tails"]);
}

#[tokio::test]
async fn a_full_list_takes_nobody_else() {
    let app = TestApp::new().await;
    let (a, b) = (app.user("Sonic").await, app.user("Tails").await);
    app.db()
        .execute_unprepared(
            "WITH u AS (INSERT INTO users (id, username, email, password_hash)
                SELECT gen_random_uuid(), 'player' || i, 'player' || i || '@example.com', 'x'
                FROM generate_series(1, 100) i RETURNING id, username),
            p AS (INSERT INTO user_profiles (user_id, display_name) SELECT id, username FROM u)
            INSERT INTO friendships (requester_id, addressee_id, accepted_at)
            SELECT u.id, s.id, now() FROM u, users s WHERE s.username = 'Sonic'",
        )
        .await
        .unwrap();
    let (status, body) = ask(&app, &a, "Tails").await;
    assert_eq!(
        (status.as_u16(), &body["code"]),
        (409, &json!("friend_limit"))
    );
    ok(ask(&app, &b, "Sonic").await).await;
    let accept = "/friends/requests/Tails/accept";
    let full = app
        .call(axum::http::Method::POST, accept, Some(&a.token), None)
        .await;
    assert_eq!(full.0, 409);
    assert_eq!(
        list(&app, &a).await["friends"].as_array().unwrap().len(),
        100
    );
}

#[tokio::test]
async fn friends_see_the_stage_and_strangers_do_not() {
    let app = TestApp::new().await;
    let (a, b) = (app.user("Sonic").await, app.user("Tails").await);
    // Nobody to show it to: nothing is kept.
    assert!(!doing(&app, &a.token, "stage", Some(3), 60).await);
    let kept = "SELECT count(*) AS n FROM presence";
    let rows = || async {
        let row = app.db().query_one_raw(sea_orm::Statement::from_string(
            sea_orm::DbBackend::Postgres,
            kept,
        ));
        row.await.unwrap().unwrap().try_get::<i64>("", "n").unwrap()
    };
    assert_eq!(rows().await, 0);

    befriend(&app, &a, &b).await;
    assert!(doing(&app, &a.token, "stage", Some(3), 754).await);
    let sonic = || async { list(&app, &b).await["friends"][0].clone() };
    let f = sonic().await;
    assert_eq!((&f["state"], &f["stage"]), (&json!("playing"), &json!(3)));
    assert!(
        (754..760).contains(&f["stage_seconds"].as_u64().unwrap()),
        "{f}"
    );
    assert_eq!(f["last_seen_seconds"], Value::Null);
    // The public profile says nothing about it.
    let (_, profile) = app.get("/profiles/Sonic", None).await;
    assert!(!profile.to_string().contains("playing"), "{profile}");

    // Another device's launcher does not speak over the game; the same device's does.
    let other = app.device(&a).await;
    doing(&app, &other, "launcher", None, 0).await;
    assert_eq!(sonic().await["state"], "playing");
    doing(&app, &a.token, "menu", None, 5).await;
    let f = sonic().await;
    assert_eq!((&f["in_menu"], &f["stage"]), (&json!(true), &Value::Null));
    doing(&app, &a.token, "launcher", None, 0).await;
    assert_eq!(sonic().await["state"], "online");

    // Silence means gone.
    doing(&app, &a.token, "stage", Some(3), 0).await;
    app.db()
        .execute_unprepared("UPDATE presence SET seen_at = now() - interval '10 minutes'")
        .await
        .unwrap();
    let f = sonic().await;
    assert_eq!(
        (&f["state"], &f["stage"]),
        (&json!("offline"), &Value::Null)
    );
    assert!(f["last_seen_seconds"].as_u64().unwrap() >= 600);

    // Without friends again, what was known is deleted.
    ok(app.delete("/friends/by-name/Sonic", Some(&b.token)).await).await;
    assert_eq!(rows().await, 0);
}

#[tokio::test]
async fn each_privacy_option_hides_its_part() {
    let app = TestApp::new().await;
    let (a, b) = (app.user("Sonic").await, app.user("Tails").await);
    befriend(&app, &a, &b).await;
    let set = |change: Value| {
        let mut s = json!({"show_status": true, "show_stage": true, "show_time": true,
            "show_last_seen": true, "allow_requests": true});
        for (k, v) in change.as_object().unwrap() {
            s[k] = v.clone();
        }
        let (app, token) = (&app, &a.token);
        async move { ok(app.put("/friends/settings", Some(token), s).await).await }
    };
    let sonic = || async { list(&app, &b).await["friends"][0].clone() };
    doing(&app, &a.token, "stage", Some(20), 90).await;

    set(json!({"show_time": false})).await;
    let f = sonic().await;
    assert_eq!(
        (&f["stage"], &f["stage_seconds"]),
        (&json!(20), &Value::Null)
    );

    set(json!({"show_stage": false})).await;
    let f = sonic().await;
    assert_eq!(f["state"], "playing");
    for hidden in ["stage", "stage_seconds"] {
        assert_eq!(f[hidden], Value::Null);
    }
    assert_eq!(f["in_menu"], false);

    app.db()
        .execute_unprepared("UPDATE presence SET seen_at = now() - interval '10 minutes'")
        .await
        .unwrap();
    set(json!({"show_last_seen": false})).await;
    let f = sonic().await;
    assert_eq!(
        (&f["state"], &f["last_seen_seconds"]),
        (&json!("offline"), &Value::Null)
    );

    // Off: deleted, and new ones are not kept.
    set(json!({"show_status": false})).await;
    assert!(!doing(&app, &a.token, "stage", Some(1), 0).await);
    let f = sonic().await;
    assert_eq!(
        (&f["state"], &f["last_seen_seconds"]),
        (&json!("offline"), &Value::Null)
    );
}

#[tokio::test]
async fn presence_takes_only_real_stages() {
    let app = TestApp::new().await;
    let a = app.user("Sonic").await;
    for bad in [
        json!({"activity": "stage"}),
        json!({"activity": "stage", "stage": 24}),
        json!({"activity": "menu", "stage": 1}),
        json!({"activity": "sleeping"}),
        json!({"activity": "menu", "user": "Tails"}),
    ] {
        let (status, body) = app.put("/presence", Some(&a.token), bad).await;
        assert!([400, 422].contains(&status.as_u16()), "{status} {body}");
    }
}

#[tokio::test]
async fn the_friends_board_keeps_the_places_of_the_whole_board() {
    let app = TestApp::new().await;
    let (a, b, c) = (
        app.user("Sonic").await,
        app.user("Tails").await,
        app.user("Eggman").await,
    );
    let at = chrono::Utc::now().timestamp_millis();
    for (user, value) in [(&a, 40_000), (&b, 60_000), (&c, 50_000)] {
        let result = json!({"id": Uuid::new_v4(), "stage": 0, "source": "ranking_upload",
            "metric": "score", "value": value, "super_sonic": false, "achieved_at": at});
        let path = format!("/rankings/{GAME}/results");
        ok(app
            .post(&path, Some(&user.token), json!({"results": [result]}))
            .await)
        .await;
    }
    let path = format!("/rankings/{GAME}/boards/3/friends");
    let shown = |board: &Value| -> Vec<(String, u64, bool)> {
        board["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                (
                    e["username"].as_str().unwrap().into(),
                    e["rank"].as_u64().unwrap(),
                    e["mine"] == true,
                )
            })
            .collect()
    };
    let alone = ok(app.get(&path, Some(&a.token)).await).await;
    assert_eq!(shown(&alone), [("Sonic".into(), 3, true)]);
    // A request that waits is not a friendship.
    ok(ask(&app, &a, "Tails").await).await;
    let alone = ok(app.get(&path, Some(&a.token)).await).await;
    assert_eq!(shown(&alone).len(), 1);
    ok(ask(&app, &b, "Sonic").await).await;
    let both = ok(app.get(&path, Some(&a.token)).await).await;
    assert_eq!(
        shown(&both),
        [("Tails".into(), 1, false), ("Sonic".into(), 3, true)]
    );
    assert_eq!(app.get(&path, None).await.0, 401);
}

#[tokio::test]
async fn a_deleted_account_leaves_every_list() {
    let app = TestApp::new().await;
    let (a, b) = (app.user("Sonic").await, app.user("Tails").await);
    befriend(&app, &a, &b).await;
    doing(&app, &a.token, "menu", None, 0).await;
    let body = json!({ "password": PASSWORD });
    let gone = app
        .call(
            axum::http::Method::DELETE,
            "/users/me",
            Some(&a.token),
            Some(body),
        )
        .await;
    assert_eq!(gone.0, 204);
    assert!(names(&list(&app, &b).await["friends"]).is_empty());
}

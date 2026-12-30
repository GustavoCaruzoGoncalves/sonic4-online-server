//! Results, boards, records, "Contender" and the moderation of results.
mod common;
use common::*;
use serde_json::{json, Value};
use uuid::Uuid;

/// Milliseconds, `minutes` ago: each result needs its own time, as in a real game.
fn ago(minutes: i64) -> i64 {
    chrono::Utc::now().timestamp_millis() - minutes * 60_000
}

fn result(stage: u8, metric: &str, value: u32, at: i64) -> Value {
    json!({"id": Uuid::new_v4(), "stage": stage, "source": "act_result", "metric": metric,
           "value": value, "super_sonic": false, "achieved_at": at, "game_version": "0.9.0-test"})
}

fn with(mut value: Value, key: &str, new: Value) -> Value {
    value[key] = new;
    value
}

async fn send(app: &TestApp, token: &str, results: Vec<Value>) -> Value {
    let (status, body) = app
        .post(
            &format!("/rankings/{GAME}/results"),
            Some(token),
            json!({"results": results}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    body
}

async fn board(app: &TestApp, id: u16, token: Option<&str>) -> Value {
    let (status, body) = app
        .get(&format!("/rankings/{GAME}/boards/{id}"), token)
        .await;
    assert_eq!(status, 200, "{body}");
    body
}

fn names(board: &Value) -> Vec<&str> {
    board["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["username"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn results_reach_the_right_boards_in_the_right_order() {
    let app = TestApp::new().await;
    let (a, b) = (app.user("Sonic").await, app.user("Tails").await);
    let first = send(
        &app,
        &a.token,
        vec![
            result(0, "score", 50_000, ago(90)),
            result(0, "time", 4_000, ago(80)),
            result(17, "time", 1_000, ago(70)),
        ],
    )
    .await;
    for r in first["results"].as_array().unwrap() {
        assert_eq!(
            (
                &r["status"],
                &r["personal_best"],
                &r["world_record"],
                &r["rank"]
            ),
            (&json!("accepted"), &json!(true), &json!(true), &json!(1)),
            "{r}"
        );
    }
    send(
        &app,
        &b.token,
        vec![
            with(
                result(0, "score", 60_000, ago(60)),
                "super_sonic",
                json!(true),
            ),
            result(0, "time", 5_000, ago(50)),
            result(17, "time", 1_500, ago(40)),
        ],
    )
    .await;
    // Score: more is better. Super Sonic counts for its own board and the general one.
    assert_eq!(names(&board(&app, 3, None).await), ["Tails", "Sonic"]);
    assert_eq!(names(&board(&app, 4, None).await), ["Sonic"]);
    assert_eq!(names(&board(&app, 5, None).await), ["Tails"]);
    // Act time: less is better. Special stage: time left, so more is better.
    assert_eq!(names(&board(&app, 0, None).await), ["Sonic", "Tails"]);
    assert_eq!(names(&board(&app, 102, None).await), ["Tails", "Sonic"]);
    // A worse result is kept in the history and moves nothing.
    let worse = send(&app, &a.token, vec![result(0, "score", 10_000, ago(30))]).await;
    assert_eq!(worse["results"][0]["personal_best"], json!(false));
    let better = send(
        &app,
        &a.token,
        vec![
            result(0, "score", 70_000, ago(20)),
            result(1, "score", 5_000, ago(10)),
        ],
    )
    .await;
    assert_eq!(better["results"][0]["world_record"], json!(true));
    let total = board(&app, 116, Some(&a.token)).await;
    assert_eq!(names(&total), ["Sonic", "Tails"]);
    assert_eq!(total["mine"]["value"], json!(75_000));
    assert_eq!(total["board"]["players"], json!(2));
    let (_, mine) = app
        .get(&format!("/rankings/{GAME}/mine"), Some(&a.token))
        .await;
    assert_eq!(mine["total"]["rank"], json!(1));
    assert_eq!(mine["records"].as_array().unwrap().len(), 7);
    let (_, history) = app
        .get(
            &format!("/rankings/{GAME}/mine/history?per_page=2"),
            Some(&a.token),
        )
        .await;
    assert_eq!(
        (&history["page"]["total"], &history["items"][0]["value"]),
        (&json!(6), &json!(5_000))
    );
    let (_, notes) = app.get("/notifications", Some(&a.token)).await;
    assert!(notes["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["detail"] == json!("world_record:0:score") && n["kind"] == json!("account")));
    // Being first where nobody else has played is a record, but not news.
    let firsts = notes["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| {
            n["detail"]
                .as_str()
                .is_some_and(|d| d.starts_with("world_record"))
        })
        .count();
    assert_eq!(firsts, 1);
}

#[tokio::test]
async fn ties_share_a_rank_and_pages_follow_positions() {
    let app = TestApp::new().await;
    let mut tokens = vec![];
    for (i, score) in [300, 500, 500, 100, 200].into_iter().enumerate() {
        let u = app.user(&format!("Player{i}")).await;
        send(
            &app,
            &u.token,
            vec![result(2, "score", score * 10, ago(30))],
        )
        .await;
        tokens.push(u.token);
    }
    let all = board(&app, 15, None).await;
    let ranks: Vec<_> = all["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["position"].as_u64().unwrap(), e["rank"].as_u64().unwrap()))
        .collect();
    assert_eq!(ranks, [(1, 1), (2, 1), (3, 3), (4, 4), (5, 5)]);
    assert_eq!(
        names(&all)[..2],
        ["Player1", "Player2"],
        "the first to reach it stays ahead"
    );
    let (_, page) = app
        .get(
            &format!("/rankings/{GAME}/boards/15?start=3&count=2"),
            Some(&tokens[3]),
        )
        .await;
    assert_eq!(names(&page), ["Player0", "Player4"]);
    assert_eq!(
        (&page["mine"]["position"], &page["mine"]["mine"]),
        (&json!(5), &json!(true))
    );
    let (_, beyond) = app
        .get(
            &format!("/rankings/{GAME}/boards/15?start=50&count=10"),
            None,
        )
        .await;
    assert_eq!(
        (names(&beyond).len(), &beyond["board"]["players"]),
        (0, &json!(5))
    );
    assert_eq!(
        app.get(&format!("/rankings/{GAME}/boards/117"), None)
            .await
            .0,
        404
    );
}

#[tokio::test]
async fn repeats_change_nothing() {
    let app = TestApp::new().await;
    let u = app.user("Sonic").await;
    let r = result(0, "score", 50_000, ago(20));
    send(&app, &u.token, vec![r.clone()]).await;
    let again = send(&app, &u.token, vec![r.clone()]).await;
    assert_eq!(
        (
            &again["results"][0]["duplicate"],
            &again["results"][0]["status"]
        ),
        (&json!(true), &json!("accepted"))
    );
    let changed = send(
        &app,
        &u.token,
        vec![with(r.clone(), "value", json!(90_000))],
    )
    .await;
    assert_eq!(changed["results"][0]["reason"], json!("id_already_used"));
    // The game's own upload of the same record.
    let upload = with(
        result(0, "score", 50_000, ago(1)),
        "source",
        json!("ranking_upload"),
    );
    assert_eq!(
        send(&app, &u.token, vec![upload]).await["results"][0]["duplicate"],
        json!(true)
    );
    // Two requests at once.
    let twin = vec![result(1, "score", 1_000, ago(10))];
    let (x, y) = tokio::join!(
        send(&app, &u.token, twin.clone()),
        send(&app, &u.token, twin.clone())
    );
    assert_ne!(x["results"][0]["duplicate"], y["results"][0]["duplicate"]);
    let (_, history) = app
        .get(&format!("/rankings/{GAME}/mine/history"), Some(&u.token))
        .await;
    assert_eq!(history["page"]["total"], json!(2));
    // The same ID from another account is another result.
    let other = app.user("Tails").await;
    assert_eq!(
        send(&app, &other.token, vec![r]).await["results"][0]["duplicate"],
        json!(false)
    );
}

#[tokio::test]
async fn impossible_results_are_rejected_and_unlikely_ones_wait() {
    let app = TestApp::new().await;
    let u = app.user("Sonic").await;
    let ok = || result(0, "score", 1_000, ago(500));
    for (bad, why) in [
        (with(ok(), "stage", json!(24)), "unknown_stage"),
        (with(ok(), "value", json!(1_005)), "value_out_of_range"),
        (
            with(ok(), "value", json!(1_000_000_000)),
            "value_out_of_range",
        ),
        (result(0, "time", 36_000, ago(1)), "value_out_of_range"),
        (result(0, "time", 0, ago(1)), "value_out_of_range"),
        (
            with(with(ok(), "stage", json!(18)), "super_sonic", json!(true)),
            "no_super_sonic_here",
        ),
        (with(ok(), "abilities", json!(4)), "unknown_abilities"),
        (
            with(
                ok(),
                "parts",
                json!({"base": 500, "ring_bonus": 300, "time_bonus": 0}),
            ),
            "score_does_not_add_up",
        ),
        (
            with(
                ok(),
                "parts",
                json!({"base": 850, "ring_bonus": 150, "time_bonus": 0}),
            ),
            "score_does_not_add_up",
        ),
    ] {
        let body = send(&app, &u.token, vec![bad, ok()]).await;
        assert_eq!(
            (&body["results"][0]["status"], &body["results"][0]["reason"]),
            (&json!("rejected"), &json!(why))
        );
    }
    let path = format!("/rankings/{GAME}/results");
    for bad in [
        json!({"results": []}),
        json!({"results": [with(ok(), "achievement_unlocked", json!(true))]}),
        json!({"results": [with(ok(), "value", json!(-10))]}),
        json!({"results": (0..21).map(|_| ok()).collect::<Vec<_>>()}),
    ] {
        assert!(app
            .post(&path, Some(&u.token), bad)
            .await
            .0
            .is_client_error());
    }
    assert_eq!(
        app.post(&path, None, json!({"results": [ok()]})).await.0,
        401
    );
    let unverified = app.unverified("Knuckles").await;
    assert_eq!(
        app.post(&path, Some(&unverified.token), json!({"results": [ok()]}))
            .await
            .0,
        403
    );

    let held = send(
        &app,
        &u.token,
        vec![
            result(3, "time", 300, ago(400)),
            result(3, "score", 6_000_000, ago(390)),
            result(4, "time", 9_000, ago(100)),
            result(5, "time", 9_000, ago(99)),
        ],
    )
    .await;
    let reasons: Vec<_> = held["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["reason"].as_str())
        .collect();
    assert_eq!(
        reasons,
        [
            Some("too_fast"),
            Some("unusual_score"),
            None,
            Some("overlapping_acts")
        ]
    );
    assert!(names(&board(&app, 18, None).await).is_empty());
}

#[tokio::test]
async fn added_moves_are_registered_but_not_ranked() {
    let app = TestApp::new().await;
    let u = app.user("Sonic").await;
    let r = with(result(0, "time", 3_000, ago(10)), "abilities", json!(1));
    assert_eq!(
        send(&app, &u.token, vec![r]).await["results"][0]["status"],
        json!("unranked")
    );
    // The save does not know how the record was made; the server remembers.
    let upload = with(
        result(0, "time", 3_000, ago(1)),
        "source",
        json!("ranking_upload"),
    );
    assert_eq!(
        send(&app, &u.token, vec![upload]).await["results"][0]["status"],
        json!("unranked")
    );
    assert!(names(&board(&app, 0, None).await).is_empty());
}

#[tokio::test]
async fn moderators_decide_held_results() {
    let app = TestApp::new().await;
    let (u, m) = (app.user("Sonic").await, app.staff("Mod", "moderator").await);
    send(
        &app,
        &u.token,
        vec![
            result(0, "score", 40_000, ago(50)),
            result(0, "score", 6_000_000, ago(20)),
        ],
    )
    .await;
    assert_eq!(app.get("/admin/results", Some(&u.token)).await.0, 403);
    let (_, queue) = app.get("/admin/results", Some(&m.token)).await;
    let item = &queue["items"][0];
    let path = format!(
        "/admin/results/{}/{}",
        item["user_id"].as_str().unwrap(),
        item["result"]["id"].as_str().unwrap()
    );
    let decide = |accept: bool| json!({"accept": accept, "reason": "checked the video"});
    assert_eq!(app.post(&path, Some(&u.token), decide(true)).await.0, 403);
    assert_eq!(app.post(&path, Some(&m.token), decide(true)).await.0, 204);
    assert_eq!(
        board(&app, 3, None).await["entries"][0]["value"],
        json!(6_000_000)
    );
    assert_eq!(app.post(&path, Some(&m.token), decide(false)).await.0, 204);
    assert_eq!(
        board(&app, 3, None).await["entries"][0]["value"],
        json!(40_000),
        "the next best returns"
    );
    assert_eq!(
        board(&app, 116, None).await["entries"][0]["value"],
        json!(40_000)
    );
}

#[tokio::test]
async fn contender_is_unlocked_by_the_server_only() {
    let app = TestApp::new().await;
    let u = app.user("Sonic").await;
    let claim = json!({"unlocks": [{"id": 6, "unlocked_at": 1_700_000_000}, {"id": 0, "unlocked_at": 1_700_000_000}]});
    let (status, list) = app
        .post(&format!("/achievements/{GAME}/sync"), Some(&u.token), claim)
        .await;
    assert_eq!(
        (status.as_u16(), &list["unlocked"]),
        (200, &json!(1)),
        "a claim is not enough"
    );
    let mut all: Vec<Value> = (0..24)
        .flat_map(|s| {
            let at = i64::from(s) * 40;
            [
                result(s, "score", 1_000, ago(3_000 - at)),
                result(s, "time", 5_000, ago(2_980 - at)),
            ]
        })
        .collect();
    let last = all.pop().unwrap();
    for part in all.chunks(20) {
        assert_eq!(
            send(&app, &u.token, part.to_vec()).await["unlocked"],
            json!([])
        );
    }
    let achievement = |list: &Value| list["achievements"][6].clone();
    let (_, before) = app
        .get(&format!("/achievements/{GAME}"), Some(&u.token))
        .await;
    assert_eq!(
        (
            &achievement(&before)["progress"],
            &achievement(&before)["target"]
        ),
        (&json!(47), &json!(48))
    );
    assert_eq!(
        send(&app, &u.token, vec![last.clone()]).await["unlocked"],
        json!([6])
    );
    assert_eq!(
        send(&app, &u.token, vec![last]).await["unlocked"],
        json!([]),
        "once"
    );
    let (_, after) = app
        .get(&format!("/achievements/{GAME}"), Some(&u.token))
        .await;
    assert_eq!(
        (
            &achievement(&after)["unlocked"],
            &achievement(&after)["server_verified"]
        ),
        (&json!(true), &json!(true))
    );
    let (_, notes) = app.get("/notifications?per_page=100", Some(&u.token)).await;
    assert_eq!(
        notes["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["detail"] == json!("contender"))
            .count(),
        1
    );
}

#[tokio::test]
async fn privacy_suspension_and_leaving() {
    let app = TestApp::new().await;
    let (u, a) = (app.user("Sonic").await, app.staff("Boss", "admin").await);
    send(&app, &u.token, vec![result(0, "score", 1_000, ago(10))]).await;
    let page = format!("/rankings/{GAME}/players/sonic");
    assert_eq!(app.get(&page, None).await.0, 200);
    let private = json!({"display_name": "Sonic", "bio": "", "visibility": "private", "show_achievements": true, "show_progress": true});
    app.put("/profiles/me", Some(&u.token), private).await;
    assert_eq!(app.get(&page, None).await.0, 404);
    let shown = board(&app, 3, None).await.to_string();
    assert!(shown.contains("Sonic") && !shown.contains("@example.com"));
    let (_, found) = app.get("/admin/users?search=sonic", Some(&a.token)).await;
    let id = found["items"][0]["id"].as_str().unwrap();
    app.post(
        &format!("/admin/users/{id}/suspend"),
        Some(&a.token),
        json!({"reason": "testing"}),
    )
    .await;
    assert!(names(&board(&app, 3, None).await).is_empty());
    app.post(
        &format!("/admin/users/{id}/reactivate"),
        Some(&a.token),
        json!({"reason": "testing"}),
    )
    .await;
    let again = app.device(&u).await;
    assert_eq!(names(&board(&app, 3, None).await), ["Sonic"]);
    assert_eq!(
        app.delete(&format!("/rankings/{GAME}/mine"), Some(&again))
            .await
            .0,
        204
    );
    assert!(names(&board(&app, 116, None).await).is_empty());
    let (_, history) = app
        .get(&format!("/rankings/{GAME}/mine/history"), Some(&again))
        .await;
    assert_eq!(history["page"]["total"], json!(0));
}

#[tokio::test]
async fn submissions_are_limited() {
    let app = TestApp::with(|c| c.rate_limits = true).await;
    let u = app.user("Sonic").await;
    let path = format!("/rankings/{GAME}/results");
    let batch = || json!({"results": (0..20).map(|i| result(0, "score", 10, ago(9_000 + i))).collect::<Vec<_>>()});
    for _ in 0..12 {
        assert_eq!(app.post(&path, Some(&u.token), batch()).await.0, 200);
    }
    assert_eq!(app.post(&path, Some(&u.token), batch()).await.0, 429);
}

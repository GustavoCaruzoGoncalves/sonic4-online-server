mod common;
use base64::prelude::{Engine, BASE64_STANDARD};
use common::*;
use serde_json::json;
use sonic4_online_contracts::save::SaveBuilder;

const V: &str = "/saves/sonic4-ep1/versions";

#[tokio::test]
async fn upload_then_download_on_another_device() {
    let app = TestApp::new().await;
    let u = app.user("Sonic").await;
    assert!(app.get("/saves/sonic4-ep1", Some(&u.token)).await.1["head"].is_null());
    let save = SaveBuilder {
        lives: 7,
        enemies: 25,
        emeralds: 1,
        scores: vec![27_300],
        act1_time: None,
    };
    let (s, v) = app.upload(&u.token, None, &save).await;
    assert_eq!(
        (s.as_u16(), &v["revision"], &v["summary"]["lives"]),
        (200, &json!(1), &json!(7))
    );
    let phone = app.device(&u).await;
    let (_, content) = app.get(&format!("{V}/1"), Some(&phone)).await;
    assert_eq!(
        BASE64_STANDARD
            .decode(content["sdata"].as_str().unwrap())
            .unwrap(),
        save.build()
    );
    assert_eq!(content["version"]["device_name"], json!("PC"));
    let (_, stats) = app.get("/game/sonic4-ep1/stats", Some(&phone)).await;
    assert_eq!(
        (
            &stats["emeralds"],
            &stats["total_score"],
            &stats["enemies_defeated"]
        ),
        (&json!(1), &json!(27_300), &json!(25))
    );
}

#[tokio::test]
async fn stale_device_gets_a_conflict_and_loses_nothing() {
    let app = TestApp::new().await;
    let u = app.user("Sonic").await;
    let phone = app.device(&u).await;
    app.upload(&u.token, None, &lives(3)).await;
    assert_eq!(
        app.upload(&u.token, Some(1), &lives(9)).await.1["revision"],
        json!(2)
    );
    // The phone last saw revision 1.
    let (s, c) = app.upload(&phone, Some(1), &lives(4)).await;
    assert_eq!(
        (s.as_u16(), &c["code"], &c["remote"]["revision"]),
        (409, &json!("save_conflict"), &json!(2))
    );
    let (s, _) = app.upload(&phone, None, &lives(4)).await;
    assert_eq!(s, 409, "never having synced is not a licence to overwrite");
    assert_eq!(
        app.get("/saves/sonic4-ep1", Some(&u.token)).await.1["head"]["summary"]["lives"],
        json!(9)
    );
    let (_, n) = app.get("/notifications", Some(&u.token)).await;
    let waiting = n["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["kind"] == json!("sync_conflict"))
        .count();
    assert_eq!(waiting, 1, "one notice per pending conflict");
    // The player keeps the phone's save.
    let body = json!({"base_revision": 2, "sdata": BASE64_STANDARD.encode(lives(4).build()), "param_sfo": null, "resolves_conflict": true});
    let (s, v) = app.post(V, Some(&phone), body).await;
    assert_eq!(
        (s.as_u16(), &v["revision"], &v["source"]),
        (200, &json!(3), &json!("conflict_resolution"))
    );
    // The losing side can still be restored.
    let (s, v) = app
        .post(
            &format!("{V}/2/restore"),
            Some(&u.token),
            json!({"base_revision": 3}),
        )
        .await;
    assert_eq!(
        (s.as_u16(), &v["revision"], &v["summary"]["lives"]),
        (200, &json!(4), &json!(9))
    );
    assert_eq!(
        app.post(
            &format!("{V}/1/restore"),
            Some(&u.token),
            json!({"base_revision": 3})
        )
        .await
        .0,
        409
    );
    assert_eq!(
        app.get(V, Some(&u.token)).await.1["page"]["total"],
        json!(4)
    );
}

#[tokio::test]
async fn retry_and_race_are_safe() {
    let app = TestApp::new().await;
    let u = app.user("Sonic").await;
    app.upload(&u.token, None, &lives(3)).await;
    assert_eq!(
        app.upload(&u.token, None, &lives(3)).await.1["revision"],
        json!(1),
        "a retry is not a new revision"
    );
    let phone = app.device(&u).await;
    let (sa, sb) = (lives(5), lives(6));
    let (a, b) = tokio::join!(
        app.upload(&u.token, Some(1), &sa),
        app.upload(&phone, Some(1), &sb)
    );
    let mut codes = [a.0.as_u16(), b.0.as_u16()];
    codes.sort();
    assert_eq!(codes, [200, 409]);
}

#[tokio::test]
async fn invalid_files_are_refused() {
    let app = TestApp::new().await;
    let u = app.user("Sonic").await;
    let mut damaged = lives(3).build();
    damaged[100] ^= 0xFF;
    let cases = [
        json!({"base_revision": null, "sdata": BASE64_STANDARD.encode(damaged), "param_sfo": null}),
        json!({"base_revision": null, "sdata": BASE64_STANDARD.encode(b"MZ executable"), "param_sfo": null}),
        json!({"base_revision": null, "sdata": "not base64!", "param_sfo": null}),
        json!({"base_revision": null, "sdata": "A".repeat(20_000), "param_sfo": null}),
        json!({"base_revision": null, "sdata": BASE64_STANDARD.encode(lives(3).build()), "param_sfo": BASE64_STANDARD.encode([0u8; 64])}),
    ];
    for body in cases {
        assert_eq!(app.post(V, Some(&u.token), body).await.0, 422);
    }
    let huge = json!({"base_revision": null, "sdata": "A".repeat(200_000), "param_sfo": null});
    assert_eq!(app.post(V, Some(&u.token), huge).await.0, 413);
    assert!(app.get("/saves/sonic4-ep1", Some(&u.token)).await.1["head"].is_null());
}

#[tokio::test]
async fn saves_are_private_to_the_account() {
    let app = TestApp::new().await;
    let (a, b) = (app.user("Sonic").await, app.user("Tails").await);
    app.upload(&a.token, None, &lives(8)).await;
    assert!(app.get("/saves/sonic4-ep1", Some(&b.token)).await.1["head"].is_null());
    assert_eq!(app.get(&format!("{V}/1"), Some(&b.token)).await.0, 404);
    assert_eq!(
        app.post(
            &format!("{V}/1/restore"),
            Some(&b.token),
            json!({"base_revision": 1})
        )
        .await
        .0,
        404
    );
    assert_eq!(app.delete("/saves/sonic4-ep1", Some(&b.token)).await.0, 204);
    assert_eq!(
        app.get("/saves/sonic4-ep1", Some(&a.token)).await.1["head"]["revision"],
        json!(1)
    );
    assert_eq!(app.get("/saves/sonic4-ep1", None).await.0, 401);
    assert_eq!(app.get("/saves/other-game", Some(&a.token)).await.0, 404);
}

#[tokio::test]
async fn history_keeps_fifty_and_uploads_are_limited() {
    let app = TestApp::new().await;
    let u = app.user("Sonic").await;
    for i in 0..53i64 {
        assert_eq!(
            app.upload(&u.token, (i > 0).then_some(i), &lives(i as u32 + 1))
                .await
                .0,
            200
        );
    }
    let (_, page) = app.get(&format!("{V}?per_page=100"), Some(&u.token)).await;
    assert_eq!(
        (&page["page"]["total"], &page["items"][0]["revision"]),
        (&json!(50), &json!(53))
    );
    let (_, page) = app
        .get(&format!("{V}?page=3&per_page=20"), Some(&u.token))
        .await;
    assert_eq!(page["items"].as_array().unwrap().len(), 10);

    let app = TestApp::with(|c| c.rate_limits = true).await;
    let u = app.user("Sonic").await;
    let mut last = 0;
    for _ in 0..31 {
        last = app.upload(&u.token, None, &lives(3)).await.0.as_u16();
    }
    assert_eq!(last, 429);
}

#[tokio::test]
async fn achievements_merge_across_devices() {
    let app = TestApp::new().await;
    let u = app.user("Sonic").await;
    let (path, sync) = ("/achievements/sonic4-ep1", "/achievements/sonic4-ep1/sync");
    let (_, list) = app.get(path, Some(&u.token)).await;
    assert_eq!(
        (&list["total"], &list["unlocked"], &list["set_id"]),
        (&json!(12), &json!(0), &json!("NPWR00954"))
    );
    let (_, list) = app.post(sync, Some(&u.token), json!({"unlocks": [{"id": 0, "unlocked_at": 1797829262}, {"id": 2, "unlocked_at": 1797829262}]})).await;
    assert_eq!(
        list["achievements"][2]["evidence"],
        json!("client_reported")
    );
    // Another device: a later date for the same trophy, one with a broken clock.
    let phone = app.device(&u).await;
    let (_, list) = app.post(sync, Some(&phone), json!({"unlocks": [{"id": 0, "unlocked_at": 1797829999}, {"id": 10, "unlocked_at": 5}]})).await;
    assert_eq!(list["unlocked"], json!(3));
    assert_eq!(
        list["achievements"][0]["unlocked_at"],
        json!("2026-12-21T05:01:02Z"),
        "the first date stays"
    );
    // A save with an emerald backs trophy 2 up, and nothing else.
    app.upload(
        &u.token,
        None,
        &SaveBuilder {
            lives: 3,
            enemies: 400,
            emeralds: 1,
            ..Default::default()
        },
    )
    .await;
    let (_, list) = app.get(path, Some(&u.token)).await;
    assert_eq!(
        list["achievements"][2]["evidence"],
        json!("save_corroborated")
    );
    assert_eq!(
        list["achievements"][10]["evidence"],
        json!("client_reported")
    );
    assert_eq!(
        (
            &list["achievements"][3]["progress"],
            &list["achievements"][3]["target"]
        ),
        (&json!(400), &json!(1000))
    );
    assert_eq!(
        app.post(
            sync,
            Some(&u.token),
            json!({"unlocks": [{"id": 12, "unlocked_at": 1797829262}]})
        )
        .await
        .0,
        422
    );
}

#[tokio::test]
async fn a_new_game_leaves_the_other_one_and_the_total_alone() {
    let app = TestApp::new().await;
    let u = app.user("Sonic").await;
    let phone = app.device(&u).await;
    let old = SaveBuilder {
        lives: 9,
        enemies: 300,
        emeralds: 4,
        scores: vec![50_000, 40_000],
        act1_time: Some(4_000),
    };
    app.upload(&u.token, None, &old).await;
    let new = SaveBuilder {
        lives: 3,
        enemies: 2,
        emeralds: 0,
        scores: vec![60_000],
        act1_time: Some(5_000),
    };
    let body = |save: &SaveBuilder, base: Option<i64>| json!({"base_revision": base, "sdata": BASE64_STANDARD.encode(save.build()), "param_sfo": null});
    let (s, v) = app
        .post(&format!("{V}?slot=1"), Some(&phone), body(&new, None))
        .await;
    assert_eq!((s.as_u16(), &v["revision"]), (200, &json!(1)), "{v}");
    // Launchers from before know the first one only, and it is as it was.
    let (_, head) = app.get("/saves/sonic4-ep1", Some(&u.token)).await;
    assert_eq!(head["head"]["summary"]["lives"], json!(9));
    let (_, head) = app.get("/saves/sonic4-ep1?slot=1", Some(&u.token)).await;
    assert_eq!(head["head"]["summary"]["lives"], json!(3));
    let (_, all) = app.get("/saves/sonic4-ep1/slots", Some(&u.token)).await;
    assert_eq!(
        (all["slots"].as_array().unwrap().len(), &all["limit"]),
        (2, &json!(5))
    );
    let (_, stats) = app.get("/game/sonic4-ep1/stats", Some(&u.token)).await;
    assert_eq!(
        (
            &stats["emeralds"],
            &stats["total_score"],
            &stats["enemies_defeated"],
            &stats["save_versions"]
        ),
        (&json!(4), &json!(100_000), &json!(300), &json!(2))
    );
    assert_eq!(
        app.get(&format!("{V}?slot=1"), Some(&phone)).await.1["page"]["total"],
        json!(1)
    );
    assert_eq!(app.get(&format!("{V}/1?slot=2"), Some(&phone)).await.0, 404);
    assert_eq!(
        app.post(&format!("{V}?slot=5"), Some(&phone), body(&new, None))
            .await
            .0,
        422
    );
    // Another account sees none of it.
    let other = app.user("Tails").await;
    assert_eq!(
        app.get("/saves/sonic4-ep1/slots", Some(&other.token))
            .await
            .1["slots"],
        json!([])
    );
    // One can go; the other stays.
    assert_eq!(
        app.delete("/saves/sonic4-ep1?slot=1", Some(&phone)).await.0,
        204
    );
    let (_, all) = app.get("/saves/sonic4-ep1/slots", Some(&u.token)).await;
    assert_eq!(all["slots"][0]["slot"], json!(0));
}

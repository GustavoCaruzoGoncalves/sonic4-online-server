mod common;
use axum::http::Method;
use common::*;
use serde_json::{json, Value};

const R: &str = "/reviews/sonic4-ep1";
const C: &str = "/comments/sonic4-ep1";

async fn comment(app: &TestApp, token: &str, body: &str, parent: Option<&str>) -> (u16, Value) {
    let (s, v) = app
        .post(C, Some(token), json!({"body": body, "parent_id": parent}))
        .await;
    (s.as_u16(), v)
}

#[tokio::test]
async fn one_review_per_account_and_server_side_average() {
    let app = TestApp::new().await;
    assert!(app.get(&format!("{R}/stats"), None).await.1["average"].is_null());
    let mut users = Vec::new();
    for (i, stars) in [5, 4, 4].into_iter().enumerate() {
        let u = app.user(&format!("player{i}")).await;
        let text = (i > 0).then(|| format!("Review number {i}"));
        assert_eq!(
            app.put(
                &format!("{R}/mine"),
                Some(&u.token),
                json!({"stars": stars, "comment": text})
            )
            .await
            .0,
            200
        );
        users.push(u);
    }
    let (_, st) = app.get(&format!("{R}/stats"), None).await;
    assert_eq!(
        st,
        json!({"average": 4.33, "total": 3, "distribution": [0, 0, 0, 2, 1]})
    );
    // Changing a review replaces it.
    app.put(
        &format!("{R}/mine"),
        Some(&users[0].token),
        json!({"stars": 1, "comment": null}),
    )
    .await;
    let (_, st) = app.get(&format!("{R}/stats"), None).await;
    assert_eq!(
        st,
        json!({"average": 3.0, "total": 3, "distribution": [1, 0, 0, 2, 0]})
    );
    for stars in [0, 6, -1] {
        assert_eq!(
            app.put(
                &format!("{R}/mine"),
                Some(&users[0].token),
                json!({"stars": stars, "comment": null})
            )
            .await
            .0,
            422
        );
    }
    assert_eq!(
        app.put(
            &format!("{R}/mine"),
            Some(&users[0].token),
            json!({"stars": 5, "comment": null, "average": 5})
        )
        .await
        .0,
        400
    );
    let (_, p) = app
        .get(
            &format!("{R}?sort=highest&per_page=2"),
            Some(&users[2].token),
        )
        .await;
    assert_eq!(
        (
            p["items"].as_array().unwrap().len(),
            &p["page"]["total"],
            &p["items"][0]["mine"]
        ),
        (2, &json!(3), &json!(true))
    );
    assert_eq!(
        app.get(&format!("{R}?stars=4&with_comment=true"), None)
            .await
            .1["page"]["total"],
        json!(2)
    );
    assert_eq!(app.get(&format!("{R}?sort=bogus"), None).await.0, 400);
    assert_eq!(
        app.delete(&format!("{R}/mine"), Some(&users[0].token))
            .await
            .0,
        204
    );
    assert_eq!(
        app.get(&format!("{R}/mine"), Some(&users[0].token)).await.0,
        404
    );
    assert_eq!(
        app.get(&format!("{R}/stats"), None).await.1["total"],
        json!(2)
    );
}

#[tokio::test]
async fn threads_replies_and_notifications() {
    let app = TestApp::new().await;
    let (a, b) = (app.user("Sonic").await, app.user("Tails").await);
    let (_, root) = comment(&app, &a.token, "Best zone?", None).await;
    let root_id = root["id"].as_str().unwrap();
    let (_, reply) = comment(&app, &b.token, "Splash Hill!", Some(root_id)).await;
    let (_, nested) = comment(&app, &a.token, "Agreed.", reply["id"].as_str()).await;
    assert_eq!(
        nested["parent_id"],
        json!(root_id),
        "a reply to a reply joins the thread"
    );
    let (_, list) = app.get(C, None).await;
    assert_eq!(
        (&list["page"]["total"], &list["items"][0]["replies"]),
        (&json!(1), &json!(2))
    );
    let (_, replies) = app.get(&format!("{C}/{root_id}/replies"), None).await;
    assert_eq!(replies["items"][0]["author"]["username"], json!("Tails"));
    let (_, n) = app.get("/notifications", Some(&a.token)).await;
    assert_eq!(
        (&n["items"][0]["kind"], &n["items"][0]["title"]),
        (&json!("comment_reply"), &json!("Tails replied to you"))
    );
    let id = n["items"][0]["id"].as_str().unwrap();
    assert_eq!(
        app.post(
            &format!("/notifications/{id}/read"),
            Some(&b.token),
            json!(null)
        )
        .await
        .0,
        404
    );
    assert_eq!(
        app.post(
            &format!("/notifications/{id}/read"),
            Some(&a.token),
            json!(null)
        )
        .await
        .0,
        204
    );
    assert_eq!(
        app.get("/notifications/unread-count", Some(&a.token))
            .await
            .1["unread"],
        json!(0)
    );
}

#[tokio::test]
async fn only_the_author_changes_a_comment() {
    let app = TestApp::new().await;
    let (a, b) = (app.user("Sonic").await, app.user("Tails").await);
    let (_, c) = comment(&app, &a.token, "First version", None).await;
    let path = format!("/comments/by-id/{}", c["id"].as_str().unwrap());
    let edit = Some(json!({"body": "Second version"}));
    assert_eq!(
        app.call(Method::PATCH, &path, Some(&b.token), edit.clone())
            .await
            .0,
        403
    );
    assert_eq!(app.delete(&path, Some(&b.token)).await.0, 403);
    let (s, c) = app.call(Method::PATCH, &path, Some(&a.token), edit).await;
    assert!(s == 200 && c["body"] == json!("Second version") && c["edited_at"].is_string());
    comment(&app, &b.token, "a reply", c["id"].as_str()).await;
    assert_eq!(app.delete(&path, Some(&a.token)).await.0, 204);
    // Still there because it has a reply, but empty.
    let (_, list) = app.get(C, None).await;
    let shell = &list["items"][0];
    assert!(
        shell["body"].is_null() && shell["author"].is_null() && shell["status"] == json!("removed")
    );
    assert_eq!(app.delete(&path, Some(&a.token)).await.0, 404);
}

#[tokio::test]
async fn hostile_text_is_refused() {
    let app = TestApp::new().await;
    let u = app.user("Eggman").await;
    for bad in [
        "<script>alert(1)</script>",
        "<img src=x onerror=alert(1)>",
        "javascript:alert(1)",
        "",
        "   ",
        &"x".repeat(50),
    ] {
        assert_eq!(comment(&app, &u.token, bad, None).await.0, 422, "{bad}");
    }
    assert_eq!(
        comment(&app, &u.token, &"long text ".repeat(300), None)
            .await
            .0,
        422
    );
    let sql = "'; DROP TABLE comments; --";
    assert_eq!(
        comment(&app, &u.token, sql, None).await.1["body"],
        json!(sql)
    );
    assert_eq!(
        comment(&app, &u.token, "'; drop table COMMENTS", None)
            .await
            .0,
        409,
        "same words again"
    );
    let (_, c) = comment(&app, &u.token, "see https://example.com", None).await;
    assert_eq!(c["status"], json!("in_review"));
    assert_eq!(
        app.get(C, None).await.1["page"]["total"],
        json!(1),
        "others do not see it yet"
    );
    assert_eq!(
        app.get(C, Some(&u.token)).await.1["page"]["total"],
        json!(2)
    );
}

#[tokio::test]
async fn reactions_count_once() {
    let app = TestApp::new().await;
    let (a, b) = (app.user("Sonic").await, app.user("Tails").await);
    let (_, c) = comment(&app, &a.token, "Like this", None).await;
    let path = format!("/comments/by-id/{}/reaction", c["id"].as_str().unwrap());
    for _ in 0..3 {
        app.put(&path, Some(&b.token), json!({"kind": "like"}))
            .await;
    }
    let (_, c) = app
        .put(&path, Some(&b.token), json!({"kind": "like"}))
        .await;
    assert_eq!(
        (&c["likes"], &c["my_reaction"]),
        (&json!(1), &json!("like"))
    );
    let (_, c) = app
        .put(&path, Some(&b.token), json!({"kind": "dislike"}))
        .await;
    assert_eq!((&c["likes"], &c["dislikes"]), (&json!(0), &json!(1)));
    let (_, c) = app.delete(&path, Some(&b.token)).await;
    assert_eq!(
        (&c["dislikes"], &c["my_reaction"]),
        (&json!(0), &json!(null))
    );
    assert_eq!(
        app.put(&path, Some(&a.token), json!({"kind": "like"}))
            .await
            .0,
        403,
        "not on your own"
    );
    comment(&app, &a.token, "A newer one", None).await;
    app.put(&path, Some(&b.token), json!({"kind": "like"}))
        .await;
    assert_eq!(
        app.get(&format!("{C}?sort=top"), None).await.1["items"][0]["body"],
        json!("Like this")
    );
}

#[tokio::test]
async fn moderation_hides_keeps_and_records() {
    let app = TestApp::new().await;
    let (author, moderator, admin) = (
        app.user("Eggman").await,
        app.staff("Mod", "moderator").await,
        app.staff("Boss", "admin").await,
    );
    let (_, c) = comment(&app, &author.token, "Rude words", None).await;
    let id = c["id"].as_str().unwrap();
    let flag = json!({"reason": "abuse", "details": null});
    assert_eq!(
        app.post(
            &format!("/comments/by-id/{id}/flag"),
            Some(&author.token),
            flag.clone()
        )
        .await
        .0,
        403
    );
    for i in 0..3 {
        let u = app.user(&format!("fan{i}")).await;
        assert_eq!(
            app.post(
                &format!("/comments/by-id/{id}/flag"),
                Some(&u.token),
                flag.clone()
            )
            .await
            .0,
            204
        );
    }
    let (_, queue) = app.get("/admin/comments", Some(&moderator.token)).await;
    assert_eq!(
        (&queue["items"][0]["flags"], &queue["items"][0]["body"]),
        (&json!(3), &json!("Rude words"))
    );
    let path = format!("/admin/comments/{id}/status");
    let hide = json!({"status": "hidden", "reason": "insults"});
    assert_eq!(
        app.put(&path, Some(&author.token), hide.clone()).await.0,
        403
    );
    assert_eq!(app.put(&path, Some(&moderator.token), hide).await.0, 204);
    assert_eq!(
        app.get(C, Some(&author.token)).await.1["page"]["total"],
        json!(0)
    );
    let edit = Some(json!({"body": "Try again"}));
    assert_eq!(
        app.call(
            Method::PATCH,
            &format!("/comments/by-id/{id}"),
            Some(&author.token),
            edit
        )
        .await
        .0,
        404
    );
    let (_, kept) = app
        .get("/admin/comments?status=hidden", Some(&moderator.token))
        .await;
    assert_eq!(
        kept["items"][0]["body"],
        json!("Rude words"),
        "kept for the record"
    );
    let (_, log) = app.get("/admin/audit-log", Some(&admin.token)).await;
    assert_eq!(
        (&log["items"][0]["action"], &log["items"][0]["actor"]),
        (&json!("comment.hidden"), &json!("Mod"))
    );
    // Same for reviews: the average forgets it and the author cannot bring it back.
    app.put(
        &format!("{R}/mine"),
        Some(&author.token),
        json!({"stars": 1, "comment": "Rude review"}),
    )
    .await;
    let review = app.get("/admin/reviews", Some(&moderator.token)).await.1["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    app.put(
        &format!("/admin/reviews/{review}/status"),
        Some(&moderator.token),
        json!({"status": "removed", "reason": "insults"}),
    )
    .await;
    assert_eq!(
        app.get(&format!("{R}/stats"), None).await.1["total"],
        json!(0)
    );
    assert_eq!(
        app.put(
            &format!("{R}/mine"),
            Some(&author.token),
            json!({"stars": 1, "comment": null})
        )
        .await
        .0,
        403
    );
    assert_eq!(
        app.delete(&format!("{R}/mine"), Some(&author.token))
            .await
            .0,
        403
    );
}

#[tokio::test]
async fn flood_is_limited() {
    let app = TestApp::with(|c| c.rate_limits = true).await;
    let u = app.user("Sonic").await;
    for i in 0..5 {
        assert_eq!(
            comment(&app, &u.token, &format!("comment number {i}"), None)
                .await
                .0,
            200
        );
    }
    assert_eq!(comment(&app, &u.token, "one more", None).await.0, 429);
}

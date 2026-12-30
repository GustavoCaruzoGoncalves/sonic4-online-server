mod common;
use common::*;
use sea_orm::ConnectionTrait;
use serde_json::json;
use uuid::Uuid;

#[tokio::test]
async fn sign_up_verify_and_read_account() {
    let app = TestApp::new().await;
    let u = app.unverified("Tails").await;
    let (s, me) = app.get("/users/me", Some(&u.token)).await;
    assert_eq!(
        (s.as_u16(), &me["email_verified"], &me["role"]),
        (200, &json!(false), &json!("user"))
    );
    // Unverified accounts may sync but not publish.
    let (s, e) = app
        .put(
            "/reviews/sonic4-ep1/mine",
            Some(&u.token),
            json!({"stars": 5, "comment": null}),
        )
        .await;
    assert_eq!(
        (s.as_u16(), &e["code"]),
        (403, &json!("email_not_verified"))
    );
    let (s, _) = app
        .post(
            "/auth/email/verify",
            Some(&u.token),
            json!({"code": "WRNG-CODE"}),
        )
        .await;
    assert_eq!(s, 400);
    let code = app.code(&u.email, "Confirm your e-mail").await;
    assert_eq!(
        app.post(
            "/auth/email/verify",
            Some(&u.token),
            json!({"code": code.to_lowercase()})
        )
        .await
        .0,
        204
    );
    assert_eq!(
        app.get("/users/me", Some(&u.token)).await.1["email_verified"],
        json!(true)
    );
    assert_eq!(
        app.post("/auth/email/verify", Some(&u.token), json!({"code": code}))
            .await
            .0,
        400,
        "codes work once"
    );
}

#[tokio::test]
async fn passwords_are_argon2id_and_never_returned() {
    let app = TestApp::new().await;
    let u = app.unverified("Knuckles").await;
    let row = app
        .db()
        .query_one_raw(sea_orm::Statement::from_string(
            sea_orm::DbBackend::Postgres,
            "SELECT password_hash FROM users",
        ))
        .await
        .unwrap()
        .unwrap();
    let hash: String = row.try_get("", "password_hash").unwrap();
    assert!(
        hash.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"),
        "{hash}"
    );
    assert!(!hash.contains(PASSWORD));
    let me = app.get("/users/me", Some(&u.token)).await.1.to_string();
    assert!(!me.contains("argon2") && !me.contains("password"));
}

#[tokio::test]
async fn sign_up_rejects_bad_input_and_mass_assignment() {
    let app = TestApp::new().await;
    let (s, e) = app
        .post(
            "/auth/register",
            None,
            json!({"username": "a b", "email": "nope", "password": "short"}),
        )
        .await;
    assert_eq!((s.as_u16(), &e["code"]), (422, &json!("validation_failed")));
    for field in ["username", "email", "password"] {
        assert!(e["fields"][field].is_string(), "{field}: {e}");
    }
    let body = json!({"username": "Eggman", "email": "e@example.com", "password": PASSWORD, "role": "admin"});
    assert_eq!(
        app.post("/auth/register", None, body).await.0,
        400,
        "unknown fields are refused"
    );
    let u = app.user("Eggman").await;
    let profile = json!({"display_name": "E", "bio": "", "visibility": "public", "show_achievements": true, "show_progress": true, "role": "admin"});
    assert_eq!(
        app.put("/profiles/me", Some(&u.token), profile).await.0,
        400
    );
    assert_eq!(
        app.get("/users/me", Some(&u.token)).await.1["role"],
        json!("user")
    );
}

#[tokio::test]
async fn answers_do_not_reveal_accounts() {
    let app = TestApp::new().await;
    let u = app.unverified("Amy").await;
    let known = app
        .post(
            "/auth/register",
            None,
            json!({"username": "Other", "email": u.email, "password": PASSWORD}),
        )
        .await;
    let fresh = app
        .post(
            "/auth/register",
            None,
            json!({"username": "Other2", "email": "new@example.com", "password": PASSWORD}),
        )
        .await;
    assert_eq!(known, fresh);
    assert_eq!(
        app.login("nobody", PASSWORD, Uuid::new_v4()).await,
        app.login("amy", "wrong-password", Uuid::new_v4()).await
    );
    let a = app
        .post("/auth/password/forgot", None, json!({"email": u.email}))
        .await;
    let b = app
        .post(
            "/auth/password/forgot",
            None,
            json!({"email": "ghost@example.com"}),
        )
        .await;
    assert_eq!(a, b);
    let reset = |email: &str| json!({"email": email, "code": "AAAA-AAAA", "new_password": "another-pass-22"});
    assert_eq!(
        app.post("/auth/password/reset", None, reset(&u.email))
            .await,
        app.post("/auth/password/reset", None, reset("ghost@example.com"))
            .await
    );
}

#[tokio::test]
async fn refresh_rotates_and_reuse_ends_the_session() {
    let app = TestApp::new().await;
    let u = app.unverified("Shadow").await;
    let (s, new) = app
        .post("/auth/refresh", None, json!({"refresh_token": u.refresh}))
        .await;
    assert_eq!(s, 200);
    let token = new["access_token"].as_str().unwrap();
    assert_eq!(
        app.get("/users/me", Some(&u.token)).await.0,
        401,
        "the old access token stops working"
    );
    assert_eq!(app.get("/users/me", Some(token)).await.0, 200);
    assert_eq!(
        app.post("/auth/refresh", None, json!({"refresh_token": u.refresh}))
            .await
            .0,
        401
    );
    assert_eq!(
        app.get("/users/me", Some(token)).await.0,
        401,
        "reuse revokes the whole session"
    );
    let latest = json!({"refresh_token": new["refresh_token"]});
    assert_eq!(app.post("/auth/refresh", None, latest).await.0, 401);
}

#[tokio::test]
async fn simultaneous_refresh_has_one_winner() {
    let app = TestApp::new().await;
    let u = app.unverified("Silver").await;
    let body = json!({"refresh_token": u.refresh});
    let (a, b) = tokio::join!(
        app.post("/auth/refresh", None, body.clone()),
        app.post("/auth/refresh", None, body)
    );
    let mut codes = [a.0.as_u16(), b.0.as_u16()];
    codes.sort();
    assert_eq!(codes, [200, 401]);
}

#[tokio::test]
async fn expired_and_logged_out_tokens_fail() {
    let app = TestApp::new().await;
    let u = app.unverified("Blaze").await;
    app.db()
        .execute_unprepared("UPDATE sessions SET access_expires_at = now() - interval '1 second'")
        .await
        .unwrap();
    assert_eq!(
        app.get("/users/me", Some(&u.token)).await.1["code"],
        json!("invalid_token")
    );
    let (_, new) = app
        .post("/auth/refresh", None, json!({"refresh_token": u.refresh}))
        .await;
    let token = new["access_token"].as_str().unwrap();
    assert_eq!(
        app.post("/auth/logout", Some(token), json!(null)).await.0,
        204
    );
    assert_eq!(app.get("/users/me", Some(token)).await.0, 401);
    assert_eq!(
        app.post(
            "/auth/refresh",
            None,
            json!({"refresh_token": new["refresh_token"]})
        )
        .await
        .0,
        401
    );
}

#[tokio::test]
async fn recovery_signs_out_every_device() {
    let app = TestApp::new().await;
    let u = app.unverified("Rouge").await;
    let second = app.device(&u).await;
    app.post("/auth/password/forgot", None, json!({"email": u.email}))
        .await;
    let code = app.code(&u.email, "Password recovery").await;
    let body = json!({"email": u.email, "code": code, "new_password": "chaos-emerald-7"});
    assert_eq!(app.post("/auth/password/reset", None, body).await.0, 204);
    for t in [&u.token, &second] {
        assert_eq!(app.get("/users/me", Some(t)).await.0, 401);
    }
    assert_eq!(app.login("rouge", PASSWORD, Uuid::new_v4()).await.0, 401);
    assert_eq!(
        app.login("rouge", "chaos-emerald-7", Uuid::new_v4())
            .await
            .0,
        200
    );
}

#[tokio::test]
async fn codes_allow_five_attempts() {
    let app = TestApp::new().await;
    let u = app.unverified("Cream").await;
    let code = app.code(&u.email, "Confirm your e-mail").await;
    for _ in 0..5 {
        assert_eq!(
            app.post(
                "/auth/email/verify",
                Some(&u.token),
                json!({"code": "AAAAAAAA"})
            )
            .await
            .0,
            400
        );
    }
    assert_eq!(
        app.post("/auth/email/verify", Some(&u.token), json!({"code": code}))
            .await
            .0,
        400
    );
}

#[tokio::test]
async fn change_password_and_email() {
    let app = TestApp::new().await;
    let u = app.user("Vector").await;
    let other = app.device(&u).await;
    let body = |old: &str| json!({"current_password": old, "new_password": "new-password-99"});
    assert_eq!(
        app.post("/auth/password/change", Some(&u.token), body("wrong"))
            .await
            .0,
        422
    );
    assert_eq!(
        app.post("/auth/password/change", Some(&u.token), body(PASSWORD))
            .await
            .0,
        204
    );
    assert_eq!(
        app.get("/users/me", Some(&u.token)).await.0,
        200,
        "this session stays"
    );
    assert_eq!(app.get("/users/me", Some(&other)).await.0, 401);
    let body = json!({"current_password": "new-password-99", "new_email": "VECTOR@New.example"});
    assert_eq!(
        app.post("/auth/email/change", Some(&u.token), body).await.0,
        202
    );
    let code = app
        .code("vector@new.example", "Confirm your new e-mail")
        .await;
    assert_eq!(
        app.post(
            "/auth/email/change/confirm",
            Some(&u.token),
            json!({"code": code})
        )
        .await
        .0,
        204
    );
    assert_eq!(
        app.get("/users/me", Some(&u.token)).await.1["email"],
        json!("vector@new.example")
    );
}

#[tokio::test]
async fn devices_belong_to_their_owner() {
    let app = TestApp::new().await;
    let (a, b) = (app.user("Espio").await, app.user("Charmy").await);
    let second = app.device(&a).await;
    let (_, list) = app.get("/devices", Some(&a.token)).await;
    assert_eq!(list.as_array().unwrap().len(), 2);
    let id = list
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["current"] == json!(false))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let path = format!("/devices/{id}");
    use axum::http::Method;
    assert_eq!(
        app.call(
            Method::PATCH,
            &path,
            Some(&b.token),
            Some(json!({"name": "mine"}))
        )
        .await
        .0,
        404
    );
    assert_eq!(app.delete(&path, Some(&b.token)).await.0, 404);
    assert_eq!(
        app.call(
            Method::PATCH,
            &path,
            Some(&a.token),
            Some(json!({"name": " Living  room "}))
        )
        .await
        .0,
        204
    );
    let (_, list) = app.get("/devices", Some(&a.token)).await;
    assert!(list.to_string().contains("Living room"));
    assert_eq!(app.delete(&path, Some(&a.token)).await.0, 204);
    assert_eq!(
        app.get("/users/me", Some(&second)).await.0,
        401,
        "removing a device ends its session"
    );
}

#[tokio::test]
async fn private_profiles_show_only_names() {
    let app = TestApp::new().await;
    let u = app.user("Omega").await;
    app.upload(&u.token, None, &lives(5)).await;
    let (_, p) = app.get("/profiles/OMEGA", None).await;
    assert_eq!(p["is_private"], json!(false));
    assert!(p["progress"]["act_count"] == json!(17) && !p.to_string().contains("example.com"));
    let set = |v: &str, a: bool| json!({"display_name": "Omega E-123", "bio": "robot", "visibility": v, "show_achievements": a, "show_progress": false});
    app.put("/profiles/me", Some(&u.token), set("public", false))
        .await;
    let (_, p) = app.get("/profiles/omega", None).await;
    assert!(p["achievements"].is_null() && p["progress"].is_null() && p["bio"] == json!("robot"));
    app.put("/profiles/me", Some(&u.token), set("private", true))
        .await;
    let (_, p) = app.get("/profiles/omega", None).await;
    assert!(p["is_private"] == json!(true) && p["bio"].is_null() && p["achievements"].is_null());
    let bad = json!({"display_name": "<b>x</b>", "bio": "", "visibility": "public", "show_achievements": true, "show_progress": true});
    assert_eq!(app.put("/profiles/me", Some(&u.token), bad).await.0, 422);
}

#[tokio::test]
async fn deleting_an_account_removes_its_data() {
    let app = TestApp::new().await;
    let u = app.user("Metal").await;
    app.upload(&u.token, None, &lives(5)).await;
    app.post(
        "/comments/sonic4-ep1",
        Some(&u.token),
        json!({"body": "secret text here", "parent_id": null}),
    )
    .await;
    app.put(
        "/reviews/sonic4-ep1/mine",
        Some(&u.token),
        json!({"stars": 4, "comment": null}),
    )
    .await;
    use axum::http::Method;
    let del = |p: &str| Some(json!({"password": p}));
    assert_eq!(
        app.call(Method::DELETE, "/users/me", Some(&u.token), del("nope"))
            .await
            .0,
        422
    );
    assert_eq!(
        app.call(Method::DELETE, "/users/me", Some(&u.token), del(PASSWORD))
            .await
            .0,
        204
    );
    assert_eq!(app.get("/users/me", Some(&u.token)).await.0, 401);
    assert_eq!(app.get("/profiles/metal", None).await.0, 404);
    let left = "SELECT (SELECT count(*) FROM users) + (SELECT count(*) FROM saves) + (SELECT count(*) FROM reviews) \
                + (SELECT count(*) FROM comments WHERE body <> '') AS n";
    let row = app
        .db()
        .query_one_raw(sea_orm::Statement::from_string(
            sea_orm::DbBackend::Postgres,
            left,
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.try_get::<i64>("", "n").unwrap(), 0);
}

#[tokio::test]
async fn limits_stop_guessing() {
    let app = TestApp::with(|c| c.rate_limits = true).await;
    app.unverified("Big").await;
    let home = Uuid::new_v4();
    assert_eq!(app.login("big", PASSWORD, home).await.0, 200);
    for _ in 0..10 {
        assert_eq!(
            app.login("big", "wrong-password", Uuid::new_v4()).await.0,
            401
        );
    }
    // The account is protected even against the right password, with the same answer.
    assert_eq!(
        app.login("big", PASSWORD, Uuid::new_v4()).await.1["code"],
        json!("invalid_credentials")
    );
    assert_eq!(
        app.login("big", PASSWORD, home).await.0,
        200,
        "the owner's own device still gets in"
    );
    let mut last = 0;
    for _ in 0..12 {
        last = app
            .login("big", "wrong-password", Uuid::new_v4())
            .await
            .0
            .as_u16();
    }
    assert_eq!(last, 429);
}

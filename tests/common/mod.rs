//! Runs the real application against a throwaway PostgreSQL database.
//! `scripts/dev.sh test` sets TEST_DATABASE_URL; without it these tests fail, never skip.
#![allow(dead_code)]

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use base64::prelude::{Engine, BASE64_STANDARD};
use sea_orm::{ConnectionTrait, Database, DatabaseConnection};
use serde_json::{json, Value};
use sonic4_online_contracts::save::SaveBuilder;
use sonic4_online_server::config::{Config, Environment, MailConfig, StorageConfig};
use sonic4_online_server::state::AppState;
use sonic4_online_server::{database, routes};
use std::path::PathBuf;
use tower::ServiceExt;
use uuid::Uuid;

pub const PASSWORD: &str = "green-hill-1991";
pub const GAME: &str = "sonic4-ep1";

pub struct TestApp {
    pub state: AppState,
    pub router: Router,
    admin_url: String,
    name: String,
    dir: PathBuf,
}

pub struct User {
    pub name: String,
    pub email: String,
    pub token: String,
    pub refresh: String,
}

fn admin_url() -> String {
    std::env::var("TEST_DATABASE_URL")
        .expect("TEST_DATABASE_URL is not set; run scripts/dev.sh test")
}

impl TestApp {
    pub async fn new() -> Self {
        Self::with(|_| {}).await
    }

    pub async fn with(change: impl FnOnce(&mut Config)) -> Self {
        let app = Self::unmigrated(change).await;
        database::migrate(&app.state.db).await.expect("migrations");
        app
    }

    pub async fn unmigrated(change: impl FnOnce(&mut Config)) -> Self {
        let admin_url = admin_url();
        let name = format!("s4test_{}", Uuid::new_v4().simple());
        let admin = Database::connect(&admin_url).await.expect("PostgreSQL");
        admin
            .execute_unprepared(&format!("CREATE DATABASE {name}"))
            .await
            .expect("create database");
        admin.close().await.unwrap();
        let dir = std::env::temp_dir().join(&name);
        let base = admin_url.rsplit_once('/').unwrap().0;
        let mut config = Config {
            env: Environment::Development,
            database_url: format!("{base}/{name}"),
            database_max_connections: 5,
            bind_addr: "127.0.0.1:0".parse().unwrap(),
            cors_origins: vec!["https://sonic4.example".into()],
            trust_proxy: false,
            mail: MailConfig::Directory(dir.join("mail")),
            storage: StorageConfig::Local(dir.join("files")),
            enable_docs: true,
            rate_limits: false,
        };
        change(&mut config);
        let db = database::connect(&config).await.expect("connect");
        let state = AppState::new(db, config).unwrap();
        Self {
            router: routes::app(state.clone()),
            state,
            admin_url,
            name,
            dir,
        }
    }

    pub fn db(&self) -> &DatabaseConnection {
        &self.state.db
    }

    pub fn files(&self) -> usize {
        fn count(dir: &std::path::Path) -> usize {
            std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| {
                    if e.path().is_dir() {
                        count(&e.path())
                    } else {
                        1
                    }
                })
                .sum()
        }
        count(&self.dir.join("files"))
    }

    pub async fn send(
        &self,
        request: Request<Body>,
    ) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
        let response = self.router.clone().oneshot(request).await.unwrap();
        let (parts, body) = response.into_parts();
        let bytes = axum::body::to_bytes(body, 10 << 20).await.unwrap();
        (parts.status, parts.headers, bytes.to_vec())
    }

    pub async fn call(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(format!("/api/v1{path}"));
        if let Some(t) = token {
            request = request.header("authorization", format!("Bearer {t}"));
        }
        let body = match body {
            Some(v) => {
                request = request.header("content-type", "application/json");
                Body::from(v.to_string())
            }
            None => Body::empty(),
        };
        let (status, _, bytes) = self.send(request.body(body).unwrap()).await;
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    pub async fn get(&self, path: &str, token: Option<&str>) -> (StatusCode, Value) {
        self.call(Method::GET, path, token, None).await
    }
    pub async fn post(&self, path: &str, token: Option<&str>, body: Value) -> (StatusCode, Value) {
        self.call(Method::POST, path, token, Some(body)).await
    }
    pub async fn put(&self, path: &str, token: Option<&str>, body: Value) -> (StatusCode, Value) {
        self.call(Method::PUT, path, token, Some(body)).await
    }
    pub async fn delete(&self, path: &str, token: Option<&str>) -> (StatusCode, Value) {
        self.call(Method::DELETE, path, token, None).await
    }

    /// Messages written for an address, oldest first.
    pub fn mails(&self, to: &str) -> Vec<String> {
        let mut files: Vec<_> = std::fs::read_dir(self.dir.join("mail"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        files.sort();
        files
            .iter()
            .filter_map(|p| std::fs::read_to_string(p).ok())
            .filter(|t| t.starts_with(&format!("To: {to}\n")))
            .collect()
    }

    /// The newest code sent to an address with this subject. Mail is sent in the background.
    pub async fn code(&self, to: &str, subject: &str) -> String {
        for _ in 0..200 {
            let found = self
                .mails(to)
                .into_iter()
                .rev()
                .find(|t| t.contains(&format!("Subject: {subject}\n")));
            let code = found.and_then(|t| {
                t.lines()
                    .find(|l| l.starts_with("    "))
                    .map(|l| l.trim().to_string())
            });
            if let Some(code) = code {
                return code;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("no code for {to}");
    }

    pub async fn login(&self, name: &str, password: &str, install: Uuid) -> (StatusCode, Value) {
        self.post(
            "/auth/login",
            None,
            json!({"login": name, "password": password, "device": device(install, "PC")}),
        )
        .await
    }

    pub async fn unverified(&self, name: &str) -> User {
        let email = format!("{}@example.com", name.to_lowercase());
        let (status, body) = self
            .post(
                "/auth/register",
                None,
                json!({"username": name, "email": email, "password": PASSWORD}),
            )
            .await;
        assert_eq!(status, 202, "{body}");
        let (status, body) = self.login(name, PASSWORD, Uuid::new_v4()).await;
        assert_eq!(status, 200, "{body}");
        let text = |k: &str| body["tokens"][k].as_str().unwrap().to_string();
        User {
            name: name.into(),
            email,
            token: text("access_token"),
            refresh: text("refresh_token"),
        }
    }

    pub async fn user(&self, name: &str) -> User {
        let user = self.unverified(name).await;
        let code = self.code(&user.email, "Confirm your e-mail").await;
        let (status, body) = self
            .post(
                "/auth/email/verify",
                Some(&user.token),
                json!({"code": code}),
            )
            .await;
        assert_eq!(status, 204, "{body}");
        user
    }

    pub async fn staff(&self, name: &str, role: &str) -> User {
        let user = self.user(name).await;
        let role = sonic4_online_contracts::api::Role::parse(role).unwrap();
        sonic4_online_server::services::admin::set_role_locally(&self.state, name, role)
            .await
            .unwrap();
        user
    }

    /// A second device of the same account.
    pub async fn device(&self, user: &User) -> String {
        let (status, body) = self.login(&user.name, PASSWORD, Uuid::new_v4()).await;
        assert_eq!(status, 200, "{body}");
        body["tokens"]["access_token"].as_str().unwrap().to_string()
    }

    pub async fn upload(
        &self,
        token: &str,
        base: Option<i64>,
        save: &SaveBuilder,
    ) -> (StatusCode, Value) {
        self.post(
            &format!("/saves/{GAME}/versions"),
            Some(token),
            json!({"base_revision": base, "sdata": BASE64_STANDARD.encode(save.build()), "param_sfo": null}),
        )
        .await
    }
}

pub fn device(install: Uuid, name: &str) -> Value {
    json!({"install_id": install, "name": name, "platform": "linux", "launcher_version": "0.9.0-test"})
}

pub fn lives(n: u32) -> SaveBuilder {
    SaveBuilder {
        lives: n,
        ..Default::default()
    }
}

impl Drop for TestApp {
    fn drop(&mut self) {
        let (url, name) = (self.admin_url.clone(), self.name.clone());
        let _ = std::fs::remove_dir_all(&self.dir);
        // Drop cannot await, so a short-lived thread removes the database.
        let _ = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    let db = Database::connect(url).await?;
                    db.execute_unprepared(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
                        .await
                })
        })
        .join();
    }
}

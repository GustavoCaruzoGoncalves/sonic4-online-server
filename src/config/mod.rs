//! Configuration, read once from environment variables. `.env.example` documents each one.

use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Environment {
    Development,
    Production,
}

#[derive(Debug, Clone)]
pub enum MailConfig {
    /// Writes each message to a file. Development only.
    Directory(PathBuf),
    /// `smtps://user:password@host:465` or `smtp://...?tls=required`.
    Smtp { url: String, from: String },
}

#[derive(Debug, Clone)]
pub enum StorageConfig {
    Local(PathBuf),
    /// Bucket and credentials come from the standard `AWS_*` variables.
    S3 {
        bucket: String,
    },
}

#[derive(Clone)]
pub struct Config {
    pub env: Environment,
    pub database_url: String,
    pub database_max_connections: u32,
    pub bind_addr: SocketAddr,
    /// Web origins allowed by CORS. The launchers are not browsers and need none.
    pub cors_origins: Vec<String>,
    /// Take the client address and scheme from the reverse proxy's headers.
    pub trust_proxy: bool,
    pub mail: MailConfig,
    pub storage: StorageConfig,
    /// Swagger UI at /docs.
    pub enable_docs: bool,
    /// Turned off only by tests that are not about limits.
    pub rate_limits: bool,
}

fn var(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn flag(name: &str, default: bool) -> Result<bool, String> {
    match var(name).as_deref() {
        None => Ok(default),
        Some("true" | "1") => Ok(true),
        Some("false" | "0") => Ok(false),
        Some(other) => Err(format!("{name} must be true or false, not {other}")),
    }
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        let env = match var("APP_ENV").as_deref() {
            Some("production") => Environment::Production,
            Some("development") | None => Environment::Development,
            Some(other) => {
                return Err(format!(
                    "APP_ENV must be development or production, not {other}"
                ))
            }
        };
        let production = env == Environment::Production;
        let mail = match var("SMTP_URL") {
            Some(url) => MailConfig::Smtp {
                url,
                from: var("MAIL_FROM").ok_or("MAIL_FROM is required with SMTP_URL")?,
            },
            None if production => return Err(
                "SMTP_URL is required in production: accounts are verified and recovered by e-mail"
                    .into(),
            ),
            None => {
                MailConfig::Directory(var("MAIL_DIR").unwrap_or_else(|| "var/mail".into()).into())
            }
        };
        if let (true, MailConfig::Smtp { url, .. }) = (production, &mail) {
            let encrypted = url.starts_with("smtps://")
                || url.contains("tls=required")
                || url.contains("tls=wrapper");
            let local = ["smtp://localhost", "smtp://127.0.0.1"].iter().any(|h| {
                url.strip_prefix(h)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/', '?']))
            });
            if !encrypted && !local {
                return Err("SMTP_URL must use smtps:// or ?tls=required in production".into());
            }
        }
        let storage = match var("STORAGE_BACKEND").as_deref() {
            None | Some("local") => StorageConfig::Local(
                var("STORAGE_DIR")
                    .unwrap_or_else(|| "var/files".into())
                    .into(),
            ),
            Some("s3") => StorageConfig::S3 {
                bucket: var("S3_BUCKET").ok_or("S3_BUCKET is required with STORAGE_BACKEND=s3")?,
            },
            Some(other) => return Err(format!("STORAGE_BACKEND must be local or s3, not {other}")),
        };
        let config = Self {
            env,
            database_url: var("DATABASE_URL").ok_or("DATABASE_URL is required")?,
            database_max_connections: var("DATABASE_MAX_CONNECTIONS").map_or(Ok(20), |v| {
                v.parse()
                    .map_err(|_| "DATABASE_MAX_CONNECTIONS must be a number")
            })?,
            bind_addr: var("BIND_ADDR")
                .unwrap_or_else(|| "127.0.0.1:8080".into())
                .parse()
                .map_err(|_| "BIND_ADDR must be an address such as 127.0.0.1:8080")?,
            cors_origins: var("CORS_ORIGINS")
                .map(|v| {
                    v.split(',')
                        .map(|o| o.trim().to_string())
                        .filter(|o| !o.is_empty())
                        .collect()
                })
                .unwrap_or_default(),
            trust_proxy: flag("TRUST_PROXY", false)?,
            mail,
            storage,
            enable_docs: flag("ENABLE_DOCS", !production)?,
            rate_limits: true,
        };
        if production && !config.trust_proxy {
            return Err(
                "production needs TRUST_PROXY=true: the API must sit behind an HTTPS reverse proxy"
                    .into(),
            );
        }
        if config.trust_proxy && !config.bind_addr.ip().is_loopback() {
            return Err("with TRUST_PROXY=true, BIND_ADDR must be a loopback address so nobody can bypass the proxy".into());
        }
        if config.cors_origins.iter().any(|o| o == "*") {
            return Err("CORS_ORIGINS must list exact origins".into());
        }
        Ok(config)
    }
}

use crate::config::Config;
use crate::errors::{ApiError, ApiResult};
use crate::mail::Mailer;
use crate::security::limiter::{Limit, Limiter};
use crate::storage::Storage;
use sea_orm::DatabaseConnection;
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState(Arc<Inner>);

pub struct Inner {
    pub db: DatabaseConnection,
    pub config: Config,
    pub mailer: Mailer,
    pub storage: Storage,
    limiter: Limiter,
}

impl std::ops::Deref for AppState {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl AppState {
    pub fn new(db: DatabaseConnection, config: Config) -> Result<Self, String> {
        let mailer = Mailer::new(&config.mail)?;
        let storage = Storage::new(&config.storage)?;
        Ok(Self(Arc::new(Inner {
            db,
            config,
            mailer,
            storage,
            limiter: Limiter::default(),
        })))
    }

    pub fn limit(&self, limit: Limit, key: impl ToString) -> ApiResult<()> {
        if !self.config.rate_limits {
            return Ok(());
        }
        self.limiter
            .check(limit, &key.to_string())
            .map_err(|retry_after| ApiError::RateLimited { retry_after })
    }
}

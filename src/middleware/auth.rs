//! Turns a bearer token into an account. Role and status come from the database on every
//! request, so a suspension or a revoked device takes effect at once.

use crate::errors::{ApiError, ApiResult};
use crate::repositories::sessions;
use crate::state::AppState;
use axum::extract::{FromRequestParts, OptionalFromRequestParts};
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use sonic4_online_contracts::api::{AccountStatus, Role};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct Auth {
    pub user_id: Uuid,
    pub username: String,
    pub role: Role,
    pub email_verified: bool,
    pub session_id: Uuid,
    pub device_id: Uuid,
}

impl Auth {
    pub fn require(&self, role: Role) -> ApiResult<()> {
        if self.role >= role {
            Ok(())
        } else {
            Err(ApiError::forbidden(
                "forbidden",
                "your account does not have this permission",
            ))
        }
    }

    /// Publishing needs a confirmed address: it is what makes throwaway accounts costly.
    pub fn require_verified(&self) -> ApiResult<()> {
        if self.email_verified {
            Ok(())
        } else {
            Err(ApiError::forbidden(
                "email_not_verified",
                "confirm your e-mail address first",
            ))
        }
    }
}

async fn authenticate(parts: &Parts, state: &AppState) -> ApiResult<Option<Auth>> {
    let Some(header) = parts.headers.get(AUTHORIZATION) else {
        return Ok(None);
    };
    let invalid = || {
        ApiError::unauthorized(
            "invalid_token",
            "the access token is missing, wrong or expired",
        )
    };
    let token = header
        .to_str()
        .ok()
        .and_then(|h| h.strip_prefix("Bearer "))
        .ok_or_else(invalid)?;
    let (session, user) = sessions::by_access_token(&state.db, token)
        .await?
        .ok_or_else(invalid)?;
    if user.status != AccountStatus::Active.as_str() {
        return Err(ApiError::forbidden(
            "account_suspended",
            "this account is suspended",
        ));
    }
    sessions::touch(&state.db, &session).await?;
    Ok(Some(Auth {
        user_id: user.id,
        username: user.username,
        role: Role::parse(&user.role).unwrap_or(Role::User),
        email_verified: user.email_verified,
        session_id: session.id,
        device_id: session.device_id,
    }))
}

impl FromRequestParts<AppState> for Auth {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ApiResult<Self> {
        authenticate(parts, state)
            .await?
            .ok_or_else(|| ApiError::unauthorized("not_signed_in", "sign in to use this"))
    }
}

/// `Option<Auth>`: anonymous when there is no header; a bad token is still an error, so the
/// client knows to refresh it.
impl OptionalFromRequestParts<AppState> for Auth {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ApiResult<Option<Self>> {
        authenticate(parts, state).await
    }
}

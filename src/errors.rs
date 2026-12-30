//! The one error type handlers return, and its JSON form.

use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use sea_orm::DbErr;
use sonic4_online_contracts::api::{ErrorBody, SaveConflict};
use std::collections::BTreeMap;

pub type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug)]
pub enum ApiError {
    /// Status, stable code, English message.
    Plain(StatusCode, &'static str, String),
    Validation(BTreeMap<String, String>),
    RateLimited {
        retry_after: u64,
    },
    SaveConflict(Box<SaveConflict>),
    /// Logged in full, reported to the client only as "internal error".
    Internal(String),
}

macro_rules! shorthand {
    ($($name:ident => $status:ident),*) => {$(
        pub fn $name(code: &'static str, message: impl Into<String>) -> Self {
            Self::Plain(StatusCode::$status, code, message.into())
        }
    )*};
}

impl ApiError {
    shorthand!(bad_request => BAD_REQUEST, unauthorized => UNAUTHORIZED, forbidden => FORBIDDEN, conflict => CONFLICT);

    pub fn not_found() -> Self {
        Self::Plain(
            StatusCode::NOT_FOUND,
            "not_found",
            "the resource does not exist".into(),
        )
    }
    pub fn field(name: &str, problem: impl Into<String>) -> Self {
        Self::Validation(BTreeMap::from([(name.to_string(), problem.into())]))
    }
    pub fn internal(e: impl std::fmt::Display) -> Self {
        Self::Internal(e.to_string())
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for ApiError {}

impl From<DbErr> for ApiError {
    fn from(e: DbErr) -> Self {
        Self::Internal(format!("database: {e}"))
    }
}

impl From<sea_orm::TransactionError<ApiError>> for ApiError {
    fn from(e: sea_orm::TransactionError<ApiError>) -> Self {
        match e {
            sea_orm::TransactionError::Connection(e) => e.into(),
            sea_orm::TransactionError::Transaction(e) => e,
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = |code: &str, message: String, fields| ErrorBody {
            code: code.into(),
            message,
            fields,
        };
        match self {
            Self::Plain(status, code, message) => {
                (status, Json(body(code, message, BTreeMap::new()))).into_response()
            }
            Self::Validation(fields) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(body(
                    "validation_failed",
                    "some fields are invalid".into(),
                    fields,
                )),
            )
                .into_response(),
            Self::RateLimited { retry_after } => (
                StatusCode::TOO_MANY_REQUESTS,
                [(header::RETRY_AFTER, retry_after.to_string())],
                Json(body(
                    "rate_limited",
                    format!("too many requests; try again in {retry_after} s"),
                    BTreeMap::new(),
                )),
            )
                .into_response(),
            Self::SaveConflict(conflict) => (StatusCode::CONFLICT, Json(conflict)).into_response(),
            Self::Internal(detail) => {
                tracing::error!(detail, "internal error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(body("internal", "internal error".into(), BTreeMap::new())),
                )
                    .into_response()
            }
        }
    }
}

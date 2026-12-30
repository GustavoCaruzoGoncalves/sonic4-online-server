//! JSON, query and path extractors whose failures use the standard error body.

use crate::errors::ApiError;
use axum::extract::rejection::JsonRejection;
use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::request::Parts;
use axum::http::StatusCode;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use sonic4_online_contracts::api::{Page, PageInfo};

pub struct Body<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for Body<T> {
    type Rejection = ApiError;
    async fn from_request(req: Request, state: &S) -> Result<Self, ApiError> {
        match axum::Json::<T>::from_request(req, state).await {
            Ok(axum::Json(value)) => Ok(Self(value)),
            Err(JsonRejection::BytesRejection(e))
                if e.status() == StatusCode::PAYLOAD_TOO_LARGE =>
            {
                Err(ApiError::Plain(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "payload_too_large",
                    "the request is too large".into(),
                ))
            }
            Err(e) => Err(ApiError::bad_request("invalid_json", e.body_text())),
        }
    }
}

pub struct Query<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequestParts<S> for Query<T> {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        axum::extract::Query::<T>::from_request_parts(parts, state)
            .await
            .map(|q| Self(q.0))
            .map_err(|e| ApiError::bad_request("invalid_query", e.body_text()))
    }
}

pub struct Path<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned + Send> FromRequestParts<S> for Path<T> {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        // A malformed ID names nothing.
        axum::extract::Path::<T>::from_request_parts(parts, state)
            .await
            .map(|p| Self(p.0))
            .map_err(|_| ApiError::not_found())
    }
}

#[derive(Debug, Clone, Copy, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Paging {
    /// First page is 1.
    #[serde(default = "one")]
    #[param(default = 1, minimum = 1)]
    pub page: u64,
    #[serde(default = "twenty")]
    #[param(default = 20, minimum = 1, maximum = 100)]
    pub per_page: u64,
}
fn one() -> u64 {
    1
}
fn twenty() -> u64 {
    20
}

impl Paging {
    pub fn limit(self) -> u64 {
        self.per_page.clamp(1, 100)
    }
    /// Zero-based index of the first row.
    pub fn offset(self) -> u64 {
        (self.page.clamp(1, 100_000) - 1) * self.limit()
    }
    pub fn wrap<T>(self, items: Vec<T>, total: u64) -> Page<T> {
        Page {
            items,
            page: PageInfo {
                page: self.page.max(1),
                per_page: self.limit(),
                total,
            },
        }
    }
}

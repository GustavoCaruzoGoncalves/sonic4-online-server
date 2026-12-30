//! HTTP layer: decode, authorise, call one service, encode.

mod account;
mod admin;
mod community;
mod friends;
mod game;
mod health;
mod inbox;
mod rankings;
mod reports;

use crate::config::Environment;
use crate::errors::ApiError;
use crate::middleware::client;
use crate::state::AppState;
use axum::extract::{DefaultBodyLimit, Request};
use axum::http::{header, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::IntoResponse;
use axum::Router;
use std::time::Duration;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::cors::CorsLayer;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;
use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi};
use utoipa_axum::router::OpenApiRouter;
use utoipa_swagger_ui::SwaggerUi;

const BODY_LIMIT: usize = 64 * 1024;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Sonic 4 Recompiled Online API",
        description = "Accounts, synced saves, achievements, rankings, friends, reviews, community and problem reports.\n\nErrors always use `ErrorBody`: `code` is stable, `message` is English text for people."
    ),
    modifiers(&BearerAuth)
)]
struct ApiDoc;

struct BearerAuth;
impl Modify for BearerAuth {
    fn modify(&self, api: &mut utoipa::openapi::OpenApi) {
        let scheme = HttpBuilder::new()
            .scheme(HttpAuthScheme::Bearer)
            .description(Some("Access token from /auth/login"))
            .build();
        api.components
            .get_or_insert_default()
            .add_security_scheme("token", SecurityScheme::Http(scheme));
    }
}

fn api() -> OpenApiRouter<AppState> {
    let v1 = OpenApiRouter::new()
        .merge(account::routes())
        .merge(game::routes())
        .merge(community::routes())
        .merge(reports::routes())
        .merge(inbox::routes())
        .merge(rankings::routes())
        .merge(friends::routes())
        .merge(admin::routes());
    OpenApiRouter::with_openapi(ApiDoc::openapi())
        .nest(sonic4_online_contracts::API_PREFIX, v1)
        .merge(health::routes())
}

/// The OpenAPI document, built from the same routes the server mounts.
pub fn openapi() -> utoipa::openapi::OpenApi {
    api().split_for_parts().1
}

pub fn app(state: AppState) -> Router {
    let (router, doc) = api().split_for_parts();
    let mut router = router
        .fallback(|| async { ApiError::not_found() })
        .method_not_allowed_fallback(|| async {
            ApiError::Plain(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "this method is not supported here".into(),
            )
        });
    if state.config.enable_docs {
        router = router.merge(SwaggerUi::new("/docs").url("/openapi.json", doc));
    }
    let request_id = HeaderName::from_static("x-request-id");
    let secure = |name: HeaderName, value: &'static str| {
        SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value))
    };
    let origins: Vec<HeaderValue> = state
        .config
        .cors_origins
        .iter()
        .filter_map(|o| o.parse().ok())
        .collect();
    let cors = CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE]);
    // The path is logged without its query, and headers never are.
    let trace = TraceLayer::new_for_http()
        .make_span_with(|r: &Request| {
            let id = r
                .headers()
                .get("x-request-id")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            tracing::info_span!("http", method = %r.method(), path = r.uri().path(), id)
        })
        .on_response(
            |r: &axum::response::Response, took: Duration, _: &tracing::Span| {
                tracing::info!(
                    status = r.status().as_u16(),
                    ms = took.as_millis() as u64,
                    "request"
                );
            },
        )
        .on_failure(());
    let production = state.config.env == Environment::Production;
    let router = router
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            client::identify,
        ))
        .layer(cors)
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(20),
        ))
        .layer(CatchPanicLayer::custom(
            |_: Box<dyn std::any::Any + Send>| {
                ApiError::internal("handler panicked").into_response()
            },
        ))
        .layer(secure(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(secure(header::X_FRAME_OPTIONS, "DENY"))
        .layer(secure(header::REFERRER_POLICY, "no-referrer"))
        .layer(secure(header::CACHE_CONTROL, "no-store"))
        .layer(trace)
        .layer(PropagateRequestIdLayer::new(request_id.clone()))
        .layer(SetRequestIdLayer::new(request_id, MakeRequestUuid));
    let router = if production {
        router.layer(secure(
            header::STRICT_TRANSPORT_SECURITY,
            "max-age=31536000",
        ))
    } else {
        router
    };
    router.with_state(state)
}

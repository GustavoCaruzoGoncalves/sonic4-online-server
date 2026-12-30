use crate::database;
use crate::state::AppState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use sonic4_online_contracts::api::Message;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(live))
        .routes(routes!(ready))
}

fn message(text: &str) -> Json<Message> {
    Json(Message {
        message: text.into(),
    })
}

/// The process answers. Restart it if this fails.
#[utoipa::path(get, path = "/health/live", tag = "health", responses((status = 200, body = Message)))]
async fn live() -> Json<Message> {
    message("ok")
}

/// The database answers and its schema is current. Send no traffic while this fails.
#[utoipa::path(get, path = "/health/ready", tag = "health", responses((status = 200, body = Message), (status = 503, body = Message)))]
async fn ready(State(s): State<AppState>) -> (StatusCode, Json<Message>) {
    match database::is_current(&s.db).await {
        Ok(true) => (StatusCode::OK, message("ready")),
        Ok(false) => (
            StatusCode::SERVICE_UNAVAILABLE,
            message("migrations pending"),
        ),
        Err(error) => {
            tracing::error!(%error, "database unavailable");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                message("database unavailable"),
            )
        }
    }
}

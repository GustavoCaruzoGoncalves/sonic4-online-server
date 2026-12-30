use crate::errors::ApiResult;
use crate::middleware::auth::Auth;
use crate::middleware::body::{Paging, Path, Query};
use crate::services::news;
use crate::state::AppState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use sonic4_online_contracts::api::*;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_notifications))
        .routes(routes!(unread_count))
        .routes(routes!(read_all))
        .routes(routes!(read_one))
        .routes(routes!(list_announcements))
}

/// Notifications, newest first.
#[utoipa::path(get, path = "/notifications", tag = "notifications", params(Paging), responses((status = 200, body = Page<Notification>), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn list_notifications(
    State(s): State<AppState>,
    auth: Auth,
    Query(paging): Query<Paging>,
) -> ApiResult<Json<Page<Notification>>> {
    Ok(Json(news::list(&s, &auth, paging).await?))
}

/// How many are unread. Cheap enough to poll.
#[utoipa::path(get, path = "/notifications/unread-count", tag = "notifications", responses((status = 200, body = UnreadCount), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn unread_count(State(s): State<AppState>, auth: Auth) -> ApiResult<Json<UnreadCount>> {
    Ok(Json(news::unread_count(&s, &auth).await?))
}

/// Marks everything as read.
#[utoipa::path(post, path = "/notifications/read-all", tag = "notifications", responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn read_all(State(s): State<AppState>, auth: Auth) -> ApiResult<StatusCode> {
    news::mark_read(&s, &auth, None).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Marks one as read.
#[utoipa::path(post, path = "/notifications/{id}/read", tag = "notifications", params(("id" = Uuid, Path)), responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn read_one(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    news::mark_read(&s, &auth, Some(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// News for everyone, newest first.
#[utoipa::path(get, path = "/announcements", tag = "notifications", params(Paging), responses((status = 200, body = Page<Announcement>), (status = "4XX", body = ErrorBody)))]
async fn list_announcements(
    State(s): State<AppState>,
    Query(paging): Query<Paging>,
) -> ApiResult<Json<Page<Announcement>>> {
    Ok(Json(news::announcements(&s, paging).await?))
}

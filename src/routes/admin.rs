use crate::errors::ApiResult;
use crate::middleware::auth::Auth;
use crate::middleware::body::{Body, Paging, Path, Query};
use crate::services::admin;
use crate::state::AppState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use sonic4_online_contracts::api::*;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_users))
        .routes(routes!(suspend_user))
        .routes(routes!(reactivate_user))
        .routes(routes!(set_role))
        .routes(routes!(moderation_queue))
        .routes(routes!(moderate_comment))
        .routes(routes!(list_all_reviews))
        .routes(routes!(moderate_review))
        .routes(routes!(list_reports))
        .routes(routes!(get_report))
        .routes(routes!(set_report_status))
        .routes(routes!(get_attachment))
        .routes(routes!(publish_announcement))
        .routes(routes!(delete_announcement))
        .routes(routes!(put_version))
        .routes(routes!(metrics))
        .routes(routes!(audit_log))
}

#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct UserQuery {
    /// Part of a user name or e-mail.
    search: Option<String>,
    #[param(inline)]
    status: Option<AccountStatus>,
}

#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct ContentQuery {
    #[param(inline)]
    status: Option<ContentStatus>,
}

#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct ReportQuery {
    #[param(inline)]
    status: Option<ReportStatus>,
    #[param(inline)]
    category: Option<ReportCategory>,
}

/// Accounts. Admin.
#[utoipa::path(get, path = "/admin/users", tag = "admin", params(Paging, UserQuery), responses((status = 200, body = Page<AdminUser>), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn list_users(
    State(s): State<AppState>,
    auth: Auth,
    Query(paging): Query<Paging>,
    Query(q): Query<UserQuery>,
) -> ApiResult<Json<Page<AdminUser>>> {
    auth.require(Role::Admin)?;
    Ok(Json(admin::users(&s, q.search, q.status, paging).await?))
}

/// Suspends an account and signs it out. Admin.
#[utoipa::path(post, path = "/admin/users/{id}/suspend", tag = "admin", params(("id" = Uuid, Path)), request_body = SuspendRequest, responses((status = 200, body = AdminUser), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn suspend_user(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Body(req): Body<SuspendRequest>,
) -> ApiResult<Json<AdminUser>> {
    auth.require(Role::Admin)?;
    Ok(Json(
        admin::set_account_status(&s, &auth, id, AccountStatus::Suspended, &req.reason).await?,
    ))
}

/// Lifts a suspension. Admin.
#[utoipa::path(post, path = "/admin/users/{id}/reactivate", tag = "admin", params(("id" = Uuid, Path)), request_body = SuspendRequest, responses((status = 200, body = AdminUser), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn reactivate_user(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Body(req): Body<SuspendRequest>,
) -> ApiResult<Json<AdminUser>> {
    auth.require(Role::Admin)?;
    Ok(Json(
        admin::set_account_status(&s, &auth, id, AccountStatus::Active, &req.reason).await?,
    ))
}

/// Grants or removes the moderator role. Admin.
/// Administrators can only be created on the server.
#[utoipa::path(put, path = "/admin/users/{id}/role", tag = "admin", params(("id" = Uuid, Path)), request_body = SetRoleRequest, responses((status = 200, body = AdminUser), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn set_role(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Body(req): Body<SetRoleRequest>,
) -> ApiResult<Json<AdminUser>> {
    auth.require(Role::Admin)?;
    Ok(Json(admin::set_role(&s, &auth, id, req.role).await?))
}

/// Comments by status, waiting ones by default. Moderator.
#[utoipa::path(get, path = "/admin/comments", tag = "admin", params(Paging, ContentQuery), responses((status = 200, body = Page<ModeratedComment>), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn moderation_queue(
    State(s): State<AppState>,
    auth: Auth,
    Query(paging): Query<Paging>,
    Query(q): Query<ContentQuery>,
) -> ApiResult<Json<Page<ModeratedComment>>> {
    auth.require(Role::Moderator)?;
    Ok(Json(admin::comments(&s, q.status, paging).await?))
}

/// Changes a comment's status and settles its flags. Moderator.
#[utoipa::path(put, path = "/admin/comments/{id}/status", tag = "admin", params(("id" = Uuid, Path)), request_body = ModerateRequest, responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn moderate_comment(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Body(req): Body<ModerateRequest>,
) -> ApiResult<StatusCode> {
    auth.require(Role::Moderator)?;
    admin::moderate_comment(&s, &auth, id, req).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Reviews in any status. Moderator.
#[utoipa::path(get, path = "/admin/reviews", tag = "admin", params(Paging, ContentQuery), responses((status = 200, body = Page<Review>), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn list_all_reviews(
    State(s): State<AppState>,
    auth: Auth,
    Query(paging): Query<Paging>,
    Query(q): Query<ContentQuery>,
) -> ApiResult<Json<Page<Review>>> {
    auth.require(Role::Moderator)?;
    Ok(Json(admin::reviews(&s, q.status, paging).await?))
}

/// Changes a review's status. Moderator.
#[utoipa::path(put, path = "/admin/reviews/{id}/status", tag = "admin", params(("id" = Uuid, Path)), request_body = ModerateRequest, responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn moderate_review(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Body(req): Body<ModerateRequest>,
) -> ApiResult<StatusCode> {
    auth.require(Role::Moderator)?;
    admin::moderate_review(&s, &auth, id, req).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Problem reports. Moderator.
#[utoipa::path(get, path = "/admin/reports", tag = "admin", params(Paging, ReportQuery), responses((status = 200, body = Page<ReportSummary>), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn list_reports(
    State(s): State<AppState>,
    auth: Auth,
    Query(paging): Query<Paging>,
    Query(q): Query<ReportQuery>,
) -> ApiResult<Json<Page<ReportSummary>>> {
    auth.require(Role::Moderator)?;
    Ok(Json(
        admin::reports(&s, q.status, q.category, paging).await?,
    ))
}

/// A report in full; the access is recorded. Moderator.
#[utoipa::path(get, path = "/admin/reports/{id}", tag = "admin", params(("id" = Uuid, Path)), responses((status = 200, body = ReportDetail), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn get_report(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<ReportDetail>> {
    auth.require(Role::Moderator)?;
    Ok(Json(admin::report(&s, &auth, id).await?))
}

/// Changes a report's status and tells its author. Moderator.
#[utoipa::path(put, path = "/admin/reports/{id}/status", tag = "admin", params(("id" = Uuid, Path)), request_body = ReportStatusRequest, responses((status = 200, body = ReportSummary), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn set_report_status(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Body(req): Body<ReportStatusRequest>,
) -> ApiResult<Json<ReportSummary>> {
    auth.require(Role::Moderator)?;
    Ok(Json(
        admin::set_report_status(&s, &auth, id, req.status).await?,
    ))
}

/// A log as text; the access is recorded. Moderator.
#[utoipa::path(get, path = "/admin/reports/{report}/attachments/{id}", tag = "admin", params(("report" = Uuid, Path), ("id" = Uuid, Path)), responses((status = 200, body = String, content_type = "text/plain"), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn get_attachment(
    State(s): State<AppState>,
    auth: Auth,
    Path((report, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<String> {
    auth.require(Role::Moderator)?;
    admin::attachment(&s, &auth, report, id).await
}

/// Publishes an announcement. Admin.
#[utoipa::path(post, path = "/admin/announcements", tag = "admin", request_body = AnnouncementRequest, responses((status = 200, body = Announcement), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn publish_announcement(
    State(s): State<AppState>,
    auth: Auth,
    Body(req): Body<AnnouncementRequest>,
) -> ApiResult<Json<Announcement>> {
    auth.require(Role::Admin)?;
    Ok(Json(admin::publish_announcement(&s, &auth, req).await?))
}

/// Deletes an announcement. Admin.
#[utoipa::path(delete, path = "/admin/announcements/{id}", tag = "admin", params(("id" = Uuid, Path)), responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn delete_announcement(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    auth.require(Role::Admin)?;
    admin::delete_announcement(&s, &auth, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Publishes, corrects or withdraws a version. Admin.
#[utoipa::path(put, path = "/admin/game/{game}/versions", tag = "admin", params(("game" = String, Path)), request_body = GameVersion, responses((status = 200, body = GameVersion), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn put_version(
    State(s): State<AppState>,
    auth: Auth,
    Path(game): Path<String>,
    Body(req): Body<GameVersion>,
) -> ApiResult<Json<GameVersion>> {
    auth.require(Role::Admin)?;
    Ok(Json(admin::put_version(&s, &auth, &game, req).await?))
}

/// Totals. Moderator.
#[utoipa::path(get, path = "/admin/metrics", tag = "admin", responses((status = 200, body = Metrics), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn metrics(State(s): State<AppState>, auth: Auth) -> ApiResult<Json<Metrics>> {
    auth.require(Role::Moderator)?;
    Ok(Json(admin::metrics(&s).await?))
}

/// Recorded actions, newest first. Admin.
#[utoipa::path(get, path = "/admin/audit-log", tag = "admin", params(Paging), responses((status = 200, body = Page<AuditEntry>), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn audit_log(
    State(s): State<AppState>,
    auth: Auth,
    Query(paging): Query<Paging>,
) -> ApiResult<Json<Page<AuditEntry>>> {
    auth.require(Role::Admin)?;
    Ok(Json(admin::audit_log(&s, paging).await?))
}

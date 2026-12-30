use crate::errors::ApiResult;
use crate::middleware::auth::Auth;
use crate::middleware::body::{Body, Paging, Path, Query};
use crate::middleware::client::ClientIp;
use crate::services::reports;
use crate::state::AppState;
use axum::extract::DefaultBodyLimit;
use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use sonic4_online_contracts::api::*;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;

/// Four logs of 256 KiB, with room for JSON escapes.
const REPORT_LIMIT: usize = 3 * 1024 * 1024;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(create_report, my_reports))
        .routes(routes!(my_report, delete_report))
        .routes(routes!(delete_report_with_code))
        .layer(DefaultBodyLimit::max(REPORT_LIMIT))
}

/// Sends a problem report. An account is optional; agreeing to the notice is not.
/// Logs are filtered again on arrival. Everything is deleted after 180 days.
#[utoipa::path(post, path = "/reports", tag = "reports", request_body = CreateReportRequest, responses((status = 200, body = ReportCreated), (status = "4XX", body = ErrorBody)), security((), ("token" = [])))]
async fn create_report(
    State(s): State<AppState>,
    auth: Option<Auth>,
    ip: ClientIp,
    Body(req): Body<CreateReportRequest>,
) -> ApiResult<Json<ReportCreated>> {
    Ok(Json(reports::create(&s, auth.as_ref(), ip, req).await?))
}

/// Reports sent while signed in.
#[utoipa::path(get, path = "/reports", tag = "reports", params(Paging), responses((status = 200, body = Page<ReportSummary>), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn my_reports(
    State(s): State<AppState>,
    auth: Auth,
    Query(paging): Query<Paging>,
) -> ApiResult<Json<Page<ReportSummary>>> {
    Ok(Json(reports::list_mine(&s, &auth, paging).await?))
}

/// One of the caller's reports, with everything that was sent.
#[utoipa::path(get, path = "/reports/{id}", tag = "reports", params(("id" = Uuid, Path)), responses((status = 200, body = ReportDetail), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn my_report(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<ReportDetail>> {
    Ok(Json(reports::get_mine(&s, &auth, id).await?))
}

/// Deletes one of the caller's reports and its logs.
#[utoipa::path(delete, path = "/reports/{id}", tag = "reports", params(("id" = Uuid, Path)), responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn delete_report(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    reports::delete_mine(&s, &auth, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Deletes a report with the code shown when it was sent.
#[utoipa::path(post, path = "/reports/{id}/delete", tag = "reports", params(("id" = Uuid, Path)), request_body = DeleteReportRequest, responses((status = 204), (status = "4XX", body = ErrorBody)))]
async fn delete_report_with_code(
    State(s): State<AppState>,
    ip: ClientIp,
    Path(id): Path<Uuid>,
    Body(req): Body<DeleteReportRequest>,
) -> ApiResult<StatusCode> {
    reports::delete_with_code(&s, ip, id, &req.deletion_code).await?;
    Ok(StatusCode::NO_CONTENT)
}

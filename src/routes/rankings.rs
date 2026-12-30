use crate::errors::ApiResult;
use crate::middleware::auth::Auth;
use crate::middleware::body::{Body, Paging, Path, Query};
use crate::services::rankings;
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
        .routes(routes!(list_boards))
        .routes(routes!(show_board))
        .routes(routes!(friends_board))
        .routes(routes!(submit_results))
        .routes(routes!(my_records, forget_results))
        .routes(routes!(my_history))
        .routes(routes!(player_records))
        .routes(routes!(list_results))
        .routes(routes!(review_result))
}

#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct Window {
    /// First position to return.
    #[serde(default = "first")]
    #[param(default = 1, minimum = 1)]
    start: u64,
    #[serde(default = "ten")]
    #[param(default = 10, minimum = 1, maximum = 100)]
    count: u64,
}
fn first() -> u64 {
    1
}
fn ten() -> u64 {
    10
}

#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct ResultQuery {
    /// `held` when absent.
    #[param(inline)]
    status: Option<ResultStatus>,
}

/// Every board and how many players are on it.
#[utoipa::path(get, path = "/rankings/{game}", tag = "rankings", params(("game" = String, Path)), responses((status = 200, body = Vec<BoardInfo>), (status = "4XX", body = ErrorBody)))]
async fn list_boards(
    State(s): State<AppState>,
    Path(game): Path<String>,
) -> ApiResult<Json<Vec<BoardInfo>>> {
    Ok(Json(rankings::boards(&s, &game).await?))
}

/// Part of one board. With a session, also the player's own entry. Board 116 is the total.
#[utoipa::path(get, path = "/rankings/{game}/boards/{board}", tag = "rankings", params(("game" = String, Path), ("board" = u16, Path), Window), responses((status = 200, body = Ranking), (status = "4XX", body = ErrorBody)), security((), ("token" = [])))]
async fn show_board(
    State(s): State<AppState>,
    auth: Option<Auth>,
    Path((game, board)): Path<(String, u16)>,
    Query(w): Query<Window>,
) -> ApiResult<Json<Ranking>> {
    Ok(Json(
        rankings::board(&s, auth.as_ref(), &game, board, w.start, w.count).await?,
    ))
}

/// The player and their friends on one board. `position` and `rank` are those of the whole board;
/// `players` counts only the entries here.
#[utoipa::path(get, path = "/rankings/{game}/boards/{board}/friends", tag = "rankings", params(("game" = String, Path), ("board" = u16, Path)), responses((status = 200, body = Ranking), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn friends_board(
    State(s): State<AppState>,
    auth: Auth,
    Path((game, board)): Path<(String, u16)>,
) -> ApiResult<Json<Ranking>> {
    Ok(Json(
        rankings::friends_board(&s, &auth, &game, board).await?,
    ))
}

/// Registers 1 to 20 results. Each has its own outcome, and repeating a request is safe.
#[utoipa::path(post, path = "/rankings/{game}/results", tag = "rankings", params(("game" = String, Path)), request_body = SubmitResultsRequest, responses((status = 200, body = SubmitResultsResponse), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn submit_results(
    State(s): State<AppState>,
    auth: Auth,
    Path(game): Path<String>,
    Body(req): Body<SubmitResultsRequest>,
) -> ApiResult<Json<SubmitResultsResponse>> {
    Ok(Json(rankings::submit(&s, &auth, &game, req).await?))
}

/// The player's best results and their positions.
#[utoipa::path(get, path = "/rankings/{game}/mine", tag = "rankings", params(("game" = String, Path)), responses((status = 200, body = PlayerRankings), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn my_records(
    State(s): State<AppState>,
    auth: Auth,
    Path(game): Path<String>,
) -> ApiResult<Json<PlayerRankings>> {
    Ok(Json(rankings::mine(&s, &auth, &game).await?))
}

/// Deletes every result of the player and leaves the boards.
#[utoipa::path(delete, path = "/rankings/{game}/mine", tag = "rankings", params(("game" = String, Path)), responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn forget_results(
    State(s): State<AppState>,
    auth: Auth,
    Path(game): Path<String>,
) -> ApiResult<StatusCode> {
    rankings::forget(&s, &auth, &game).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Every result the player sent, newest first.
#[utoipa::path(get, path = "/rankings/{game}/mine/history", tag = "rankings", params(("game" = String, Path), Paging), responses((status = 200, body = Page<ResultRecord>), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn my_history(
    State(s): State<AppState>,
    auth: Auth,
    Path(game): Path<String>,
    Query(paging): Query<Paging>,
) -> ApiResult<Json<Page<ResultRecord>>> {
    Ok(Json(rankings::history(&s, &auth, &game, paging).await?))
}

/// Another player's records. 404 when the profile does not show progress.
#[utoipa::path(get, path = "/rankings/{game}/players/{username}", tag = "rankings", params(("game" = String, Path), ("username" = String, Path)), responses((status = 200, body = PlayerRankings), (status = "4XX", body = ErrorBody)))]
async fn player_records(
    State(s): State<AppState>,
    Path((game, username)): Path<(String, String)>,
) -> ApiResult<Json<PlayerRankings>> {
    Ok(Json(rankings::player(&s, &game, &username).await?))
}

/// Results by status, the held ones first of all. Moderator.
#[utoipa::path(get, path = "/admin/results", tag = "admin", params(Paging, ResultQuery), responses((status = 200, body = Page<AdminResult>), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn list_results(
    State(s): State<AppState>,
    auth: Auth,
    Query(paging): Query<Paging>,
    Query(q): Query<ResultQuery>,
) -> ApiResult<Json<Page<AdminResult>>> {
    auth.require(Role::Moderator)?;
    Ok(Json(rankings::admin_list(&s, q.status, paging).await?))
}

/// Ranks a held result, or takes a result off the boards. Moderator.
#[utoipa::path(post, path = "/admin/results/{user}/{id}", tag = "admin", params(("user" = Uuid, Path), ("id" = Uuid, Path)), request_body = ReviewResultRequest, responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn review_result(
    State(s): State<AppState>,
    auth: Auth,
    Path((user, id)): Path<(Uuid, Uuid)>,
    Body(req): Body<ReviewResultRequest>,
) -> ApiResult<StatusCode> {
    auth.require(Role::Moderator)?;
    rankings::review(&s, &auth, user, id, req).await?;
    Ok(StatusCode::NO_CONTENT)
}

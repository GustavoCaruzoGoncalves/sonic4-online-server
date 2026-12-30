use crate::errors::{ApiError, ApiResult};
use crate::middleware::auth::Auth;
use crate::middleware::body::{Body, Paging, Path, Query};
use crate::services::{achievements, games, saves};
use crate::state::AppState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use sonic4_online_contracts::api::*;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

#[derive(Debug, Clone, Copy, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct Slot {
    /// Which of the games in progress. Launchers that know only one do not send it.
    #[serde(default)]
    #[param(minimum = 0, maximum = 4)]
    slot: Option<u8>,
}

impl Slot {
    fn get(self) -> ApiResult<u8> {
        Some(self.slot.unwrap_or(0))
            .filter(|s| *s < SAVE_SLOTS)
            .ok_or_else(|| ApiError::field("slot", format!("0 to {}", SAVE_SLOTS - 1)))
    }
}

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(game_info))
        .routes(routes!(game_stats))
        .routes(routes!(save_head, delete_saves))
        .routes(routes!(save_slots))
        .routes(routes!(save_versions, upload_save))
        .routes(routes!(download_save))
        .routes(routes!(restore_save))
        .routes(routes!(list_achievements))
        .routes(routes!(sync_achievements))
}

/// The game and its available versions.
#[utoipa::path(get, path = "/game/{game}", tag = "game", params(("game" = String, Path)), responses((status = 200, body = GameInfo), (status = "4XX", body = ErrorBody)))]
async fn game_info(
    State(s): State<AppState>,
    Path(game): Path<String>,
) -> ApiResult<Json<GameInfo>> {
    Ok(Json(games::info(&s, &game).await?))
}

/// Statistics of all the synced games together.
#[utoipa::path(get, path = "/game/{game}/stats", tag = "game", params(("game" = String, Path)), responses((status = 200, body = GameStats), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn game_stats(
    State(s): State<AppState>,
    auth: Auth,
    Path(game): Path<String>,
) -> ApiResult<Json<GameStats>> {
    Ok(Json(achievements::stats(&s, &auth, &game).await?))
}

/// The newest revision, without its content. `head` is null before the first upload.
#[utoipa::path(get, path = "/saves/{game}", tag = "game", params(("game" = String, Path), Slot), responses((status = 200, body = SaveHead), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn save_head(
    State(s): State<AppState>,
    auth: Auth,
    Path(game): Path<String>,
    Query(slot): Query<Slot>,
) -> ApiResult<Json<SaveHead>> {
    Ok(Json(saves::get_head(&s, &auth, &game, slot.get()?).await?))
}

/// The games in progress, each with its newest revision.
#[utoipa::path(get, path = "/saves/{game}/slots", tag = "game", params(("game" = String, Path)), responses((status = 200, body = SaveSlots), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn save_slots(
    State(s): State<AppState>,
    auth: Auth,
    Path(game): Path<String>,
) -> ApiResult<Json<SaveSlots>> {
    Ok(Json(saves::slots(&s, &auth, &game).await?))
}

/// Deletes every synced revision, of one slot or of all. Saves on devices are not touched.
#[utoipa::path(delete, path = "/saves/{game}", tag = "game", params(("game" = String, Path), Slot), responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn delete_saves(
    State(s): State<AppState>,
    auth: Auth,
    Path(game): Path<String>,
    Query(slot): Query<Slot>,
) -> ApiResult<StatusCode> {
    slot.get()?;
    saves::delete(&s, &auth, &game, slot.slot).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Revision history, newest first. The last 50 are kept.
#[utoipa::path(get, path = "/saves/{game}/versions", tag = "game", params(("game" = String, Path), Paging, Slot), responses((status = 200, body = Page<SaveVersion>), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn save_versions(
    State(s): State<AppState>,
    auth: Auth,
    Path(game): Path<String>,
    Query(slot): Query<Slot>,
    Query(paging): Query<Paging>,
) -> ApiResult<Json<Page<SaveVersion>>> {
    Ok(Json(
        saves::list(&s, &auth, &game, slot.get()?, paging).await?,
    ))
}

/// Uploads progress made from `base_revision`.
/// Sending the content of the newest revision again succeeds and changes nothing.
#[utoipa::path(post, path = "/saves/{game}/versions", tag = "game", params(("game" = String, Path), Slot), request_body = UploadSaveRequest, responses((status = 200, body = SaveVersion), (status = 409, body = SaveConflict, description = "The account has newer progress"), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn upload_save(
    State(s): State<AppState>,
    auth: Auth,
    Path(game): Path<String>,
    Query(slot): Query<Slot>,
    Body(req): Body<UploadSaveRequest>,
) -> ApiResult<Json<SaveVersion>> {
    Ok(Json(
        saves::upload(&s, &auth, &game, slot.get()?, req).await?,
    ))
}

/// A revision with its files.
#[utoipa::path(get, path = "/saves/{game}/versions/{revision}", tag = "game", params(("game" = String, Path), ("revision" = i64, Path), Slot), responses((status = 200, body = SaveContent), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn download_save(
    State(s): State<AppState>,
    auth: Auth,
    Path((game, revision)): Path<(String, i64)>,
    Query(slot): Query<Slot>,
) -> ApiResult<Json<SaveContent>> {
    Ok(Json(
        saves::download(&s, &auth, &game, slot.get()?, revision).await?,
    ))
}

/// Makes an old revision the newest one again.
#[utoipa::path(post, path = "/saves/{game}/versions/{revision}/restore", tag = "game", params(("game" = String, Path), ("revision" = i64, Path), Slot), request_body = RestoreSaveRequest, responses((status = 200, body = SaveVersion), (status = 409, body = SaveConflict, description = "The account has newer progress"), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn restore_save(
    State(s): State<AppState>,
    auth: Auth,
    Path((game, revision)): Path<(String, i64)>,
    Query(slot): Query<Slot>,
    Body(req): Body<RestoreSaveRequest>,
) -> ApiResult<Json<SaveVersion>> {
    Ok(Json(
        saves::restore(&s, &auth, &game, slot.get()?, revision, req.base_revision).await?,
    ))
}

/// Every achievement with its state and, when the save shows it, progress.
#[utoipa::path(get, path = "/achievements/{game}", tag = "game", params(("game" = String, Path)), responses((status = 200, body = AchievementList), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn list_achievements(
    State(s): State<AppState>,
    auth: Auth,
    Path(game): Path<String>,
) -> ApiResult<Json<AchievementList>> {
    Ok(Json(achievements::list(&s, &auth, &game).await?))
}

/// Adds the unlocks this device knows of. Existing dates are kept.
#[utoipa::path(post, path = "/achievements/{game}/sync", tag = "game", params(("game" = String, Path)), request_body = SyncAchievementsRequest, responses((status = 200, body = AchievementList), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn sync_achievements(
    State(s): State<AppState>,
    auth: Auth,
    Path(game): Path<String>,
    Body(req): Body<SyncAchievementsRequest>,
) -> ApiResult<Json<AchievementList>> {
    Ok(Json(achievements::sync(&s, &auth, &game, req).await?))
}

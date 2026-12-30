use crate::errors::ApiResult;
use crate::middleware::auth::Auth;
use crate::middleware::body::{Body, Path};
use crate::services::friends;
use crate::state::AppState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use sonic4_online_contracts::api::*;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_friends))
        .routes(routes!(send_request))
        .routes(routes!(accept_request))
        .routes(routes!(dismiss_request))
        .routes(routes!(save_friend_settings))
        .routes(routes!(block_player, unblock_player))
        .routes(routes!(remove_friend))
        .routes(routes!(update_presence))
}

/// Friends and what they are doing, open requests, blocked players and the player's settings.
#[utoipa::path(get, path = "/friends", tag = "friends", responses((status = 200, body = FriendList), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn list_friends(State(s): State<AppState>, auth: Auth) -> ApiResult<Json<FriendList>> {
    Ok(Json(friends::list(&s, &auth).await?))
}

/// Asks a player to be a friend. If that player had already asked, both are friends at once.
#[utoipa::path(post, path = "/friends/requests", tag = "friends", request_body = FriendRequest, responses((status = 200, body = FriendRequestAnswer), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn send_request(
    State(s): State<AppState>,
    auth: Auth,
    Body(req): Body<FriendRequest>,
) -> ApiResult<Json<FriendRequestAnswer>> {
    Ok(Json(friends::request(&s, &auth, req).await?))
}

/// Accepts the request of this player.
#[utoipa::path(post, path = "/friends/requests/{username}/accept", tag = "friends", params(("username" = String, Path)), responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn accept_request(
    State(s): State<AppState>,
    auth: Auth,
    Path(username): Path<String>,
) -> ApiResult<StatusCode> {
    friends::accept(&s, &auth, &username).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Declines the request of this player, or takes back the one sent to them.
#[utoipa::path(delete, path = "/friends/requests/{username}", tag = "friends", params(("username" = String, Path)), responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn dismiss_request(
    State(s): State<AppState>,
    auth: Auth,
    Path(username): Path<String>,
) -> ApiResult<StatusCode> {
    friends::dismiss(&s, &auth, &username).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Ends a friendship. The other player is not told.
#[utoipa::path(delete, path = "/friends/by-name/{username}", tag = "friends", params(("username" = String, Path)), responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn remove_friend(
    State(s): State<AppState>,
    auth: Auth,
    Path(username): Path<String>,
) -> ApiResult<StatusCode> {
    friends::remove(&s, &auth, &username).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Blocks a player: no friendship, no requests in either direction.
#[utoipa::path(put, path = "/friends/blocks/{username}", tag = "friends", params(("username" = String, Path)), responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn block_player(
    State(s): State<AppState>,
    auth: Auth,
    Path(username): Path<String>,
) -> ApiResult<StatusCode> {
    friends::block(&s, &auth, &username).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Lifts a block. An earlier friendship does not come back.
#[utoipa::path(delete, path = "/friends/blocks/{username}", tag = "friends", params(("username" = String, Path)), responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn unblock_player(
    State(s): State<AppState>,
    auth: Auth,
    Path(username): Path<String>,
) -> ApiResult<StatusCode> {
    friends::unblock(&s, &auth, &username).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// What friends may see, and whether others may ask to be one.
#[utoipa::path(put, path = "/friends/settings", tag = "friends", request_body = FriendSettings, responses((status = 200, body = FriendSettings), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn save_friend_settings(
    State(s): State<AppState>,
    auth: Auth,
    Body(req): Body<FriendSettings>,
) -> ApiResult<Json<FriendSettings>> {
    Ok(Json(friends::put_settings(&s, &auth, req).await?))
}

/// What the player is doing now. Repeat it at least every two minutes while it lasts.
#[utoipa::path(put, path = "/presence", tag = "friends", request_body = PresenceUpdate, responses((status = 200, body = PresenceAnswer), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn update_presence(
    State(s): State<AppState>,
    auth: Auth,
    Body(req): Body<PresenceUpdate>,
) -> ApiResult<Json<PresenceAnswer>> {
    Ok(Json(friends::presence(&s, &auth, req).await?))
}

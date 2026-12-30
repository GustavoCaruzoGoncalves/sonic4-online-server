use crate::errors::ApiResult;
use crate::middleware::auth::Auth;
use crate::middleware::body::{Body, Paging, Path, Query};
use crate::services::reviews::ReviewFilter;
use crate::services::{comments, reviews};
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
        .routes(routes!(list_reviews))
        .routes(routes!(review_stats))
        .routes(routes!(my_review, put_review, delete_review))
        .routes(routes!(list_comments, create_comment))
        .routes(routes!(list_replies))
        .routes(routes!(edit_comment, delete_comment))
        .routes(routes!(react, unreact))
        .routes(routes!(flag_comment))
}

#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct ReviewQuery {
    #[param(inline)]
    sort: Option<ReviewSort>,
    /// Only this number of stars.
    stars: Option<i16>,
    #[serde(default)]
    with_comment: bool,
}

#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct CommentQuery {
    #[param(inline)]
    sort: Option<CommentSort>,
}

/// Published reviews.
#[utoipa::path(get, path = "/reviews/{game}", tag = "community", params(("game" = String, Path), Paging, ReviewQuery), responses((status = 200, body = Page<Review>), (status = "4XX", body = ErrorBody)), security((), ("token" = [])))]
async fn list_reviews(
    State(s): State<AppState>,
    auth: Option<Auth>,
    Path(game): Path<String>,
    Query(paging): Query<Paging>,
    Query(q): Query<ReviewQuery>,
) -> ApiResult<Json<Page<Review>>> {
    Ok(Json(
        reviews::list(
            &s,
            auth.as_ref(),
            &game,
            ReviewFilter {
                sort: q.sort.unwrap_or(ReviewSort::Relevant),
                stars: q.stars,
                with_comment: q.with_comment,
            },
            paging,
        )
        .await?,
    ))
}

/// Average and distribution, computed from published reviews.
#[utoipa::path(get, path = "/reviews/{game}/stats", tag = "community", params(("game" = String, Path)), responses((status = 200, body = ReviewStats), (status = "4XX", body = ErrorBody)))]
async fn review_stats(
    State(s): State<AppState>,
    Path(game): Path<String>,
) -> ApiResult<Json<ReviewStats>> {
    Ok(Json(reviews::stats(&s, &game).await?))
}

/// The caller's review.
#[utoipa::path(get, path = "/reviews/{game}/mine", tag = "community", params(("game" = String, Path)), responses((status = 200, body = Review), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn my_review(
    State(s): State<AppState>,
    auth: Auth,
    Path(game): Path<String>,
) -> ApiResult<Json<Review>> {
    Ok(Json(reviews::mine(&s, &auth, &game).await?))
}

/// Creates or replaces the caller's review. Needs a confirmed e-mail.
#[utoipa::path(put, path = "/reviews/{game}/mine", tag = "community", params(("game" = String, Path)), request_body = PutReviewRequest, responses((status = 200, body = Review), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn put_review(
    State(s): State<AppState>,
    auth: Auth,
    Path(game): Path<String>,
    Body(req): Body<PutReviewRequest>,
) -> ApiResult<Json<Review>> {
    Ok(Json(reviews::put(&s, &auth, &game, req).await?))
}

/// Deletes the caller's review.
#[utoipa::path(delete, path = "/reviews/{game}/mine", tag = "community", params(("game" = String, Path)), responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn delete_review(
    State(s): State<AppState>,
    auth: Auth,
    Path(game): Path<String>,
) -> ApiResult<StatusCode> {
    reviews::delete(&s, &auth, &game).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Top-level comments.
#[utoipa::path(get, path = "/comments/{game}", tag = "community", params(("game" = String, Path), Paging, CommentQuery), responses((status = 200, body = Page<Comment>), (status = "4XX", body = ErrorBody)), security((), ("token" = [])))]
async fn list_comments(
    State(s): State<AppState>,
    auth: Option<Auth>,
    Path(game): Path<String>,
    Query(paging): Query<Paging>,
    Query(q): Query<CommentQuery>,
) -> ApiResult<Json<Page<Comment>>> {
    Ok(Json(
        comments::list(
            &s,
            auth.as_ref(),
            &game,
            None,
            q.sort.unwrap_or(CommentSort::Newest),
            paging,
        )
        .await?,
    ))
}

/// Publishes a comment or a reply. Comments with links wait for a moderator.
#[utoipa::path(post, path = "/comments/{game}", tag = "community", params(("game" = String, Path)), request_body = CreateCommentRequest, responses((status = 200, body = Comment), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn create_comment(
    State(s): State<AppState>,
    auth: Auth,
    Path(game): Path<String>,
    Body(req): Body<CreateCommentRequest>,
) -> ApiResult<Json<Comment>> {
    Ok(Json(comments::create(&s, &auth, &game, req).await?))
}

/// Replies, oldest first.
#[utoipa::path(get, path = "/comments/{game}/{id}/replies", tag = "community", params(("game" = String, Path), ("id" = Uuid, Path), Paging), responses((status = 200, body = Page<Comment>), (status = "4XX", body = ErrorBody)), security((), ("token" = [])))]
async fn list_replies(
    State(s): State<AppState>,
    auth: Option<Auth>,
    Path((game, id)): Path<(String, Uuid)>,
    Query(paging): Query<Paging>,
) -> ApiResult<Json<Page<Comment>>> {
    Ok(Json(
        comments::list(
            &s,
            auth.as_ref(),
            &game,
            Some(id),
            CommentSort::Oldest,
            paging,
        )
        .await?,
    ))
}

/// Edits the caller's comment.
#[utoipa::path(patch, path = "/comments/by-id/{id}", tag = "community", params(("id" = Uuid, Path)), request_body = EditCommentRequest, responses((status = 200, body = Comment), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn edit_comment(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Body(req): Body<EditCommentRequest>,
) -> ApiResult<Json<Comment>> {
    Ok(Json(comments::edit(&s, &auth, id, &req.body).await?))
}

/// Removes the caller's comment from view.
#[utoipa::path(delete, path = "/comments/by-id/{id}", tag = "community", params(("id" = Uuid, Path)), responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn delete_comment(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    comments::delete(&s, &auth, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Likes or dislikes a comment, replacing any earlier reaction.
#[utoipa::path(put, path = "/comments/by-id/{id}/reaction", tag = "community", params(("id" = Uuid, Path)), request_body = ReactRequest, responses((status = 200, body = Comment), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn react(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Body(req): Body<ReactRequest>,
) -> ApiResult<Json<Comment>> {
    Ok(Json(comments::react(&s, &auth, id, Some(req.kind)).await?))
}

/// Removes the reaction.
#[utoipa::path(delete, path = "/comments/by-id/{id}/reaction", tag = "community", params(("id" = Uuid, Path)), responses((status = 200, body = Comment), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn unreact(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Comment>> {
    Ok(Json(comments::react(&s, &auth, id, None).await?))
}

/// Reports a comment to the moderators.
#[utoipa::path(post, path = "/comments/by-id/{id}/flag", tag = "community", params(("id" = Uuid, Path)), request_body = FlagRequest, responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn flag_comment(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Body(req): Body<FlagRequest>,
) -> ApiResult<StatusCode> {
    comments::flag(&s, &auth, id, req).await?;
    Ok(StatusCode::NO_CONTENT)
}

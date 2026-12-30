use crate::entities::reviews;
use crate::errors::{ApiError, ApiResult};
use crate::middleware::auth::Auth;
use crate::middleware::body::Paging;
use crate::repositories::{community, users};
use crate::security::content::{self, Verdict};
use crate::security::limiter;
use crate::services::games;
use crate::state::AppState;
use chrono::Utc;
use sea_orm::sea_query::OnConflict;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, Set};
use sonic4_online_contracts::api::*;
use uuid::Uuid;

fn dto(r: reviews::Model, author: Option<Author>, viewer: Option<Uuid>) -> Review {
    Review {
        id: r.id,
        // Reviews are deleted with their account, so an author is always found.
        author: author.unwrap_or(Author {
            username: String::new(),
            display_name: String::new(),
        }),
        stars: r.stars,
        comment: r.comment,
        status: ContentStatus::parse(&r.status).unwrap_or(ContentStatus::Hidden),
        created_at: r.created_at.to_utc(),
        updated_at: r.updated_at.to_utc(),
        mine: viewer == Some(r.user_id),
    }
}

async fn own(state: &AppState, auth: &Auth, game: Uuid) -> ApiResult<Option<reviews::Model>> {
    Ok(reviews::Entity::find()
        .filter(reviews::Column::UserId.eq(auth.user_id))
        .filter(reviews::Column::GameId.eq(game))
        .one(&state.db)
        .await?)
}

pub async fn mine(state: &AppState, auth: &Auth, slug: &str) -> ApiResult<Review> {
    let game = games::by_slug(&state.db, slug).await?;
    let review = own(state, auth, game.id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let author = users::authors(&state.db, [auth.user_id])
        .await?
        .remove(&auth.user_id);
    Ok(dto(review, author, Some(auth.user_id)))
}

pub async fn put(
    state: &AppState,
    auth: &Auth,
    slug: &str,
    req: PutReviewRequest,
) -> ApiResult<Review> {
    auth.require_verified()?;
    if !(1..=5).contains(&req.stars) {
        return Err(ApiError::field("stars", "choose 1 to 5 stars"));
    }
    let comment = req
        .comment
        .map(|c| content::clean(&c))
        .filter(|c| !c.is_empty());
    let mut status = ContentStatus::Published;
    if let Some(text) = &comment {
        if text.chars().count() > 2000 {
            return Err(ApiError::field("comment", "use at most 2000 characters"));
        }
        if content::check("comment", text)? == Verdict::Review {
            status = ContentStatus::InReview;
        }
    }
    state.limit(limiter::REVIEW, auth.user_id)?;
    let game = games::by_slug(&state.db, slug).await?;
    if let Some(old) = own(state, auth, game.id).await? {
        refuse_if_moderated(&old)?;
    }
    use reviews::Column;
    reviews::Entity::insert(reviews::ActiveModel {
        id: Set(Uuid::new_v4()),
        user_id: Set(auth.user_id),
        game_id: Set(game.id),
        stars: Set(req.stars),
        comment: Set(comment),
        status: Set(status.as_str().into()),
        updated_at: Set(Utc::now().into()),
        ..Default::default()
    })
    .on_conflict(
        OnConflict::columns([Column::UserId, Column::GameId])
            .update_columns([
                Column::Stars,
                Column::Comment,
                Column::Status,
                Column::UpdatedAt,
            ])
            .to_owned(),
    )
    .exec_without_returning(&state.db)
    .await?;
    mine(state, auth, slug).await
}

/// Otherwise editing, or deleting and writing again, would undo a moderator's decision.
fn refuse_if_moderated(r: &reviews::Model) -> ApiResult<()> {
    let hidden = [
        ContentStatus::Hidden.as_str(),
        ContentStatus::Removed.as_str(),
    ]
    .contains(&r.status.as_str());
    if hidden {
        Err(ApiError::forbidden(
            "moderated",
            "a moderator hid this review; it can no longer be changed",
        ))
    } else {
        Ok(())
    }
}

pub async fn delete(state: &AppState, auth: &Auth, slug: &str) -> ApiResult<()> {
    let game = games::by_slug(&state.db, slug).await?;
    let review = own(state, auth, game.id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    refuse_if_moderated(&review)?;
    reviews::Entity::delete_by_id(review.id)
        .exec(&state.db)
        .await?;
    Ok(())
}

pub struct ReviewFilter {
    pub sort: ReviewSort,
    pub stars: Option<i16>,
    pub with_comment: bool,
}

pub async fn list(
    state: &AppState,
    viewer: Option<&Auth>,
    slug: &str,
    filter: ReviewFilter,
    paging: Paging,
) -> ApiResult<Page<Review>> {
    let game = games::by_slug(&state.db, slug).await?;
    let (rows, total) = community::reviews(&state.db, game.id, &filter, paging).await?;
    let authors = users::authors(&state.db, rows.iter().map(|r| r.user_id)).await?;
    let viewer = viewer.map(|a| a.user_id);
    let items = rows
        .into_iter()
        .map(|r| {
            let author = authors.get(&r.user_id).cloned();
            dto(r, author, viewer)
        })
        .collect();
    Ok(paging.wrap(items, total))
}

pub async fn stats(state: &AppState, slug: &str) -> ApiResult<ReviewStats> {
    let game = games::by_slug(&state.db, slug).await?;
    let distribution = community::star_counts(&state.db, game.id).await?;
    let total: u64 = distribution.iter().sum();
    let points: u64 = distribution
        .iter()
        .zip(1..)
        .map(|(n, stars)| n * stars)
        .sum();
    Ok(ReviewStats {
        average: (total > 0).then(|| (points as f64 / total as f64 * 100.0).round() / 100.0),
        total,
        distribution,
    })
}

use crate::entities::{comment_flags, comment_reactions, comments, games};
use crate::errors::{ApiError, ApiResult};
use crate::middleware::auth::Auth;
use crate::middleware::body::Paging;
use crate::repositories::community::{self, Counts};
use crate::repositories::users;
use crate::security::content::{self, Verdict};
use crate::security::limiter;
use crate::services::news;
use crate::state::AppState;
use chrono::{Duration, Utc};
use sea_orm::sea_query::OnConflict;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, Set};
use sonic4_online_contracts::api::*;
use uuid::Uuid;

/// Independent flags that send a comment back to the moderators.
const FLAGS_TO_REVIEW: u64 = 3;

fn status(c: &comments::Model) -> ContentStatus {
    ContentStatus::parse(&c.status).unwrap_or(ContentStatus::Hidden)
}

fn dto(
    c: comments::Model,
    author: Option<Author>,
    counts: Counts,
    viewer: Option<Uuid>,
) -> Comment {
    let status = status(&c);
    let mine = viewer.is_some() && viewer == c.user_id;
    let readable =
        status == ContentStatus::Published || (mine && status == ContentStatus::InReview);
    Comment {
        id: c.id,
        parent_id: c.parent_id,
        author: author.filter(|_| readable),
        body: readable.then_some(c.body),
        status,
        created_at: c.created_at.to_utc(),
        edited_at: c.edited_at.map(|t| t.to_utc()),
        likes: counts.likes,
        dislikes: counts.dislikes,
        replies: counts.replies,
        my_reaction: counts.mine,
        mine,
    }
}

async fn present(
    state: &AppState,
    rows: Vec<comments::Model>,
    viewer: Option<Uuid>,
) -> ApiResult<Vec<Comment>> {
    let authors = users::authors(&state.db, rows.iter().filter_map(|c| c.user_id)).await?;
    let ids: Vec<Uuid> = rows.iter().map(|c| c.id).collect();
    let counts = community::counts(&state.db, &ids, viewer).await?;
    Ok(rows
        .into_iter()
        .map(|c| {
            let author = c.user_id.and_then(|id| authors.get(&id).cloned());
            let n = counts.get(&c.id).copied().unwrap_or_default();
            dto(c, author, n, viewer)
        })
        .collect())
}

pub async fn list(
    state: &AppState,
    viewer: Option<&Auth>,
    slug: &str,
    parent: Option<Uuid>,
    sort: CommentSort,
    paging: Paging,
) -> ApiResult<Page<Comment>> {
    let game = crate::services::games::by_slug(&state.db, slug).await?;
    let viewer = viewer.map(|a| a.user_id);
    let (rows, total) =
        community::comments(&state.db, game.id, parent, viewer, sort, paging).await?;
    Ok(paging.wrap(present(state, rows, viewer).await?, total))
}

fn check_body(body: &str) -> ApiResult<(String, Verdict)> {
    let body = content::clean(body);
    if !(1..=2000).contains(&body.chars().count()) {
        return Err(ApiError::field("body", "write 1 to 2000 characters"));
    }
    let verdict = content::check("body", &body)?;
    Ok((body, verdict))
}

fn status_for(verdict: Verdict) -> ContentStatus {
    match verdict {
        Verdict::Publish => ContentStatus::Published,
        Verdict::Review => ContentStatus::InReview,
    }
}

async fn one(state: &AppState, auth: &Auth, row: comments::Model) -> ApiResult<Comment> {
    present(state, vec![row], Some(auth.user_id))
        .await?
        .pop()
        .ok_or_else(ApiError::not_found)
}

pub async fn create(
    state: &AppState,
    auth: &Auth,
    slug: &str,
    req: CreateCommentRequest,
) -> ApiResult<Comment> {
    auth.require_verified()?;
    let (body, verdict) = check_body(&req.body)?;
    state.limit(limiter::COMMENT, auth.user_id)?;
    state.limit(limiter::COMMENT_DAY, auth.user_id)?;
    let game: games::Model = crate::services::games::by_slug(&state.db, slug).await?;
    let body_hash = content::fingerprint(&body);
    let repeated = comments::Entity::find()
        .filter(comments::Column::UserId.eq(auth.user_id))
        .filter(comments::Column::BodyHash.eq(body_hash.clone()))
        .filter(comments::Column::CreatedAt.gt(Utc::now() - Duration::hours(24)))
        .count(&state.db)
        .await?;
    if repeated > 0 {
        return Err(ApiError::conflict(
            "duplicate_comment",
            "you already posted this",
        ));
    }
    // Threads have one level: a reply to a reply joins the same thread.
    let mut answered = None;
    let parent_id = match req.parent_id {
        Some(id) => {
            let target = published(state, id).await?;
            if target.game_id != game.id {
                return Err(ApiError::not_found());
            }
            answered = target.user_id.filter(|u| *u != auth.user_id);
            Some(target.parent_id.unwrap_or(target.id))
        }
        None => None,
    };
    let status = status_for(verdict);
    let row = comments::ActiveModel {
        id: Set(Uuid::new_v4()),
        game_id: Set(game.id),
        parent_id: Set(parent_id),
        user_id: Set(Some(auth.user_id)),
        body: Set(body),
        body_hash: Set(body_hash),
        status: Set(status.as_str().into()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    if let (Some(user), ContentStatus::Published) = (answered, status) {
        let excerpt: String = row.body.chars().take(140).collect();
        news::notify(
            &state.db,
            user,
            news::Event::Reply {
                username: &auth.username,
                excerpt: &excerpt,
            },
        )
        .await?;
    }
    one(state, auth, row).await
}

async fn published(state: &AppState, id: Uuid) -> ApiResult<comments::Model> {
    comments::Entity::find_by_id(id)
        .filter(comments::Column::Status.eq(ContentStatus::Published.as_str()))
        .one(&state.db)
        .await?
        .ok_or_else(ApiError::not_found)
}

/// The caller's own comment, while they may still change it.
async fn own(state: &AppState, auth: &Auth, id: Uuid) -> ApiResult<comments::Model> {
    let row = comments::Entity::find_by_id(id)
        .one(&state.db)
        .await?
        .ok_or_else(ApiError::not_found)?;
    match status(&row) {
        ContentStatus::Published | ContentStatus::InReview if row.user_id == Some(auth.user_id) => {
            Ok(row)
        }
        ContentStatus::Published => Err(ApiError::forbidden(
            "not_owner",
            "this comment belongs to someone else",
        )),
        _ => Err(ApiError::not_found()),
    }
}

pub async fn edit(state: &AppState, auth: &Auth, id: Uuid, body: &str) -> ApiResult<Comment> {
    let (body, verdict) = check_body(body)?;
    state.limit(limiter::COMMENT, auth.user_id)?;
    let row = own(state, auth, id).await?;
    // Editing must not publish something that is waiting for a moderator.
    let new_status = if status(&row) == ContentStatus::InReview {
        ContentStatus::InReview
    } else {
        status_for(verdict)
    };
    let row = comments::ActiveModel {
        id: Set(row.id),
        body_hash: Set(content::fingerprint(&body)),
        body: Set(body),
        status: Set(new_status.as_str().into()),
        edited_at: Set(Some(Utc::now().into())),
        ..Default::default()
    }
    .update(&state.db)
    .await?;
    one(state, auth, row).await
}

/// Hides the comment from everyone. The text stays for moderators until the account is deleted.
pub async fn delete(state: &AppState, auth: &Auth, id: Uuid) -> ApiResult<()> {
    let row = own(state, auth, id).await?;
    comments::ActiveModel {
        id: Set(row.id),
        status: Set(ContentStatus::Removed.as_str().into()),
        ..Default::default()
    }
    .update(&state.db)
    .await?;
    Ok(())
}

/// One reaction per account: `None` removes it.
pub async fn react(
    state: &AppState,
    auth: &Auth,
    id: Uuid,
    kind: Option<ReactionKind>,
) -> ApiResult<Comment> {
    auth.require_verified()?;
    state.limit(limiter::REACTION, auth.user_id)?;
    let comment = published(state, id).await?;
    if comment.user_id == Some(auth.user_id) {
        return Err(ApiError::forbidden(
            "own_comment",
            "you cannot react to your own comment",
        ));
    }
    use comment_reactions::Column;
    match kind {
        Some(kind) => {
            comment_reactions::Entity::insert(comment_reactions::ActiveModel {
                comment_id: Set(id),
                user_id: Set(auth.user_id),
                kind: Set(kind.as_str().into()),
                ..Default::default()
            })
            .on_conflict(
                OnConflict::columns([Column::CommentId, Column::UserId])
                    .update_column(Column::Kind)
                    .to_owned(),
            )
            .exec_without_returning(&state.db)
            .await?;
        }
        None => {
            comment_reactions::Entity::delete_by_id((id, auth.user_id))
                .exec(&state.db)
                .await?;
        }
    }
    one(state, auth, comment).await
}

pub async fn flag(state: &AppState, auth: &Auth, id: Uuid, req: FlagRequest) -> ApiResult<()> {
    auth.require_verified()?;
    state.limit(limiter::FLAG, auth.user_id)?;
    let details = req
        .details
        .map(|d| content::clean(&d))
        .filter(|d| !d.is_empty());
    if details.as_ref().is_some_and(|d| d.chars().count() > 500) {
        return Err(ApiError::field("details", "use at most 500 characters"));
    }
    let comment = published(state, id).await?;
    if comment.user_id == Some(auth.user_id) {
        return Err(ApiError::forbidden(
            "own_comment",
            "you cannot report your own comment",
        ));
    }
    use comment_flags::Column;
    // A second flag from the same account changes nothing, and says so to nobody.
    comment_flags::Entity::insert(comment_flags::ActiveModel {
        comment_id: Set(id),
        user_id: Set(auth.user_id),
        reason: Set(req.reason.as_str().into()),
        details: Set(details),
        ..Default::default()
    })
    .on_conflict(
        OnConflict::columns([Column::CommentId, Column::UserId])
            .do_nothing()
            .to_owned(),
    )
    .exec_without_returning(&state.db)
    .await?;
    let open = comment_flags::Entity::find()
        .filter(Column::CommentId.eq(id))
        .filter(Column::ResolvedAt.is_null())
        .count(&state.db)
        .await?;
    if open >= FLAGS_TO_REVIEW {
        comments::ActiveModel {
            id: Set(id),
            status: Set(ContentStatus::InReview.as_str().into()),
            ..Default::default()
        }
        .update(&state.db)
        .await?;
    }
    Ok(())
}

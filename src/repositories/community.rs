//! Lists and counts for reviews and comments.

use crate::entities::{comment_reactions, comments, reviews};
use crate::middleware::body::Paging;
use crate::services::reviews::ReviewFilter;
use sea_orm::sea_query::{Expr, Query};
use sea_orm::{
    ColumnTrait, Condition, ConnectionTrait, DbErr, EntityTrait, ExprTrait, Order, PaginatorTrait,
    QueryFilter, QueryOrder, QuerySelect,
};
use sonic4_online_contracts::api::{CommentSort, ContentStatus, ReactionKind, ReviewSort};
use std::collections::HashMap;
use uuid::Uuid;

const PUBLISHED: &str = "published";

pub async fn reviews<C: ConnectionTrait>(
    db: &C,
    game: Uuid,
    filter: &ReviewFilter,
    paging: Paging,
) -> Result<(Vec<reviews::Model>, u64), DbErr> {
    use reviews::Column;
    let mut query = reviews::Entity::find()
        .filter(Column::GameId.eq(game))
        .filter(Column::Status.eq(PUBLISHED));
    if let Some(stars) = filter.stars {
        query = query.filter(Column::Stars.eq(stars));
    }
    if filter.with_comment {
        query = query.filter(Column::Comment.is_not_null());
    }
    let total = query.clone().count(db).await?;
    query = match filter.sort {
        // Written reviews first; a bare score helps nobody decide.
        ReviewSort::Relevant => query
            .order_by(Expr::col(Column::Comment).is_not_null(), Order::Desc)
            .order_by_desc(Column::UpdatedAt),
        ReviewSort::Newest => query.order_by_desc(Column::CreatedAt),
        ReviewSort::Oldest => query.order_by_asc(Column::CreatedAt),
        ReviewSort::Highest => query
            .order_by_desc(Column::Stars)
            .order_by_desc(Column::CreatedAt),
        ReviewSort::Lowest => query
            .order_by_asc(Column::Stars)
            .order_by_desc(Column::CreatedAt),
    };
    let rows = query
        .order_by_asc(Column::Id)
        .offset(paging.offset())
        .limit(paging.limit())
        .all(db)
        .await?;
    Ok((rows, total))
}

/// Published reviews per star, one star first.
pub async fn star_counts<C: ConnectionTrait>(db: &C, game: Uuid) -> Result<[u64; 5], DbErr> {
    use reviews::Column;
    let rows: Vec<(i16, i64)> = reviews::Entity::find()
        .select_only()
        .column(Column::Stars)
        .column_as(Column::Id.count(), "n")
        .filter(Column::GameId.eq(game))
        .filter(Column::Status.eq(PUBLISHED))
        .group_by(Column::Stars)
        .into_tuple()
        .all(db)
        .await?;
    let mut out = [0; 5];
    for (stars, n) in rows {
        if let Some(slot) = out.get_mut((stars - 1) as usize) {
            *slot = n as u64;
        }
    }
    Ok(out)
}

/// What a viewer may see: published comments, their own that await review, and the empty shell
/// of hidden or removed ones that still have published replies.
fn visible(viewer: Option<Uuid>) -> Condition {
    use comments::Column;
    let answered = Query::select()
        .column(Column::ParentId)
        .from(comments::Entity)
        .and_where(Expr::col(Column::ParentId).is_not_null())
        .and_where(Expr::col(Column::Status).eq(PUBLISHED))
        .to_owned();
    let mut any = Condition::any().add(Column::Status.eq(PUBLISHED)).add(
        Condition::all()
            .add(Column::Status.is_in([
                ContentStatus::Hidden.as_str(),
                ContentStatus::Removed.as_str(),
            ]))
            .add(Column::Id.in_subquery(answered)),
    );
    if let Some(user) = viewer {
        any = any.add(
            Condition::all()
                .add(Column::UserId.eq(user))
                .add(Column::Status.eq(ContentStatus::InReview.as_str())),
        );
    }
    any
}

pub async fn comments<C: ConnectionTrait>(
    db: &C,
    game: Uuid,
    parent: Option<Uuid>,
    viewer: Option<Uuid>,
    sort: CommentSort,
    paging: Paging,
) -> Result<(Vec<comments::Model>, u64), DbErr> {
    use comments::Column;
    let query = comments::Entity::find()
        .filter(Column::GameId.eq(game))
        .filter(visible(viewer));
    let query = match parent {
        Some(id) => query.filter(Column::ParentId.eq(id)),
        None => query.filter(Column::ParentId.is_null()),
    };
    let total = query.clone().count(db).await?;
    let query = match sort {
        CommentSort::Newest => query.order_by_desc(Column::CreatedAt),
        CommentSort::Oldest => query.order_by_asc(Column::CreatedAt),
        CommentSort::Top => {
            // A correlated count; the primary key of comment_reactions starts with comment_id.
            query
                .order_by(
                    Expr::cust(
                        "(SELECT count(*) FROM comment_reactions r WHERE r.comment_id = comments.id AND r.kind = 'like')",
                    ),
                    Order::Desc,
                )
                .order_by_desc(Column::CreatedAt)
        }
    };
    let rows = query
        .order_by_asc(Column::Id)
        .offset(paging.offset())
        .limit(paging.limit())
        .all(db)
        .await?;
    Ok((rows, total))
}

#[derive(Default, Clone, Copy)]
pub struct Counts {
    pub likes: u64,
    pub dislikes: u64,
    pub replies: u64,
    pub mine: Option<ReactionKind>,
}

pub async fn counts<C: ConnectionTrait>(
    db: &C,
    ids: &[Uuid],
    viewer: Option<Uuid>,
) -> Result<HashMap<Uuid, Counts>, DbErr> {
    let mut out: HashMap<Uuid, Counts> = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    use comment_reactions::Column as R;
    let reactions: Vec<(Uuid, String, i64)> = comment_reactions::Entity::find()
        .select_only()
        .column(R::CommentId)
        .column(R::Kind)
        .column_as(R::UserId.count(), "n")
        .filter(R::CommentId.is_in(ids.iter().copied()))
        .group_by(R::CommentId)
        .group_by(R::Kind)
        .into_tuple()
        .all(db)
        .await?;
    for (id, kind, n) in reactions {
        let c = out.entry(id).or_default();
        match ReactionKind::parse(&kind) {
            Some(ReactionKind::Like) => c.likes = n as u64,
            Some(ReactionKind::Dislike) => c.dislikes = n as u64,
            None => {}
        }
    }
    let replies: Vec<(Uuid, i64)> = comments::Entity::find()
        .select_only()
        .column(comments::Column::ParentId)
        .column_as(comments::Column::Id.count(), "n")
        .filter(comments::Column::ParentId.is_in(ids.iter().copied()))
        .filter(comments::Column::Status.eq(PUBLISHED))
        .group_by(comments::Column::ParentId)
        .into_tuple()
        .all(db)
        .await?;
    for (id, n) in replies {
        out.entry(id).or_default().replies = n as u64;
    }
    if let Some(user) = viewer {
        let mine = comment_reactions::Entity::find()
            .filter(R::UserId.eq(user))
            .filter(R::CommentId.is_in(ids.iter().copied()))
            .all(db)
            .await?;
        for r in mine {
            out.entry(r.comment_id).or_default().mine = ReactionKind::parse(&r.kind);
        }
    }
    Ok(out)
}

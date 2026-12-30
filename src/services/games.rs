use crate::entities::{game_versions, games};
use crate::errors::{ApiError, ApiResult};
use crate::state::AppState;
use sea_orm::{ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
use sonic4_online_contracts::api::{GameInfo, GameVersion, Platform};

pub async fn by_slug<C: ConnectionTrait>(db: &C, slug: &str) -> ApiResult<games::Model> {
    games::Entity::find()
        .filter(games::Column::Slug.eq(slug))
        .one(db)
        .await?
        .ok_or_else(ApiError::not_found)
}

pub fn version(v: game_versions::Model) -> GameVersion {
    GameVersion {
        platform: Platform::parse(&v.platform).unwrap_or(Platform::Linux),
        version: v.version,
        notes: v.notes,
        released_at: v.released_at.to_utc(),
        available: v.available,
    }
}

pub async fn info(state: &AppState, slug: &str) -> ApiResult<GameInfo> {
    let game = by_slug(&state.db, slug).await?;
    let versions = game_versions::Entity::find()
        .filter(game_versions::Column::GameId.eq(game.id))
        .filter(game_versions::Column::Available.eq(true))
        .order_by_desc(game_versions::Column::ReleasedAt)
        .limit(50)
        .all(&state.db)
        .await?;
    Ok(GameInfo {
        slug: game.slug,
        title: game.title,
        versions: versions.into_iter().map(version).collect(),
    })
}

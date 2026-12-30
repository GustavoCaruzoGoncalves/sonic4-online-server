//! Achievements linked to an account.
//!
//! The game decides unlocks on the player's machine, so the server cannot prove one. It checks
//! what it can (known ID, sane time) and labels the rest: `client_reported`, or
//! `save_corroborated` when the synced save shows the same condition met. "Contender" is the
//! exception: its condition is to register results here, so only the server unlocks it.

use crate::entities::{achievement_definitions, save_versions, saves, user_achievements};
use crate::errors::{ApiError, ApiResult};
use crate::middleware::auth::Auth;
use crate::security::limiter;
use crate::services::{games, news, rankings, saves as save_service};
use crate::state::AppState;
use chrono::{DateTime, Duration, Utc};
use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::{
    ColumnTrait, ConnectionTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, Set,
};
use sonic4_online_contracts::achievements::{save_progress, COMM_ID};
use sonic4_online_contracts::api::*;
use sonic4_online_contracts::rankings::{CONTENDER, CONTENDER_RECORDS};
use sonic4_online_contracts::save::{SaveSummary, ACT_COUNT};
use std::collections::HashMap;
use uuid::Uuid;

/// The game's release; no unlock can be older.
pub const EARLIEST: i64 = 1_286_323_200;

fn evidence(id: u32, save: Option<&SaveSummary>) -> UnlockEvidence {
    match save.and_then(|s| save_progress(id, s)) {
        Some((have, need)) if have >= need => UnlockEvidence::SaveCorroborated,
        _ => UnlockEvidence::ClientReported,
    }
}

/// After a new save: unlocks it backs up move to the stronger label. Never the reverse, since
/// lives can go down after the trophy was earned.
pub async fn corroborate<C: ConnectionTrait>(
    db: &C,
    user: Uuid,
    game: Uuid,
    save: &SaveSummary,
) -> ApiResult<()> {
    let backed: Vec<i32> = (0..64)
        .filter(|id| evidence(*id, Some(save)) == UnlockEvidence::SaveCorroborated)
        .map(|id| id as i32)
        .collect();
    use user_achievements::Column;
    user_achievements::Entity::update_many()
        .col_expr(
            Column::Evidence,
            Expr::value(UnlockEvidence::SaveCorroborated.as_str()),
        )
        .filter(Column::UserId.eq(user))
        .filter(Column::GameId.eq(game))
        .filter(Column::TrophyId.is_in(backed))
        .exec(db)
        .await?;
    Ok(())
}

pub async fn sync(
    state: &AppState,
    auth: &Auth,
    slug: &str,
    req: SyncAchievementsRequest,
) -> ApiResult<AchievementList> {
    state.limit(limiter::ACHIEVEMENTS, auth.user_id)?;
    let game = games::by_slug(&state.db, slug).await?;
    let known: Vec<i32> = definitions(&state.db, game.id)
        .await?
        .into_iter()
        .map(|d| d.trophy_id)
        .collect();
    if req.unlocks.len() > known.len() {
        return Err(ApiError::field("unlocks", "more unlocks than achievements"));
    }
    let save = save_service::overall(&state.db, auth.user_id, game.id)
        .await?
        .map(|(summary, _)| summary);
    let latest = Utc::now() + Duration::days(1);
    let mut rows: HashMap<i32, user_achievements::ActiveModel> = HashMap::new();
    for claim in &req.unlocks {
        let id = i32::try_from(claim.id).ok().filter(|id| known.contains(id));
        let id = id.ok_or_else(|| {
            ApiError::field("unlocks", format!("unknown achievement {}", claim.id))
        })?;
        if claim.id == CONTENDER {
            continue;
        }
        let at = DateTime::from_timestamp(claim.unlocked_at, 0)
            .filter(|t| t.timestamp() >= EARLIEST && *t <= latest)
            // A device with a wrong clock still unlocked it; the server's time is the best left.
            .unwrap_or_else(Utc::now)
            .min(Utc::now());
        rows.insert(
            id,
            user_achievements::ActiveModel {
                user_id: Set(auth.user_id),
                game_id: Set(game.id),
                trophy_id: Set(id),
                unlocked_at: Set(at.into()),
                recorded_at: Set(Utc::now().into()),
                device_id: Set(Some(auth.device_id)),
                evidence: Set(evidence(claim.id, save.as_ref()).as_str().into()),
            },
        );
    }
    if !rows.is_empty() {
        use user_achievements::Column;
        // The first record wins: a second device must not move the unlock date.
        user_achievements::Entity::insert_many(rows.into_values())
            .on_conflict(
                OnConflict::columns([Column::UserId, Column::GameId, Column::TrophyId])
                    .do_nothing()
                    .to_owned(),
            )
            .exec_without_returning(&state.db)
            .await?;
    }
    list(state, auth, slug).await
}

async fn definitions<C: ConnectionTrait>(
    db: &C,
    game: Uuid,
) -> ApiResult<Vec<achievement_definitions::Model>> {
    Ok(achievement_definitions::Entity::find()
        .filter(achievement_definitions::Column::GameId.eq(game))
        .order_by_asc(achievement_definitions::Column::TrophyId)
        .all(db)
        .await?)
}

async fn records<C: ConnectionTrait>(
    db: &C,
    user: Uuid,
    game: Uuid,
) -> ApiResult<Vec<user_achievements::Model>> {
    Ok(user_achievements::Entity::find()
        .filter(user_achievements::Column::UserId.eq(user))
        .filter(user_achievements::Column::GameId.eq(game))
        .order_by_asc(user_achievements::Column::TrophyId)
        .all(db)
        .await?)
}

fn level(row: &user_achievements::Model) -> UnlockEvidence {
    if row.evidence == news::SERVER_VERIFIED {
        // Launchers already out know two levels only; `server_verified` says the rest.
        return UnlockEvidence::SaveCorroborated;
    }
    UnlockEvidence::parse(&row.evidence).unwrap_or(UnlockEvidence::ClientReported)
}

pub async fn list(state: &AppState, auth: &Auth, slug: &str) -> ApiResult<AchievementList> {
    let game = games::by_slug(&state.db, slug).await?;
    let save = save_service::overall(&state.db, auth.user_id, game.id)
        .await?
        .map(|(summary, _)| summary);
    let mine: HashMap<i32, _> = records(&state.db, auth.user_id, game.id)
        .await?
        .into_iter()
        .map(|r| (r.trophy_id, r))
        .collect();
    let registered = rankings::contender_records(&state.db, auth.user_id, game.id).await?;
    let achievements: Vec<Achievement> = definitions(&state.db, game.id)
        .await?
        .into_iter()
        .map(|d| {
            let id = d.trophy_id as u32;
            let row = mine.get(&d.trophy_id);
            let progress = match id {
                CONTENDER => Some((registered, CONTENDER_RECORDS)),
                _ => save.as_ref().and_then(|s| save_progress(id, s)),
            };
            Achievement {
                id,
                grade: d.grade,
                unlocked: row.is_some(),
                unlocked_at: row.map(|r| r.unlocked_at.to_utc()),
                recorded_at: row.map(|r| r.recorded_at.to_utc()),
                evidence: row.map(level),
                server_verified: row.is_some_and(|r| r.evidence == news::SERVER_VERIFIED),
                progress: progress.map(|p| p.0),
                target: progress.map(|p| p.1),
            }
        })
        .collect();
    Ok(AchievementList {
        set_id: COMM_ID.into(),
        unlocked: achievements.iter().filter(|a| a.unlocked).count() as u32,
        total: achievements.len() as u32,
        achievements,
    })
}

pub async fn unlocked<C: ConnectionTrait>(
    db: &C,
    user: Uuid,
    game: Uuid,
) -> ApiResult<Vec<UnlockedAchievement>> {
    let grades: HashMap<i32, String> = definitions(db, game)
        .await?
        .into_iter()
        .map(|d| (d.trophy_id, d.grade))
        .collect();
    Ok(records(db, user, game)
        .await?
        .into_iter()
        .map(|r| UnlockedAchievement {
            id: r.trophy_id as u32,
            grade: grades.get(&r.trophy_id).cloned().unwrap_or_default(),
            unlocked_at: r.unlocked_at.to_utc(),
            evidence: level(&r),
            server_verified: r.evidence == news::SERVER_VERIFIED,
        })
        .collect())
}

pub async fn stats(state: &AppState, auth: &Auth, slug: &str) -> ApiResult<GameStats> {
    let game = games::by_slug(&state.db, slug).await?;
    let all = save_service::overall(&state.db, auth.user_id, game.id).await?;
    let updated_at = all.as_ref().map(|(_, at)| *at);
    let summary = all.map(|(summary, _)| summary).unwrap_or_default();
    Ok(GameStats {
        lives: summary.lives,
        enemies_defeated: summary.enemies_defeated,
        emeralds: summary.emerald_count() as u32,
        acts_recorded: summary.acts_recorded() as u32,
        act_count: ACT_COUNT as u32,
        total_score: summary.total_score(),
        save_versions: save_versions::Entity::find()
            .inner_join(saves::Entity)
            .filter(saves::Column::UserId.eq(auth.user_id))
            .filter(saves::Column::GameId.eq(game.id))
            .count(&state.db)
            .await?,
        achievements_unlocked: records(&state.db, auth.user_id, game.id).await?.len() as u32,
        updated_at,
    })
}

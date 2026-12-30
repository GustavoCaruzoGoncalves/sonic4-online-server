//! Retention. Runs hourly inside the server, or once with `sonic4-online-server purge`.

use crate::entities::{
    email_codes, login_events, notifications, refresh_tokens, reports, sessions,
};
use crate::errors::ApiResult;
use crate::services::reports as report_service;
use crate::state::AppState;
use chrono::{Duration, Utc};
use sea_orm::{ColumnTrait, Condition, EntityTrait, QueryFilter, QuerySelect};
use uuid::Uuid;

pub async fn purge(state: &AppState) -> ApiResult<usize> {
    let db = &state.db;
    let now = Utc::now();
    let expired: Vec<Uuid> = reports::Entity::find()
        .select_only()
        .column(reports::Column::Id)
        .filter(reports::Column::ExpiresAt.lt(now))
        .limit(500)
        .into_tuple()
        .all(db)
        .await?;
    for id in &expired {
        report_service::erase(state, *id).await?;
    }
    email_codes::Entity::delete_many()
        .filter(email_codes::Column::ExpiresAt.lt(now))
        .exec(db)
        .await?;
    // Used tokens stay until they expire, so a late reuse is still recognised.
    refresh_tokens::Entity::delete_many()
        .filter(refresh_tokens::Column::ExpiresAt.lt(now))
        .exec(db)
        .await?;
    let month = now - Duration::days(30);
    sessions::Entity::delete_many()
        .filter(
            Condition::any()
                .add(sessions::Column::RevokedAt.lt(month))
                .add(
                    sessions::Column::LastSeenAt
                        .lt(now - crate::repositories::sessions::REFRESH_TTL),
                ),
        )
        .exec(db)
        .await?;
    login_events::Entity::delete_many()
        .filter(login_events::Column::CreatedAt.lt(now - Duration::days(90)))
        .exec(db)
        .await?;
    notifications::Entity::delete_many()
        .filter(notifications::Column::ReadAt.lt(now - Duration::days(90)))
        .exec(db)
        .await?;
    // "Last seen" says nothing after this long.
    crate::repositories::friends::forget_old_presence(db, 30).await?;
    Ok(expired.len())
}

pub async fn run(state: AppState) {
    let mut timer = tokio::time::interval(std::time::Duration::from_secs(3600));
    loop {
        timer.tick().await;
        match purge(&state).await {
            Ok(0) => {}
            Ok(reports) => tracing::info!(reports, "expired reports deleted"),
            Err(error) => tracing::error!(?error, "retention job failed"),
        }
    }
}

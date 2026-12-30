//! Connection pool, migrations and the rows the code itself depends on.

use crate::config::Config;
use crate::entities::{achievement_definitions, games};
use migration::{Migrator, MigratorTrait};
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ColumnTrait, ConnectOptions, Database, DatabaseConnection, DbErr, EntityTrait, QueryFilter, Set,
};
use sonic4_online_contracts::{achievements, GAME_SLUG};
use std::time::Duration;

pub async fn connect(config: &Config) -> Result<DatabaseConnection, DbErr> {
    let mut options = ConnectOptions::new(&config.database_url);
    options
        .max_connections(config.database_max_connections)
        .connect_timeout(Duration::from_secs(10))
        .acquire_timeout(Duration::from_secs(10))
        .sqlx_logging_level(tracing::log::LevelFilter::Trace);
    Database::connect(options).await
}

pub async fn migrate(db: &DatabaseConnection) -> Result<(), DbErr> {
    Migrator::up(db, None).await?;
    seed(db).await
}

/// True when every migration this binary knows has been applied.
pub async fn is_current(db: &DatabaseConnection) -> Result<bool, DbErr> {
    Ok(Migrator::get_pending_migrations(db).await?.is_empty())
}

/// Copies the trophy IDs from the shared contract, so there is no second list to maintain.
async fn seed(db: &DatabaseConnection) -> Result<(), DbErr> {
    let game = games::Entity::find()
        .filter(games::Column::Slug.eq(GAME_SLUG))
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(GAME_SLUG.into()))?;
    let rows = achievements::GRADES.iter().enumerate().map(|(id, grade)| {
        achievement_definitions::ActiveModel {
            game_id: Set(game.id),
            trophy_id: Set(id as i32),
            grade: Set(grade.key().into()),
        }
    });
    use achievement_definitions::Column;
    achievement_definitions::Entity::insert_many(rows)
        .on_conflict(
            OnConflict::columns([Column::GameId, Column::TrophyId])
                .update_column(Column::Grade)
                .to_owned(),
        )
        .exec_without_returning(db)
        .await?;
    Ok(())
}

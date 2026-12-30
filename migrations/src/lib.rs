//! Versioned schema changes, run by SeaORM Migration.
//!
//! The DDL lives in `sql/` as plain PostgreSQL: it relies on CHECK constraints, partial and
//! expression indexes that the schema builder cannot express clearly. Each file runs in one
//! transaction. Never edit an applied file; add a new migration.

pub use sea_orm_migration::prelude::*;

macro_rules! sql_migration {
    ($name:ident, $id:literal) => {
        pub struct $name;
        impl MigrationName for $name {
            fn name(&self) -> &str {
                $id
            }
        }
        #[async_trait::async_trait]
        impl MigrationTrait for $name {
            async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
                manager
                    .get_connection()
                    .execute_unprepared(include_str!(concat!("../sql/", $id, ".up.sql")))
                    .await
                    .map(|_| ())
            }
            async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
                manager
                    .get_connection()
                    .execute_unprepared(include_str!(concat!("../sql/", $id, ".down.sql")))
                    .await
                    .map(|_| ())
            }
        }
    };
}

sql_migration!(Accounts, "m20261222_000001_accounts");
sql_migration!(Game, "m20261222_000002_game");
sql_migration!(Community, "m20261222_000003_community");
sql_migration!(Operations, "m20261222_000004_operations");
sql_migration!(NotificationData, "m20261222_000005_notification_data");
sql_migration!(Rankings, "m20261227_000006_rankings");
sql_migration!(Friends, "m20261229_000007_friends");
sql_migration!(SaveSlots, "m20261229_000008_save_slots");

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(Accounts),
            Box::new(Game),
            Box::new(Community),
            Box::new(Operations),
            Box::new(NotificationData),
            Box::new(Rankings),
            Box::new(Friends),
            Box::new(SaveSlots),
        ]
    }
}

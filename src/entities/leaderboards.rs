//! `SeaORM` Entity for `leaderboards`

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "leaderboards")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub game_id: Uuid,
    #[sea_orm(primary_key, auto_increment = false)]
    pub board: i16,
    pub stage: Option<i16>,
    #[sea_orm(column_type = "Text")]
    pub metric: String,
    #[sea_orm(column_type = "Text")]
    pub form: String,
    pub lower_is_better: bool,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(has_many = "super::leaderboard_entries::Entity")]
    LeaderboardEntries,
}

impl Related<super::leaderboard_entries::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::LeaderboardEntries.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}

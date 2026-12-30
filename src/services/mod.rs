//! Business rules. Services know nothing about HTTP beyond the error codes they return.

pub mod accounts;
pub mod achievements;
pub mod admin;
pub mod comments;
pub mod devices;
pub mod friends;
pub mod games;
pub mod maintenance;
pub mod news;
pub mod profiles;
pub mod rankings;
pub mod reports;
pub mod reviews;
pub mod saves;

use crate::entities::audit_logs;
use sea_orm::{ActiveModelTrait, ConnectionTrait, DbErr, Set};
use uuid::Uuid;

/// Records an action worth explaining later. Never put secrets or addresses in `detail`.
pub async fn audit<C: ConnectionTrait>(
    db: &C,
    actor: Option<Uuid>,
    action: &str,
    target: impl ToString,
    detail: Option<String>,
) -> Result<(), DbErr> {
    audit_logs::ActiveModel {
        id: Set(Uuid::new_v4()),
        actor_id: Set(actor),
        action: Set(action.into()),
        target: Set(target.to_string()),
        detail: Set(detail),
        ..Default::default()
    }
    .insert(db)
    .await?;
    Ok(())
}

use crate::entities::{user_profiles, users};
use sea_orm::sea_query::{Expr, Func};
use sea_orm::{ColumnTrait, ConnectionTrait, DbErr, EntityTrait, ExprTrait, QueryFilter};
use sonic4_online_contracts::api::Author;
use std::collections::HashMap;
use uuid::Uuid;

pub async fn by_username<C: ConnectionTrait>(
    db: &C,
    username: &str,
) -> Result<Option<users::Model>, DbErr> {
    users::Entity::find()
        .filter(
            Expr::expr(Func::lower(Expr::col(users::Column::Username))).eq(username.to_lowercase()),
        )
        .one(db)
        .await
}

pub async fn by_email<C: ConnectionTrait>(
    db: &C,
    email: &str,
) -> Result<Option<users::Model>, DbErr> {
    users::Entity::find()
        .filter(users::Column::Email.eq(email.trim().to_lowercase()))
        .one(db)
        .await
}

pub async fn by_login<C: ConnectionTrait>(
    db: &C,
    login: &str,
) -> Result<Option<users::Model>, DbErr> {
    if login.contains('@') {
        by_email(db, login).await
    } else {
        by_username(db, login.trim()).await
    }
}

/// Public names for a set of accounts, in one query.
pub async fn authors<C: ConnectionTrait>(
    db: &C,
    ids: impl IntoIterator<Item = Uuid>,
) -> Result<HashMap<Uuid, Author>, DbErr> {
    let mut ids: Vec<Uuid> = ids.into_iter().collect();
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = users::Entity::find()
        .filter(users::Column::Id.is_in(ids))
        .find_also_related(user_profiles::Entity)
        .all(db)
        .await?;
    Ok(rows
        .into_iter()
        .map(|(u, p)| {
            let display_name = p.map_or_else(|| u.username.clone(), |p| p.display_name);
            (
                u.id,
                Author {
                    username: u.username,
                    display_name,
                },
            )
        })
        .collect())
}

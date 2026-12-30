use crate::entities::{devices, refresh_tokens, sessions, users};
use crate::security::tokens;
use chrono::{DateTime, Duration, Utc};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, Set,
};
use sonic4_online_contracts::api::TokenPair;
use uuid::Uuid;

pub const ACCESS_TTL: Duration = Duration::minutes(15);
pub const REFRESH_TTL: Duration = Duration::days(60);

pub async fn by_access_token<C: ConnectionTrait>(
    db: &C,
    token: &str,
) -> Result<Option<(sessions::Model, users::Model)>, DbErr> {
    let found = sessions::Entity::find()
        .filter(sessions::Column::AccessTokenHash.eq(tokens::sha256(token.as_bytes())))
        .filter(sessions::Column::RevokedAt.is_null())
        .filter(sessions::Column::AccessExpiresAt.gt(Utc::now()))
        .find_also_related(users::Entity)
        .one(db)
        .await?;
    Ok(found.and_then(|(s, u)| u.map(|u| (s, u))))
}

/// Records activity, at most once every five minutes per session.
pub async fn touch<C: ConnectionTrait>(db: &C, session: &sessions::Model) -> Result<(), DbErr> {
    let now = Utc::now();
    if now - session.last_seen_at.to_utc() < Duration::minutes(5) {
        return Ok(());
    }
    sessions::ActiveModel {
        id: Set(session.id),
        last_seen_at: Set(now.into()),
        ..Default::default()
    }
    .update(db)
    .await?;
    devices::ActiveModel {
        id: Set(session.device_id),
        last_seen_at: Set(now.into()),
        ..Default::default()
    }
    .update(db)
    .await?;
    Ok(())
}

async fn add_refresh<C: ConnectionTrait>(
    db: &C,
    session: Uuid,
) -> Result<(String, DateTime<Utc>), DbErr> {
    let (token, hash) = tokens::new_token();
    let expires = Utc::now() + REFRESH_TTL;
    refresh_tokens::ActiveModel {
        id: Set(Uuid::new_v4()),
        session_id: Set(session),
        token_hash: Set(hash),
        expires_at: Set(expires.into()),
        ..Default::default()
    }
    .insert(db)
    .await?;
    Ok((token, expires))
}

pub async fn create<C: ConnectionTrait>(
    db: &C,
    user: Uuid,
    device: Uuid,
) -> Result<TokenPair, DbErr> {
    let (access_token, hash) = tokens::new_token();
    let access_expires_at = Utc::now() + ACCESS_TTL;
    let session = sessions::ActiveModel {
        id: Set(Uuid::new_v4()),
        user_id: Set(user),
        device_id: Set(device),
        access_token_hash: Set(hash),
        access_expires_at: Set(access_expires_at.into()),
        ..Default::default()
    }
    .insert(db)
    .await?;
    let (refresh_token, refresh_expires_at) = add_refresh(db, session.id).await?;
    Ok(TokenPair {
        access_token,
        access_expires_at,
        refresh_token,
        refresh_expires_at,
    })
}

/// Replaces both tokens of a session. The old access token stops working at once.
pub async fn rotate<C: ConnectionTrait>(db: &C, session: Uuid) -> Result<TokenPair, DbErr> {
    let (access_token, hash) = tokens::new_token();
    let access_expires_at = Utc::now() + ACCESS_TTL;
    sessions::ActiveModel {
        id: Set(session),
        access_token_hash: Set(hash),
        access_expires_at: Set(access_expires_at.into()),
        last_seen_at: Set(Utc::now().into()),
        ..Default::default()
    }
    .update(db)
    .await?;
    let (refresh_token, refresh_expires_at) = add_refresh(db, session).await?;
    Ok(TokenPair {
        access_token,
        access_expires_at,
        refresh_token,
        refresh_expires_at,
    })
}

pub enum Scope {
    Session(Uuid),
    Device(Uuid),
    User(Uuid),
    UserExcept { user: Uuid, session: Uuid },
}

pub async fn revoke<C: ConnectionTrait>(db: &C, scope: Scope) -> Result<u64, DbErr> {
    let query = sessions::Entity::update_many()
        .col_expr(sessions::Column::RevokedAt, Expr::value(Utc::now()))
        .filter(sessions::Column::RevokedAt.is_null());
    let query = match scope {
        Scope::Session(id) => query.filter(sessions::Column::Id.eq(id)),
        Scope::Device(id) => query.filter(sessions::Column::DeviceId.eq(id)),
        Scope::User(id) => query.filter(sessions::Column::UserId.eq(id)),
        Scope::UserExcept { user, session } => query
            .filter(sessions::Column::UserId.eq(user))
            .filter(sessions::Column::Id.ne(session)),
    };
    Ok(query.exec(db).await?.rows_affected)
}

use crate::entities::{devices, sessions};
use crate::errors::{ApiError, ApiResult};
use crate::middleware::auth::Auth;
use crate::repositories::sessions::{revoke, Scope};
use crate::security::content;
use crate::state::AppState;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, QueryOrder, Set};
use sonic4_online_contracts::api::{Device, Platform};
use std::collections::HashSet;
use uuid::Uuid;

pub fn clean_name(name: &str) -> ApiResult<String> {
    let name: String = content::clean_line(name).chars().take(40).collect();
    if name.is_empty() || content::has_markup(&name) {
        return Err(ApiError::field("name", "enter a device name"));
    }
    Ok(name)
}

/// The device, if it belongs to the caller. Someone else's device does not exist for them.
async fn own(state: &AppState, auth: &Auth, id: Uuid) -> ApiResult<devices::Model> {
    devices::Entity::find_by_id(id)
        .filter(devices::Column::UserId.eq(auth.user_id))
        .one(&state.db)
        .await?
        .ok_or_else(ApiError::not_found)
}

pub async fn list(state: &AppState, auth: &Auth) -> ApiResult<Vec<Device>> {
    let signed_in: HashSet<Uuid> = sessions::Entity::find()
        .filter(sessions::Column::UserId.eq(auth.user_id))
        .filter(sessions::Column::RevokedAt.is_null())
        .all(&state.db)
        .await?
        .into_iter()
        .map(|s| s.device_id)
        .collect();
    let rows = devices::Entity::find()
        .filter(devices::Column::UserId.eq(auth.user_id))
        .order_by_desc(devices::Column::LastSeenAt)
        .all(&state.db)
        .await?;
    Ok(rows
        .into_iter()
        .map(|d| dto(d, &signed_in, auth.device_id))
        .collect())
}

fn dto(d: devices::Model, signed_in: &HashSet<Uuid>, current: Uuid) -> Device {
    Device {
        signed_in: signed_in.contains(&d.id),
        current: d.id == current,
        id: d.id,
        platform: Platform::parse(&d.platform).unwrap_or(Platform::Linux),
        name: d.name,
        launcher_version: d.launcher_version,
        linked_at: d.linked_at.to_utc(),
        last_seen_at: d.last_seen_at.to_utc(),
    }
}

pub async fn rename(state: &AppState, auth: &Auth, id: Uuid, name: &str) -> ApiResult<()> {
    let device = own(state, auth, id).await?;
    devices::ActiveModel {
        id: Set(device.id),
        name: Set(clean_name(name)?),
        ..Default::default()
    }
    .update(&state.db)
    .await?;
    Ok(())
}

/// Ends the device's sessions but keeps it linked.
pub async fn sign_out(state: &AppState, auth: &Auth, id: Uuid) -> ApiResult<()> {
    let device = own(state, auth, id).await?;
    revoke(&state.db, Scope::Device(device.id)).await?;
    Ok(())
}

/// Unlinks the device. Its sessions go with it (foreign key); its saves stay.
pub async fn remove(state: &AppState, auth: &Auth, id: Uuid) -> ApiResult<()> {
    let device = own(state, auth, id).await?;
    devices::Entity::delete_by_id(device.id)
        .exec(&state.db)
        .await?;
    Ok(())
}

pub async fn sign_out_others(state: &AppState, auth: &Auth) -> ApiResult<u64> {
    Ok(revoke(
        &state.db,
        Scope::UserExcept {
            user: auth.user_id,
            session: auth.session_id,
        },
    )
    .await?)
}

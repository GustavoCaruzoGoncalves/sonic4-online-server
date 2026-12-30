//! Save synchronisation.
//!
//! Each upload names the revision it was made from. If that is still the newest one, it becomes
//! the next revision; otherwise the caller gets a conflict and nothing changes. Device clocks
//! play no part, and older revisions stay available for restoring. An account can have several
//! games in progress, each in a slot with revisions of its own.

use crate::entities::{devices, save_versions, saves};
use crate::errors::{ApiError, ApiResult};
use crate::middleware::auth::Auth;
use crate::middleware::body::Paging;
use crate::security::{limiter, tokens};
use crate::services::{achievements, games, news};
use crate::state::AppState;
use base64::prelude::{Engine, BASE64_STANDARD};
use chrono::{DateTime, Utc};
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseTransaction, EntityTrait,
    PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, Set, TransactionTrait,
};
use sonic4_online_contracts::api::*;
use sonic4_online_contracts::save::{self, SaveSummary};
use uuid::Uuid;

const KEEP_VERSIONS: i64 = 50;

type Row = (save_versions::Model, Option<devices::Model>);

fn version((v, device): Row) -> ApiResult<SaveVersion> {
    Ok(SaveVersion {
        revision: v.revision,
        sha256: hex::encode(&v.sha256),
        size: v.sdata.len() as u32,
        source: SaveSource::parse(&v.source).unwrap_or(SaveSource::Upload),
        summary: save::parse(&v.sdata).map_err(ApiError::internal)?,
        created_at: v.created_at.to_utc(),
        platform: device.as_ref().and_then(|d| Platform::parse(&d.platform)),
        device_name: device.map(|d| d.name),
        based_on: v.based_on,
    })
}

async fn find<C: ConnectionTrait>(
    db: &C,
    user: Uuid,
    game: Uuid,
    slot: u8,
    revision: Option<i64>,
) -> ApiResult<Option<Row>> {
    let Some(s) = saves::Entity::find()
        .filter(saves::Column::UserId.eq(user))
        .filter(saves::Column::GameId.eq(game))
        .filter(saves::Column::Slot.eq(i16::from(slot)))
        .one(db)
        .await?
    else {
        return Ok(None);
    };
    Ok(save_versions::Entity::find()
        .filter(save_versions::Column::SaveId.eq(s.id))
        .filter(save_versions::Column::Revision.eq(revision.unwrap_or(s.head_revision)))
        .find_also_related(devices::Entity)
        .one(db)
        .await?)
}

/// The newest revision of every game in progress, by slot.
async fn heads<C: ConnectionTrait>(db: &C, user: Uuid, game: Uuid) -> ApiResult<Vec<SaveSlot>> {
    let mut out = Vec::new();
    for slot in 0..SAVE_SLOTS {
        if let Some(row) = find(db, user, game, slot, None).await? {
            out.push(SaveSlot {
                slot,
                head: version(row)?,
            });
        }
    }
    Ok(out)
}

/// What the player has reached in all their games together, and when the last one was synced.
pub async fn overall<C: ConnectionTrait>(
    db: &C,
    user: Uuid,
    game: Uuid,
) -> ApiResult<Option<(SaveSummary, DateTime<Utc>)>> {
    let heads = heads(db, user, game).await?;
    let Some(last) = heads.iter().map(|s| s.head.created_at).max() else {
        return Ok(None);
    };
    let mut all = SaveSummary::default();
    for s in &heads {
        all.join(&s.head.summary);
    }
    Ok(Some((all, last)))
}

pub async fn slots(state: &AppState, auth: &Auth, slug: &str) -> ApiResult<SaveSlots> {
    let game = games::by_slug(&state.db, slug).await?;
    Ok(SaveSlots {
        slots: heads(&state.db, auth.user_id, game.id).await?,
        limit: SAVE_SLOTS,
    })
}

pub async fn get_head(state: &AppState, auth: &Auth, slug: &str, slot: u8) -> ApiResult<SaveHead> {
    let game = games::by_slug(&state.db, slug).await?;
    let row = find(&state.db, auth.user_id, game.id, slot, None).await?;
    Ok(SaveHead {
        head: row.map(version).transpose()?,
    })
}

pub async fn list(
    state: &AppState,
    auth: &Auth,
    slug: &str,
    slot: u8,
    paging: Paging,
) -> ApiResult<Page<SaveVersion>> {
    let game = games::by_slug(&state.db, slug).await?;
    let query = save_versions::Entity::find()
        .inner_join(saves::Entity)
        .filter(saves::Column::UserId.eq(auth.user_id))
        .filter(saves::Column::GameId.eq(game.id))
        .filter(saves::Column::Slot.eq(i16::from(slot)));
    let total = query.clone().count(&state.db).await?;
    let rows = query
        .find_also_related(devices::Entity)
        .order_by_desc(save_versions::Column::Revision)
        .offset(paging.offset())
        .limit(paging.limit())
        .all(&state.db)
        .await?;
    Ok(paging.wrap(
        rows.into_iter().map(version).collect::<ApiResult<_>>()?,
        total,
    ))
}

pub async fn download(
    state: &AppState,
    auth: &Auth,
    slug: &str,
    slot: u8,
    revision: i64,
) -> ApiResult<SaveContent> {
    let game = games::by_slug(&state.db, slug).await?;
    let row = find(&state.db, auth.user_id, game.id, slot, Some(revision))
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(SaveContent {
        sdata: BASE64_STANDARD.encode(&row.0.sdata),
        param_sfo: row.0.param_sfo.as_ref().map(|b| BASE64_STANDARD.encode(b)),
        version: version(row)?,
    })
}

struct NewVersion {
    slot: u8,
    sdata: Vec<u8>,
    param_sfo: Option<Vec<u8>>,
    base: Option<i64>,
    source: SaveSource,
}

/// Holds the row lock of the player's save, so simultaneous uploads run one after the other.
async fn lock(
    tx: &DatabaseTransaction,
    user: Uuid,
    game: Uuid,
    slot: u8,
) -> ApiResult<saves::Model> {
    use saves::Column;
    saves::Entity::insert(saves::ActiveModel {
        id: Set(Uuid::new_v4()),
        user_id: Set(user),
        game_id: Set(game),
        slot: Set(slot.into()),
        ..Default::default()
    })
    .on_conflict(
        OnConflict::columns([Column::UserId, Column::GameId, Column::Slot])
            .do_nothing()
            .to_owned(),
    )
    .exec_without_returning(tx)
    .await?;
    saves::Entity::find()
        .filter(Column::UserId.eq(user))
        .filter(Column::GameId.eq(game))
        .filter(Column::Slot.eq(i16::from(slot)))
        .lock_exclusive()
        .one(tx)
        .await?
        .ok_or_else(|| ApiError::internal("save row vanished"))
}

enum Stored {
    Head(Box<SaveVersion>),
    Conflict(Box<SaveVersion>),
}

async fn store(
    tx: &DatabaseTransaction,
    auth: &Auth,
    game: Uuid,
    new: NewVersion,
) -> ApiResult<Stored> {
    let save = lock(tx, auth.user_id, game, new.slot).await?;
    let sha256 = tokens::sha256(&new.sdata);
    if let Some(current) = find(tx, auth.user_id, game, new.slot, None).await? {
        // Same content: a retry after a lost answer, or two devices in the same state.
        if current.0.sha256 == sha256 && new.source != SaveSource::Restore {
            return Ok(Stored::Head(Box::new(version(current)?)));
        }
        if new.base != Some(save.head_revision) {
            return Ok(Stored::Conflict(Box::new(version(current)?)));
        }
    }
    let revision = save.head_revision + 1;
    save_versions::ActiveModel {
        id: Set(Uuid::new_v4()),
        save_id: Set(save.id),
        revision: Set(revision),
        based_on: Set(new.base),
        source: Set(new.source.as_str().into()),
        device_id: Set(Some(auth.device_id)),
        sha256: Set(sha256),
        sdata: Set(new.sdata),
        param_sfo: Set(new.param_sfo),
        ..Default::default()
    }
    .insert(tx)
    .await?;
    saves::ActiveModel {
        id: Set(save.id),
        head_revision: Set(revision),
        updated_at: Set(Utc::now().into()),
        ..Default::default()
    }
    .update(tx)
    .await?;
    save_versions::Entity::delete_many()
        .filter(save_versions::Column::SaveId.eq(save.id))
        .filter(save_versions::Column::Revision.lte(revision - KEEP_VERSIONS))
        .exec(tx)
        .await?;
    let stored = find(tx, auth.user_id, game, new.slot, None)
        .await?
        .map(version)
        .transpose()?
        .ok_or_else(|| ApiError::internal("stored save not found"))?;
    achievements::corroborate(tx, auth.user_id, game, &stored.summary).await?;
    Ok(Stored::Head(Box::new(stored)))
}

async fn commit(
    state: &AppState,
    auth: &Auth,
    game: Uuid,
    new: NewVersion,
) -> ApiResult<SaveVersion> {
    let caller = auth.clone();
    let stored = state
        .db
        .transaction::<_, _, ApiError>(|tx| {
            Box::pin(async move { store(tx, &caller, game, new).await })
        })
        .await?;
    match stored {
        Stored::Head(v) => Ok(*v),
        Stored::Conflict(remote) => {
            let from = remote.device_name.as_deref().unwrap_or("another device");
            news::notify_once(
                &state.db,
                auth.user_id,
                news::Event::SaveConflict { other_device: from },
            )
            .await?;
            Err(ApiError::SaveConflict(Box::new(SaveConflict {
                code: "save_conflict".into(),
                message: "the account has progress this device has not seen".into(),
                remote: *remote,
            })))
        }
    }
}

fn decode(field: &str, value: &str, max: usize) -> ApiResult<Vec<u8>> {
    if value.len() > max * 4 / 3 + 4 {
        return Err(ApiError::field(field, "the file is too large"));
    }
    BASE64_STANDARD
        .decode(value)
        .map_err(|_| ApiError::field(field, "invalid base64"))
}

pub async fn upload(
    state: &AppState,
    auth: &Auth,
    slug: &str,
    slot: u8,
    req: UploadSaveRequest,
) -> ApiResult<SaveVersion> {
    state.limit(limiter::SAVE_UPLOAD, auth.user_id)?;
    let game = games::by_slug(&state.db, slug).await?;
    let sdata = decode("sdata", &req.sdata, save::SAVE_SIZE)?;
    save::parse(&sdata).map_err(|e| ApiError::field("sdata", e.to_string()))?;
    let param_sfo = match &req.param_sfo {
        Some(text) => {
            let bytes = decode("param_sfo", text, save::MAX_PARAM_SFO)?;
            save::check_param_sfo(&bytes).map_err(|e| ApiError::field("param_sfo", e))?;
            Some(bytes)
        }
        None => None,
    };
    let source = if req.resolves_conflict {
        SaveSource::ConflictResolution
    } else {
        SaveSource::Upload
    };
    commit(
        state,
        auth,
        game.id,
        NewVersion {
            slot,
            sdata,
            param_sfo,
            base: req.base_revision,
            source,
        },
    )
    .await
}

/// Puts an old revision back on top, as a new revision. Nothing is lost.
pub async fn restore(
    state: &AppState,
    auth: &Auth,
    slug: &str,
    slot: u8,
    revision: i64,
    base: i64,
) -> ApiResult<SaveVersion> {
    state.limit(limiter::SAVE_UPLOAD, auth.user_id)?;
    let game = games::by_slug(&state.db, slug).await?;
    let (old, _) = find(&state.db, auth.user_id, game.id, slot, Some(revision))
        .await?
        .ok_or_else(ApiError::not_found)?;
    let new = NewVersion {
        slot,
        sdata: old.sdata,
        param_sfo: old.param_sfo,
        base: Some(base),
        source: SaveSource::Restore,
    };
    commit(state, auth, game.id, new).await
}

/// One game in progress, or every one.
pub async fn delete(state: &AppState, auth: &Auth, slug: &str, slot: Option<u8>) -> ApiResult<()> {
    let game = games::by_slug(&state.db, slug).await?;
    let mut query = saves::Entity::delete_many()
        .filter(saves::Column::UserId.eq(auth.user_id))
        .filter(saves::Column::GameId.eq(game.id));
    if let Some(slot) = slot {
        query = query.filter(saves::Column::Slot.eq(i16::from(slot)));
    }
    query.exec(&state.db).await?;
    Ok(())
}

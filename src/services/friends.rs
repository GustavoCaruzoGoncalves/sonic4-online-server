//! Friends, and what they see of each other.
//!
//! Both players have to agree. What a player is doing is shown to accepted friends only, as far
//! as that player's own settings allow, and it is not kept when nobody could see it.

use crate::entities::users;
use crate::errors::{ApiError, ApiResult};
use crate::middleware::auth::Auth;
use crate::repositories::friends::{self as repo, Link, Pair};
use crate::repositories::users as user_repo;
use crate::security::limiter;
use crate::services::news;
use crate::state::AppState;
use sea_orm::{DatabaseTransaction, TransactionTrait};
use sonic4_online_contracts::api::*;
use sonic4_online_contracts::rankings::STAGES;

/// Requests that can wait for an answer at the same time.
const MAX_SENT: u64 = 50;
/// A day: longer than anyone is in one stage.
const LONGEST: u32 = 86_400;

fn friend(l: Link, since: chrono::DateTime<chrono::Utc>) -> Friend {
    let fresh = l.show_status && l.seen_seconds.is_some_and(|s| s <= PRESENCE_TTL);
    let activity = l.activity.as_deref().and_then(Activity::parse);
    let state = match activity {
        Some(Activity::Launcher) if fresh => FriendState::Online,
        Some(_) if fresh => FriendState::Playing,
        _ => FriendState::Offline,
    };
    let playing = state == FriendState::Playing && l.show_stage;
    let stage = l.stage.filter(|_| playing).map(|s| s as u8);
    let last_seen = state == FriendState::Offline && l.show_status && l.show_last_seen;
    Friend {
        player: Author {
            username: l.username,
            display_name: l.display_name,
        },
        friends_since: since,
        state,
        in_menu: playing && stage.is_none(),
        stage,
        stage_seconds: l
            .stage_seconds
            .filter(|_| stage.is_some() && l.show_time)
            .map(|s| s.max(0) as u64),
        last_seen_seconds: l
            .seen_seconds
            .filter(|_| last_seen)
            .map(|s| s.max(0) as u64),
    }
}

pub async fn list(state: &AppState, auth: &Auth) -> ApiResult<FriendList> {
    let db = &state.db;
    let mut out = FriendList {
        friends: vec![],
        incoming: vec![],
        outgoing: vec![],
        blocked: repo::blocked(db, auth.user_id).await?,
        settings: repo::settings(db, auth.user_id).await?,
        limit: MAX_FRIENDS,
    };
    for l in repo::links(db, auth.user_id).await? {
        if let Some(at) = l.accepted_at {
            out.friends.push(friend(l, at.to_utc()));
            continue;
        }
        let list = if l.sent {
            &mut out.outgoing
        } else {
            &mut out.incoming
        };
        list.push(PendingFriend {
            player: Author {
                username: l.username,
                display_name: l.display_name,
            },
            created_at: l.created_at.to_utc(),
        });
    }
    // Who is there first; names are already in order.
    out.friends.sort_by_key(|f| std::cmp::Reverse(f.state));
    Ok(out)
}

async fn other(state: &AppState, auth: &Auth, username: &str) -> ApiResult<users::Model> {
    let user = user_repo::by_username(&state.db, username.trim())
        .await?
        .filter(|u| u.status == AccountStatus::Active.as_str())
        .ok_or_else(|| {
            ApiError::Plain(
                axum::http::StatusCode::NOT_FOUND,
                "unknown_player",
                "there is no player with this name".into(),
            )
        })?;
    if user.id == auth.user_id {
        return Err(ApiError::bad_request("friend_self", "this is you"));
    }
    Ok(user)
}

async fn room(tx: &DatabaseTransaction, user: uuid::Uuid) -> ApiResult<()> {
    if repo::counts(tx, user).await?.0 >= MAX_FRIENDS {
        return Err(ApiError::conflict(
            "friend_limit",
            format!("one of the lists already has {MAX_FRIENDS} friends"),
        ));
    }
    Ok(())
}

async fn befriend(tx: &DatabaseTransaction, auth: &Auth, from: &users::Model) -> ApiResult<()> {
    room(tx, auth.user_id).await?;
    room(tx, from.id).await?;
    repo::accept(tx, from.id, auth.user_id).await?;
    let event = news::Event::FriendAccepted {
        username: &auth.username,
    };
    news::notify_new(tx, from.id, event).await?;
    Ok(())
}

pub async fn request(
    state: &AppState,
    auth: &Auth,
    req: FriendRequest,
) -> ApiResult<FriendRequestAnswer> {
    auth.require_verified()?;
    state.limit(limiter::FRIEND, auth.user_id)?;
    let to = other(state, auth, &req.username).await?;
    let tx = state.db.begin().await?;
    repo::lock(&tx, auth.user_id, to.id).await?;
    let accepted = match repo::pair(&tx, auth.user_id, to.id).await? {
        Pair::Friends => true,
        Pair::Sent => false,
        Pair::Received => {
            befriend(&tx, auth, &to).await?;
            true
        }
        Pair::None => {
            // The same answer for both, so that being blocked is not announced.
            if repo::either_blocked(&tx, auth.user_id, to.id).await?
                || !repo::settings(&tx, to.id).await?.allow_requests
            {
                return Err(ApiError::forbidden(
                    "requests_closed",
                    "this player does not take friend requests",
                ));
            }
            room(&tx, auth.user_id).await?;
            if repo::counts(&tx, auth.user_id).await?.1 >= MAX_SENT {
                return Err(ApiError::conflict(
                    "too_many_friend_requests",
                    "too many of your requests are waiting for an answer",
                ));
            }
            repo::request(&tx, auth.user_id, to.id).await?;
            let event = news::Event::FriendRequest {
                username: &auth.username,
            };
            news::notify_new(&tx, to.id, event).await?;
            false
        }
    };
    tx.commit().await?;
    Ok(FriendRequestAnswer { accepted })
}

pub async fn accept(state: &AppState, auth: &Auth, username: &str) -> ApiResult<()> {
    auth.require_verified()?;
    state.limit(limiter::FRIEND_CHANGE, auth.user_id)?;
    let from = other(state, auth, username).await?;
    let tx = state.db.begin().await?;
    repo::lock(&tx, auth.user_id, from.id).await?;
    match repo::pair(&tx, auth.user_id, from.id).await? {
        Pair::Friends => {}
        Pair::Received => befriend(&tx, auth, &from).await?,
        Pair::Sent | Pair::None => return Err(ApiError::not_found()),
    }
    tx.commit().await?;
    Ok(())
}

/// Declines a request, or takes back one's own. The other player is not told.
pub async fn dismiss(state: &AppState, auth: &Auth, username: &str) -> ApiResult<()> {
    state.limit(limiter::FRIEND_CHANGE, auth.user_id)?;
    let to = other(state, auth, username).await?;
    repo::unlink(&state.db, auth.user_id, to.id, Some(false)).await?;
    Ok(())
}

pub async fn remove(state: &AppState, auth: &Auth, username: &str) -> ApiResult<()> {
    state.limit(limiter::FRIEND_CHANGE, auth.user_id)?;
    let to = other(state, auth, username).await?;
    repo::unlink(&state.db, auth.user_id, to.id, Some(true)).await?;
    forget_unseen(state, auth.user_id).await?;
    forget_unseen(state, to.id).await
}

/// Ends any friendship or request between the two and lets no new one start.
pub async fn block(state: &AppState, auth: &Auth, username: &str) -> ApiResult<()> {
    state.limit(limiter::FRIEND_CHANGE, auth.user_id)?;
    let to = other(state, auth, username).await?;
    let tx = state.db.begin().await?;
    repo::lock(&tx, auth.user_id, to.id).await?;
    repo::unlink(&tx, auth.user_id, to.id, None).await?;
    repo::block(&tx, auth.user_id, to.id).await?;
    tx.commit().await?;
    forget_unseen(state, auth.user_id).await?;
    forget_unseen(state, to.id).await
}

pub async fn unblock(state: &AppState, auth: &Auth, username: &str) -> ApiResult<()> {
    state.limit(limiter::FRIEND_CHANGE, auth.user_id)?;
    // Also for an account that was suspended in the meantime.
    let to = user_repo::by_username(&state.db, username)
        .await?
        .ok_or_else(ApiError::not_found)?;
    repo::unblock(&state.db, auth.user_id, to.id).await?;
    Ok(())
}

pub async fn put_settings(
    state: &AppState,
    auth: &Auth,
    req: FriendSettings,
) -> ApiResult<FriendSettings> {
    state.limit(limiter::FRIEND_CHANGE, auth.user_id)?;
    repo::put_settings(&state.db, auth.user_id, &req).await?;
    if !req.show_status {
        repo::clear_presence(&state.db, auth.user_id).await?;
    }
    Ok(req)
}

/// Without friends there is nobody to show it to.
async fn forget_unseen(state: &AppState, user: uuid::Uuid) -> ApiResult<()> {
    if repo::counts(&state.db, user).await?.0 == 0 {
        repo::clear_presence(&state.db, user).await?;
    }
    Ok(())
}

pub async fn presence(
    state: &AppState,
    auth: &Auth,
    req: PresenceUpdate,
) -> ApiResult<PresenceAnswer> {
    state.limit(limiter::PRESENCE, auth.user_id)?;
    let fits = match req.activity {
        Activity::Stage => req.stage.is_some_and(|s| s < STAGES),
        _ => req.stage.is_none(),
    };
    if !fits {
        return Err(ApiError::field(
            "stage",
            "0 to 23, and only with the activity stage",
        ));
    }
    let db = &state.db;
    let shared = repo::settings(db, auth.user_id).await?.show_status
        && repo::counts(db, auth.user_id).await?.0 > 0;
    if shared {
        repo::put_presence(
            db,
            auth.user_id,
            auth.device_id,
            req.activity,
            req.stage,
            req.seconds.min(LONGEST),
            PRESENCE_TTL,
        )
        .await?;
    }
    Ok(PresenceAnswer { shared })
}

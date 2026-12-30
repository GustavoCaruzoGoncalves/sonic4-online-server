//! Notifications for one player and announcements for everyone.
//!
//! Launchers poll. `notify` is the single place that creates a notification, so a push channel
//! can be added there later.

use crate::entities::{announcements, notifications};
use crate::errors::{ApiError, ApiResult};
use crate::middleware::auth::Auth;
use crate::middleware::body::Paging;
use crate::state::AppState;
use chrono::Utc;
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, PaginatorTrait,
    QueryFilter, QueryOrder, QuerySelect, Set,
};
use sonic4_online_contracts::api::*;
use uuid::Uuid;

/// Stored as the evidence of an achievement whose condition the server itself saw met.
pub const SERVER_VERIFIED: &str = "server_verified";

/// Something an account is told about. Each one maps to a kind that launchers can translate.
pub enum Event<'a> {
    NewDevice {
        name: &'a str,
    },
    Reply {
        username: &'a str,
        excerpt: &'a str,
    },
    Hidden {
        what: &'a str,
        reason: &'a str,
    },
    SaveConflict {
        other_device: &'a str,
    },
    ReportStatus {
        title: &'a str,
        status: ReportStatus,
    },
    WorldRecord {
        stage: u8,
        metric: Metric,
    },
    /// The achievement for registering a score and a time for every stage.
    Contender,
    FriendRequest {
        username: &'a str,
    },
    FriendAccepted {
        username: &'a str,
    },
}

impl Event<'_> {
    fn into_row(self, user: Uuid) -> notifications::ActiveModel {
        // Launchers already out refuse a list with a kind they do not know, so these are of the
        // kind `account`. Without a subject those show the English text; newer ones read `detail`.
        let plain = match &self {
            Self::WorldRecord { stage, metric } => Some((
                "You hold a record",
                "Your result is now first on its board. See Online, Rankings.",
                format!("world_record:{stage}:{}", metric.as_str()),
            )),
            Self::Contender => Some((
                "Achievement confirmed",
                "You registered a score and a time for every stage.",
                "contender".to_owned(),
            )),
            Self::FriendRequest { username } => Some((
                "Friend request",
                "Another player wants to be your friend. See Online, Friends.",
                format!("friend_request:{username}"),
            )),
            Self::FriendAccepted { username } => Some((
                "New friend",
                "A player accepted your friend request. See Online, Friends.",
                format!("friend_accepted:{username}"),
            )),
            _ => None,
        };
        if let Some((title, body, detail)) = plain {
            return notifications::ActiveModel {
                id: Set(Uuid::new_v4()),
                user_id: Set(user),
                kind: Set(NotificationKind::Account.as_str().into()),
                title: Set(title.into()),
                body: Set(body.into()),
                subject: Set(None),
                detail: Set(Some(detail)),
                ..Default::default()
            };
        }
        let (kind, title, body, subject, detail) = match self {
            Self::WorldRecord { .. }
            | Self::Contender
            | Self::FriendRequest { .. }
            | Self::FriendAccepted { .. } => unreachable!("handled above"),
            Self::NewDevice { name } => (
                NotificationKind::Account,
                "New device".to_owned(),
                format!("{name} was linked to your account. If this was not you, remove it and change your password."),
                name,
                None,
            ),
            Self::Reply { username, excerpt } => {
                (NotificationKind::CommentReply, format!("{username} replied to you"), excerpt.to_owned(), username, Some(excerpt))
            }
            Self::Hidden { what, reason } => (
                NotificationKind::Moderation,
                format!("A moderator hid your {what}"),
                format!("Reason: {reason}"),
                what,
                Some(reason),
            ),
            Self::SaveConflict { other_device } => (
                NotificationKind::SyncConflict,
                "Your save needs a decision".to_owned(),
                format!("This device and {other_device} both have new progress. Open Synced progress to choose which one to keep."),
                other_device,
                None,
            ),
            Self::ReportStatus { title, status } => (
                NotificationKind::Report,
                "Your report was updated".to_owned(),
                format!("\"{title}\" is now: {}", status.as_str().replace('_', " ")),
                title,
                Some(status.as_str()),
            ),
        };
        notifications::ActiveModel {
            id: Set(Uuid::new_v4()),
            user_id: Set(user),
            kind: Set(kind.as_str().into()),
            title: Set(title),
            body: Set(body),
            subject: Set(Some(subject.into())),
            detail: Set(detail.map(Into::into)),
            ..Default::default()
        }
    }
}

pub async fn notify<C: ConnectionTrait>(db: &C, user: Uuid, event: Event<'_>) -> Result<(), DbErr> {
    event.into_row(user).insert(db).await?;
    Ok(())
}

/// Skips it while an unread notification of the same kind is waiting.
pub async fn notify_once<C: ConnectionTrait>(
    db: &C,
    user: Uuid,
    event: Event<'_>,
) -> Result<(), DbErr> {
    let row = event.into_row(user);
    let waiting = unread(user)
        .filter(notifications::Column::Kind.eq(row.kind.clone().unwrap()))
        .count(db)
        .await?;
    if waiting == 0 {
        row.insert(db).await?;
    }
    Ok(())
}

/// Skips it while the same words are waiting to be read.
pub async fn notify_new<C: ConnectionTrait>(
    db: &C,
    user: Uuid,
    event: Event<'_>,
) -> Result<(), DbErr> {
    let row = event.into_row(user);
    let waiting = unread(user)
        .filter(notifications::Column::Detail.eq(row.detail.clone().unwrap()))
        .count(db)
        .await?;
    if waiting == 0 {
        row.insert(db).await?;
    }
    Ok(())
}

fn unread(user: Uuid) -> sea_orm::Select<notifications::Entity> {
    notifications::Entity::find()
        .filter(notifications::Column::UserId.eq(user))
        .filter(notifications::Column::ReadAt.is_null())
}

pub async fn unread_count(state: &AppState, auth: &Auth) -> ApiResult<UnreadCount> {
    Ok(UnreadCount {
        unread: unread(auth.user_id).count(&state.db).await?,
    })
}

pub async fn list(state: &AppState, auth: &Auth, paging: Paging) -> ApiResult<Page<Notification>> {
    let query =
        notifications::Entity::find().filter(notifications::Column::UserId.eq(auth.user_id));
    let total = query.clone().count(&state.db).await?;
    let rows = query
        .order_by_desc(notifications::Column::CreatedAt)
        .order_by_asc(notifications::Column::Id)
        .offset(paging.offset())
        .limit(paging.limit())
        .all(&state.db)
        .await?;
    let items = rows
        .into_iter()
        .map(|n| Notification {
            id: n.id,
            kind: NotificationKind::parse(&n.kind).unwrap_or(NotificationKind::Account),
            title: n.title,
            body: n.body,
            subject: n.subject,
            detail: n.detail,
            created_at: n.created_at.to_utc(),
            read: n.read_at.is_some(),
        })
        .collect();
    Ok(paging.wrap(items, total))
}

/// Marks one notification, or all of them, as read.
pub async fn mark_read(state: &AppState, auth: &Auth, id: Option<Uuid>) -> ApiResult<()> {
    let mut update = notifications::Entity::update_many()
        .col_expr(notifications::Column::ReadAt, Expr::value(Utc::now()))
        .filter(notifications::Column::UserId.eq(auth.user_id))
        .filter(notifications::Column::ReadAt.is_null());
    if let Some(id) = id {
        let owned = notifications::Entity::find_by_id(id)
            .filter(notifications::Column::UserId.eq(auth.user_id))
            .count(&state.db)
            .await?;
        if owned == 0 {
            return Err(ApiError::not_found());
        }
        update = update.filter(notifications::Column::Id.eq(id));
    }
    update.exec(&state.db).await?;
    Ok(())
}

pub fn announcement(a: announcements::Model) -> Announcement {
    Announcement {
        id: a.id,
        kind: AnnouncementKind::parse(&a.kind).unwrap_or(AnnouncementKind::News),
        title: a.title,
        body: a.body,
        published_at: a.published_at.to_utc(),
    }
}

pub async fn announcements(state: &AppState, paging: Paging) -> ApiResult<Page<Announcement>> {
    let query = announcements::Entity::find();
    let total = query.clone().count(&state.db).await?;
    let rows = query
        .order_by_desc(announcements::Column::PublishedAt)
        .order_by_asc(announcements::Column::Id)
        .offset(paging.offset())
        .limit(paging.limit())
        .all(&state.db)
        .await?;
    Ok(paging.wrap(rows.into_iter().map(announcement).collect(), total))
}

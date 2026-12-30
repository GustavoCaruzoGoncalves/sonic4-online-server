//! Moderation and administration. Routes check the role; each change leaves a record.

use crate::entities::*;
use crate::errors::{ApiError, ApiResult};
use crate::middleware::auth::Auth;
use crate::middleware::body::Paging;
use crate::repositories::sessions::{revoke, Scope};
use crate::repositories::users as user_repo;
use crate::security::content;
use crate::services::{audit, games as game_service, news, reports as report_service};
use crate::state::AppState;
use chrono::Utc;
use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, ExprTrait, PaginatorTrait,
    QueryFilter, QueryOrder, QuerySelect, Set, TransactionTrait,
};
use sonic4_online_contracts::api::*;
use std::collections::HashMap;
use uuid::Uuid;

pub fn reason(text: &str) -> ApiResult<String> {
    let text = content::clean(text);
    if (3..=500).contains(&text.chars().count()) {
        Ok(text)
    } else {
        Err(ApiError::field("reason", "write 3 to 500 characters"))
    }
}

fn admin_user(u: users::Model) -> AdminUser {
    AdminUser {
        role: Role::parse(&u.role).unwrap_or(Role::User),
        status: AccountStatus::parse(&u.status).unwrap_or(AccountStatus::Suspended),
        id: u.id,
        username: u.username,
        email: u.email,
        email_verified: u.email_verified,
        created_at: u.created_at.to_utc(),
        suspended_reason: u.suspended_reason,
    }
}

pub async fn users(
    state: &AppState,
    search: Option<String>,
    status: Option<AccountStatus>,
    paging: Paging,
) -> ApiResult<Page<AdminUser>> {
    let mut query = users::Entity::find();
    if let Some(text) = search.filter(|s| !s.trim().is_empty()) {
        // `contains` escapes nothing, so wildcards typed by the admin are removed first.
        let text = text.trim().to_lowercase().replace(['%', '_', '\\'], "");
        query = query.filter(
            sea_orm::Condition::any()
                .add(
                    Expr::expr(sea_orm::sea_query::Func::lower(Expr::col(
                        users::Column::Username,
                    )))
                    .like(format!("%{text}%")),
                )
                .add(users::Column::Email.contains(&text)),
        );
    }
    if let Some(status) = status {
        query = query.filter(users::Column::Status.eq(status.as_str()));
    }
    let total = query.clone().count(&state.db).await?;
    let rows = query
        .order_by_desc(users::Column::CreatedAt)
        .order_by_asc(users::Column::Id)
        .offset(paging.offset())
        .limit(paging.limit())
        .all(&state.db)
        .await?;
    Ok(paging.wrap(rows.into_iter().map(admin_user).collect(), total))
}

/// Nobody acts on themselves or on someone of equal or higher role.
async fn subordinate(state: &AppState, auth: &Auth, id: Uuid) -> ApiResult<users::Model> {
    let user = users::Entity::find_by_id(id)
        .one(&state.db)
        .await?
        .ok_or_else(ApiError::not_found)?;
    if user.id == auth.user_id || Role::parse(&user.role).unwrap_or(Role::User) >= auth.role {
        return Err(ApiError::forbidden(
            "forbidden",
            "you cannot change this account",
        ));
    }
    Ok(user)
}

struct Action {
    moderator: Uuid,
    kind: &'static str,
    target: Uuid,
    from: String,
    to: &'static str,
    reason: String,
}

async fn record<C: ConnectionTrait>(db: &C, a: Action) -> ApiResult<()> {
    audit(
        db,
        Some(a.moderator),
        &format!("{}.{}", a.kind, a.to),
        a.target,
        Some(a.reason.clone()),
    )
    .await?;
    moderation_actions::ActiveModel {
        id: Set(Uuid::new_v4()),
        moderator_id: Set(Some(a.moderator)),
        target_kind: Set(a.kind.into()),
        target_id: Set(a.target),
        from_status: Set(a.from),
        to_status: Set(a.to.into()),
        reason: Set(a.reason),
        ..Default::default()
    }
    .insert(db)
    .await?;
    Ok(())
}

pub async fn set_account_status(
    state: &AppState,
    auth: &Auth,
    id: Uuid,
    status: AccountStatus,
    why: &str,
) -> ApiResult<AdminUser> {
    let why = reason(why)?;
    let user = subordinate(state, auth, id).await?;
    let moderator = auth.user_id;
    let updated = state
        .db
        .transaction::<_, _, ApiError>(|tx| {
            Box::pin(async move {
                let suspended = status == AccountStatus::Suspended;
                let row = users::ActiveModel {
                    id: Set(id),
                    status: Set(status.as_str().into()),
                    suspended_reason: Set(suspended.then(|| why.clone())),
                    updated_at: Set(Utc::now().into()),
                    ..Default::default()
                }
                .update(tx)
                .await?;
                if suspended {
                    revoke(tx, Scope::User(id)).await?;
                }
                let to = status.as_str();
                record(
                    tx,
                    Action {
                        moderator,
                        kind: "user",
                        target: id,
                        from: user.status,
                        to,
                        reason: why,
                    },
                )
                .await?;
                Ok(row)
            })
        })
        .await?;
    Ok(admin_user(updated))
}

pub async fn set_role(state: &AppState, auth: &Auth, id: Uuid, role: Role) -> ApiResult<AdminUser> {
    if role == Role::Admin {
        return Err(ApiError::forbidden(
            "forbidden",
            "administrators are created on the server, not through the API",
        ));
    }
    let user = subordinate(state, auth, id).await?;
    let row = users::ActiveModel {
        id: Set(id),
        role: Set(role.as_str().into()),
        updated_at: Set(Utc::now().into()),
        ..Default::default()
    }
    .update(&state.db)
    .await?;
    audit(
        &state.db,
        Some(auth.user_id),
        "user.role",
        id,
        Some(format!("{} -> {}", user.role, role.as_str())),
    )
    .await?;
    Ok(admin_user(row))
}

/// `admin set-role` on the server itself: the only way to create the first administrator.
pub async fn set_role_locally(state: &AppState, username: &str, role: Role) -> ApiResult<()> {
    let user = user_repo::by_username(&state.db, username)
        .await?
        .ok_or_else(ApiError::not_found)?;
    users::ActiveModel {
        id: Set(user.id),
        role: Set(role.as_str().into()),
        ..Default::default()
    }
    .update(&state.db)
    .await?;
    audit(
        &state.db,
        None,
        "user.role",
        user.id,
        Some(format!(
            "{} -> {} (server console)",
            user.role,
            role.as_str()
        )),
    )
    .await?;
    Ok(())
}

pub async fn comments(
    state: &AppState,
    status: Option<ContentStatus>,
    paging: Paging,
) -> ApiResult<Page<ModeratedComment>> {
    let query = comments::Entity::find()
        .filter(comments::Column::Status.eq(status.unwrap_or(ContentStatus::InReview).as_str()));
    let total = query.clone().count(&state.db).await?;
    let rows = query
        .order_by_asc(comments::Column::CreatedAt)
        .order_by_asc(comments::Column::Id)
        .offset(paging.offset())
        .limit(paging.limit())
        .all(&state.db)
        .await?;
    let authors = user_repo::authors(&state.db, rows.iter().filter_map(|c| c.user_id)).await?;
    let flags: HashMap<Uuid, i64> = comment_flags::Entity::find()
        .select_only()
        .column(comment_flags::Column::CommentId)
        .column_as(comment_flags::Column::UserId.count(), "n")
        .filter(comment_flags::Column::CommentId.is_in(rows.iter().map(|c| c.id)))
        .filter(comment_flags::Column::ResolvedAt.is_null())
        .group_by(comment_flags::Column::CommentId)
        .into_tuple::<(Uuid, i64)>()
        .all(&state.db)
        .await?
        .into_iter()
        .collect();
    let items = rows
        .into_iter()
        .map(|c| ModeratedComment {
            id: c.id,
            author: c.user_id.and_then(|u| authors.get(&u).cloned()),
            status: ContentStatus::parse(&c.status).unwrap_or(ContentStatus::Hidden),
            created_at: c.created_at.to_utc(),
            flags: flags.get(&c.id).copied().unwrap_or(0) as u64,
            body: c.body,
        })
        .collect();
    Ok(paging.wrap(items, total))
}

pub async fn moderate_comment(
    state: &AppState,
    auth: &Auth,
    id: Uuid,
    req: ModerateRequest,
) -> ApiResult<()> {
    let why = reason(&req.reason)?;
    let row = comments::Entity::find_by_id(id)
        .one(&state.db)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let moderator = auth.user_id;
    state
        .db
        .transaction::<_, _, ApiError>(|tx| {
            Box::pin(async move {
                comments::ActiveModel {
                    id: Set(id),
                    status: Set(req.status.as_str().into()),
                    ..Default::default()
                }
                .update(tx)
                .await?;
                comment_flags::Entity::update_many()
                    .col_expr(comment_flags::Column::ResolvedAt, Expr::value(Utc::now()))
                    .filter(comment_flags::Column::CommentId.eq(id))
                    .filter(comment_flags::Column::ResolvedAt.is_null())
                    .exec(tx)
                    .await?;
                if let Some(author) = row.user_id {
                    tell_author(tx, author, "comment", req.status, &why).await?;
                }
                let to = req.status.as_str();
                record(
                    tx,
                    Action {
                        moderator,
                        kind: "comment",
                        target: id,
                        from: row.status,
                        to,
                        reason: why,
                    },
                )
                .await
            })
        })
        .await?;
    Ok(())
}

async fn tell_author<C: ConnectionTrait>(
    db: &C,
    author: Uuid,
    what: &str,
    status: ContentStatus,
    why: &str,
) -> ApiResult<()> {
    if matches!(status, ContentStatus::Hidden | ContentStatus::Removed) {
        news::notify(db, author, news::Event::Hidden { what, reason: why }).await?;
    }
    Ok(())
}

pub async fn reviews(
    state: &AppState,
    status: Option<ContentStatus>,
    paging: Paging,
) -> ApiResult<Page<Review>> {
    let mut query = reviews::Entity::find();
    if let Some(status) = status {
        query = query.filter(reviews::Column::Status.eq(status.as_str()));
    }
    let total = query.clone().count(&state.db).await?;
    let rows = query
        .order_by_desc(reviews::Column::UpdatedAt)
        .order_by_asc(reviews::Column::Id)
        .offset(paging.offset())
        .limit(paging.limit())
        .all(&state.db)
        .await?;
    let authors = user_repo::authors(&state.db, rows.iter().map(|r| r.user_id)).await?;
    let items = rows
        .into_iter()
        .filter_map(|r| {
            Some(Review {
                author: authors.get(&r.user_id)?.clone(),
                id: r.id,
                stars: r.stars,
                comment: r.comment,
                status: ContentStatus::parse(&r.status)?,
                created_at: r.created_at.to_utc(),
                updated_at: r.updated_at.to_utc(),
                mine: false,
            })
        })
        .collect();
    Ok(paging.wrap(items, total))
}

pub async fn moderate_review(
    state: &AppState,
    auth: &Auth,
    id: Uuid,
    req: ModerateRequest,
) -> ApiResult<()> {
    let why = reason(&req.reason)?;
    let row = reviews::Entity::find_by_id(id)
        .one(&state.db)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let moderator = auth.user_id;
    state
        .db
        .transaction::<_, _, ApiError>(|tx| {
            Box::pin(async move {
                reviews::ActiveModel {
                    id: Set(id),
                    status: Set(req.status.as_str().into()),
                    ..Default::default()
                }
                .update(tx)
                .await?;
                tell_author(tx, row.user_id, "review", req.status, &why).await?;
                let to = req.status.as_str();
                record(
                    tx,
                    Action {
                        moderator,
                        kind: "review",
                        target: id,
                        from: row.status,
                        to,
                        reason: why,
                    },
                )
                .await
            })
        })
        .await?;
    Ok(())
}

pub async fn reports(
    state: &AppState,
    status: Option<ReportStatus>,
    category: Option<ReportCategory>,
    paging: Paging,
) -> ApiResult<Page<ReportSummary>> {
    let mut query = reports::Entity::find();
    if let Some(s) = status {
        query = query.filter(reports::Column::Status.eq(s.as_str()));
    }
    if let Some(c) = category {
        query = query.filter(reports::Column::Category.eq(c.as_str()));
    }
    let total = query.clone().count(&state.db).await?;
    let rows = query
        .order_by_desc(reports::Column::CreatedAt)
        .order_by_asc(reports::Column::Id)
        .offset(paging.offset())
        .limit(paging.limit())
        .all(&state.db)
        .await?;
    Ok(paging.wrap(rows.iter().map(report_service::summary).collect(), total))
}

async fn find_report(state: &AppState, id: Uuid) -> ApiResult<reports::Model> {
    reports::Entity::find_by_id(id)
        .one(&state.db)
        .await?
        .ok_or_else(ApiError::not_found)
}

pub async fn report(state: &AppState, auth: &Auth, id: Uuid) -> ApiResult<ReportDetail> {
    let row = find_report(state, id).await?;
    // Reports hold data about someone's computer, so reading one is recorded too.
    audit(&state.db, Some(auth.user_id), "report.read", id, None).await?;
    report_service::detail(state, row).await
}

pub async fn attachment(
    state: &AppState,
    auth: &Auth,
    report: Uuid,
    id: Uuid,
) -> ApiResult<String> {
    let file = report_attachments::Entity::find_by_id(id)
        .filter(report_attachments::Column::ReportId.eq(report))
        .one(&state.db)
        .await?
        .ok_or_else(ApiError::not_found)?;
    audit(
        &state.db,
        Some(auth.user_id),
        "report.attachment_read",
        id,
        None,
    )
    .await?;
    let bytes = state.storage.get(&file.storage_key).await?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub async fn set_report_status(
    state: &AppState,
    auth: &Auth,
    id: Uuid,
    status: ReportStatus,
) -> ApiResult<ReportSummary> {
    let old = find_report(state, id).await?;
    let row = reports::ActiveModel {
        id: Set(id),
        status: Set(status.as_str().into()),
        updated_at: Set(Utc::now().into()),
        ..Default::default()
    }
    .update(&state.db)
    .await?;
    audit(
        &state.db,
        Some(auth.user_id),
        "report.status",
        id,
        Some(format!("{} -> {}", old.status, status.as_str())),
    )
    .await?;
    if let (Some(user), true) = (row.user_id, old.status != row.status) {
        news::notify(
            &state.db,
            user,
            news::Event::ReportStatus {
                title: &row.title,
                status,
            },
        )
        .await?;
    }
    Ok(report_service::summary(&row))
}

pub async fn publish_announcement(
    state: &AppState,
    auth: &Auth,
    req: AnnouncementRequest,
) -> ApiResult<Announcement> {
    let title = content::clean_line(&req.title);
    let body = content::clean(&req.body);
    if !(1..=120).contains(&title.chars().count()) {
        return Err(ApiError::field("title", "write 1 to 120 characters"));
    }
    if !(1..=5000).contains(&body.chars().count()) {
        return Err(ApiError::field("body", "write 1 to 5000 characters"));
    }
    let row = announcements::ActiveModel {
        id: Set(Uuid::new_v4()),
        author_id: Set(Some(auth.user_id)),
        kind: Set(req.kind.as_str().into()),
        title: Set(title),
        body: Set(body),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    audit(
        &state.db,
        Some(auth.user_id),
        "announcement.published",
        row.id,
        None,
    )
    .await?;
    Ok(news::announcement(row))
}

pub async fn delete_announcement(state: &AppState, auth: &Auth, id: Uuid) -> ApiResult<()> {
    if announcements::Entity::delete_by_id(id)
        .exec(&state.db)
        .await?
        .rows_affected
        == 0
    {
        return Err(ApiError::not_found());
    }
    audit(
        &state.db,
        Some(auth.user_id),
        "announcement.deleted",
        id,
        None,
    )
    .await?;
    Ok(())
}

/// Creates the version, or updates it when it exists (to fix notes or withdraw it).
pub async fn put_version(
    state: &AppState,
    auth: &Auth,
    slug: &str,
    req: GameVersion,
) -> ApiResult<GameVersion> {
    let game = game_service::by_slug(&state.db, slug).await?;
    let version = content::clean_line(&req.version);
    if !(1..=40).contains(&version.chars().count()) {
        return Err(ApiError::field("version", "write 1 to 40 characters"));
    }
    use game_versions::Column;
    let row = game_versions::Entity::insert(game_versions::ActiveModel {
        id: Set(Uuid::new_v4()),
        game_id: Set(game.id),
        version: Set(version.clone()),
        platform: Set(req.platform.as_str().into()),
        notes: Set(content::clean(&req.notes)),
        available: Set(req.available),
        released_at: Set(req.released_at.into()),
    })
    .on_conflict(
        OnConflict::columns([Column::GameId, Column::Platform, Column::Version])
            .update_columns([Column::Notes, Column::Available, Column::ReleasedAt])
            .to_owned(),
    )
    .exec_with_returning(&state.db)
    .await?;
    audit(
        &state.db,
        Some(auth.user_id),
        "version.saved",
        format!("{version} {}", req.platform.as_str()),
        None,
    )
    .await?;
    Ok(game_service::version(row))
}

pub async fn audit_log(state: &AppState, paging: Paging) -> ApiResult<Page<AuditEntry>> {
    let query = audit_logs::Entity::find();
    let total = query.clone().count(&state.db).await?;
    let rows = query
        .order_by_desc(audit_logs::Column::CreatedAt)
        .order_by_asc(audit_logs::Column::Id)
        .offset(paging.offset())
        .limit(paging.limit())
        .all(&state.db)
        .await?;
    let actors = user_repo::authors(&state.db, rows.iter().filter_map(|r| r.actor_id)).await?;
    let items = rows
        .into_iter()
        .map(|r| AuditEntry {
            at: r.created_at.to_utc(),
            actor: r
                .actor_id
                .and_then(|a| actors.get(&a))
                .map(|a| a.username.clone()),
            action: r.action,
            target: r.target,
            detail: r.detail,
        })
        .collect();
    Ok(paging.wrap(items, total))
}

pub async fn metrics(state: &AppState) -> ApiResult<Metrics> {
    let db = &state.db;
    let published = ContentStatus::Published.as_str();
    Ok(Metrics {
        users: users::Entity::find().count(db).await?,
        verified_users: users::Entity::find()
            .filter(users::Column::EmailVerified.eq(true))
            .count(db)
            .await?,
        suspended_users: users::Entity::find()
            .filter(users::Column::Status.eq("suspended"))
            .count(db)
            .await?,
        active_sessions: sessions::Entity::find()
            .filter(sessions::Column::RevokedAt.is_null())
            .count(db)
            .await?,
        devices: devices::Entity::find().count(db).await?,
        save_versions: save_versions::Entity::find().count(db).await?,
        reviews: reviews::Entity::find()
            .filter(reviews::Column::Status.eq(published))
            .count(db)
            .await?,
        comments: comments::Entity::find()
            .filter(comments::Column::Status.eq(published))
            .count(db)
            .await?,
        comments_waiting: comments::Entity::find()
            .filter(comments::Column::Status.eq(ContentStatus::InReview.as_str()))
            .count(db)
            .await?,
        open_reports: reports::Entity::find()
            .filter(reports::Column::Status.is_in(["open", "triaged", "in_progress"]))
            .count(db)
            .await?,
    })
}

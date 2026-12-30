//! Friendships, blocks and presence. Every read joins several tables, so it is plain SQL.

use sea_orm::prelude::DateTimeWithTimeZone;
use sea_orm::{ConnectionTrait, DbBackend, DbErr, FromQueryResult, Statement, Value};
use sonic4_online_contracts::api::{Activity, Author, FriendSettings};
use uuid::Uuid;

#[derive(Debug, FromQueryResult)]
pub struct Link {
    pub username: String,
    pub display_name: String,
    /// The player whose list this is sent the request.
    pub sent: bool,
    pub created_at: DateTimeWithTimeZone,
    pub accepted_at: Option<DateTimeWithTimeZone>,
    pub show_status: bool,
    pub show_stage: bool,
    pub show_time: bool,
    pub show_last_seen: bool,
    pub activity: Option<String>,
    pub stage: Option<i16>,
    pub stage_seconds: Option<i64>,
    pub seen_seconds: Option<i64>,
}

fn sql(text: &str, values: Vec<Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, text, values)
}

async fn run<C: ConnectionTrait>(db: &C, text: &str, values: Vec<Value>) -> Result<u64, DbErr> {
    Ok(db.execute_raw(sql(text, values)).await?.rows_affected())
}

/// Friends and requests in both directions. Suspended accounts are left out.
pub async fn links<C: ConnectionTrait>(db: &C, user: Uuid) -> Result<Vec<Link>, DbErr> {
    let text = "SELECT u.username, p.display_name, f.requester_id = $1 AS sent,
            f.created_at, f.accepted_at,
            coalesce(s.show_status, true) AS show_status, coalesce(s.show_stage, true) AS show_stage,
            coalesce(s.show_time, true) AS show_time, coalesce(s.show_last_seen, true) AS show_last_seen,
            r.activity, r.stage,
            extract(epoch FROM now() - r.since)::bigint AS stage_seconds,
            extract(epoch FROM now() - r.seen_at)::bigint AS seen_seconds
        FROM friendships f
        JOIN users u ON u.status = 'active'
            AND u.id = CASE WHEN f.requester_id = $1 THEN f.addressee_id ELSE f.requester_id END
        JOIN user_profiles p ON p.user_id = u.id
        LEFT JOIN friend_settings s ON s.user_id = u.id
        LEFT JOIN presence r ON r.user_id = u.id
        WHERE $1 IN (f.requester_id, f.addressee_id)
        ORDER BY lower(u.username)";
    Link::find_by_statement(sql(text, vec![user.into()]))
        .all(db)
        .await
}

pub async fn blocked<C: ConnectionTrait>(db: &C, user: Uuid) -> Result<Vec<Author>, DbErr> {
    let text = "SELECT u.username, p.display_name FROM friend_blocks b
        JOIN users u ON u.id = b.blocked_id JOIN user_profiles p ON p.user_id = u.id
        WHERE b.user_id = $1 ORDER BY lower(u.username)";
    db.query_all_raw(sql(text, vec![user.into()]))
        .await?
        .into_iter()
        .map(|r| {
            Ok(Author {
                username: r.try_get("", "username")?,
                display_name: r.try_get("", "display_name")?,
            })
        })
        .collect()
}

pub async fn settings<C: ConnectionTrait>(db: &C, user: Uuid) -> Result<FriendSettings, DbErr> {
    let text = "SELECT show_status, show_stage, show_time, show_last_seen, allow_requests
        FROM friend_settings WHERE user_id = $1";
    let Some(r) = db.query_one_raw(sql(text, vec![user.into()])).await? else {
        return Ok(FriendSettings::default());
    };
    Ok(FriendSettings {
        show_status: r.try_get("", "show_status")?,
        show_stage: r.try_get("", "show_stage")?,
        show_time: r.try_get("", "show_time")?,
        show_last_seen: r.try_get("", "show_last_seen")?,
        allow_requests: r.try_get("", "allow_requests")?,
    })
}

pub async fn put_settings<C: ConnectionTrait>(
    db: &C,
    user: Uuid,
    s: &FriendSettings,
) -> Result<(), DbErr> {
    let text = "INSERT INTO friend_settings
            (user_id, show_status, show_stage, show_time, show_last_seen, allow_requests)
        VALUES ($1, $2, $3, $4, $5, $6)
        ON CONFLICT (user_id) DO UPDATE SET show_status = $2, show_stage = $3, show_time = $4,
            show_last_seen = $5, allow_requests = $6, updated_at = now()";
    let values = vec![
        user.into(),
        s.show_status.into(),
        s.show_stage.into(),
        s.show_time.into(),
        s.show_last_seen.into(),
        s.allow_requests.into(),
    ];
    run(db, text, values).await.map(|_| ())
}

/// Holds both accounts until the transaction ends, so two changes of the same pair, or of the
/// same list, happen one after the other.
pub async fn lock<C: ConnectionTrait>(db: &C, a: Uuid, b: Uuid) -> Result<(), DbErr> {
    let text = "SELECT id FROM users WHERE id IN ($1, $2) ORDER BY id FOR NO KEY UPDATE";
    db.query_all_raw(sql(text, vec![a.into(), b.into()]))
        .await
        .map(|_| ())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pair {
    None,
    Friends,
    /// The first player asked.
    Sent,
    /// The second one did.
    Received,
}

pub async fn pair<C: ConnectionTrait>(db: &C, user: Uuid, other: Uuid) -> Result<Pair, DbErr> {
    let text =
        "SELECT requester_id = $1 AS sent, accepted_at IS NOT NULL AS accepted FROM friendships
        WHERE (requester_id = $1 AND addressee_id = $2) OR (requester_id = $2 AND addressee_id = $1)";
    let row = db
        .query_one_raw(sql(text, vec![user.into(), other.into()]))
        .await?;
    Ok(match row {
        None => Pair::None,
        Some(r) if r.try_get("", "accepted")? => Pair::Friends,
        Some(r) if r.try_get("", "sent")? => Pair::Sent,
        Some(_) => Pair::Received,
    })
}

/// Friends, and requests sent and still open.
pub async fn counts<C: ConnectionTrait>(db: &C, user: Uuid) -> Result<(u64, u64), DbErr> {
    let text = "SELECT count(*) FILTER (WHERE accepted_at IS NOT NULL) AS friends,
            count(*) FILTER (WHERE accepted_at IS NULL AND requester_id = $1) AS sent
        FROM friendships WHERE $1 IN (requester_id, addressee_id)";
    let Some(r) = db.query_one_raw(sql(text, vec![user.into()])).await? else {
        return Ok((0, 0));
    };
    Ok((
        r.try_get::<i64>("", "friends")? as u64,
        r.try_get::<i64>("", "sent")? as u64,
    ))
}

pub async fn either_blocked<C: ConnectionTrait>(db: &C, a: Uuid, b: Uuid) -> Result<bool, DbErr> {
    let text = "SELECT 1 FROM friend_blocks
        WHERE (user_id = $1 AND blocked_id = $2) OR (user_id = $2 AND blocked_id = $1)";
    Ok(db
        .query_one_raw(sql(text, vec![a.into(), b.into()]))
        .await?
        .is_some())
}

pub async fn request<C: ConnectionTrait>(db: &C, from: Uuid, to: Uuid) -> Result<(), DbErr> {
    let text = "INSERT INTO friendships (requester_id, addressee_id) VALUES ($1, $2)";
    run(db, text, vec![from.into(), to.into()])
        .await
        .map(|_| ())
}

pub async fn accept<C: ConnectionTrait>(db: &C, from: Uuid, to: Uuid) -> Result<u64, DbErr> {
    let text = "UPDATE friendships SET accepted_at = now()
        WHERE requester_id = $1 AND addressee_id = $2 AND accepted_at IS NULL";
    run(db, text, vec![from.into(), to.into()]).await
}

/// Ends a friendship, or takes back or declines a request.
pub async fn unlink<C: ConnectionTrait>(
    db: &C,
    a: Uuid,
    b: Uuid,
    accepted: Option<bool>,
) -> Result<u64, DbErr> {
    let text = "DELETE FROM friendships
        WHERE ((requester_id = $1 AND addressee_id = $2) OR (requester_id = $2 AND addressee_id = $1))
        AND ($3::boolean IS NULL OR (accepted_at IS NOT NULL) = $3)";
    run(db, text, vec![a.into(), b.into(), accepted.into()]).await
}

pub async fn block<C: ConnectionTrait>(db: &C, user: Uuid, other: Uuid) -> Result<(), DbErr> {
    let text =
        "INSERT INTO friend_blocks (user_id, blocked_id) VALUES ($1, $2) ON CONFLICT DO NOTHING";
    run(db, text, vec![user.into(), other.into()])
        .await
        .map(|_| ())
}

pub async fn unblock<C: ConnectionTrait>(db: &C, user: Uuid, other: Uuid) -> Result<u64, DbErr> {
    let text = "DELETE FROM friend_blocks WHERE user_id = $1 AND blocked_id = $2";
    run(db, text, vec![user.into(), other.into()]).await
}

/// Replaces what the player was doing. The launcher says nothing over a game that is running on
/// another device.
pub async fn put_presence<C: ConnectionTrait>(
    db: &C,
    user: Uuid,
    device: Uuid,
    activity: Activity,
    stage: Option<u8>,
    seconds: u32,
    ttl: i64,
) -> Result<(), DbErr> {
    let text = "INSERT INTO presence AS p (user_id, device_id, activity, stage, since, seen_at)
        VALUES ($1, $2, $3, $4, now() - make_interval(secs => $5), now())
        ON CONFLICT (user_id) DO UPDATE SET device_id = excluded.device_id,
            activity = excluded.activity, stage = excluded.stage, since = excluded.since,
            seen_at = excluded.seen_at
        WHERE excluded.activity <> 'launcher' OR p.activity = 'launcher'
            OR p.device_id = excluded.device_id OR p.seen_at < now() - make_interval(secs => $6)";
    let values = vec![
        user.into(),
        device.into(),
        activity.as_str().into(),
        stage.map(i16::from).into(),
        f64::from(seconds).into(),
        (ttl as f64).into(),
    ];
    run(db, text, values).await.map(|_| ())
}

pub async fn clear_presence<C: ConnectionTrait>(db: &C, user: Uuid) -> Result<(), DbErr> {
    run(
        db,
        "DELETE FROM presence WHERE user_id = $1",
        vec![user.into()],
    )
    .await
    .map(|_| ())
}

pub async fn forget_old_presence<C: ConnectionTrait>(db: &C, days: i32) -> Result<(), DbErr> {
    let text = "DELETE FROM presence WHERE seen_at < now() - make_interval(days => $1)";
    run(db, text, vec![days.into()]).await.map(|_| ())
}

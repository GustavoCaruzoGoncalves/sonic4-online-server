//! Leaderboard reads. Positions need window functions, which the query builder cannot write.

use sea_orm::prelude::DateTimeWithTimeZone;
use sea_orm::{ConnectionTrait, DbBackend, DbErr, FromQueryResult, Statement, Value};
use uuid::Uuid;

#[derive(Debug, FromQueryResult)]
pub struct Row {
    pub user_id: Uuid,
    pub username: String,
    pub display_name: String,
    pub position: i64,
    pub rank: i64,
    pub value: i64,
    pub super_sonic: bool,
    pub tag: i16,
    pub achieved_at: DateTimeWithTimeZone,
}

#[derive(Debug, FromQueryResult)]
pub struct Record {
    pub board: i16,
    pub rank: i64,
    pub players: i64,
    pub value: i64,
    pub super_sonic: bool,
    pub achieved_at: DateTimeWithTimeZone,
}

/// Suspended accounts keep their results but leave the boards.
const RANKED: &str =
    "SELECT e.user_id, u.username, p.display_name, e.value, e.super_sonic, e.tag, e.achieved_at,
        rank() OVER (ORDER BY e.sort_key) AS rank,
        row_number() OVER (ORDER BY e.sort_key, e.received_at, e.user_id) AS position
    FROM leaderboard_entries e
    JOIN users u ON u.id = e.user_id AND u.status = 'active'
    JOIN user_profiles p ON p.user_id = e.user_id
    WHERE e.game_id = $1 AND e.board = $2";

fn sql(text: String, values: Vec<Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, text, values)
}

pub async fn page<C: ConnectionTrait>(
    db: &C,
    game: Uuid,
    board: i16,
    start: i64,
    count: i64,
) -> Result<Vec<Row>, DbErr> {
    let text =
        format!("SELECT * FROM ({RANKED}) r WHERE position >= $3 ORDER BY position LIMIT $4");
    Row::find_by_statement(sql(
        text,
        vec![game.into(), board.into(), start.into(), count.into()],
    ))
    .all(db)
    .await
}

pub async fn of_user<C: ConnectionTrait>(
    db: &C,
    game: Uuid,
    board: i16,
    user: Uuid,
) -> Result<Option<Row>, DbErr> {
    let text = format!("SELECT * FROM ({RANKED}) r WHERE user_id = $3");
    Row::find_by_statement(sql(text, vec![game.into(), board.into(), user.into()]))
        .one(db)
        .await
}

/// The player and their friends, in the order of the whole board.
pub async fn of_friends<C: ConnectionTrait>(
    db: &C,
    game: Uuid,
    board: i16,
    user: Uuid,
) -> Result<Vec<Row>, DbErr> {
    let text = format!(
        "SELECT * FROM ({RANKED}) r WHERE user_id = $3 OR user_id IN (
            SELECT CASE WHEN requester_id = $3 THEN addressee_id ELSE requester_id END
            FROM friendships WHERE $3 IN (requester_id, addressee_id) AND accepted_at IS NOT NULL)
        ORDER BY position"
    );
    Row::find_by_statement(sql(text, vec![game.into(), board.into(), user.into()]))
        .all(db)
        .await
}

/// Players on each board that has any.
pub async fn players<C: ConnectionTrait>(db: &C, game: Uuid) -> Result<Vec<(i16, i64)>, DbErr> {
    let text = "SELECT e.board, count(*) AS n FROM leaderboard_entries e
        JOIN users u ON u.id = e.user_id AND u.status = 'active'
        WHERE e.game_id = $1 GROUP BY e.board";
    db.query_all_raw(sql(text.into(), vec![game.into()]))
        .await?
        .into_iter()
        .map(|r| Ok((r.try_get("", "board")?, r.try_get("", "n")?)))
        .collect()
}

/// Every entry of one player with its place.
pub async fn records<C: ConnectionTrait>(
    db: &C,
    game: Uuid,
    user: Uuid,
) -> Result<Vec<Record>, DbErr> {
    let text = "SELECT e.board, e.value, e.super_sonic, e.achieved_at,
            1 + count(o.user_id) FILTER (WHERE o.sort_key < e.sort_key) AS rank,
            count(o.user_id) AS players
        FROM leaderboard_entries e
        JOIN (leaderboard_entries o JOIN users u ON u.id = o.user_id AND u.status = 'active')
            ON o.game_id = e.game_id AND o.board = e.board
        WHERE e.game_id = $1 AND e.user_id = $2
        GROUP BY e.board, e.value, e.super_sonic, e.achieved_at
        ORDER BY e.board";
    Record::find_by_statement(sql(text.into(), vec![game.into(), user.into()]))
        .all(db)
        .await
}

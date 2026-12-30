//! Results and leaderboards.
//!
//! The game runs on the player's machine, so a result cannot be proven. What is done: only
//! results the game can produce are accepted, one that is unlikely waits for a moderator, the
//! server decides every position, record and unlock, and everything received is kept.

use crate::entities::{leaderboard_entries, score_submissions, user_achievements, users};
use crate::errors::{ApiError, ApiResult};
use crate::middleware::auth::Auth;
use crate::middleware::body::Paging;
use crate::repositories::{rankings as repo, users as user_repo};
use crate::security::{content, limiter};
use crate::services::{audit, games, news};
use crate::state::AppState;
use chrono::{DateTime, Duration, TimeZone, Utc};
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseTransaction, EntityTrait,
    PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, Set, TransactionTrait,
};
use sonic4_online_contracts::api::*;
use sonic4_online_contracts::rankings::{self as rules, Board};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// Ten seconds: no act can be crossed in less.
const SHORTEST_ACT: u32 = 600;
/// Far above what an act gives, even with every bonus and a long stay.
const UNLIKELY_SCORE: u32 = 5_000_000;

fn reject(id: Uuid, reason: &str) -> ResultOutcome {
    ResultOutcome {
        id,
        status: ResultStatus::Rejected,
        reason: Some(reason.into()),
        duplicate: false,
        personal_best: false,
        world_record: false,
        rank: None,
    }
}

/// What the game itself can never produce.
fn impossible(r: &StageResult) -> Option<&'static str> {
    if r.stage >= rules::STAGES {
        return Some("unknown_stage");
    }
    let in_range = match r.metric {
        // The save keeps scores divided by ten.
        Metric::Score => r.value <= rules::MAX_SCORE && r.value.is_multiple_of(10),
        Metric::Time => (1..rules::NO_TIME).contains(&r.value),
    };
    if !in_range {
        return Some("value_out_of_range");
    }
    if r.time_frames.is_some_and(|t| t == 0 || t > rules::NO_TIME) {
        return Some("time_out_of_range");
    }
    if let Some(p) = &r.parts {
        // 000B43E4 in the game: the ring bonus stops at 99,900 and the sum at the highest score.
        let sum = u64::from(p.base) + u64::from(p.ring_bonus) + u64::from(p.time_bonus);
        let adds_up = sum.min(rules::MAX_SCORE.into()) / 10 * 10 == u64::from(r.value);
        let rings = p.ring_bonus <= 99_900 && p.ring_bonus % 100 == 0;
        if r.metric != Metric::Score || !adds_up || !rings {
            return Some("score_does_not_add_up");
        }
    }
    if r.super_sonic && r.stage >= rules::ACTS {
        return Some("no_super_sonic_here");
    }
    if r.abilities & !rules::ABILITY_MASK != 0 {
        return Some("unknown_abilities");
    }
    None
}

/// Possible, but worth a look before it is ranked.
async fn suspicious<C: ConnectionTrait>(
    db: &C,
    auth: &Auth,
    r: &StageResult,
    achieved_at: DateTime<Utc>,
) -> ApiResult<Option<&'static str>> {
    if r.metric == Metric::Time && r.stage < rules::ACTS && r.value < SHORTEST_ACT {
        return Ok(Some("too_fast"));
    }
    if r.metric == Metric::Score && r.value > UNLIKELY_SCORE {
        return Ok(Some("unusual_score"));
    }
    // One device plays one act at a time. Half the length allows for a clock that was adjusted.
    let elapsed = match r.metric {
        Metric::Time if r.stage < rules::ACTS => Some(r.value),
        _ => r.time_frames,
    };
    if let (ResultSource::ActResult, Some(frames)) = (r.source, elapsed) {
        let half = Duration::milliseconds(i64::from(frames) * 1000 / 60 / 2);
        use score_submissions::Column;
        let overlapping = score_submissions::Entity::find()
            .filter(Column::UserId.eq(auth.user_id))
            .filter(Column::DeviceId.eq(auth.device_id))
            .filter(Column::Source.eq(ResultSource::ActResult.as_str()))
            .filter(Column::AchievedAt.gt(achieved_at - half))
            .filter(Column::AchievedAt.lte(achieved_at))
            .count(db)
            .await?;
        if overlapping > 0 {
            return Ok(Some("overlapping_acts"));
        }
    }
    Ok(None)
}

fn status_of(row: &score_submissions::Model) -> ResultStatus {
    ResultStatus::parse(&row.status).unwrap_or(ResultStatus::Held)
}

async fn stored<C: ConnectionTrait>(
    db: &C,
    row: &score_submissions::Model,
    id: Uuid,
    duplicate: bool,
) -> ApiResult<ResultOutcome> {
    let status = status_of(row);
    let metric = Metric::parse(&row.metric).unwrap_or(Metric::Score);
    let board = rules::boards_of(row.stage as u8, metric, row.super_sonic)
        .first()
        .copied();
    let rank = match board {
        Some(board) if status == ResultStatus::Accepted => {
            repo::of_user(db, row.game_id, board as i16, row.user_id)
                .await?
                .map(|r| r.rank as u64)
        }
        _ => None,
    };
    Ok(ResultOutcome {
        id,
        status,
        reason: row.reason.clone(),
        duplicate,
        personal_best: row.personal_best,
        world_record: row.world_record,
        rank,
    })
}

fn same_result(row: &score_submissions::Model, r: &StageResult) -> bool {
    row.stage == i16::from(r.stage)
        && row.metric == r.metric.as_str()
        && row.value == r.value as i32
        && row.super_sonic == r.super_sonic
}

pub async fn submit(
    state: &AppState,
    auth: &Auth,
    slug: &str,
    req: SubmitResultsRequest,
) -> ApiResult<SubmitResultsResponse> {
    auth.require_verified()?;
    if req.results.is_empty() || req.results.len() > rules::MAX_BATCH {
        return Err(ApiError::field("results", "send 1 to 20 results"));
    }
    for _ in &req.results {
        state.limit(limiter::RESULTS, auth.user_id)?;
    }
    let game = games::by_slug(&state.db, slug).await?.id;
    let (mut results, mut unlocked) = (Vec::with_capacity(req.results.len()), Vec::new());
    for result in req.results {
        let (auth, user) = (auth.clone(), auth.user_id);
        // One transaction each: a bad result does not hold back the others.
        let (outcome, contender) = state
            .db
            .transaction::<_, _, ApiError>(|tx| {
                Box::pin(async move {
                    // Results of one player are taken in turns.
                    users::Entity::find_by_id(auth.user_id)
                        .lock_exclusive()
                        .one(tx)
                        .await?;
                    let outcome = register(tx, &auth, game, result).await?;
                    let counts = matches!(
                        outcome.status,
                        ResultStatus::Accepted | ResultStatus::Unranked
                    );
                    let contender =
                        counts && contender(tx, auth.user_id, game, Some(auth.device_id)).await?;
                    Ok((outcome, contender))
                })
            })
            .await?;
        if outcome.status == ResultStatus::Held || outcome.status == ResultStatus::Rejected {
            tracing::warn!(user = %user, submission = %outcome.id, reason = outcome.reason.as_deref(), "result not ranked");
        }
        results.push(outcome);
        if contender {
            unlocked.push(rules::CONTENDER);
        }
    }
    Ok(SubmitResultsResponse { results, unlocked })
}

async fn register(
    tx: &DatabaseTransaction,
    auth: &Auth,
    game: Uuid,
    r: StageResult,
) -> ApiResult<ResultOutcome> {
    if let Some(row) = score_submissions::Entity::find_by_id((auth.user_id, r.id))
        .one(tx)
        .await?
    {
        return if same_result(&row, &r) {
            stored(tx, &row, r.id, true).await
        } else {
            Ok(reject(r.id, "id_already_used"))
        };
    }
    if let Some(why) = impossible(&r) {
        return Ok(reject(r.id, why));
    }
    if r.source == ResultSource::RankingUpload {
        // The Rankings screen sends a record of the save once per form, and usually after the
        // act itself was reported: the first registration stands, with its status.
        use score_submissions::Column;
        let known = score_submissions::Entity::find()
            .filter(Column::UserId.eq(auth.user_id))
            .filter(Column::GameId.eq(game))
            .filter(Column::Stage.eq(i16::from(r.stage)))
            .filter(Column::Metric.eq(r.metric.as_str()))
            .filter(Column::Value.eq(r.value as i32))
            .filter(Column::SuperSonic.eq(r.super_sonic))
            .order_by_asc(Column::ReceivedAt)
            .one(tx)
            .await?;
        if let Some(row) = known {
            return stored(tx, &row, r.id, true).await;
        }
    }
    let now = Utc::now();
    let achieved_at = Utc
        .timestamp_millis_opt(r.achieved_at)
        .single()
        .filter(|t| t.timestamp() >= crate::services::achievements::EARLIEST)
        .unwrap_or(now)
        .min(now);
    let (status, reason) = match suspicious(tx, auth, &r, achieved_at).await? {
        Some(why) => (ResultStatus::Held, Some(why.to_owned())),
        None if r.abilities != 0 => (ResultStatus::Unranked, Some("added_moves".to_owned())),
        None => (ResultStatus::Accepted, None),
    };
    let row = score_submissions::ActiveModel {
        user_id: Set(auth.user_id),
        id: Set(r.id),
        game_id: Set(game),
        stage: Set(i16::from(r.stage)),
        metric: Set(r.metric.as_str().into()),
        value: Set(r.value as i32),
        super_sonic: Set(r.super_sonic),
        time_frames: Set(r.time_frames.map(|t| t as i32)),
        ring_bonus: Set(r.parts.as_ref().map(|p| p.ring_bonus as i32)),
        time_bonus: Set(r.parts.as_ref().map(|p| p.time_bonus as i32)),
        abilities: Set(i16::from(r.abilities)),
        tag: Set(i16::from(r.tag)),
        source: Set(r.source.as_str().into()),
        status: Set(status.as_str().into()),
        reason: Set(reason),
        personal_best: Set(false),
        world_record: Set(false),
        device_id: Set(Some(auth.device_id)),
        game_version: Set(content::clean_line(&r.game_version)
            .chars()
            .take(40)
            .collect()),
        achieved_at: Set(achieved_at.into()),
        received_at: Set(now.into()),
    }
    .insert(tx)
    .await?;
    let row = match status {
        ResultStatus::Accepted => rank(tx, row).await?,
        _ => row,
    };
    stored(tx, &row, r.id, false).await
}

/// Puts an accepted result on its boards where it beats what the player has there.
async fn rank(
    tx: &DatabaseTransaction,
    row: score_submissions::Model,
) -> ApiResult<score_submissions::Model> {
    let metric = Metric::parse(&row.metric).unwrap_or(Metric::Score);
    let boards = rules::boards_of(row.stage as u8, metric, row.super_sonic);
    let main = boards[0] as i16;
    let led = repo::of_user(tx, row.game_id, main, row.user_id)
        .await?
        .is_some_and(|r| r.rank == 1);
    let mut best = false;
    for (i, board) in boards.iter().enumerate() {
        let better = place(tx, *board, &row).await?;
        // The first board is the stage's own, for any form.
        best |= better && i == 0;
    }
    if !best {
        return Ok(row);
    }
    if metric == Metric::Score {
        total(tx, row.user_id, row.game_id).await?;
    }
    let first = repo::of_user(tx, row.game_id, main, row.user_id)
        .await?
        .is_some_and(|r| r.rank == 1);
    let (user, stage) = (row.user_id, row.stage);
    let mut change: score_submissions::ActiveModel = row.into();
    change.personal_best = Set(true);
    change.world_record = Set(first);
    let row = change.update(tx).await?;
    // Worth a message only when somebody was overtaken: an empty board has 48 firsts to give.
    if first && !led && repo::page(tx, row.game_id, main, 1, 2).await?.len() > 1 {
        news::notify(
            tx,
            user,
            news::Event::WorldRecord {
                stage: stage as u8,
                metric,
            },
        )
        .await?;
    }
    Ok(row)
}

async fn place(
    tx: &DatabaseTransaction,
    board: u16,
    row: &score_submissions::Model,
) -> ApiResult<bool> {
    let lower = Board::from_id(board).is_some_and(Board::lower_is_better);
    let value = i64::from(row.value);
    let sort_key = if lower { value } else { -value };
    let old = leaderboard_entries::Entity::find_by_id((row.game_id, board as i16, row.user_id))
        .one(tx)
        .await?;
    if old.is_some_and(|o| o.sort_key <= sort_key) {
        return Ok(false);
    }
    put(
        tx,
        leaderboard_entries::Model {
            game_id: row.game_id,
            board: board as i16,
            user_id: row.user_id,
            value,
            sort_key,
            super_sonic: row.super_sonic,
            tag: row.tag,
            submission_id: Some(row.id),
            achieved_at: row.achieved_at,
            received_at: row.received_at,
        },
    )
    .await?;
    Ok(true)
}

async fn put(tx: &DatabaseTransaction, entry: leaderboard_entries::Model) -> ApiResult<()> {
    use leaderboard_entries::Column;
    let entry: leaderboard_entries::ActiveModel = entry.into();
    leaderboard_entries::Entity::insert(entry.reset_all())
        .on_conflict(
            OnConflict::columns([Column::GameId, Column::Board, Column::UserId])
                .update_columns([
                    Column::Value,
                    Column::SortKey,
                    Column::SuperSonic,
                    Column::Tag,
                    Column::SubmissionId,
                    Column::AchievedAt,
                    Column::ReceivedAt,
                ])
                .to_owned(),
        )
        .exec_without_returning(tx)
        .await?;
    Ok(())
}

/// Adds up the player's best score of each stage.
async fn total(tx: &DatabaseTransaction, user: Uuid, game: Uuid) -> ApiResult<()> {
    let boards = (0..rules::STAGES).filter_map(|s| {
        Board {
            stage: Some(s),
            metric: Metric::Score,
            form: RecordForm::Any,
        }
        .id()
    });
    use leaderboard_entries::Column;
    let rows = leaderboard_entries::Entity::find()
        .filter(Column::UserId.eq(user))
        .filter(Column::GameId.eq(game))
        .filter(Column::Board.is_in(boards.map(|b| b as i16)))
        .all(tx)
        .await?;
    let Some(last) = rows.iter().max_by_key(|r| r.received_at) else {
        leaderboard_entries::Entity::delete_by_id((game, rules::TOTAL_BOARD as i16, user))
            .exec(tx)
            .await?;
        return Ok(());
    };
    let value: i64 = rows.iter().map(|r| r.value).sum();
    put(
        tx,
        leaderboard_entries::Model {
            board: rules::TOTAL_BOARD as i16,
            value,
            sort_key: -value,
            super_sonic: false,
            tag: 0,
            submission_id: None,
            ..last.clone()
        },
    )
    .await
}

/// How many of the 48 records of "Contender" the player has registered.
pub async fn contender_records<C: ConnectionTrait>(
    db: &C,
    user: Uuid,
    game: Uuid,
) -> ApiResult<u32> {
    use score_submissions::Column;
    let found: Vec<(i16, String)> = score_submissions::Entity::find()
        .select_only()
        .column(Column::Stage)
        .column(Column::Metric)
        .distinct()
        .filter(Column::UserId.eq(user))
        .filter(Column::GameId.eq(game))
        .filter(Column::Status.is_in([
            ResultStatus::Accepted.as_str(),
            ResultStatus::Unranked.as_str(),
        ]))
        .into_tuple()
        .all(db)
        .await?;
    Ok(found.len() as u32)
}

/// The game's own condition: a score and a time registered for every stage. True when this
/// call unlocked the achievement.
async fn contender(
    tx: &DatabaseTransaction,
    user: Uuid,
    game: Uuid,
    device: Option<Uuid>,
) -> ApiResult<bool> {
    let key = (user, game, rules::CONTENDER as i32);
    let old = user_achievements::Entity::find_by_id(key).one(tx).await?;
    let verified = news::SERVER_VERIFIED;
    if old.as_ref().is_some_and(|o| o.evidence == verified)
        || contender_records(tx, user, game).await? < rules::CONTENDER_RECORDS
    {
        return Ok(false);
    }
    let now = Utc::now();
    if let Some(old) = old {
        let mut row: user_achievements::ActiveModel = old.into();
        row.evidence = Set(verified.into());
        row.update(tx).await?;
        return Ok(false);
    }
    user_achievements::ActiveModel {
        user_id: Set(user),
        game_id: Set(game),
        trophy_id: Set(rules::CONTENDER as i32),
        unlocked_at: Set(now.into()),
        recorded_at: Set(now.into()),
        device_id: Set(device),
        evidence: Set(verified.into()),
    }
    .insert(tx)
    .await?;
    news::notify(tx, user, news::Event::Contender).await?;
    Ok(true)
}

fn info(id: u16, players: u64) -> Option<BoardInfo> {
    let board = Board::from_id(id)?;
    Some(BoardInfo {
        board: id,
        stage: board.stage,
        metric: board.metric,
        form: board.form,
        lower_is_better: board.lower_is_better(),
        players,
    })
}

pub async fn boards(state: &AppState, slug: &str) -> ApiResult<Vec<BoardInfo>> {
    let game = games::by_slug(&state.db, slug).await?.id;
    let players: HashMap<i16, i64> = repo::players(&state.db, game).await?.into_iter().collect();
    Ok((0..=rules::TOTAL_BOARD)
        .filter_map(|b| info(b, players.get(&(b as i16)).copied().unwrap_or(0) as u64))
        .collect())
}

fn entry(r: repo::Row, viewer: Option<Uuid>) -> RankingEntry {
    RankingEntry {
        position: r.position as u64,
        rank: r.rank as u64,
        mine: viewer == Some(r.user_id),
        username: r.username,
        display_name: r.display_name,
        value: r.value as u64,
        super_sonic: r.super_sonic,
        tag: r.tag as u8,
        achieved_at: r.achieved_at.to_utc(),
    }
}

/// The player and their friends on one board, with their places among everybody.
pub async fn friends_board(
    state: &AppState,
    auth: &Auth,
    slug: &str,
    id: u16,
) -> ApiResult<Ranking> {
    let game = games::by_slug(&state.db, slug).await?.id;
    if Board::from_id(id).is_none() {
        return Err(ApiError::not_found());
    }
    let user = auth.user_id;
    let entries: Vec<_> = repo::of_friends(&state.db, game, id as i16, user)
        .await?
        .into_iter()
        .map(|r| entry(r, Some(user)))
        .collect();
    Ok(Ranking {
        board: info(id, entries.len() as u64).ok_or_else(ApiError::not_found)?,
        start: 1,
        mine: entries.iter().find(|e| e.mine).cloned(),
        entries,
    })
}

pub async fn board(
    state: &AppState,
    viewer: Option<&Auth>,
    slug: &str,
    id: u16,
    start: u64,
    count: u64,
) -> ApiResult<Ranking> {
    let game = games::by_slug(&state.db, slug).await?.id;
    if Board::from_id(id).is_none() {
        return Err(ApiError::not_found());
    }
    let db = &state.db;
    let players = repo::players(db, game)
        .await?
        .into_iter()
        .find(|(b, _)| *b == id as i16)
        .map_or(0, |(_, n)| n as u64);
    let viewer = viewer.map(|a| a.user_id);
    let entry = |r| entry(r, viewer);
    let start = start.clamp(1, i64::MAX as u64 / 2);
    let entries = repo::page(
        db,
        game,
        id as i16,
        start as i64,
        count.clamp(1, 100) as i64,
    )
    .await?
    .into_iter()
    .map(entry)
    .collect();
    let mine = match viewer {
        Some(user) => repo::of_user(db, game, id as i16, user).await?.map(entry),
        None => None,
    };
    Ok(Ranking {
        board: info(id, players).ok_or_else(ApiError::not_found)?,
        start,
        entries,
        mine,
    })
}

async fn records_of(
    state: &AppState,
    slug: &str,
    author: Author,
    user: Uuid,
) -> ApiResult<PlayerRankings> {
    let game = games::by_slug(&state.db, slug).await?.id;
    let mut records: Vec<PersonalRecord> = repo::records(&state.db, game, user)
        .await?
        .into_iter()
        .filter_map(|r| {
            Some(PersonalRecord {
                board: info(r.board as u16, r.players as u64)?,
                rank: r.rank as u64,
                value: r.value as u64,
                super_sonic: r.super_sonic,
                achieved_at: r.achieved_at.to_utc(),
            })
        })
        .collect();
    let total = records
        .iter()
        .position(|r| r.board.stage.is_none())
        .map(|i| records.remove(i));
    Ok(PlayerRankings {
        username: author.username,
        display_name: author.display_name,
        total,
        records,
    })
}

async fn author(state: &AppState, user: Uuid) -> ApiResult<Author> {
    user_repo::authors(&state.db, [user])
        .await?
        .remove(&user)
        .ok_or_else(ApiError::not_found)
}

pub async fn mine(state: &AppState, auth: &Auth, slug: &str) -> ApiResult<PlayerRankings> {
    records_of(
        state,
        slug,
        author(state, auth.user_id).await?,
        auth.user_id,
    )
    .await
}

/// Another player's records, all in one place: only when the profile shows progress. The same
/// answer as for an unknown name otherwise.
pub async fn player(state: &AppState, slug: &str, username: &str) -> ApiResult<PlayerRankings> {
    let user = user_repo::by_username(&state.db, username)
        .await?
        .filter(|u| u.status == AccountStatus::Active.as_str())
        .ok_or_else(ApiError::not_found)?;
    let profile = crate::entities::user_profiles::Entity::find_by_id(user.id)
        .one(&state.db)
        .await?
        .filter(|p| p.visibility == Visibility::Public.as_str() && p.show_progress)
        .ok_or_else(ApiError::not_found)?;
    let author = Author {
        username: user.username,
        display_name: profile.display_name,
    };
    records_of(state, slug, author, user.id).await
}

fn record(r: score_submissions::Model) -> ResultRecord {
    ResultRecord {
        id: r.id,
        stage: r.stage as u8,
        metric: Metric::parse(&r.metric).unwrap_or(Metric::Score),
        value: r.value as u32,
        super_sonic: r.super_sonic,
        abilities: r.abilities as u8,
        source: ResultSource::parse(&r.source).unwrap_or(ResultSource::ActResult),
        status: status_of(&r),
        reason: r.reason,
        personal_best: r.personal_best,
        world_record: r.world_record,
        achieved_at: r.achieved_at.to_utc(),
        received_at: r.received_at.to_utc(),
    }
}

pub async fn history(
    state: &AppState,
    auth: &Auth,
    slug: &str,
    paging: Paging,
) -> ApiResult<Page<ResultRecord>> {
    let game = games::by_slug(&state.db, slug).await?.id;
    use score_submissions::Column;
    let query = score_submissions::Entity::find()
        .filter(Column::UserId.eq(auth.user_id))
        .filter(Column::GameId.eq(game));
    let total = query.clone().count(&state.db).await?;
    let rows = query
        .order_by_desc(Column::ReceivedAt)
        .order_by_asc(Column::Id)
        .offset(paging.offset())
        .limit(paging.limit())
        .all(&state.db)
        .await?;
    Ok(paging.wrap(rows.into_iter().map(record).collect(), total))
}

/// Leaves every board and erases the history. Achievements stay.
pub async fn forget(state: &AppState, auth: &Auth, slug: &str) -> ApiResult<()> {
    let game = games::by_slug(&state.db, slug).await?.id;
    let user = auth.user_id;
    state
        .db
        .transaction::<_, _, ApiError>(|tx| {
            Box::pin(async move {
                leaderboard_entries::Entity::delete_many()
                    .filter(leaderboard_entries::Column::UserId.eq(user))
                    .filter(leaderboard_entries::Column::GameId.eq(game))
                    .exec(tx)
                    .await?;
                score_submissions::Entity::delete_many()
                    .filter(score_submissions::Column::UserId.eq(user))
                    .filter(score_submissions::Column::GameId.eq(game))
                    .exec(tx)
                    .await?;
                audit(tx, Some(user), "rankings.forget", user, None).await?;
                Ok(())
            })
        })
        .await?;
    Ok(())
}

pub async fn admin_list(
    state: &AppState,
    status: Option<ResultStatus>,
    paging: Paging,
) -> ApiResult<Page<AdminResult>> {
    use score_submissions::Column;
    let query = score_submissions::Entity::find()
        .filter(Column::Status.eq(status.unwrap_or(ResultStatus::Held).as_str()));
    let total = query.clone().count(&state.db).await?;
    let rows = query
        .order_by_desc(Column::ReceivedAt)
        .order_by_asc(Column::Id)
        .offset(paging.offset())
        .limit(paging.limit())
        .all(&state.db)
        .await?;
    let users: HashSet<Uuid> = rows.iter().map(|r| r.user_id).collect();
    let authors = user_repo::authors(&state.db, users).await?;
    let items = rows
        .into_iter()
        .filter_map(|r| {
            Some(AdminResult {
                user_id: r.user_id,
                player: authors.get(&r.user_id)?.clone(),
                game_version: r.game_version.clone(),
                time_frames: r.time_frames.map(|t| t as u32),
                parts: r
                    .ring_bonus
                    .zip(r.time_bonus)
                    .map(|(rings, time)| ScoreParts {
                        base: (r.value - rings - time).max(0) as u32,
                        ring_bonus: rings as u32,
                        time_bonus: time as u32,
                    }),
                result: record(r),
            })
        })
        .collect();
    Ok(paging.wrap(items, total))
}

/// A moderator ranks a held result or takes any result off the boards.
pub async fn review(
    state: &AppState,
    auth: &Auth,
    user: Uuid,
    id: Uuid,
    req: ReviewResultRequest,
) -> ApiResult<()> {
    let why = crate::services::admin::reason(&req.reason)?;
    if user == auth.user_id {
        return Err(ApiError::forbidden(
            "forbidden",
            "someone else has to review your results",
        ));
    }
    let moderator = auth.user_id;
    state
        .db
        .transaction::<_, _, ApiError>(|tx| {
            Box::pin(async move {
                users::Entity::find_by_id(user)
                    .lock_exclusive()
                    .one(tx)
                    .await?;
                let row = score_submissions::Entity::find_by_id((user, id))
                    .one(tx)
                    .await?
                    .ok_or_else(ApiError::not_found)?;
                let (game, stage, metric) = (row.game_id, row.stage, row.metric.clone());
                let status = match (req.accept, row.abilities) {
                    (false, _) => ResultStatus::Rejected,
                    (true, 0) => ResultStatus::Accepted,
                    (true, _) => ResultStatus::Unranked,
                };
                let mut change: score_submissions::ActiveModel = row.into();
                change.status = Set(status.as_str().into());
                change.reason = Set(match status {
                    ResultStatus::Accepted => None,
                    ResultStatus::Unranked => Some("added_moves".into()),
                    _ => Some("moderator".into()),
                });
                change.personal_best = Set(false);
                change.world_record = Set(false);
                change.update(tx).await?;
                rebuild(tx, user, game, stage, &metric).await?;
                contender(tx, user, game, None).await?;
                let action = format!("result.{}", status.as_str());
                audit(tx, Some(moderator), &action, id, Some(why)).await?;
                Ok(())
            })
        })
        .await?;
    Ok(())
}

/// Makes the player's entries of one stage again from the accepted results.
async fn rebuild(
    tx: &DatabaseTransaction,
    user: Uuid,
    game: Uuid,
    stage: i16,
    metric: &str,
) -> ApiResult<()> {
    let kind = Metric::parse(metric).unwrap_or(Metric::Score);
    let boards: Vec<i16> = [false, true]
        .into_iter()
        .flat_map(|form| rules::boards_of(stage as u8, kind, form))
        .map(|b| b as i16)
        .collect();
    leaderboard_entries::Entity::delete_many()
        .filter(leaderboard_entries::Column::UserId.eq(user))
        .filter(leaderboard_entries::Column::GameId.eq(game))
        .filter(leaderboard_entries::Column::Board.is_in(boards))
        .exec(tx)
        .await?;
    use score_submissions::Column;
    let rows = score_submissions::Entity::find()
        .filter(Column::UserId.eq(user))
        .filter(Column::GameId.eq(game))
        .filter(Column::Stage.eq(stage))
        .filter(Column::Metric.eq(metric))
        .filter(Column::Status.eq(ResultStatus::Accepted.as_str()))
        .order_by_asc(Column::ReceivedAt)
        .all(tx)
        .await?;
    for row in rows {
        for board in rules::boards_of(stage as u8, kind, row.super_sonic) {
            place(tx, board, &row).await?;
        }
    }
    total(tx, user, game).await
}

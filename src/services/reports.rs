//! Problem reports. Accepted only with the player's explicit agreement to the current notice.

use crate::entities::{report_attachments, reports};
use crate::errors::{ApiError, ApiResult};
use crate::middleware::auth::Auth;
use crate::middleware::body::Paging;
use crate::middleware::client::ClientIp;
use crate::repositories::users;
use crate::security::{content, limiter, tokens};
use crate::state::AppState;
use chrono::{Duration, Utc};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder,
    QuerySelect, Set, TransactionTrait,
};
use sonic4_online_contracts::api::*;
use sonic4_online_contracts::redact::redact_log;
use sonic4_online_contracts::{DIAGNOSTICS_POLICY_VERSION, REPORT_RETENTION_DAYS};
use std::collections::BTreeMap;
use uuid::Uuid;

fn required(
    problems: &mut BTreeMap<String, String>,
    field: &str,
    value: &str,
    max: usize,
) -> String {
    let value = content::clean_line(value);
    if value.is_empty() || value.chars().count() > max {
        problems.insert(field.into(), format!("required, at most {max} characters"));
    }
    value
}

fn length(
    problems: &mut BTreeMap<String, String>,
    field: &str,
    value: &str,
    min: usize,
    max: usize,
) {
    if !(min..=max).contains(&value.chars().count()) {
        problems.insert(field.into(), format!("write {min} to {max} characters"));
    }
}

fn attachment_name(name: &str) -> Option<String> {
    let ok = (1..=64).contains(&name.len())
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && [".log", ".txt"].iter().any(|ext| name.ends_with(ext));
    ok.then(|| name.to_string())
}

pub async fn create(
    state: &AppState,
    auth: Option<&Auth>,
    ip: ClientIp,
    req: CreateReportRequest,
) -> ApiResult<ReportCreated> {
    if !req.consent.accepted {
        return Err(ApiError::bad_request(
            "consent_required",
            "a report needs your agreement to send technical data",
        ));
    }
    if req.consent.policy_version != DIAGNOSTICS_POLICY_VERSION {
        return Err(ApiError::conflict(
            "consent_outdated",
            "the notice has changed; read it again before sending",
        ));
    }
    let mut problems = BTreeMap::new();
    let title = content::clean_line(&req.title);
    length(&mut problems, "title", &title, 3, 120);
    let description = content::clean(&req.description);
    length(&mut problems, "description", &description, 10, 5000);
    let t = &req.technical;
    let os_version = required(&mut problems, "technical.os_version", &t.os_version, 120);
    let arch = required(&mut problems, "technical.arch", &t.arch, 40);
    let game_version = required(&mut problems, "technical.game_version", &t.game_version, 80);
    let launcher_version = required(
        &mut problems,
        "technical.launcher_version",
        &t.launcher_version,
        40,
    );
    let mut details = serde_json::Map::new();
    for (key, value) in &t.details {
        if !HARDWARE_KEYS.contains(&key.as_str()) {
            problems.insert(
                format!("technical.details.{key}"),
                "this value is not part of the notice".into(),
            );
        } else if value.len() > MAX_DETAIL_BYTES {
            problems.insert(format!("technical.details.{key}"), "too long".into());
        } else {
            details.insert(key.clone(), redact_log(value).trim_end().into());
        }
    }
    if req.logs.len() > MAX_LOGS {
        problems.insert("logs".into(), format!("attach at most {MAX_LOGS} files"));
    }
    let mut files = Vec::new();
    for (i, log) in req.logs.iter().take(MAX_LOGS).enumerate() {
        match attachment_name(&log.name) {
            None => {
                _ = problems.insert(
                    format!("logs.{i}.name"),
                    "use a simple .log or .txt name".into(),
                )
            }
            Some(_) if log.content.len() > MAX_LOG_BYTES => {
                problems.insert(
                    format!("logs.{i}.content"),
                    format!("at most {MAX_LOG_BYTES} bytes"),
                );
            }
            // Text only: a renamed binary is refused rather than stored.
            Some(_) if log.content.contains('\0') => {
                problems.insert(
                    format!("logs.{i}.content"),
                    "only text files are accepted".into(),
                );
            }
            Some(name) => files.push((Uuid::new_v4(), name, redact_log(&log.content))),
        }
    }
    if !problems.is_empty() {
        return Err(ApiError::Validation(problems));
    }
    state.limit(limiter::REPORT, ip)?;

    let id = Uuid::new_v4();
    let key = |file: Uuid| format!("reports/{id}/{file}.log");
    // Files first: a failure leaves an unreferenced file, never a report without its logs.
    for (file, _, text) in &files {
        state.storage.put(&key(*file), text.clone()).await?;
    }
    let (deletion_code, deletion_hash) = tokens::new_token();
    let now = Utc::now();
    let expires_at = now + Duration::days(REPORT_RETENTION_DAYS);
    let report = reports::ActiveModel {
        id: Set(id),
        user_id: Set(auth.map(|a| a.user_id)),
        install_id: Set(req.install_id),
        title: Set(title),
        description: Set(description),
        category: Set(req.category.as_str().into()),
        severity: Set(req.severity.as_str().into()),
        platform: Set(t.platform.as_str().into()),
        os_version: Set(os_version),
        arch: Set(arch),
        game_version: Set(game_version),
        launcher_version: Set(launcher_version),
        details: Set(details.into()),
        policy_version: Set(req.consent.policy_version as i32),
        consented_at: Set(now.into()),
        deletion_code_hash: Set(deletion_hash),
        expires_at: Set(expires_at.into()),
        ..Default::default()
    };
    let attachments: Vec<_> = files
        .iter()
        .map(|(file, name, text)| report_attachments::ActiveModel {
            id: Set(*file),
            report_id: Set(id),
            name: Set(name.clone()),
            size: Set(text.len() as i64),
            storage_key: Set(key(*file)),
        })
        .collect();
    let saved = state
        .db
        .transaction::<_, _, ApiError>(|tx| {
            Box::pin(async move {
                report.insert(tx).await?;
                if !attachments.is_empty() {
                    report_attachments::Entity::insert_many(attachments)
                        .exec_without_returning(tx)
                        .await?;
                }
                Ok(())
            })
        })
        .await;
    if let Err(e) = saved {
        for (file, ..) in &files {
            let _ = state.storage.delete(&key(*file)).await;
        }
        return Err(e.into());
    }
    tracing::info!(report = %id, category = req.category.as_str(), "report received");
    Ok(ReportCreated {
        id,
        expires_at,
        deletion_code,
    })
}

pub fn summary(r: &reports::Model) -> ReportSummary {
    ReportSummary {
        id: r.id,
        title: r.title.clone(),
        category: ReportCategory::parse(&r.category).unwrap_or(ReportCategory::Other),
        severity: Severity::parse(&r.severity).unwrap_or(Severity::Medium),
        status: ReportStatus::parse(&r.status).unwrap_or(ReportStatus::Open),
        created_at: r.created_at.to_utc(),
        updated_at: r.updated_at.to_utc(),
        expires_at: r.expires_at.to_utc(),
    }
}

pub async fn detail(state: &AppState, r: reports::Model) -> ApiResult<ReportDetail> {
    let attachments = report_attachments::Entity::find()
        .filter(report_attachments::Column::ReportId.eq(r.id))
        .order_by_asc(report_attachments::Column::Name)
        .all(&state.db)
        .await?;
    let reporter = users::authors(&state.db, r.user_id)
        .await?
        .into_values()
        .next();
    let details = serde_json::from_value(r.details.clone()).map_err(ApiError::internal)?;
    Ok(ReportDetail {
        summary: summary(&r),
        description: r.description,
        install_id: r.install_id,
        technical: TechnicalInfo {
            platform: Platform::parse(&r.platform).unwrap_or(Platform::Linux),
            os_version: r.os_version,
            arch: r.arch,
            game_version: r.game_version,
            launcher_version: r.launcher_version,
            details,
        },
        attachments: attachments
            .into_iter()
            .map(|a| ReportAttachment {
                id: a.id,
                name: a.name,
                size: a.size,
            })
            .collect(),
        reporter,
    })
}

async fn own(state: &AppState, auth: &Auth, id: Uuid) -> ApiResult<reports::Model> {
    reports::Entity::find_by_id(id)
        .filter(reports::Column::UserId.eq(auth.user_id))
        .one(&state.db)
        .await?
        .ok_or_else(ApiError::not_found)
}

pub async fn list_mine(
    state: &AppState,
    auth: &Auth,
    paging: Paging,
) -> ApiResult<Page<ReportSummary>> {
    let query = reports::Entity::find().filter(reports::Column::UserId.eq(auth.user_id));
    let total = query.clone().count(&state.db).await?;
    let rows = query
        .order_by_desc(reports::Column::CreatedAt)
        .offset(paging.offset())
        .limit(paging.limit())
        .all(&state.db)
        .await?;
    Ok(paging.wrap(rows.iter().map(summary).collect(), total))
}

pub async fn get_mine(state: &AppState, auth: &Auth, id: Uuid) -> ApiResult<ReportDetail> {
    let report = own(state, auth, id).await?;
    detail(state, report).await
}

/// Removes the report and its files.
pub async fn erase(state: &AppState, id: Uuid) -> ApiResult<()> {
    let files = report_attachments::Entity::find()
        .filter(report_attachments::Column::ReportId.eq(id))
        .all(&state.db)
        .await?;
    for file in files {
        state.storage.delete(&file.storage_key).await?;
    }
    reports::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(())
}

pub async fn delete_mine(state: &AppState, auth: &Auth, id: Uuid) -> ApiResult<()> {
    let report = own(state, auth, id).await?;
    erase(state, report.id).await
}

pub async fn delete_with_code(
    state: &AppState,
    ip: ClientIp,
    id: Uuid,
    code: &str,
) -> ApiResult<()> {
    state.limit(limiter::CODE, ip)?;
    let report = reports::Entity::find_by_id(id)
        .filter(reports::Column::DeletionCodeHash.eq(tokens::sha256(code.trim().as_bytes())))
        .one(&state.db)
        .await?
        .ok_or_else(ApiError::not_found)?;
    erase(state, report.id).await
}

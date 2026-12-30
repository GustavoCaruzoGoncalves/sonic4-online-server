//! Sign-up, sign-in, session renewal, recovery and removal of accounts.

use crate::entities::{
    comments, devices, email_codes, login_events, refresh_tokens, sessions, user_profiles, users,
};
use crate::errors::{ApiError, ApiResult};
use crate::middleware::auth::Auth;
use crate::middleware::client::ClientIp;
use crate::repositories::sessions::{self as session_repo, Scope};
use crate::repositories::users as user_repo;
use crate::security::{content, limiter, password, tokens};
use crate::services::{audit, news, profiles};
use crate::state::AppState;
use chrono::{Duration, Utc};
use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, ExprTrait, PaginatorTrait, QueryFilter, QueryOrder,
    QuerySelect, Set, SqlErr, TransactionTrait,
};
use sonic4_online_contracts::api::*;
use std::collections::BTreeMap;
use uuid::Uuid;

const MAX_DEVICES: u64 = 20;
const FAILED_LOGINS: u64 = 10;
const FAILED_WINDOW: Duration = Duration::minutes(15);
const CODE_TTL: Duration = Duration::minutes(30);
const CODE_ATTEMPTS: i32 = 5;

#[derive(Clone, Copy)]
enum Purpose {
    VerifyEmail,
    ResetPassword,
    ChangeEmail,
}

impl Purpose {
    fn key(self) -> &'static str {
        match self {
            Self::VerifyEmail => "verify_email",
            Self::ResetPassword => "reset_password",
            Self::ChangeEmail => "change_email",
        }
    }
}

fn password_problem(password: &str, username: &str) -> Option<&'static str> {
    const COMMON: &[&str] = &[
        "1234567890",
        "password123",
        "qwertyuiop",
        "sonicthehedgehog",
        "senha12345",
        "0987654321",
    ];
    let n = password.chars().count();
    let lower = password.to_lowercase();
    if n < 10 {
        Some("use at least 10 characters")
    } else if password.len() > 256 {
        Some("use at most 256 bytes")
    } else if COMMON.contains(&lower.as_str()) || lower == username.to_lowercase() {
        Some("this password is too easy to guess")
    } else if password
        .chars()
        .collect::<std::collections::HashSet<_>>()
        .len()
        < 4
    {
        Some("use more varied characters")
    } else {
        None
    }
}

fn check_password(field: &str, password: &str, username: &str) -> ApiResult<()> {
    password_problem(password, username).map_or(Ok(()), |p| Err(ApiError::field(field, p)))
}

fn normalize_email(email: &str) -> Option<String> {
    let email = email.trim().to_lowercase();
    let (local, domain) = email.split_once('@')?;
    let ok = !local.is_empty()
        && local.len() <= 64
        && email.len() <= 254
        && domain.contains('.')
        && !domain.split('.').any(str::is_empty)
        && domain
            .chars()
            .all(|c| c.is_alphanumeric() || c == '.' || c == '-')
        && email.parse::<lettre::Address>().is_ok();
    ok.then_some(email)
}

fn bad_credentials() -> ApiError {
    ApiError::unauthorized("invalid_credentials", "wrong user name or password")
}

fn bad_code() -> ApiError {
    ApiError::bad_request("invalid_code", "the code is wrong or has expired")
}

pub async fn register(state: &AppState, ip: ClientIp, req: RegisterRequest) -> ApiResult<()> {
    let mut problems = BTreeMap::new();
    let username = req.username.trim().to_string();
    let valid_name = (3..=20).contains(&username.len())
        && username
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if !valid_name {
        problems.insert(
            "username".into(),
            "use 3 to 20 letters, digits, _ or -".into(),
        );
    }
    const RESERVED: &[&str] = &[
        "admin",
        "administrator",
        "moderator",
        "support",
        "system",
        "sega",
        "official",
        "me",
    ];
    if RESERVED.contains(&username.to_lowercase().as_str()) {
        problems.insert("username".into(), "this name is reserved".into());
    }
    let email = normalize_email(&req.email);
    if email.is_none() {
        problems.insert("email".into(), "this is not a valid address".into());
    }
    if let Some(p) = password_problem(&req.password, &username) {
        problems.insert("password".into(), p.into());
    }
    let (true, Some(email)) = (problems.is_empty(), email) else {
        return Err(ApiError::Validation(problems));
    };
    // Counted after validation, so typing mistakes do not use up the allowance.
    state.limit(limiter::REGISTER, ip)?;

    let taken = || ApiError::conflict("username_taken", "this user name is already in use");
    if user_repo::by_username(&state.db, &username)
        .await?
        .is_some()
    {
        return Err(taken());
    }
    // Hash first in both cases, so the time taken does not reveal a known address.
    let password_hash = password::hash(req.password).await?;
    if user_repo::by_email(&state.db, &email).await?.is_some() {
        state.mailer.send(
            &email,
            "You already have an account",
            "Someone tried to create an account with this address, which already has one.\n\
             If it was you, sign in or use \"Forgot password\". Otherwise ignore this message."
                .into(),
        );
        return Ok(());
    }
    let user_id = Uuid::new_v4();
    let created = state
        .db
        .transaction::<_, _, ApiError>(|tx| {
            let (username, email) = (username.clone(), email.clone());
            Box::pin(async move {
                users::ActiveModel {
                    id: Set(user_id),
                    username: Set(username.clone()),
                    email: Set(email),
                    password_hash: Set(password_hash),
                    ..Default::default()
                }
                .insert(tx)
                .await
                .map_err(|e| match e.sql_err() {
                    Some(SqlErr::UniqueConstraintViolation(_)) => {
                        ApiError::conflict("race", "race")
                    }
                    _ => e.into(),
                })?;
                user_profiles::ActiveModel {
                    user_id: Set(user_id),
                    display_name: Set(username),
                    ..Default::default()
                }
                .insert(tx)
                .await?;
                Ok(())
            })
        })
        .await
        .map_err(ApiError::from);
    match created {
        Ok(()) => send_code(state, user_id, &email, Purpose::VerifyEmail, None).await,
        // Two sign-ups at once. Only a user name clash is reported.
        Err(ApiError::Plain(_, "race", _)) => {
            if user_repo::by_username(&state.db, &username)
                .await?
                .is_some()
            {
                Err(taken())
            } else {
                Ok(())
            }
        }
        Err(e) => Err(e),
    }
}

async fn send_code(
    state: &AppState,
    user: Uuid,
    to: &str,
    purpose: Purpose,
    new_email: Option<String>,
) -> ApiResult<()> {
    let (code, code_hash) = tokens::new_code(user);
    use email_codes::Column;
    email_codes::Entity::insert(email_codes::ActiveModel {
        id: Set(Uuid::new_v4()),
        user_id: Set(user),
        purpose: Set(purpose.key().into()),
        code_hash: Set(code_hash),
        new_email: Set(new_email),
        attempts: Set(0),
        created_at: Set(Utc::now().into()),
        expires_at: Set((Utc::now() + CODE_TTL).into()),
    })
    .on_conflict(
        OnConflict::columns([Column::UserId, Column::Purpose])
            .update_columns([
                Column::CodeHash,
                Column::NewEmail,
                Column::Attempts,
                Column::CreatedAt,
                Column::ExpiresAt,
            ])
            .to_owned(),
    )
    .exec_without_returning(&state.db)
    .await?;
    let (subject, purpose_text) = match purpose {
        Purpose::VerifyEmail => ("Confirm your e-mail", "confirm your e-mail address"),
        Purpose::ResetPassword => ("Password recovery", "choose a new password"),
        Purpose::ChangeEmail => (
            "Confirm your new e-mail",
            "confirm this as your new address",
        ),
    };
    state.mailer.send(
        to,
        subject,
        format!(
            "Enter this code in the launcher to {purpose_text}:\n\n    {}-{}\n\n\
             It works for 30 minutes. If you did not ask for it, ignore this message.",
            &code[..4],
            &code[4..]
        ),
    );
    Ok(())
}

/// Consumes a code. Wrong guesses are counted even though the request fails.
async fn use_code(
    state: &AppState,
    user: Uuid,
    purpose: Purpose,
    code: &str,
) -> ApiResult<email_codes::Model> {
    use email_codes::Column;
    let live = || {
        email_codes::Entity::update_many()
            .col_expr(Column::Attempts, Expr::col(Column::Attempts).add(1))
            .filter(Column::UserId.eq(user))
            .filter(Column::Purpose.eq(purpose.key()))
            .filter(Column::ExpiresAt.gt(Utc::now()))
            .filter(Column::Attempts.lt(CODE_ATTEMPTS))
    };
    let row = live()
        .exec_with_returning(&state.db)
        .await?
        .pop()
        .ok_or_else(bad_code)?;
    if row.code_hash != tokens::code_hash(user, code) {
        return Err(bad_code());
    }
    // Two requests with the right code: only the one that deletes the row wins.
    let deleted = email_codes::Entity::delete_many()
        .filter(Column::Id.eq(row.id))
        .filter(Column::CodeHash.eq(row.code_hash.clone()))
        .exec(&state.db)
        .await?;
    if deleted.rows_affected == 1 {
        Ok(row)
    } else {
        Err(bad_code())
    }
}

pub async fn login(state: &AppState, ip: ClientIp, req: LoginRequest) -> ApiResult<LoginResponse> {
    state.limit(limiter::LOGIN, ip)?;
    let device = devices::ActiveModel {
        name: Set(crate::services::devices::clean_name(&req.device.name)?),
        platform: Set(req.device.platform.as_str().into()),
        launcher_version: Set(content::clean_line(&req.device.launcher_version)
            .chars()
            .take(40)
            .collect()),
        install_id: Set(req.device.install_id),
        ..Default::default()
    };
    let user = user_repo::by_login(&state.db, &req.login).await?;
    if let Some(user) = &user {
        let failures = login_events::Entity::find()
            .filter(login_events::Column::UserId.eq(user.id))
            .filter(login_events::Column::Success.eq(false))
            .filter(login_events::Column::CreatedAt.gt(Utc::now() - FAILED_WINDOW))
            .count(&state.db)
            .await?;
        // A linked device is exempt; otherwise anyone could keep the owner out by guessing.
        let linked = devices::Entity::find()
            .filter(devices::Column::UserId.eq(user.id))
            .filter(devices::Column::InstallId.eq(req.device.install_id))
            .count(&state.db)
            .await?;
        if state.config.rate_limits && failures >= FAILED_LOGINS && linked == 0 {
            // Same cost and same answer as a wrong password: a lockout would confirm the account.
            password::verify(req.password, None).await?;
            return Err(bad_credentials());
        }
    }
    let ok = password::verify(req.password, user.as_ref().map(|u| u.password_hash.clone())).await?;
    let Some(user) = user else {
        return Err(bad_credentials());
    };
    let event = |success| login_events::ActiveModel {
        id: Set(Uuid::new_v4()),
        user_id: Set(user.id),
        success: Set(success),
        platform: Set(Some(req.device.platform.as_str().into())),
        device_name: Set(device.name.clone().take()),
        ..Default::default()
    };
    if !ok {
        event(false).insert(&state.db).await?;
        return Err(bad_credentials());
    }
    if user.status != AccountStatus::Active.as_str() {
        return Err(ApiError::forbidden(
            "account_suspended",
            "this account is suspended",
        ));
    }
    event(true).insert(&state.db).await?;

    let user_id = user.id;
    let (tokens, new_device) = state
        .db
        .transaction::<_, _, ApiError>(|tx| {
            Box::pin(async move {
                let known = devices::Entity::find()
                    .filter(devices::Column::UserId.eq(user_id))
                    .filter(devices::Column::InstallId.eq(req.device.install_id))
                    .one(tx)
                    .await?;
                let (device_id, new) = match known {
                    Some(d) => {
                        // Keep the name: the player may have changed it.
                        let mut update = devices::ActiveModel {
                            id: Set(d.id),
                            ..device
                        };
                        update.name = sea_orm::NotSet;
                        update.install_id = sea_orm::NotSet;
                        update.last_seen_at = Set(Utc::now().into());
                        update.update(tx).await?;
                        session_repo::revoke(tx, Scope::Device(d.id)).await?;
                        (d.id, false)
                    }
                    None => {
                        let count = devices::Entity::find()
                            .filter(devices::Column::UserId.eq(user_id))
                            .count(tx)
                            .await?;
                        if count >= MAX_DEVICES {
                            return Err(ApiError::conflict(
                                "too_many_devices",
                                "remove a device from your account first",
                            ));
                        }
                        let d = devices::ActiveModel {
                            id: Set(Uuid::new_v4()),
                            user_id: Set(user_id),
                            ..device
                        }
                        .insert(tx)
                        .await?;
                        if count > 0 {
                            news::notify(tx, user_id, news::Event::NewDevice { name: &d.name })
                                .await?;
                        }
                        (d.id, true)
                    }
                };
                Ok((session_repo::create(tx, user_id, device_id).await?, new))
            })
        })
        .await?;
    tracing::info!(user = %user_id, new_device, "signed in");
    Ok(LoginResponse {
        tokens,
        user: me(state, user_id).await?,
    })
}

pub async fn refresh(state: &AppState, ip: ClientIp, token: String) -> ApiResult<TokenPair> {
    state.limit(limiter::REFRESH, ip)?;
    let invalid = || ApiError::unauthorized("invalid_refresh_token", "sign in again");
    let hash = tokens::sha256(token.as_bytes());
    let outcome = state
        .db
        .transaction::<_, _, ApiError>(|tx| {
            Box::pin(async move {
                let Some(row) = refresh_tokens::Entity::find()
                    .filter(refresh_tokens::Column::TokenHash.eq(hash))
                    .lock_exclusive()
                    .one(tx)
                    .await?
                else {
                    return Ok(None);
                };
                if row.used_at.is_some() {
                    // Someone holds a copy. Which side is the thief is unknown, so both are out.
                    session_repo::revoke(tx, Scope::Session(row.session_id)).await?;
                    tracing::warn!(session = %row.session_id, "refresh token reused; session revoked");
                    return Ok(None);
                }
                let found = sessions::Entity::find_by_id(row.session_id)
                    .filter(sessions::Column::RevokedAt.is_null())
                    .find_also_related(users::Entity)
                    .one(tx)
                    .await?;
                let active = found
                    .and_then(|(_, u)| u)
                    .is_some_and(|u| u.status == AccountStatus::Active.as_str());
                if !active || row.expires_at.to_utc() <= Utc::now() {
                    return Ok(None);
                }
                refresh_tokens::ActiveModel { id: Set(row.id), used_at: Set(Some(Utc::now().into())), ..Default::default() }
                    .update(tx)
                    .await?;
                Ok(Some(session_repo::rotate(tx, row.session_id).await?))
            })
        })
        .await?;
    outcome.ok_or_else(invalid)
}

pub async fn logout(state: &AppState, auth: &Auth) -> ApiResult<()> {
    session_repo::revoke(&state.db, Scope::Session(auth.session_id)).await?;
    Ok(())
}

pub async fn me(state: &AppState, user_id: Uuid) -> ApiResult<Me> {
    let (user, profile) = users::Entity::find_by_id(user_id)
        .find_also_related(user_profiles::Entity)
        .one(&state.db)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let profile = profile.ok_or_else(|| ApiError::internal("account without a profile"))?;
    Ok(Me {
        id: user.id,
        email: user.email,
        email_verified: user.email_verified,
        role: Role::parse(&user.role).unwrap_or(Role::User),
        profile: profiles::settings(profile),
        created_at: user.created_at.to_utc(),
        username: user.username,
    })
}

pub async fn login_history(state: &AppState, auth: &Auth) -> ApiResult<Vec<LoginEvent>> {
    let rows = login_events::Entity::find()
        .filter(login_events::Column::UserId.eq(auth.user_id))
        .order_by_desc(login_events::Column::CreatedAt)
        .limit(50)
        .all(&state.db)
        .await?;
    Ok(rows
        .into_iter()
        .map(|e| LoginEvent {
            at: e.created_at.to_utc(),
            success: e.success,
            platform: e.platform.as_deref().and_then(Platform::parse),
            device_name: e.device_name,
        })
        .collect())
}

async fn load(state: &AppState, auth: &Auth) -> ApiResult<users::Model> {
    users::Entity::find_by_id(auth.user_id)
        .one(&state.db)
        .await?
        .ok_or_else(ApiError::not_found)
}

async fn confirm_password(
    state: &AppState,
    user: &users::Model,
    field: &str,
    password: String,
) -> ApiResult<()> {
    state.limit(limiter::PASSWORD, user.id)?;
    if password::verify(password, Some(user.password_hash.clone())).await? {
        Ok(())
    } else {
        Err(ApiError::field(field, "wrong password"))
    }
}

pub async fn resend_verification(state: &AppState, auth: &Auth) -> ApiResult<()> {
    state.limit(limiter::EMAIL, auth.user_id)?;
    let user = load(state, auth).await?;
    if user.email_verified {
        return Err(ApiError::conflict(
            "already_verified",
            "this address is already confirmed",
        ));
    }
    send_code(state, user.id, &user.email, Purpose::VerifyEmail, None).await
}

pub async fn verify_email(state: &AppState, auth: &Auth, code: &str) -> ApiResult<()> {
    state.limit(limiter::CODE, auth.user_id)?;
    use_code(state, auth.user_id, Purpose::VerifyEmail, code).await?;
    users::ActiveModel {
        id: Set(auth.user_id),
        email_verified: Set(true),
        updated_at: Set(Utc::now().into()),
        ..Default::default()
    }
    .update(&state.db)
    .await?;
    Ok(())
}

pub async fn forgot_password(state: &AppState, ip: ClientIp, email: &str) -> ApiResult<()> {
    state.limit(limiter::EMAIL, ip)?;
    if let Some(user) = user_repo::by_email(&state.db, email).await? {
        // The per-account limit stays silent, like an unknown address.
        if state.limit(limiter::EMAIL, user.id).is_ok() {
            send_code(state, user.id, &user.email, Purpose::ResetPassword, None).await?;
        }
    }
    Ok(())
}

pub async fn reset_password(
    state: &AppState,
    ip: ClientIp,
    req: ResetPasswordRequest,
) -> ApiResult<()> {
    state.limit(limiter::CODE, ip)?;
    check_password("new_password", &req.new_password, "")?;
    let user = user_repo::by_email(&state.db, &req.email)
        .await?
        .ok_or_else(bad_code)?;
    use_code(state, user.id, Purpose::ResetPassword, &req.code).await?;
    let password_hash = password::hash(req.new_password).await?;
    set_password(state, user.id, password_hash, Scope::User(user.id), true).await?;
    // Old failures must not keep the owner out.
    login_events::Entity::delete_many()
        .filter(login_events::Column::UserId.eq(user.id))
        .filter(login_events::Column::Success.eq(false))
        .exec(&state.db)
        .await?;
    state.mailer.send(
        &user.email,
        "Password changed",
        "Your password was changed and every device was signed out.".into(),
    );
    Ok(())
}

async fn set_password(
    state: &AppState,
    user: Uuid,
    hash: String,
    revoke: Scope,
    proves_email: bool,
) -> ApiResult<()> {
    state
        .db
        .transaction::<_, _, ApiError>(|tx| {
            Box::pin(async move {
                let mut row = users::ActiveModel {
                    id: Set(user),
                    password_hash: Set(hash),
                    updated_at: Set(Utc::now().into()),
                    ..Default::default()
                };
                if proves_email {
                    row.email_verified = Set(true);
                }
                row.update(tx).await?;
                session_repo::revoke(tx, revoke).await?;
                audit(tx, Some(user), "account.password_changed", user, None).await?;
                Ok(())
            })
        })
        .await?;
    Ok(())
}

pub async fn change_password(
    state: &AppState,
    auth: &Auth,
    req: ChangePasswordRequest,
) -> ApiResult<()> {
    let user = load(state, auth).await?;
    check_password("new_password", &req.new_password, &user.username)?;
    confirm_password(state, &user, "current_password", req.current_password).await?;
    let hash = password::hash(req.new_password).await?;
    let others = Scope::UserExcept {
        user: user.id,
        session: auth.session_id,
    };
    set_password(state, user.id, hash, others, false).await?;
    state.mailer.send(
        &user.email,
        "Password changed",
        "Your password was changed and your other devices were signed out.".into(),
    );
    Ok(())
}

pub async fn change_email(state: &AppState, auth: &Auth, req: ChangeEmailRequest) -> ApiResult<()> {
    let new_email = normalize_email(&req.new_email)
        .ok_or_else(|| ApiError::field("new_email", "this is not a valid address"))?;
    let user = load(state, auth).await?;
    confirm_password(state, &user, "current_password", req.current_password).await?;
    state.limit(limiter::EMAIL, user.id)?;
    // An address in use gets the same answer; the caller just never receives a code.
    if user_repo::by_email(&state.db, &new_email).await?.is_none() {
        send_code(
            state,
            user.id,
            &new_email,
            Purpose::ChangeEmail,
            Some(new_email.clone()),
        )
        .await?;
    }
    Ok(())
}

pub async fn confirm_email_change(state: &AppState, auth: &Auth, code: &str) -> ApiResult<()> {
    state.limit(limiter::CODE, auth.user_id)?;
    let user = load(state, auth).await?;
    let row = use_code(state, user.id, Purpose::ChangeEmail, code).await?;
    users::ActiveModel {
        id: Set(user.id),
        email: Set(row.new_email.ok_or_else(bad_code)?),
        email_verified: Set(true),
        updated_at: Set(Utc::now().into()),
        ..Default::default()
    }
    .update(&state.db)
    .await
    .map_err(|e| match e.sql_err() {
        Some(SqlErr::UniqueConstraintViolation(_)) => bad_code(),
        _ => e.into(),
    })?;
    audit(
        &state.db,
        Some(user.id),
        "account.email_changed",
        user.id,
        None,
    )
    .await?;
    state.mailer.send(
        &user.email,
        "E-mail changed",
        "Your account now uses another e-mail address. If this was not you, contact us on Discord."
            .into(),
    );
    Ok(())
}

/// Removes the account and everything that identifies its owner. Comments stay as empty
/// "removed" entries so replies keep their place; reports lose their link to the account.
pub async fn delete_account(state: &AppState, auth: &Auth, password: String) -> ApiResult<()> {
    let user = load(state, auth).await?;
    confirm_password(state, &user, "password", password).await?;
    let id = user.id;
    state
        .db
        .transaction::<_, _, ApiError>(|tx| {
            Box::pin(async move {
                comments::Entity::update_many()
                    .col_expr(comments::Column::Body, Expr::value(""))
                    .col_expr(
                        comments::Column::Status,
                        Expr::value(ContentStatus::Removed.as_str()),
                    )
                    .filter(comments::Column::UserId.eq(id))
                    .exec(tx)
                    .await?;
                users::Entity::delete_by_id(id).exec(tx).await?;
                audit(tx, None, "account.deleted", id, None).await?;
                Ok(())
            })
        })
        .await?;
    state.mailer.send(
        &user.email,
        "Account deleted",
        "Your account and its data were deleted.".into(),
    );
    Ok(())
}

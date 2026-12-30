use crate::errors::ApiResult;
use crate::middleware::auth::Auth;
use crate::middleware::body::{Body, Path};
use crate::middleware::client::ClientIp;
use crate::services::{accounts, devices, profiles};
use crate::state::AppState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use sonic4_online_contracts::api::*;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(register))
        .routes(routes!(login))
        .routes(routes!(refresh))
        .routes(routes!(logout))
        .routes(routes!(resend_verification))
        .routes(routes!(verify_email))
        .routes(routes!(change_email))
        .routes(routes!(confirm_email_change))
        .routes(routes!(forgot_password))
        .routes(routes!(reset_password))
        .routes(routes!(change_password))
        .routes(routes!(me, delete_account))
        .routes(routes!(login_history))
        .routes(routes!(update_profile))
        .routes(routes!(public_profile))
        .routes(routes!(list_devices))
        .routes(routes!(sign_out_others))
        .routes(routes!(rename_device, remove_device))
        .routes(routes!(sign_out_device))
}

/// Creates an account and e-mails a confirmation code.
/// The answer is the same when the address already has an account.
#[utoipa::path(post, path = "/auth/register", tag = "account", request_body = RegisterRequest, responses((status = 202, body = Message), (status = "4XX", body = ErrorBody)))]
async fn register(
    State(s): State<AppState>,
    ip: ClientIp,
    Body(req): Body<RegisterRequest>,
) -> ApiResult<(StatusCode, Json<Message>)> {
    accounts::register(&s, ip, req).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(Message {
            message: "if the address is right, a message is on its way".into(),
        }),
    ))
}

/// Signs in and links the device. Signing in again on a device ends its previous session.
#[utoipa::path(post, path = "/auth/login", tag = "account", request_body = LoginRequest, responses((status = 200, body = LoginResponse), (status = "4XX", body = ErrorBody)))]
async fn login(
    State(s): State<AppState>,
    ip: ClientIp,
    Body(req): Body<LoginRequest>,
) -> ApiResult<Json<LoginResponse>> {
    Ok(Json(accounts::login(&s, ip, req).await?))
}

/// Exchanges a refresh token for a new pair. Each one works once; reusing it ends the session.
#[utoipa::path(post, path = "/auth/refresh", tag = "account", request_body = RefreshRequest, responses((status = 200, body = TokenPair), (status = "4XX", body = ErrorBody)))]
async fn refresh(
    State(s): State<AppState>,
    ip: ClientIp,
    Body(req): Body<RefreshRequest>,
) -> ApiResult<Json<TokenPair>> {
    Ok(Json(accounts::refresh(&s, ip, req.refresh_token).await?))
}

/// Ends this session.
#[utoipa::path(post, path = "/auth/logout", tag = "account", responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn logout(State(s): State<AppState>, auth: Auth) -> ApiResult<StatusCode> {
    accounts::logout(&s, &auth).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Sends a new confirmation code.
#[utoipa::path(post, path = "/auth/email/resend", tag = "account", responses((status = 202, body = Message), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn resend_verification(
    State(s): State<AppState>,
    auth: Auth,
) -> ApiResult<(StatusCode, Json<Message>)> {
    accounts::resend_verification(&s, &auth).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(Message {
            message: "if the address is right, a message is on its way".into(),
        }),
    ))
}

/// Confirms the address with the code.
#[utoipa::path(post, path = "/auth/email/verify", tag = "account", request_body = CodeRequest, responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn verify_email(
    State(s): State<AppState>,
    auth: Auth,
    Body(req): Body<CodeRequest>,
) -> ApiResult<StatusCode> {
    accounts::verify_email(&s, &auth, &req.code).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Sends a code to the new address.
#[utoipa::path(post, path = "/auth/email/change", tag = "account", request_body = ChangeEmailRequest, responses((status = 202, body = Message), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn change_email(
    State(s): State<AppState>,
    auth: Auth,
    Body(req): Body<ChangeEmailRequest>,
) -> ApiResult<(StatusCode, Json<Message>)> {
    accounts::change_email(&s, &auth, req).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(Message {
            message: "if the address is right, a message is on its way".into(),
        }),
    ))
}

/// Switches to the new address.
#[utoipa::path(post, path = "/auth/email/change/confirm", tag = "account", request_body = CodeRequest, responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn confirm_email_change(
    State(s): State<AppState>,
    auth: Auth,
    Body(req): Body<CodeRequest>,
) -> ApiResult<StatusCode> {
    accounts::confirm_email_change(&s, &auth, &req.code).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// E-mails a recovery code, if the address has an account.
#[utoipa::path(post, path = "/auth/password/forgot", tag = "account", request_body = EmailRequest, responses((status = 202, body = Message), (status = "4XX", body = ErrorBody)))]
async fn forgot_password(
    State(s): State<AppState>,
    ip: ClientIp,
    Body(req): Body<EmailRequest>,
) -> ApiResult<(StatusCode, Json<Message>)> {
    accounts::forgot_password(&s, ip, &req.email).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(Message {
            message: "if the address is right, a message is on its way".into(),
        }),
    ))
}

/// Sets a new password with the code and signs out every device.
#[utoipa::path(post, path = "/auth/password/reset", tag = "account", request_body = ResetPasswordRequest, responses((status = 204), (status = "4XX", body = ErrorBody)))]
async fn reset_password(
    State(s): State<AppState>,
    ip: ClientIp,
    Body(req): Body<ResetPasswordRequest>,
) -> ApiResult<StatusCode> {
    accounts::reset_password(&s, ip, req).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Changes the password and signs out the other devices.
#[utoipa::path(post, path = "/auth/password/change", tag = "account", request_body = ChangePasswordRequest, responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn change_password(
    State(s): State<AppState>,
    auth: Auth,
    Body(req): Body<ChangePasswordRequest>,
) -> ApiResult<StatusCode> {
    accounts::change_password(&s, &auth, req).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The signed-in account.
#[utoipa::path(get, path = "/users/me", tag = "account", responses((status = 200, body = Me), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn me(State(s): State<AppState>, auth: Auth) -> ApiResult<Json<Me>> {
    Ok(Json(accounts::me(&s, auth.user_id).await?))
}

/// Deletes the account and its data for good.
#[utoipa::path(delete, path = "/users/me", tag = "account", request_body = DeleteAccountRequest, responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn delete_account(
    State(s): State<AppState>,
    auth: Auth,
    Body(req): Body<DeleteAccountRequest>,
) -> ApiResult<StatusCode> {
    accounts::delete_account(&s, &auth, req.password).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The last 50 sign-in attempts.
#[utoipa::path(get, path = "/users/me/logins", tag = "account", responses((status = 200, body = Vec<LoginEvent>), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn login_history(State(s): State<AppState>, auth: Auth) -> ApiResult<Json<Vec<LoginEvent>>> {
    Ok(Json(accounts::login_history(&s, &auth).await?))
}

/// Replaces the profile and its privacy settings.
#[utoipa::path(put, path = "/profiles/me", tag = "account", request_body = ProfileSettings, responses((status = 200, body = ProfileSettings), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn update_profile(
    State(s): State<AppState>,
    auth: Auth,
    Body(req): Body<ProfileSettings>,
) -> ApiResult<Json<ProfileSettings>> {
    Ok(Json(profiles::update(&s, &auth, req).await?))
}

/// A profile as anyone sees it.
#[utoipa::path(get, path = "/profiles/{username}", tag = "account", params(("username" = String, Path)), responses((status = 200, body = PublicProfile), (status = "4XX", body = ErrorBody)))]
async fn public_profile(
    State(s): State<AppState>,
    Path(username): Path<String>,
) -> ApiResult<Json<PublicProfile>> {
    Ok(Json(profiles::public(&s, &username).await?))
}

/// Devices linked to the account, most recent first.
#[utoipa::path(get, path = "/devices", tag = "account", responses((status = 200, body = Vec<Device>), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn list_devices(State(s): State<AppState>, auth: Auth) -> ApiResult<Json<Vec<Device>>> {
    Ok(Json(devices::list(&s, &auth).await?))
}

/// Ends every session except this one.
#[utoipa::path(post, path = "/devices/sign-out-others", tag = "account", responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn sign_out_others(State(s): State<AppState>, auth: Auth) -> ApiResult<StatusCode> {
    devices::sign_out_others(&s, &auth).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Renames a device.
#[utoipa::path(patch, path = "/devices/{id}", tag = "account", params(("id" = Uuid, Path)), request_body = RenameDeviceRequest, responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn rename_device(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Body(req): Body<RenameDeviceRequest>,
) -> ApiResult<StatusCode> {
    devices::rename(&s, &auth, id, &req.name).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Unlinks a device and ends its sessions. Its saves stay.
#[utoipa::path(delete, path = "/devices/{id}", tag = "account", params(("id" = Uuid, Path)), responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn remove_device(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    devices::remove(&s, &auth, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Ends the device's sessions but keeps it linked.
#[utoipa::path(post, path = "/devices/{id}/sign-out", tag = "account", params(("id" = Uuid, Path)), responses((status = 204), (status = "4XX", body = ErrorBody)), security(("token" = [])))]
async fn sign_out_device(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    devices::sign_out(&s, &auth, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

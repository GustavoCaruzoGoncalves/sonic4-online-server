use crate::entities::user_profiles;
use crate::errors::{ApiError, ApiResult};
use crate::middleware::auth::Auth;
use crate::repositories::users;
use crate::security::content;
use crate::services::{achievements, games, saves};
use crate::state::AppState;
use chrono::Utc;
use sea_orm::{ActiveModelTrait, EntityTrait, Set};
use sonic4_online_contracts::api::*;
use sonic4_online_contracts::{save, GAME_SLUG};

pub fn settings(p: user_profiles::Model) -> ProfileSettings {
    ProfileSettings {
        display_name: p.display_name,
        bio: p.bio,
        visibility: Visibility::parse(&p.visibility).unwrap_or(Visibility::Private),
        show_achievements: p.show_achievements,
        show_progress: p.show_progress,
    }
}

pub async fn update(
    state: &AppState,
    auth: &Auth,
    req: ProfileSettings,
) -> ApiResult<ProfileSettings> {
    let display_name = content::clean_line(&req.display_name);
    if !(1..=32).contains(&display_name.chars().count()) {
        return Err(ApiError::field("display_name", "use 1 to 32 characters"));
    }
    let bio = content::clean(&req.bio);
    if bio.chars().count() > 500 {
        return Err(ApiError::field("bio", "use at most 500 characters"));
    }
    content::check("display_name", &display_name)?;
    content::check("bio", &bio)?;
    let row = user_profiles::ActiveModel {
        user_id: Set(auth.user_id),
        display_name: Set(display_name),
        bio: Set(bio),
        visibility: Set(req.visibility.as_str().into()),
        show_achievements: Set(req.show_achievements),
        show_progress: Set(req.show_progress),
        updated_at: Set(Utc::now().into()),
    }
    .update(&state.db)
    .await?;
    Ok(settings(row))
}

/// What anyone may see. A private profile shows its names and nothing else.
pub async fn public(state: &AppState, username: &str) -> ApiResult<PublicProfile> {
    let user = users::by_username(&state.db, username)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let profile = user_profiles::Entity::find_by_id(user.id)
        .one(&state.db)
        .await?
        .map(settings)
        .ok_or_else(ApiError::not_found)?;
    if profile.visibility == Visibility::Private || user.status != AccountStatus::Active.as_str() {
        return Ok(PublicProfile {
            username: user.username,
            display_name: profile.display_name,
            is_private: true,
            bio: None,
            member_since: None,
            achievements: None,
            progress: None,
        });
    }
    let game = games::by_slug(&state.db, GAME_SLUG).await?;
    let achievements = match profile.show_achievements {
        true => Some(achievements::unlocked(&state.db, user.id, game.id).await?),
        false => None,
    };
    let progress = match profile.show_progress {
        true => saves::overall(&state.db, user.id, game.id)
            .await?
            .map(|(all, at)| PublicProgress {
                acts_recorded: all.acts_recorded() as u32,
                act_count: save::ACT_COUNT as u32,
                emeralds: all.emerald_count() as u32,
                total_score: all.total_score(),
                updated_at: at,
            }),
        false => None,
    };
    Ok(PublicProfile {
        username: user.username,
        display_name: profile.display_name,
        is_private: false,
        bio: Some(profile.bio),
        member_since: Some(user.created_at.to_utc()),
        achievements,
        progress,
    })
}

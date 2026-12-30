use crate::config::Environment;
use tracing_subscriber::EnvFilter;

/// JSON lines in production (for journald), readable text in development. `RUST_LOG` overrides
/// the level.
pub fn init(env: Environment) {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn,sea_orm_migration=info"));
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false);
    match env {
        Environment::Production => builder.json().flatten_event(true).init(),
        Environment::Development => builder.init(),
    }
}

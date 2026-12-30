use sonic4_online_contracts::api::Role;
use sonic4_online_server::config::Config;
use sonic4_online_server::services::{admin, maintenance};
use sonic4_online_server::state::AppState;
use sonic4_online_server::{database, routes, telemetry};
use std::net::SocketAddr;
use std::process::ExitCode;

const USAGE: &str = "usage: sonic4-online-server <command>

  serve                        run the API
  migrate                      apply database migrations
  purge                        delete expired reports and sessions now
  set-role <username> <role>   user, moderator or admin
  openapi                      print the OpenAPI document";

#[tokio::main]
async fn main() -> ExitCode {
    let _ = dotenvy::dotenv();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args.iter().map(String::as_str).collect::<Vec<_>>()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn open() -> Result<AppState, String> {
    let config = Config::from_env()?;
    telemetry::init(config.env);
    let db = database::connect(&config)
        .await
        .map_err(|e| format!("cannot reach PostgreSQL: {e}"))?;
    AppState::new(db, config)
}

async fn run(args: &[&str]) -> Result<(), String> {
    match args {
        ["serve"] => serve(open().await?).await,
        ["migrate"] => {
            let state = open().await?;
            database::migrate(&state.db)
                .await
                .map_err(|e| e.to_string())?;
            println!("database is up to date");
            Ok(())
        }
        ["purge"] => {
            let n = maintenance::purge(&open().await?)
                .await
                .map_err(|e| format!("{e:?}"))?;
            println!("{n} expired reports deleted");
            Ok(())
        }
        ["set-role", username, role] => {
            let role = Role::parse(role).ok_or("the role must be user, moderator or admin")?;
            admin::set_role_locally(&open().await?, username, role)
                .await
                .map_err(|e| format!("{e:?}"))?;
            println!("{username} is now {}", role.as_str());
            Ok(())
        }
        ["openapi"] => {
            println!(
                "{}",
                routes::openapi()
                    .to_pretty_json()
                    .map_err(|e| e.to_string())?
            );
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

async fn serve(state: AppState) -> Result<(), String> {
    if !database::is_current(&state.db)
        .await
        .map_err(|e| e.to_string())?
    {
        return Err("migrations are pending; run `sonic4-online-server migrate`".into());
    }
    let addr = state.config.bind_addr;
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| format!("{addr}: {e}"))?;
    tracing::info!(%addr, "listening");
    tokio::spawn(maintenance::run(state.clone()));
    let app = routes::app(state).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown())
        .await
        .map_err(|e| e.to_string())
}

/// Ctrl-C, or SIGTERM from systemd. Requests in progress finish first.
async fn shutdown() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! { _ = ctrl_c => {}, _ = term.recv() => {} }
            return;
        }
    }
    let _ = ctrl_c.await;
}

//! Rigged: a coin race where some players are secretly dealt an advantage.
//!
//! One binary serves the REST API under `/api`, game rooms over `/ws`,
//! and the compiled WASM client from `STATIC_DIR`.

mod auth;
mod error;
mod game;
mod stats;

use std::{
    collections::HashMap,
    env,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::Context;
use axum::{
    Json, Router,
    extract::State,
    routing::{delete, get, post},
};
use rigged_shared::api::LegalInfo;
use sqlx::{PgPool, postgres::PgPoolOptions};
use tokio::net::TcpListener;
use tower_http::{
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};
use tracing_subscriber::EnvFilter;

pub struct Config {
    /// Set the Secure flag on the session cookie (true behind HTTPS).
    pub cookie_secure: bool,
    /// If set, WebSocket handshakes must carry exactly this Origin.
    pub allowed_origin: Option<String>,
    /// Operator details for the Impressum and privacy notice.
    pub legal: LegalInfo,
}

fn env_nonempty(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

/// `LEGAL_ADDRESS` uses `|` between lines, e.g. `Musterstr. 1|80331 München|Germany`.
fn legal_from_env() -> LegalInfo {
    LegalInfo {
        name: env_nonempty("LEGAL_NAME"),
        address_lines: env_nonempty("LEGAL_ADDRESS")
            .map(|a| {
                a.split('|')
                    .map(|l| l.trim().to_owned())
                    .filter(|l| !l.is_empty())
                    .collect()
            })
            .unwrap_or_default(),
        email: env_nonempty("LEGAL_EMAIL"),
        hosting: env_nonempty("LEGAL_HOSTING"),
    }
}

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub rooms: game::Rooms,
    pub config: Arc<Config>,
    pub login_failures: Arc<Mutex<HashMap<String, (u32, Instant)>>>,
}

fn env_flag(name: &str) -> bool {
    env::var(name).is_ok_and(|v| matches!(v.as_str(), "1" | "true" | "yes"))
}

/// `GET /api/legal`
async fn legal(State(state): State<AppState>) -> Json<LegalInfo> {
    Json(state.config.legal.clone())
}

pub fn router(state: AppState, static_dir: &str) -> Router {
    let index = format!("{static_dir}/index.html");
    // Unknown paths fall back to index.html so client-side routes work on reload.
    let spa = ServeDir::new(static_dir).fallback(ServeFile::new(index));

    Router::new()
        .route("/api/health", get(|| async { "ok" }))
        .route("/api/session", post(auth::session))
        .route("/api/me", get(auth::me))
        .route("/api/signup", post(auth::signup))
        .route("/api/login", post(auth::login))
        .route("/api/logout", post(auth::logout))
        .route("/api/account", delete(auth::delete_account))
        .route("/api/legal", get(legal))
        .route("/api/ledger", get(stats::ledger))
        .route("/api/global", get(stats::global))
        .route("/api/rooms", post(game::create_room))
        .route("/ws", get(game::ws_handler))
        .fallback_service(spa)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("rigged_server=info,tower_http=warn")),
        )
        .init();

    let database_url = env::var("DATABASE_URL").context("DATABASE_URL must be set")?;
    let bind_addr = env::var("BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:3000".into());
    let static_dir = env::var("STATIC_DIR").unwrap_or_else(|_| "dist".into());

    let db = PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&database_url)
        .await
        .context("connecting to Postgres")?;
    sqlx::migrate!("./migrations")
        .run(&db)
        .await
        .context("running migrations")?;

    let state = AppState {
        db,
        rooms: game::Rooms::default(),
        config: Arc::new(Config {
            cookie_secure: env_flag("COOKIE_SECURE"),
            allowed_origin: env_nonempty("ALLOWED_ORIGIN"),
            legal: legal_from_env(),
        }),
        login_failures: Arc::default(),
    };

    if !state.config.legal.configured() {
        tracing::warn!(
            "LEGAL_NAME, LEGAL_ADDRESS and LEGAL_EMAIL are not all set: the Impressum and privacy notice are incomplete"
        );
    }

    let housekeeping = state.clone();
    tokio::spawn(async move {
        let mut every_hour = tokio::time::interval(Duration::from_secs(3600));
        loop {
            every_hour.tick().await;
            if let Err(err) = auth::cleanup(&housekeeping).await {
                tracing::warn!(error = ?err, "cleanup failed");
            }
        }
    });

    let listener = TcpListener::bind(&bind_addr)
        .await
        .with_context(|| format!("binding {bind_addr}"))?;
    tracing::info!("listening on http://{bind_addr}, serving {static_dir}");
    axum::serve(listener, router(state, &static_dir))
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("shutting down");
}

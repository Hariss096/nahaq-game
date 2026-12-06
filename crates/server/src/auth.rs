//! Guest sessions, signup (upgrades the guest in place) and login.
//!
//! Sessions are random 256-bit tokens in an HttpOnly cookie; the database only
//! stores their SHA-256. Passwords are hashed with Argon2id off the async runtime.

use std::{
    sync::OnceLock,
    time::{Duration as StdDuration, Instant},
};

use anyhow::{Context, anyhow};
use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use axum::{Json, extract::State, http::StatusCode};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use rigged_shared::api::{Credentials, Me, validate_password, validate_username};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    AppState,
    error::{AppError, AppResult},
};

pub const COOKIE_NAME: &str = "rigged_sid";
const SESSION_DAYS: i64 = 30;
const MAX_LOGIN_FAILURES: u32 = 10;
const LOGIN_WINDOW: StdDuration = StdDuration::from_secs(15 * 60);

#[derive(Clone, Debug, sqlx::FromRow)]
pub struct User {
    pub id: Uuid,
    pub display_name: String,
    pub is_guest: bool,
}

fn new_token() -> anyhow::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow!("getrandom failed: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn hash_token(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

fn session_cookie(state: &AppState, token: String) -> Cookie<'static> {
    Cookie::build((COOKIE_NAME, token))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Lax)
        .secure(state.config.cookie_secure)
        .max_age(time::Duration::days(SESSION_DAYS))
        .build()
}

/// Resolve the session cookie to a user, if it is valid and unexpired.
pub async fn current_user(state: &AppState, jar: &CookieJar) -> AppResult<Option<User>> {
    let Some(cookie) = jar.get(COOKIE_NAME) else {
        return Ok(None);
    };
    let user = sqlx::query_as::<_, User>(
        "select u.id, u.display_name, u.is_guest
         from sessions s join users u on u.id = s.user_id
         where s.token_hash = $1 and s.expires_at > now()",
    )
    .bind(hash_token(cookie.value()))
    .fetch_optional(&state.db)
    .await?;
    Ok(user)
}

async fn create_session(state: &AppState, user_id: Uuid) -> anyhow::Result<String> {
    let token = new_token()?;
    sqlx::query(
        "insert into sessions (token_hash, user_id, expires_at)
         values ($1, $2, now() + make_interval(days => $3))",
    )
    .bind(hash_token(&token))
    .bind(user_id)
    .bind(SESSION_DAYS as i32)
    .execute(&state.db)
    .await?;
    Ok(token)
}

async fn delete_session(state: &AppState, jar: &CookieJar) -> anyhow::Result<()> {
    if let Some(cookie) = jar.get(COOKIE_NAME) {
        sqlx::query("delete from sessions where token_hash = $1")
            .bind(hash_token(cookie.value()))
            .execute(&state.db)
            .await?;
    }
    Ok(())
}

async fn me_for(state: &AppState, user: &User) -> AppResult<Me> {
    let rounds_played: i64 =
        sqlx::query_scalar("select count(*) from round_players where user_id = $1")
            .bind(user.id)
            .fetch_one(&state.db)
            .await?;
    Ok(Me {
        id: user.id.to_string(),
        name: user.display_name.clone(),
        registered: !user.is_guest,
        rounds_played,
    })
}

async fn hash_password(password: String) -> anyhow::Result<String> {
    tokio::task::spawn_blocking(move || {
        Argon2::default()
            .hash_password(password.as_bytes())
            .map(|h| h.to_string())
            .map_err(|e| anyhow!("argon2 hash failed: {e}"))
    })
    .await
    .context("hash task panicked")?
}

/// A valid hash to verify against when the username does not exist, so a
/// missing user takes about as long to reject as a wrong password.
fn dummy_hash() -> &'static str {
    static DUMMY: OnceLock<String> = OnceLock::new();
    DUMMY.get_or_init(|| {
        Argon2::default()
            .hash_password(b"not-a-real-password")
            .map(|h| h.to_string())
            .expect("argon2 works")
    })
}

async fn verify_password(password: String, hash: Option<String>) -> anyhow::Result<bool> {
    tokio::task::spawn_blocking(move || {
        let found = hash.is_some();
        let hash = hash.unwrap_or_else(|| dummy_hash().to_owned());
        let parsed = PasswordHash::new(&hash).map_err(|e| anyhow!("bad stored hash: {e}"))?;
        let ok = Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok();
        Ok(found && ok)
    })
    .await
    .context("verify task panicked")?
}

fn is_unique_violation(err: &sqlx::Error) -> bool {
    matches!(err, sqlx::Error::Database(db) if db.is_unique_violation())
}

/// `POST /api/session`: return the current user, creating a guest if there is no session.
pub async fn session(
    State(state): State<AppState>,
    jar: CookieJar,
) -> AppResult<(CookieJar, Json<Me>)> {
    if let Some(user) = current_user(&state, &jar).await? {
        sqlx::query("update users set last_seen_at = now() where id = $1")
            .bind(user.id)
            .execute(&state.db)
            .await?;
        let me = me_for(&state, &user).await?;
        return Ok((jar, Json(me)));
    }

    let user = User {
        id: Uuid::new_v4(),
        display_name: format!("guest-{:04}", fastrand::u32(0..10_000)),
        is_guest: true,
    };
    sqlx::query("insert into users (id, display_name) values ($1, $2)")
        .bind(user.id)
        .bind(&user.display_name)
        .execute(&state.db)
        .await?;
    let token = create_session(&state, user.id).await?;
    let jar = jar.add(session_cookie(&state, token));
    Ok((
        jar,
        Json(Me {
            id: user.id.to_string(),
            name: user.display_name,
            registered: false,
            rounds_played: 0,
        }),
    ))
}

/// `GET /api/me`
pub async fn me(State(state): State<AppState>, jar: CookieJar) -> AppResult<Json<Me>> {
    let user = current_user(&state, &jar)
        .await?
        .ok_or_else(|| AppError::unauthorized("No session."))?;
    Ok(Json(me_for(&state, &user).await?))
}

/// `POST /api/signup`: give the current guest a username and password, keeping their rounds.
pub async fn signup(
    State(state): State<AppState>,
    jar: CookieJar,
    Json(creds): Json<Credentials>,
) -> AppResult<(CookieJar, Json<Me>)> {
    let username = creds.username.trim().to_owned();
    validate_username(&username).map_err(AppError::bad_request)?;
    validate_password(&creds.password).map_err(AppError::bad_request)?;

    let current = current_user(&state, &jar).await?;
    if current.as_ref().is_some_and(|u| !u.is_guest) {
        return Err(AppError::bad_request("You are already signed up."));
    }

    let password_hash = hash_password(creds.password).await?;
    let user_id = current.as_ref().map(|u| u.id).unwrap_or_else(Uuid::new_v4);

    let result = if current.is_some() {
        sqlx::query(
            "update users set username = $2, display_name = $2, password_hash = $3,
                              is_guest = false, last_seen_at = now()
             where id = $1",
        )
        .bind(user_id)
        .bind(&username)
        .bind(&password_hash)
        .execute(&state.db)
        .await
    } else {
        sqlx::query(
            "insert into users (id, username, display_name, password_hash, is_guest)
             values ($1, $2, $2, $3, false)",
        )
        .bind(user_id)
        .bind(&username)
        .bind(&password_hash)
        .execute(&state.db)
        .await
    };
    match result {
        Err(e) if is_unique_violation(&e) => {
            return Err(AppError::new(
                StatusCode::CONFLICT,
                "That username is taken.",
            ));
        }
        other => {
            other?;
        }
    }

    // New privilege level, new session token.
    delete_session(&state, &jar).await?;
    let token = create_session(&state, user_id).await?;
    let jar = jar.add(session_cookie(&state, token));
    let user = User {
        id: user_id,
        display_name: username,
        is_guest: false,
    };
    let me = me_for(&state, &user).await?;
    Ok((jar, Json(me)))
}

fn check_login_limit(state: &AppState, key: &str) -> AppResult<()> {
    let mut map = state.login_failures.lock().expect("limiter lock");
    map.retain(|_, (_, since)| since.elapsed() < LOGIN_WINDOW);
    if map
        .get(key)
        .is_some_and(|(count, _)| *count >= MAX_LOGIN_FAILURES)
    {
        return Err(AppError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many attempts. Try again in a few minutes.",
        ));
    }
    Ok(())
}

fn record_login_failure(state: &AppState, key: &str) {
    let mut map = state.login_failures.lock().expect("limiter lock");
    let entry = map.entry(key.to_owned()).or_insert((0, Instant::now()));
    entry.0 += 1;
}

/// `POST /api/login`
pub async fn login(
    State(state): State<AppState>,
    jar: CookieJar,
    Json(creds): Json<Credentials>,
) -> AppResult<(CookieJar, Json<Me>)> {
    let username = creds.username.trim().to_owned();
    if username.is_empty() || username.len() > 64 || creds.password.len() > 1024 {
        return Err(AppError::unauthorized("Wrong username or password."));
    }
    let key = username.to_ascii_lowercase();
    check_login_limit(&state, &key)?;

    let row: Option<(Uuid, String, String)> = sqlx::query_as(
        "select id, display_name, password_hash from users
         where lower(username) = lower($1) and not is_guest",
    )
    .bind(&username)
    .fetch_optional(&state.db)
    .await?;

    let (user_id, display_name, hash) = match row {
        Some((id, name, hash)) => (Some(id), name, Some(hash)),
        None => (None, String::new(), None),
    };
    if !verify_password(creds.password, hash).await? {
        record_login_failure(&state, &key);
        return Err(AppError::unauthorized("Wrong username or password."));
    }
    let user_id = user_id.expect("verified implies found");
    state
        .login_failures
        .lock()
        .expect("limiter lock")
        .remove(&key);

    delete_session(&state, &jar).await?;
    let token = create_session(&state, user_id).await?;
    let jar = jar.add(session_cookie(&state, token));
    let user = User {
        id: user_id,
        display_name,
        is_guest: false,
    };
    let me = me_for(&state, &user).await?;
    Ok((jar, Json(me)))
}

/// `POST /api/logout`
pub async fn logout(
    State(state): State<AppState>,
    jar: CookieJar,
) -> AppResult<(CookieJar, StatusCode)> {
    delete_session(&state, &jar).await?;
    let jar = jar.remove(Cookie::build(COOKIE_NAME).path("/"));
    Ok((jar, StatusCode::NO_CONTENT))
}

/// `DELETE /api/account`: erase the current user, guest or registered.
/// Sessions go with the user; their race rows stay only as anonymous numbers.
pub async fn delete_account(
    State(state): State<AppState>,
    jar: CookieJar,
) -> AppResult<(CookieJar, StatusCode)> {
    let user = current_user(&state, &jar)
        .await?
        .ok_or_else(|| AppError::unauthorized("No session."))?;
    sqlx::query("delete from users where id = $1")
        .bind(user.id)
        .execute(&state.db)
        .await?;
    tracing::info!(registered = !user.is_guest, "account deleted on request");
    let jar = jar.remove(Cookie::build(COOKIE_NAME).path("/"));
    Ok((jar, StatusCode::NO_CONTENT))
}

/// Hourly housekeeping: expired sessions, and guests idle for 30 days.
/// Their round rows stay, anonymised, for the global numbers.
pub async fn cleanup(state: &AppState) -> anyhow::Result<()> {
    let sessions = sqlx::query("delete from sessions where expires_at < now()")
        .execute(&state.db)
        .await?
        .rows_affected();
    let guests = sqlx::query(
        "delete from users where is_guest and last_seen_at < now() - interval '30 days'",
    )
    .execute(&state.db)
    .await?
    .rows_affected();
    if sessions + guests > 0 {
        tracing::info!(sessions, guests, "cleanup");
    }
    Ok(())
}

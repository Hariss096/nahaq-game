//! The Ledger (a registered player's luck-vs-skill record) and global numbers.

use axum::{Json, extract::State};
use axum_extra::extract::cookie::CookieJar;
use rigged_shared::{
    Advantage, Attribution,
    api::{AttributionCount, GlobalStats, Ledger, LedgerRound},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::{
    AppState,
    auth::current_user,
    error::{AppError, AppResult},
};

#[derive(sqlx::FromRow)]
struct Totals {
    rounds: i64,
    wins: i64,
    rigged_rounds: i64,
    rigged_wins: i64,
    avg_rank_rigged: Option<f64>,
    avg_rank_fair: Option<f64>,
}

#[derive(sqlx::FromRow)]
struct RecentRow {
    ended_at: OffsetDateTime,
    advantage: String,
    coins: i32,
    rank: i32,
    field_size: i32,
    attribution: Option<String>,
}

/// `GET /api/ledger`: signup perk.
pub async fn ledger(State(state): State<AppState>, jar: CookieJar) -> AppResult<Json<Ledger>> {
    let user = current_user(&state, &jar)
        .await?
        .ok_or_else(|| AppError::unauthorized("No session."))?;
    if user.is_guest {
        return Err(AppError::forbidden("Sign up to open your ledger."));
    }

    let totals: Totals = sqlx::query_as(
        "select count(*) as rounds,
                count(*) filter (where rank = 1) as wins,
                count(*) filter (where advantage <> 'none') as rigged_rounds,
                count(*) filter (where advantage <> 'none' and rank = 1) as rigged_wins,
                (avg(rank) filter (where advantage <> 'none'))::float8 as avg_rank_rigged,
                (avg(rank) filter (where advantage = 'none'))::float8 as avg_rank_fair
         from round_players where user_id = $1",
    )
    .bind(user.id)
    .fetch_one(&state.db)
    .await?;

    let counts: Vec<(String, bool, i64)> = sqlx::query_as(
        "select attribution, advantage <> 'none' as rigged, count(*)
         from round_players
         where user_id = $1 and attribution is not null
         group by 1, 2 order by 1, 2",
    )
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;
    let attributions = counts
        .into_iter()
        .filter_map(|(choice, rigged, count)| {
            Some(AttributionCount {
                choice: Attribution::parse(&choice)?,
                rigged,
                count,
            })
        })
        .collect();

    let recent: Vec<RecentRow> = sqlx::query_as(
        "select r.ended_at, rp.advantage, rp.coins, rp.rank, r.field_size, rp.attribution
         from round_players rp join rounds r on r.id = rp.round_id
         where rp.user_id = $1
         order by r.ended_at desc limit 20",
    )
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;
    let recent = recent
        .into_iter()
        .map(|r| LedgerRound {
            played_at: r.ended_at.format(&Rfc3339).unwrap_or_default(),
            advantage: Advantage::parse(&r.advantage).unwrap_or(Advantage::None),
            coins: r.coins,
            rank: r.rank,
            field_size: r.field_size,
            attribution: r.attribution.as_deref().and_then(Attribution::parse),
        })
        .collect();

    Ok(Json(Ledger {
        rounds: totals.rounds,
        wins: totals.wins,
        rigged_rounds: totals.rigged_rounds,
        rigged_wins: totals.rigged_wins,
        avg_rank_rigged: totals.avg_rank_rigged,
        avg_rank_fair: totals.avg_rank_fair,
        attributions,
        recent,
    }))
}

#[derive(sqlx::FromRow)]
struct GlobalRow {
    rounds: i64,
    players: i64,
    human_wins: i64,
    rigged_wins: i64,
    rigged_wins_answered: i64,
    rigged_wins_credit_self: i64,
}

/// `GET /api/global`: public numbers for the home page.
pub async fn global(State(state): State<AppState>) -> AppResult<Json<GlobalStats>> {
    let row: GlobalRow = sqlx::query_as(
        "select (select count(*) from rounds) as rounds,
                count(distinct user_id) as players,
                count(*) filter (where rank = 1) as human_wins,
                count(*) filter (where rank = 1 and advantage <> 'none') as rigged_wins,
                count(*) filter (where rank = 1 and advantage <> 'none'
                                 and attribution is not null) as rigged_wins_answered,
                count(*) filter (where rank = 1 and advantage <> 'none'
                                 and attribution in ('skill', 'strategy')) as rigged_wins_credit_self
         from round_players",
    )
    .fetch_one(&state.db)
    .await?;
    Ok(Json(GlobalStats {
        rounds: row.rounds,
        players: row.players,
        human_wins: row.human_wins,
        rigged_wins: row.rigged_wins,
        rigged_wins_answered: row.rigged_wins_answered,
        rigged_wins_credit_self: row.rigged_wins_credit_self,
    }))
}

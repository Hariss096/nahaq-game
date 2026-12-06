//! One room: lobby, countdown, a 60 second race, the attribution question,
//! then the reveal. The server is authoritative; clients only send input.

use std::{
    f32::consts::TAU,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use axum::extract::ws::Utf8Bytes;
use rigged_shared::{
    Advantage, Attribution,
    protocol::{ClientMsg, CoinSnap, Pid, PlayerInfo, PlayerSnap, RevealRow, ServerMsg, Standing},
    rules::{
        ARENA_SIZE, ATTRIBUTION_SECS, COUNTDOWN_SECS, FIELD_SIZE, LOBBY_SECS, MAX_PLAYERS,
        PLAYER_RADIUS, REVEAL_SECS, ROUND_SECS, TICK_SECS, dist2, normalize_input, quantize, ranks,
        step,
    },
};
use sqlx::PgPool;
use time::OffsetDateTime;
use tokio::sync::mpsc::{self, error::TrySendError};
use uuid::Uuid;

use super::{
    Outbox, RoomCmd, RoomStatus,
    bots::{BOT_NAMES, BotBrain},
};
use crate::AppState;

/// Public rooms close as soon as they are empty, private rooms after 10 minutes.
const PUBLIC_EMPTY_GRACE: f32 = 2.0;
const PRIVATE_EMPTY_GRACE: f32 = 600.0;
const SPAWN_RING: f32 = 230.0;

#[derive(Debug, Clone, Copy)]
pub struct Coin {
    pub id: u32,
    pub pos: (f32, f32),
}

struct Member {
    pid: Pid,
    user_id: Option<Uuid>,
    name: String,
    color: u8,
    out: Option<Outbox>,
    bot: Option<BotBrain>,
    in_round: bool,
    pos: (f32, f32),
    dir: (f32, f32),
    coins: u32,
    advantage: Advantage,
    attribution: Option<Attribution>,
}

impl Member {
    fn is_human(&self) -> bool {
        self.bot.is_none()
    }

    fn info(&self) -> PlayerInfo {
        PlayerInfo {
            id: self.pid,
            name: self.name.clone(),
            color: self.color,
            bot: self.bot.is_some(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    Lobby { starts_in: Option<f32> },
    Countdown(f32),
    Playing(f32),
    Attribution(f32),
    Reveal(f32),
}

pub struct Room {
    code: String,
    private: bool,
    host_user: Option<Uuid>,
    host_pid: Option<Pid>,
    state: AppState,
    status: Arc<RoomStatus>,
    members: Vec<Member>,
    coins: Vec<Coin>,
    next_pid: Pid,
    next_coin: u32,
    phase: Phase,
    rng: fastrand::Rng,
    round_started_at: OffsetDateTime,
    lobby_timer: f32,
    empty_for: f32,
}

pub async fn run(mut room: Room, mut rx: mpsc::UnboundedReceiver<RoomCmd>) {
    let mut ticker = tokio::time::interval(Duration::from_secs_f32(TICK_SECS));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            cmd = rx.recv() => match cmd {
                Some(cmd) => room.handle(cmd),
                None => break,
            },
            _ = ticker.tick() => {
                if !room.tick(TICK_SECS) {
                    break;
                }
            }
        }
    }
    room.state.rooms.remove(&room.code);
}

fn encode(msg: &ServerMsg) -> Utf8Bytes {
    serde_json::to_string(msg)
        .expect("server messages always serialise")
        .into()
}

impl Room {
    pub fn new(
        code: String,
        private: bool,
        host_user: Option<Uuid>,
        state: AppState,
        status: Arc<RoomStatus>,
    ) -> Self {
        Self {
            code,
            private,
            host_user,
            host_pid: None,
            state,
            status,
            members: Vec::new(),
            coins: Vec::new(),
            next_pid: 1,
            next_coin: 1,
            phase: Phase::Lobby { starts_in: None },
            rng: fastrand::Rng::new(),
            round_started_at: OffsetDateTime::now_utc(),
            lobby_timer: 0.0,
            empty_for: 0.0,
        }
    }

    fn humans(&self) -> impl Iterator<Item = &Member> {
        self.members.iter().filter(|m| m.is_human())
    }

    fn human_count(&self) -> usize {
        self.humans().count()
    }

    fn update_status(&self) {
        let humans = self.human_count();
        self.status.humans.store(humans, Ordering::Relaxed);
        let joinable =
            !self.private && matches!(self.phase, Phase::Lobby { .. }) && humans < MAX_PLAYERS;
        self.status.joinable.store(joinable, Ordering::Relaxed);
    }

    // ---- messaging -------------------------------------------------------

    fn send_to(&self, pid: Pid, msg: &ServerMsg) {
        if let Some(out) = self
            .members
            .iter()
            .find(|m| m.pid == pid)
            .and_then(|m| m.out.as_ref())
        {
            push(out, encode(msg));
        }
    }

    fn broadcast(&self, msg: &ServerMsg) {
        let frame = encode(msg);
        for out in self.members.iter().filter_map(|m| m.out.as_ref()) {
            push(out, frame.clone());
        }
    }

    fn lobby_msg(&self) -> ServerMsg {
        let starts_in = match self.phase {
            Phase::Lobby { starts_in } => starts_in,
            _ => None,
        };
        ServerMsg::Lobby {
            players: self.humans().map(Member::info).collect(),
            starts_in,
            waiting_for_host: self.private,
        }
    }

    fn round_start_msg(&self, playing: bool, countdown: f32) -> ServerMsg {
        ServerMsg::RoundStart {
            players: self
                .members
                .iter()
                .filter(|m| m.in_round)
                .map(Member::info)
                .collect(),
            playing,
            countdown,
            round_secs: ROUND_SECS,
        }
    }

    fn snapshot_msg(&self) -> ServerMsg {
        let (countdown, time_left) = match self.phase {
            Phase::Countdown(t) => (t.max(0.0), ROUND_SECS),
            Phase::Playing(t) => (0.0, t.max(0.0)),
            _ => (0.0, 0.0),
        };
        ServerMsg::Snapshot {
            countdown,
            time_left,
            players: self
                .members
                .iter()
                .filter(|m| m.in_round)
                .map(|m| PlayerSnap {
                    id: m.pid,
                    x: quantize(m.pos.0),
                    y: quantize(m.pos.1),
                    coins: m.coins,
                })
                .collect(),
            coins: self
                .coins
                .iter()
                .map(|c| CoinSnap {
                    id: c.id,
                    x: quantize(c.pos.0),
                    y: quantize(c.pos.1),
                })
                .collect(),
        }
    }

    // ---- commands --------------------------------------------------------

    pub fn handle(&mut self, cmd: RoomCmd) {
        match cmd {
            RoomCmd::Join {
                user_id,
                name,
                out,
                reply,
            } => {
                let result = self.join(user_id, name, out);
                let _ = reply.send(result);
            }
            RoomCmd::Leave { pid } => self.leave(pid),
            RoomCmd::Client { pid, msg } => self.client(pid, msg),
        }
        self.update_status();
    }

    fn free_color(&self) -> u8 {
        (0..MAX_PLAYERS as u8)
            .find(|c| !self.members.iter().any(|m| m.color == *c))
            .unwrap_or(0)
    }

    fn join(&mut self, user_id: Uuid, name: String, out: Outbox) -> Result<Pid, String> {
        if self.human_count() >= MAX_PLAYERS {
            return Err("This room is full.".into());
        }
        let pid = self.next_pid;
        self.next_pid += 1;

        let taken = |n: &str| self.members.iter().any(|m| m.name == n);
        let name = if taken(&name) {
            (2..)
                .map(|i| format!("{name} ({i})"))
                .find(|n| !taken(n))
                .expect("some suffix is free")
        } else {
            name
        };

        let color = self.free_color();
        self.members.push(Member {
            pid,
            user_id: Some(user_id),
            name,
            color,
            out: Some(out),
            bot: None,
            in_round: false,
            pos: (ARENA_SIZE / 2.0, ARENA_SIZE / 2.0),
            dir: (0.0, 0.0),
            coins: 0,
            advantage: Advantage::None,
            attribution: None,
        });

        if self.private && (self.host_pid.is_none() || self.host_user == Some(user_id)) {
            self.host_pid = Some(pid);
        }
        self.send_to(
            pid,
            &ServerMsg::Welcome {
                you: pid,
                room: self.code.clone(),
                private: self.private,
                host: self.host_pid == Some(pid),
            },
        );

        match self.phase {
            Phase::Lobby { .. } => self.broadcast(&self.lobby_msg()),
            Phase::Countdown(t) => self.send_to(pid, &self.round_start_msg(false, t)),
            Phase::Playing(_) => self.send_to(pid, &self.round_start_msg(false, 0.0)),
            Phase::Attribution(_) | Phase::Reveal(_) => self.send_to(pid, &self.lobby_msg()),
        }
        tracing::debug!(room = %self.code, pid, "join");
        Ok(pid)
    }

    fn leave(&mut self, pid: Pid) {
        self.members.retain(|m| m.pid != pid);
        if self.host_pid == Some(pid) {
            let next_host = self.humans().next().map(|m| m.pid);
            self.host_pid = next_host;
            if let Some(new_host) = self.host_pid {
                self.send_to(
                    new_host,
                    &ServerMsg::Welcome {
                        you: new_host,
                        room: self.code.clone(),
                        private: self.private,
                        host: true,
                    },
                );
            }
        }
        if matches!(self.phase, Phase::Lobby { .. }) {
            self.broadcast(&self.lobby_msg());
        }
    }

    fn client(&mut self, pid: Pid, msg: ClientMsg) {
        let phase = self.phase;
        match msg {
            ClientMsg::Input { dx, dy } => {
                if matches!(phase, Phase::Countdown(_) | Phase::Playing(_))
                    && let Some(m) = self.members.iter_mut().find(|m| m.pid == pid && m.in_round)
                {
                    m.dir = normalize_input(dx, dy);
                }
            }
            ClientMsg::Attribute { choice } => {
                if matches!(phase, Phase::Attribution(_))
                    && let Some(m) = self
                        .members
                        .iter_mut()
                        .find(|m| m.pid == pid && m.in_round && m.attribution.is_none())
                {
                    m.attribution = Some(choice);
                }
            }
            ClientMsg::Start => {
                if self.private
                    && self.host_pid == Some(pid)
                    && matches!(phase, Phase::Lobby { .. })
                {
                    self.start_round();
                }
            }
        }
    }

    // ---- simulation ------------------------------------------------------

    /// Advance the room by `dt` seconds. Returns false when the room should close.
    pub fn tick(&mut self, dt: f32) -> bool {
        if self.human_count() == 0 {
            self.empty_for += dt;
            let grace = if self.private {
                PRIVATE_EMPTY_GRACE
            } else {
                PUBLIC_EMPTY_GRACE
            };
            if self.empty_for > grace {
                return false;
            }
        } else {
            self.empty_for = 0.0;
        }

        match self.phase {
            Phase::Lobby { starts_in } => {
                if !self.private {
                    let starts_in = if self.human_count() > 0 {
                        Some(starts_in.unwrap_or(LOBBY_SECS) - dt)
                    } else {
                        None
                    };
                    self.phase = Phase::Lobby { starts_in };
                    if starts_in.is_some_and(|t| t <= 0.0) {
                        self.start_round();
                        self.update_status();
                        return true;
                    }
                }
                self.lobby_timer -= dt;
                if self.lobby_timer <= 0.0 {
                    self.lobby_timer = 1.0;
                    self.broadcast(&self.lobby_msg());
                }
            }
            Phase::Countdown(t) => {
                let t = t - dt;
                self.phase = if t <= 0.0 {
                    Phase::Playing(ROUND_SECS)
                } else {
                    Phase::Countdown(t)
                };
                self.broadcast(&self.snapshot_msg());
            }
            Phase::Playing(t) => {
                self.simulate(dt);
                let t = t - dt;
                self.phase = Phase::Playing(t);
                self.broadcast(&self.snapshot_msg());
                if t <= 0.0 {
                    self.end_round();
                }
            }
            Phase::Attribution(t) => {
                let t = t - dt;
                self.phase = Phase::Attribution(t);
                let all_answered = self
                    .members
                    .iter()
                    .filter(|m| m.in_round && m.is_human())
                    .all(|m| m.attribution.is_some());
                if t <= 0.0 || all_answered {
                    self.reveal();
                }
            }
            Phase::Reveal(t) => {
                let t = t - dt;
                self.phase = Phase::Reveal(t);
                if t <= 0.0 {
                    self.back_to_lobby();
                }
            }
        }
        self.update_status();
        true
    }

    fn start_round(&mut self) {
        self.members.retain(|m| m.is_human());
        for m in &mut self.members {
            m.in_round = true;
        }

        // Fill empty seats with bots.
        let humans = self.members.len();
        let mut names: Vec<&str> = BOT_NAMES
            .iter()
            .copied()
            .filter(|n| !self.members.iter().any(|m| m.name == *n))
            .collect();
        self.rng.shuffle(&mut names);
        for name in names.into_iter().take(FIELD_SIZE.saturating_sub(humans)) {
            let pid = self.next_pid;
            self.next_pid += 1;
            let color = self.free_color();
            let brain = BotBrain::new(&mut self.rng);
            self.members.push(Member {
                pid,
                user_id: None,
                name: name.to_owned(),
                color,
                out: None,
                bot: Some(brain),
                in_round: true,
                pos: (0.0, 0.0),
                dir: (0.0, 0.0),
                coins: 0,
                advantage: Advantage::None,
                attribution: None,
            });
        }

        // Deal the hidden advantages: half the field gets one, chosen at random.
        let n = self.members.len();
        let mut order: Vec<usize> = (0..n).collect();
        self.rng.shuffle(&mut order);
        for (slot, &i) in order.iter().enumerate() {
            self.members[i].advantage = if slot < n / 2 {
                Advantage::RIGS[self.rng.usize(..Advantage::RIGS.len())]
            } else {
                Advantage::None
            };
        }

        // Spawn everyone on a ring around the centre, in shuffled order.
        let offset = self.rng.f32() * TAU;
        let centre = ARENA_SIZE / 2.0;
        for (slot, &i) in order.iter().enumerate() {
            let angle = offset + slot as f32 * TAU / n as f32;
            let m = &mut self.members[i];
            m.pos = (
                centre + angle.cos() * SPAWN_RING,
                centre + angle.sin() * SPAWN_RING,
            );
            m.dir = (0.0, 0.0);
            m.coins = m.advantage.starting_coins();
            m.attribution = None;
        }

        self.coins.clear();
        self.refill_coins();
        self.round_started_at = OffsetDateTime::now_utc();
        self.phase = Phase::Countdown(COUNTDOWN_SECS);
        for m in self.members.iter().filter(|m| m.is_human()) {
            self.send_to(m.pid, &self.round_start_msg(true, COUNTDOWN_SECS));
        }
        tracing::info!(room = %self.code, humans, field = n, "round start");
    }

    /// Coins on the board at once. Sparse enough that a race ends around 40 to 60 coins.
    fn coin_target(&self) -> usize {
        2 + self.members.iter().filter(|m| m.in_round).count()
    }

    fn refill_coins(&mut self) {
        while self.coins.len() < self.coin_target() {
            let pos = self.coin_spawn_point();
            self.coins.push(Coin {
                id: self.next_coin,
                pos,
            });
            self.next_coin = self.next_coin.wrapping_add(1);
        }
    }

    fn coin_spawn_point(&mut self) -> (f32, f32) {
        let margin = PLAYER_RADIUS + 10.0;
        let span = ARENA_SIZE - 2.0 * margin;

        // Coin rain: some spawns land close to the favoured player.
        let favoured: Vec<(f32, f32)> = self
            .members
            .iter()
            .filter(|m| m.in_round && self.rng.f32() < m.advantage.spawn_bias())
            .map(|m| m.pos)
            .collect();
        if let Some(&centre) = favoured.first() {
            let angle = self.rng.f32() * TAU;
            let r = 60.0 + self.rng.f32() * 100.0;
            return (
                (centre.0 + angle.cos() * r).clamp(margin, ARENA_SIZE - margin),
                (centre.1 + angle.sin() * r).clamp(margin, ARENA_SIZE - margin),
            );
        }

        // Otherwise uniform, avoiding a spot right under a player.
        let mut pos = (0.0, 0.0);
        for _ in 0..8 {
            pos = (
                margin + self.rng.f32() * span,
                margin + self.rng.f32() * span,
            );
            if self
                .members
                .iter()
                .filter(|m| m.in_round)
                .all(|m| dist2(m.pos, pos) > 50.0 * 50.0)
            {
                break;
            }
        }
        pos
    }

    fn simulate(&mut self, dt: f32) {
        for i in 0..self.members.len() {
            let m = &mut self.members[i];
            if !m.in_round {
                continue;
            }
            if let Some(brain) = m.bot.as_mut() {
                m.dir = brain.steer(m.pos, &self.coins, dt, &mut self.rng);
            }
            m.pos = step(m.pos, m.dir, m.advantage.speed(), dt);
        }

        // Each coin goes to the closest player whose pickup radius reaches it.
        let mut collected = Vec::new();
        for (ci, coin) in self.coins.iter().enumerate() {
            let winner = self
                .members
                .iter()
                .enumerate()
                .filter(|(_, m)| m.in_round)
                .map(|(mi, m)| (mi, dist2(m.pos, coin.pos), m.advantage.pickup_radius()))
                .filter(|(_, d2, r)| *d2 <= r * r)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((mi, _, _)) = winner {
                collected.push((ci, mi));
            }
        }
        for &(ci, mi) in collected.iter().rev() {
            self.coins.swap_remove(ci);
            self.members[mi].coins += 1;
        }
        self.refill_coins();
    }

    fn standings(&self) -> Vec<(usize, u32)> {
        let idx: Vec<usize> = (0..self.members.len())
            .filter(|&i| self.members[i].in_round)
            .collect();
        let coins: Vec<u32> = idx.iter().map(|&i| self.members[i].coins).collect();
        let mut out: Vec<(usize, u32)> = idx.into_iter().zip(ranks(&coins)).collect();
        out.sort_by_key(|&(i, rank)| (rank, self.members[i].pid));
        out
    }

    fn end_round(&mut self) {
        for m in &mut self.members {
            m.dir = (0.0, 0.0);
        }
        self.coins.clear();
        let standings = self
            .standings()
            .into_iter()
            .map(|(i, rank)| {
                let m = &self.members[i];
                Standing {
                    id: m.pid,
                    name: m.name.clone(),
                    bot: m.bot.is_some(),
                    coins: m.coins,
                    rank,
                }
            })
            .collect();
        self.phase = Phase::Attribution(ATTRIBUTION_SECS);
        self.broadcast(&ServerMsg::AskAttribution {
            standings,
            seconds: ATTRIBUTION_SECS,
        });
    }

    fn reveal(&mut self) {
        let standings = self.standings();
        let rows: Vec<RevealRow> = standings
            .iter()
            .map(|&(i, rank)| {
                let m = &self.members[i];
                RevealRow {
                    id: m.pid,
                    name: m.name.clone(),
                    bot: m.bot.is_some(),
                    advantage: m.advantage,
                    coins: m.coins,
                    rank,
                    attribution: m.attribution,
                }
            })
            .collect();
        self.phase = Phase::Reveal(REVEAL_SECS);
        self.broadcast(&ServerMsg::Reveal {
            rows,
            seconds: REVEAL_SECS,
        });

        let players: Vec<PersistRow> = standings
            .iter()
            .filter_map(|&(i, rank)| {
                let m = &self.members[i];
                Some(PersistRow {
                    user_id: m.user_id?,
                    advantage: m.advantage,
                    coins: m.coins,
                    rank,
                    attribution: m.attribution,
                })
            })
            .collect();
        if !players.is_empty() {
            let record = RoundRecord {
                room_code: self.code.clone(),
                private: self.private,
                field_size: standings.len() as i32,
                started_at: self.round_started_at,
                ended_at: OffsetDateTime::now_utc(),
                players,
            };
            let db = self.state.db.clone();
            tokio::spawn(async move {
                if let Err(err) = persist(&db, record).await {
                    tracing::error!(error = ?err, "failed to save round");
                }
            });
        }
    }

    fn back_to_lobby(&mut self) {
        self.members.retain(|m| m.is_human());
        for m in &mut self.members {
            m.in_round = false;
            m.advantage = Advantage::None;
            m.attribution = None;
            m.coins = 0;
        }
        self.phase = Phase::Lobby { starts_in: None };
        self.lobby_timer = 0.0;
    }
}

/// Snapshots are droppable; if a client falls this far behind it will catch up on the next one.
fn push(out: &Outbox, frame: Utf8Bytes) {
    if let Err(TrySendError::Full(_)) = out.try_send(frame) {
        tracing::debug!("client outbox full, dropping frame");
    }
}

struct PersistRow {
    user_id: Uuid,
    advantage: Advantage,
    coins: u32,
    rank: u32,
    attribution: Option<Attribution>,
}

struct RoundRecord {
    room_code: String,
    private: bool,
    field_size: i32,
    started_at: OffsetDateTime,
    ended_at: OffsetDateTime,
    players: Vec<PersistRow>,
}

async fn persist(db: &PgPool, record: RoundRecord) -> anyhow::Result<()> {
    let mut tx = db.begin().await?;
    let round_id = Uuid::new_v4();
    sqlx::query(
        "insert into rounds (id, room_code, private, field_size, started_at, ended_at)
         values ($1, $2, $3, $4, $5, $6)",
    )
    .bind(round_id)
    .bind(&record.room_code)
    .bind(record.private)
    .bind(record.field_size)
    .bind(record.started_at)
    .bind(record.ended_at)
    .execute(&mut *tx)
    .await?;
    for p in &record.players {
        sqlx::query(
            "insert into round_players (round_id, user_id, advantage, coins, rank, attribution)
             values ($1, $2, $3, $4, $5, $6)",
        )
        .bind(round_id)
        .bind(p.user_id)
        .bind(p.advantage.as_str())
        .bind(p.coins as i32)
        .bind(p.rank as i32)
        .bind(p.attribution.map(Attribution::as_str))
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

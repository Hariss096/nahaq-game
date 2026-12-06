//! Client-side game state: snapshot interpolation, input and canvas drawing.
//! The server is authoritative; the client only renders and sends intent.

use std::{collections::HashMap, f64::consts::TAU};

use rigged_shared::{
    protocol::{CoinSnap, Pid, PlayerInfo, PlayerSnap},
    rules::{ARENA_SIZE, COIN_RADIUS, PLAYER_COLORS, PLAYER_RADIUS, TICK_SECS, normalize_input},
};
use web_sys::CanvasRenderingContext2d;

const PAPER: &str = "#f3eee2";
const RULE: &str = "#e1d8c3";
const MARGIN: &str = "rgba(122, 31, 31, 0.28)";
const INK: &str = "#2b2a26";
const BRASS: &str = "#c39a3a";
const BRASS_DARK: &str = "#7a5a16";

#[derive(Default)]
pub struct Scene {
    pub you: Option<Pid>,
    pub players: HashMap<Pid, PlayerInfo>,
    prev: Option<(f64, Vec<PlayerSnap>)>,
    curr: Option<(f64, Vec<PlayerSnap>)>,
    coins: Vec<CoinSnap>,
}

pub struct Drawn {
    pub id: Pid,
    pub x: f64,
    pub y: f64,
    pub coins: u32,
}

impl Scene {
    pub fn start_round(&mut self, players: Vec<PlayerInfo>) {
        self.players = players.into_iter().map(|p| (p.id, p)).collect();
        self.clear();
    }

    pub fn clear(&mut self) {
        self.prev = None;
        self.curr = None;
        self.coins.clear();
    }

    pub fn push(&mut self, now: f64, players: Vec<PlayerSnap>, coins: Vec<CoinSnap>) {
        self.prev = self.curr.take();
        self.curr = Some((now, players));
        self.coins = coins;
    }

    /// Positions blended between the last two snapshots: rendering runs one
    /// tick behind the server so motion stays smooth at 60 fps on 20 Hz data.
    pub fn positions(&self, now: f64) -> Vec<Drawn> {
        let Some((t, curr)) = &self.curr else {
            return Vec::new();
        };
        let alpha = ((now - t) / (TICK_SECS as f64 * 1000.0)).clamp(0.0, 1.0);
        curr.iter()
            .map(|p| {
                let (px, py) = self
                    .prev
                    .as_ref()
                    .and_then(|(_, prev)| prev.iter().find(|q| q.id == p.id))
                    .map(|q| (q.x as f64, q.y as f64))
                    .unwrap_or((p.x as f64, p.y as f64));
                Drawn {
                    id: p.id,
                    x: px + (p.x as f64 - px) * alpha,
                    y: py + (p.y as f64 - py) * alpha,
                    coins: p.coins,
                }
            })
            .collect()
    }

    pub fn my_position(&self, now: f64) -> Option<(f64, f64)> {
        let you = self.you?;
        self.positions(now)
            .into_iter()
            .find(|d| d.id == you)
            .map(|d| (d.x, d.y))
    }
}

/// Keyboard and pointer state. Pointer mode steers toward the held point.
#[derive(Default)]
pub struct Input {
    up: bool,
    down: bool,
    left: bool,
    right: bool,
    /// Arena coordinates of a held pointer or finger.
    pub pointer: Option<(f64, f64)>,
    last_sent: (f32, f32),
    last_sent_at: f64,
}

impl Input {
    /// Returns true if the key is a movement key.
    pub fn set_key(&mut self, code: &str, pressed: bool) -> bool {
        match code {
            "KeyW" | "ArrowUp" => self.up = pressed,
            "KeyS" | "ArrowDown" => self.down = pressed,
            "KeyA" | "ArrowLeft" => self.left = pressed,
            "KeyD" | "ArrowRight" => self.right = pressed,
            _ => return false,
        }
        true
    }

    pub fn release_all(&mut self) {
        let last = (self.last_sent, self.last_sent_at);
        *self = Self::default();
        (self.last_sent, self.last_sent_at) = last;
    }

    fn desired(&self, me: Option<(f64, f64)>) -> (f32, f32) {
        if let (Some(target), Some(me)) = (self.pointer, me) {
            let (dx, dy) = (target.0 - me.0, target.1 - me.1);
            let len = (dx * dx + dy * dy).sqrt();
            return if len < PLAYER_RADIUS as f64 * 0.5 {
                (0.0, 0.0)
            } else {
                ((dx / len) as f32, (dy / len) as f32)
            };
        }
        let axis = |neg: bool, pos: bool| (pos as i8 - neg as i8) as f32;
        normalize_input(axis(self.left, self.right), axis(self.up, self.down))
    }

    /// The direction to send, if it changed enough since the last send.
    pub fn poll(&mut self, me: Option<(f64, f64)>, now: f64) -> Option<(f32, f32)> {
        let want = self.desired(me);
        let zero = |v: (f32, f32)| v == (0.0, 0.0);
        let delta = (want.0 - self.last_sent.0).abs() + (want.1 - self.last_sent.1).abs();
        let toggled = zero(want) != zero(self.last_sent);
        if toggled || (delta > 0.08 && now - self.last_sent_at > 45.0) {
            self.last_sent = want;
            self.last_sent_at = now;
            Some(want)
        } else {
            None
        }
    }
}

fn disc(ctx: &CanvasRenderingContext2d, x: f64, y: f64, r: f64) {
    ctx.begin_path();
    let _ = ctx.arc(x, y, r, 0.0, TAU);
}

/// `text_scale` is arena units per CSS pixel, so labels stay readable when the
/// arena is shrunk to fit a phone screen.
pub fn draw(ctx: &CanvasRenderingContext2d, scene: &Scene, now: f64, text_scale: f64) {
    let size = ARENA_SIZE as f64;

    // Ledger paper: ruled grid and a red margin line.
    ctx.set_fill_style_str(PAPER);
    ctx.fill_rect(0.0, 0.0, size, size);
    ctx.set_stroke_style_str(RULE);
    ctx.set_line_width(1.0);
    ctx.begin_path();
    let mut v = 40.0;
    while v < size {
        ctx.move_to(v, 0.0);
        ctx.line_to(v, size);
        ctx.move_to(0.0, v);
        ctx.line_to(size, v);
        v += 40.0;
    }
    ctx.stroke();
    ctx.set_stroke_style_str(MARGIN);
    ctx.begin_path();
    ctx.move_to(60.0, 0.0);
    ctx.line_to(60.0, size);
    ctx.stroke();

    // Coins.
    ctx.set_line_width(1.5);
    for coin in &scene.coins {
        disc(ctx, coin.x as f64, coin.y as f64, COIN_RADIUS as f64);
        ctx.set_fill_style_str(BRASS);
        ctx.fill();
        ctx.set_stroke_style_str(BRASS_DARK);
        ctx.stroke();
    }

    // Players.
    ctx.set_text_align("center");
    ctx.set_text_baseline("middle");
    let r = PLAYER_RADIUS as f64;
    for d in scene.positions(now) {
        let info = scene.players.get(&d.id);
        let color = info
            .map(|i| PLAYER_COLORS[i.color as usize % PLAYER_COLORS.len()])
            .unwrap_or(INK);
        let is_you = scene.you == Some(d.id);

        if is_you {
            disc(ctx, d.x, d.y, r + 6.0);
            ctx.set_stroke_style_str(INK);
            ctx.set_line_width(2.0);
            ctx.stroke();
        }
        disc(ctx, d.x, d.y, r);
        ctx.set_fill_style_str(color);
        ctx.fill();

        ctx.set_fill_style_str(PAPER);
        let coin_px = (13.0 * text_scale.min(1.4)).round();
        ctx.set_font(&format!(
            "600 {coin_px}px 'IBM Plex Mono', ui-monospace, monospace"
        ));
        let _ = ctx.fill_text(&d.coins.to_string(), d.x, d.y + 0.5);

        let label = match info {
            Some(i) if is_you => format!("{} (you)", i.name),
            Some(i) if i.bot => format!("{} (bot)", i.name),
            Some(i) => i.name.clone(),
            None => String::new(),
        };
        ctx.set_fill_style_str(INK);
        ctx.set_font("500 12px 'IBM Plex Mono', ui-monospace, monospace");
        let label_y = if d.y < r * 3.0 {
            d.y + r + 13.0
        } else {
            d.y - r - 11.0
        };
        let _ = ctx.fill_text(&label, d.x, label_y);
    }
}

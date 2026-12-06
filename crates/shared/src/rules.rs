use serde::{Deserialize, Serialize};

/// Square arena so the game is playable on a portrait phone screen.
pub const ARENA_SIZE: f32 = 720.0;
pub const PLAYER_RADIUS: f32 = 15.0;
pub const COIN_RADIUS: f32 = 7.0;
/// Units per second for a player without a speed advantage.
pub const BASE_SPEED: f32 = 200.0;

pub const TICK_HZ: u32 = 20;
pub const TICK_SECS: f32 = 1.0 / TICK_HZ as f32;

pub const LOBBY_SECS: f32 = 8.0;
pub const COUNTDOWN_SECS: f32 = 3.0;
pub const ROUND_SECS: f32 = 60.0;
pub const ATTRIBUTION_SECS: f32 = 20.0;
pub const REVEAL_SECS: f32 = 30.0;

pub const MAX_PLAYERS: usize = 8;
/// Bots fill empty seats up to this many players so a solo visitor still gets a race.
pub const FIELD_SIZE: usize = 6;

/// Ink colours on manila paper, indexed by `PlayerInfo::color`.
pub const PLAYER_COLORS: [&str; MAX_PLAYERS] = [
    "#1f3a5f", // ink blue
    "#7a1f1f", // oxblood
    "#2f6f62", // verdigris
    "#b07a1c", // ochre
    "#5b2a4f", // plum
    "#a4502a", // rust
    "#5a6b2a", // olive
    "#3c4a52", // slate
];

/// The hidden edge a player may be dealt at the start of a round.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Advantage {
    None,
    Speed,
    Magnet,
    HeadStart,
    CoinRain,
}

impl Advantage {
    pub const RIGS: [Advantage; 4] = [
        Advantage::Speed,
        Advantage::Magnet,
        Advantage::HeadStart,
        Advantage::CoinRain,
    ];

    pub fn is_rigged(self) -> bool {
        self != Advantage::None
    }

    pub fn speed(self) -> f32 {
        match self {
            Advantage::Speed => BASE_SPEED * 1.3,
            _ => BASE_SPEED,
        }
    }

    /// Distance between player centre and coin centre at which a coin is collected.
    pub fn pickup_radius(self) -> f32 {
        let base = PLAYER_RADIUS + COIN_RADIUS + 2.0;
        match self {
            Advantage::Magnet => base * 2.0,
            _ => base,
        }
    }

    pub fn starting_coins(self) -> u32 {
        match self {
            Advantage::HeadStart => 8,
            _ => 0,
        }
    }

    /// Probability that a newly spawned coin is placed near this player.
    pub fn spawn_bias(self) -> f32 {
        match self {
            Advantage::CoinRain => 0.35,
            _ => 0.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Advantage::None => "None",
            Advantage::Speed => "Speed",
            Advantage::Magnet => "Magnet",
            Advantage::HeadStart => "Head start",
            Advantage::CoinRain => "Coin rain",
        }
    }

    pub fn explain(self) -> &'static str {
        match self {
            Advantage::None => "Played by the stated rules.",
            Advantage::Speed => "Moved 30% faster than everyone else.",
            Advantage::Magnet => "Collected coins from twice the normal distance.",
            Advantage::HeadStart => "Started the round with 8 coins already banked.",
            Advantage::CoinRain => "Had about a third of new coins spawn close to them.",
        }
    }

    /// The same as `explain`, addressed to the player who held it: "You " + this.
    pub fn explain_to_holder(self) -> &'static str {
        match self {
            Advantage::None => "played by the stated rules.",
            Advantage::Speed => "moved 30% faster than everyone else.",
            Advantage::Magnet => "collected coins from twice the normal distance.",
            Advantage::HeadStart => "started the round with 8 coins already banked.",
            Advantage::CoinRain => "had about a third of new coins spawn close to you.",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Advantage::None => "none",
            Advantage::Speed => "speed",
            Advantage::Magnet => "magnet",
            Advantage::HeadStart => "head_start",
            Advantage::CoinRain => "coin_rain",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "none" => Advantage::None,
            "speed" => Advantage::Speed,
            "magnet" => Advantage::Magnet,
            "head_start" => Advantage::HeadStart,
            "coin_rain" => Advantage::CoinRain,
            _ => return None,
        })
    }
}

/// What a player says decided their result, asked before the rig is revealed.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Attribution {
    Skill,
    Strategy,
    Luck,
    Rigged,
}

impl Attribution {
    pub const ALL: [Attribution; 4] = [
        Attribution::Skill,
        Attribution::Strategy,
        Attribution::Luck,
        Attribution::Rigged,
    ];

    /// True if the player credited themselves rather than circumstances.
    pub fn credits_self(self) -> bool {
        matches!(self, Attribution::Skill | Attribution::Strategy)
    }

    pub fn label(self) -> &'static str {
        match self {
            Attribution::Skill => "My skill",
            Attribution::Strategy => "My strategy",
            Attribution::Luck => "Luck",
            Attribution::Rigged => "The game was rigged",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Attribution::Skill => "skill",
            Attribution::Strategy => "strategy",
            Attribution::Luck => "luck",
            Attribution::Rigged => "rigged",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "skill" => Attribution::Skill,
            "strategy" => Attribution::Strategy,
            "luck" => Attribution::Luck,
            "rigged" => Attribution::Rigged,
            _ => return None,
        })
    }
}

/// Clamp an input vector to unit length and drop tiny values (stick drift, jitter).
pub fn normalize_input(dx: f32, dy: f32) -> (f32, f32) {
    if !dx.is_finite() || !dy.is_finite() {
        return (0.0, 0.0);
    }
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.05 {
        (0.0, 0.0)
    } else if len > 1.0 {
        (dx / len, dy / len)
    } else {
        (dx, dy)
    }
}

/// Advance a position by `dir * speed * dt`, keeping the player inside the arena.
pub fn step(pos: (f32, f32), dir: (f32, f32), speed: f32, dt: f32) -> (f32, f32) {
    let min = PLAYER_RADIUS;
    let max = ARENA_SIZE - PLAYER_RADIUS;
    (
        (pos.0 + dir.0 * speed * dt).clamp(min, max),
        (pos.1 + dir.1 * speed * dt).clamp(min, max),
    )
}

pub fn dist2(a: (f32, f32), b: (f32, f32)) -> f32 {
    let dx = a.0 - b.0;
    let dy = a.1 - b.1;
    dx * dx + dy * dy
}

/// Competition ranking by coins, highest first: ties share a rank (1, 2, 2, 4).
pub fn ranks(coins: &[u32]) -> Vec<u32> {
    coins
        .iter()
        .map(|&c| 1 + coins.iter().filter(|&&other| other > c).count() as u32)
        .collect()
}

/// Positions travel as u16 to keep snapshots small.
pub fn quantize(v: f32) -> u16 {
    v.round().clamp(0.0, u16::MAX as f32) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_share_ties() {
        assert_eq!(ranks(&[5, 9, 5, 1]), vec![2, 1, 2, 4]);
        assert_eq!(ranks(&[]), Vec::<u32>::new());
    }

    #[test]
    fn input_is_clamped() {
        let (x, y) = normalize_input(3.0, 4.0);
        assert!((x - 0.6).abs() < 1e-6 && (y - 0.8).abs() < 1e-6);
        assert_eq!(normalize_input(0.01, 0.0), (0.0, 0.0));
        assert_eq!(normalize_input(f32::NAN, 1.0), (0.0, 0.0));
    }

    #[test]
    fn step_stays_in_arena() {
        let p = step((10.0, 700.0), (-1.0, 1.0), 1000.0, 1.0);
        assert_eq!(p, (PLAYER_RADIUS, ARENA_SIZE - PLAYER_RADIUS));
    }

    #[test]
    fn enum_strings_round_trip() {
        for a in Advantage::RIGS.into_iter().chain([Advantage::None]) {
            assert_eq!(Advantage::parse(a.as_str()), Some(a));
        }
        for a in Attribution::ALL {
            assert_eq!(Attribution::parse(a.as_str()), Some(a));
        }
    }
}

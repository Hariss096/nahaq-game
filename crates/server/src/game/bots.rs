//! Bots fill empty seats. They are labelled as bots in the UI and can be
//! dealt hidden advantages like anyone else.

use rigged_shared::rules::dist2;

use super::room::Coin;

pub const BOT_NAMES: [&str; 12] = [
    "Bashir", "Mona", "Tariq", "Ines", "Kofi", "Yuki", "Saad", "Lena", "Omar", "Priya", "Jonas",
    "Hira",
];

#[derive(Debug, Clone)]
pub struct BotBrain {
    target: Option<u32>,
    retarget_in: f32,
    /// Fraction of full speed the bot uses, so humans can out-play it.
    focus: f32,
}

impl BotBrain {
    pub fn new(rng: &mut fastrand::Rng) -> Self {
        Self {
            target: None,
            retarget_in: 0.0,
            focus: 0.78 + rng.f32() * 0.15,
        }
    }

    /// Direction toward a coin. Bots re-plan every half second or so and
    /// sometimes chase the second-nearest coin instead of the nearest.
    pub fn steer(
        &mut self,
        pos: (f32, f32),
        coins: &[Coin],
        dt: f32,
        rng: &mut fastrand::Rng,
    ) -> (f32, f32) {
        self.retarget_in -= dt;
        let current = self
            .target
            .and_then(|id| coins.iter().find(|c| c.id == id))
            .filter(|_| self.retarget_in > 0.0);

        let target = match current {
            Some(coin) => Some(coin.pos),
            None => {
                self.retarget_in = 0.35 + rng.f32() * 0.6;
                let mut by_dist: Vec<&Coin> = coins.iter().collect();
                by_dist.sort_by(|a, b| dist2(pos, a.pos).total_cmp(&dist2(pos, b.pos)));
                let pick = if by_dist.len() > 1 && rng.f32() < 0.25 {
                    by_dist.get(1)
                } else {
                    by_dist.first()
                };
                self.target = pick.map(|c| c.id);
                pick.map(|c| c.pos)
            }
        };

        let Some(target) = target else {
            return (0.0, 0.0);
        };
        let (dx, dy) = (target.0 - pos.0, target.1 - pos.1);
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1.0 {
            (0.0, 0.0)
        } else {
            (dx / len * self.focus, dy / len * self.focus)
        }
    }
}

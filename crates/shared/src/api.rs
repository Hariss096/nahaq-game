//! REST payloads under `/api`.

use serde::{Deserialize, Serialize};

use crate::rules::{Advantage, Attribution};

pub const USERNAME_MIN: usize = 3;
pub const USERNAME_MAX: usize = 20;
pub const PASSWORD_MIN: usize = 8;
pub const PASSWORD_MAX: usize = 128;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Me {
    pub id: String,
    pub name: String,
    /// False for guests. Signing up upgrades the guest account in place.
    pub registered: bool,
    pub rounds_played: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ApiError {
    pub error: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RoomCreated {
    pub code: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct AttributionCount {
    pub choice: Attribution,
    pub rigged: bool,
    pub count: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LedgerRound {
    /// RFC 3339 timestamp.
    pub played_at: String,
    pub advantage: Advantage,
    pub coins: i32,
    pub rank: i32,
    pub field_size: i32,
    pub attribution: Option<Attribution>,
}

/// A registered player's luck-vs-skill record.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Ledger {
    pub rounds: i64,
    pub wins: i64,
    pub rigged_rounds: i64,
    pub rigged_wins: i64,
    pub avg_rank_rigged: Option<f64>,
    pub avg_rank_fair: Option<f64>,
    pub attributions: Vec<AttributionCount>,
    pub recent: Vec<LedgerRound>,
}

/// Operator details for the Impressum and privacy notice. They come from the
/// server's environment, so personal data never sits in the repository.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct LegalInfo {
    pub name: Option<String>,
    pub address_lines: Vec<String>,
    pub email: Option<String>,
    /// Hosting provider named in the privacy notice, e.g. "Hetzner Online GmbH, Germany".
    pub hosting: Option<String>,
}

impl LegalInfo {
    pub fn configured(&self) -> bool {
        self.name.is_some() && !self.address_lines.is_empty() && self.email.is_some()
    }
}

/// Aggregate numbers shown on the home page.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct GlobalStats {
    pub rounds: i64,
    pub players: i64,
    /// Rounds won by a human player.
    pub human_wins: i64,
    /// Of those, wins by a player holding a hidden advantage.
    pub rigged_wins: i64,
    /// Rigged winners who answered the attribution question.
    pub rigged_wins_answered: i64,
    /// Of those, how many credited their own skill or strategy.
    pub rigged_wins_credit_self: i64,
}

pub fn validate_username(name: &str) -> Result<(), String> {
    let len = name.chars().count();
    if !(USERNAME_MIN..=USERNAME_MAX).contains(&len) {
        return Err(format!(
            "Username must be {USERNAME_MIN} to {USERNAME_MAX} characters."
        ));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err("Username may only use letters, digits, _ and -.".into());
    }
    if name.to_ascii_lowercase().starts_with("guest") {
        return Err("Usernames starting with \"guest\" are reserved.".into());
    }
    Ok(())
}

pub fn validate_password(pw: &str) -> Result<(), String> {
    let len = pw.chars().count();
    if len < PASSWORD_MIN {
        return Err(format!(
            "Password must be at least {PASSWORD_MIN} characters."
        ));
    }
    if len > PASSWORD_MAX {
        return Err(format!(
            "Password must be at most {PASSWORD_MAX} characters."
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usernames() {
        assert!(validate_username("haris_dev").is_ok());
        assert!(validate_username("ab").is_err());
        assert!(validate_username("has space").is_err());
        assert!(validate_username("Guest-123").is_err());
    }
}

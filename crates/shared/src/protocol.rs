//! WebSocket messages. JSON-encoded, tagged with `"t"`.

use serde::{Deserialize, Serialize};

use crate::rules::{Advantage, Attribution};

/// Player id, unique within a room.
pub type Pid = u32;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ClientMsg {
    /// Desired movement direction; the server normalises it.
    Input { dx: f32, dy: f32 },
    /// Answer to "what decided your result?"
    Attribute { choice: Attribution },
    /// Host of a private room starts the round.
    Start,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PlayerInfo {
    pub id: Pid,
    pub name: String,
    pub color: u8,
    pub bot: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct PlayerSnap {
    pub id: Pid,
    pub x: u16,
    pub y: u16,
    pub coins: u32,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct CoinSnap {
    pub id: u32,
    pub x: u16,
    pub y: u16,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Standing {
    pub id: Pid,
    pub name: String,
    pub bot: bool,
    pub coins: u32,
    pub rank: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RevealRow {
    pub id: Pid,
    pub name: String,
    pub bot: bool,
    pub advantage: Advantage,
    pub coins: u32,
    pub rank: u32,
    pub attribution: Option<Attribution>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ServerMsg {
    Welcome {
        you: Pid,
        room: String,
        private: bool,
        host: bool,
    },
    Lobby {
        players: Vec<PlayerInfo>,
        /// Seconds until the next round starts, if a countdown is running.
        starts_in: Option<f32>,
        waiting_for_host: bool,
    },
    RoundStart {
        players: Vec<PlayerInfo>,
        /// False if you joined mid-round and are spectating.
        playing: bool,
        countdown: f32,
        round_secs: f32,
    },
    Snapshot {
        countdown: f32,
        time_left: f32,
        players: Vec<PlayerSnap>,
        coins: Vec<CoinSnap>,
    },
    AskAttribution {
        standings: Vec<Standing>,
        seconds: f32,
    },
    Reveal {
        rows: Vec<RevealRow>,
        seconds: f32,
    },
    Error {
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_format_is_tagged() {
        let json = serde_json::to_string(&ClientMsg::Input { dx: 1.0, dy: 0.0 }).unwrap();
        assert_eq!(json, r#"{"t":"input","dx":1.0,"dy":0.0}"#);
        let msg: ClientMsg = serde_json::from_str(r#"{"t":"attribute","choice":"luck"}"#).unwrap();
        assert_eq!(
            msg,
            ClientMsg::Attribute {
                choice: Attribution::Luck
            }
        );
    }
}

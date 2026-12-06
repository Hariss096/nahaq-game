//! Room registry, matchmaking and the WebSocket endpoint.
//!
//! Each room is a single tokio task that owns all of its state and receives
//! commands over a channel, so there is no shared mutable game state and no
//! locking on the hot path.

mod bots;
mod room;

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    Json,
    extract::{
        Query, State, WebSocketUpgrade,
        ws::{Message, Utf8Bytes, WebSocket},
    },
    http::{HeaderMap, header::ORIGIN},
    response::Response,
};
use axum_extra::extract::cookie::CookieJar;
use futures_util::{SinkExt, StreamExt};
use rigged_shared::{
    api::RoomCreated,
    protocol::{ClientMsg, Pid, ServerMsg},
    rules::MAX_PLAYERS,
};
use serde::Deserialize;
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use crate::{
    AppState,
    auth::{User, current_user},
    error::{AppError, AppResult},
};

/// Outgoing frames are serialised once per broadcast and shared between clients.
pub type Outbox = mpsc::Sender<Utf8Bytes>;

const OUTBOX_CAPACITY: usize = 64;
const MAX_PRIVATE_ROOMS_PER_USER: usize = 3;
/// Inbound messages per second before a client's messages are dropped.
const MAX_MSGS_PER_SEC: u32 = 60;

pub enum RoomCmd {
    Join {
        user_id: Uuid,
        name: String,
        out: Outbox,
        reply: oneshot::Sender<Result<Pid, String>>,
    },
    Leave {
        pid: Pid,
    },
    Client {
        pid: Pid,
        msg: ClientMsg,
    },
}

#[derive(Default)]
pub struct RoomStatus {
    pub humans: AtomicUsize,
    /// In the lobby phase with free seats: matchmaking prefers these rooms.
    pub joinable: AtomicBool,
}

#[derive(Clone)]
pub struct RoomHandle {
    pub tx: mpsc::UnboundedSender<RoomCmd>,
    pub private: bool,
    pub host: Option<Uuid>,
    pub status: Arc<RoomStatus>,
}

#[derive(Clone, Default)]
pub struct Rooms {
    inner: Arc<Mutex<HashMap<String, RoomHandle>>>,
}

const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";

impl Rooms {
    pub fn create(
        &self,
        state: &AppState,
        private: bool,
        host: Option<Uuid>,
    ) -> (String, RoomHandle) {
        let mut map = self.inner.lock().expect("rooms lock");
        let code = loop {
            let code: String = (0..5)
                .map(|_| CODE_ALPHABET[fastrand::usize(..CODE_ALPHABET.len())] as char)
                .collect();
            if !map.contains_key(&code) {
                break code;
            }
        };
        let (tx, rx) = mpsc::unbounded_channel();
        let status = Arc::new(RoomStatus {
            humans: AtomicUsize::new(0),
            joinable: AtomicBool::new(!private),
        });
        let handle = RoomHandle {
            tx,
            private,
            host,
            status: status.clone(),
        };
        map.insert(code.clone(), handle.clone());
        let room = room::Room::new(code.clone(), private, host, state.clone(), status);
        tokio::spawn(room::run(room, rx));
        tracing::info!(%code, private, "room created");
        (code, handle)
    }

    pub fn get(&self, code: &str) -> Option<RoomHandle> {
        self.inner.lock().expect("rooms lock").get(code).cloned()
    }

    /// The joinable public room with the most humans, so players end up together.
    pub fn find_public(&self) -> Option<RoomHandle> {
        self.inner
            .lock()
            .expect("rooms lock")
            .values()
            .filter(|h| !h.private && h.status.joinable.load(Ordering::Relaxed))
            .filter(|h| h.status.humans.load(Ordering::Relaxed) < MAX_PLAYERS)
            .max_by_key(|h| h.status.humans.load(Ordering::Relaxed))
            .cloned()
    }

    pub fn private_rooms_hosted_by(&self, user: Uuid) -> usize {
        self.inner
            .lock()
            .expect("rooms lock")
            .values()
            .filter(|h| h.private && h.host == Some(user))
            .count()
    }

    pub fn remove(&self, code: &str) {
        self.inner.lock().expect("rooms lock").remove(code);
        tracing::info!(%code, "room closed");
    }
}

/// `POST /api/rooms`: signup perk, a private room to share with friends.
pub async fn create_room(
    State(state): State<AppState>,
    jar: CookieJar,
) -> AppResult<Json<RoomCreated>> {
    let user = current_user(&state, &jar)
        .await?
        .ok_or_else(|| AppError::unauthorized("No session."))?;
    if user.is_guest {
        return Err(AppError::forbidden("Sign up to open private rooms."));
    }
    if state.rooms.private_rooms_hosted_by(user.id) >= MAX_PRIVATE_ROOMS_PER_USER {
        return Err(AppError::bad_request(
            "You already have three private rooms open. Close one first.",
        ));
    }
    let (code, _) = state.rooms.create(&state, true, Some(user.id));
    Ok(Json(RoomCreated { code }))
}

#[derive(Deserialize)]
pub struct WsQuery {
    room: Option<String>,
}

/// `GET /ws?room=CODE`
pub async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    jar: CookieJar,
    headers: HeaderMap,
    Query(query): Query<WsQuery>,
) -> AppResult<Response> {
    // Browsers attach cookies to cross-site WebSocket handshakes in some cases,
    // so pin the Origin in production.
    if let Some(allowed) = &state.config.allowed_origin {
        let origin = headers.get(ORIGIN).and_then(|v| v.to_str().ok());
        if origin != Some(allowed.as_str()) {
            return Err(AppError::forbidden("Origin not allowed."));
        }
    }
    let user = current_user(&state, &jar)
        .await?
        .ok_or_else(|| AppError::unauthorized("No session. Reload the page."))?;
    let room = query
        .room
        .map(|c| c.trim().to_ascii_uppercase())
        .filter(|c| !c.is_empty());
    Ok(ws
        .max_message_size(4 * 1024)
        .on_upgrade(move |socket| client_loop(socket, state, user, room)))
}

async fn join_room(
    state: &AppState,
    user: &User,
    code: Option<&str>,
    out: Outbox,
) -> Result<(RoomHandle, Pid), String> {
    for attempt in 0..3 {
        let handle = match code {
            Some(code) => state
                .rooms
                .get(code)
                .ok_or_else(|| "That room does not exist or has closed.".to_owned())?,
            None if attempt < 2 => state
                .rooms
                .find_public()
                .unwrap_or_else(|| state.rooms.create(state, false, None).1),
            None => state.rooms.create(state, false, None).1,
        };
        let (reply, reply_rx) = oneshot::channel();
        let cmd = RoomCmd::Join {
            user_id: user.id,
            name: user.display_name.clone(),
            out: out.clone(),
            reply,
        };
        if handle.tx.send(cmd).is_err() {
            continue; // room closed between lookup and join
        }
        match reply_rx.await {
            Ok(Ok(pid)) => return Ok((handle, pid)),
            Ok(Err(message)) if code.is_some() => return Err(message),
            _ => continue,
        }
    }
    Err("Could not find a room. Try again.".into())
}

async fn client_loop(socket: WebSocket, state: AppState, user: User, room: Option<String>) {
    let (mut sink, mut stream) = socket.split();
    let (out_tx, mut out_rx) = mpsc::channel::<Utf8Bytes>(OUTBOX_CAPACITY);

    let (handle, pid) = match join_room(&state, &user, room.as_deref(), out_tx).await {
        Ok(joined) => joined,
        Err(message) => {
            let msg = serde_json::to_string(&ServerMsg::Error { message }).unwrap_or_default();
            let _ = sink.send(Message::Text(msg.into())).await;
            let _ = sink.close().await;
            return;
        }
    };

    // Writer: forwards frames from the room until the room drops our outbox.
    let writer = tokio::spawn(async move {
        while let Some(frame) = out_rx.recv().await {
            if sink.send(Message::Text(frame)).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });

    // Reader: parse client messages and forward them, with a crude rate limit.
    let mut window = Instant::now();
    let mut count = 0u32;
    while let Some(Ok(msg)) = stream.next().await {
        match msg {
            Message::Text(text) => {
                if window.elapsed() >= Duration::from_secs(1) {
                    window = Instant::now();
                    count = 0;
                }
                count += 1;
                if count > MAX_MSGS_PER_SEC {
                    continue;
                }
                let Ok(msg) = serde_json::from_str::<ClientMsg>(&text) else {
                    continue;
                };
                if handle.tx.send(RoomCmd::Client { pid, msg }).is_err() {
                    break;
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
    let _ = handle.tx.send(RoomCmd::Leave { pid });
    writer.abort();
}

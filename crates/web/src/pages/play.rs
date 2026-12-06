//! The race: WebSocket connection, canvas loop, lobby, attribution and reveal.

use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use futures::{SinkExt, StreamExt, channel::mpsc};
use gloo_net::websocket::{Message, futures::WebSocket};
use leptos::{ev, html, prelude::*, task::spawn_local};
use leptos_router::hooks::use_query_map;
use rigged_shared::{
    Attribution,
    protocol::{ClientMsg, Pid, PlayerInfo, RevealRow, ServerMsg, Standing},
    rules::{ARENA_SIZE, ranks},
};
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, PointerEvent};

use crate::{
    copy,
    game::{Input, Scene, draw},
    session::Session,
};

#[derive(Clone, Debug, PartialEq)]
enum Stage {
    Connecting,
    Lobby {
        players: Vec<PlayerInfo>,
        starts_in: Option<f32>,
        waiting_for_host: bool,
    },
    Round {
        playing: bool,
    },
    Attribution {
        standings: Vec<Standing>,
        deadline: f64,
        played: bool,
    },
    Reveal {
        rows: Vec<RevealRow>,
        deadline: f64,
    },
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
struct Hud {
    countdown: f32,
    time_left: f32,
    coins: u32,
    rank: u32,
    field: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct RoomInfo {
    you: Pid,
    code: String,
    private: bool,
    host: bool,
}

/// Every piece of page state, all `Copy` handles, so closures can share it.
#[derive(Clone, Copy)]
struct Handles {
    session: Session,
    stage: RwSignal<Stage>,
    hud: RwSignal<Hud>,
    room: RwSignal<Option<RoomInfo>>,
    answered: RwSignal<Option<Attribution>>,
    clock: RwSignal<f64>,
    scene: StoredValue<Scene>,
    input: StoredValue<Input>,
    outbox: StoredValue<mpsc::UnboundedSender<ClientMsg>>,
}

fn now_ms() -> f64 {
    web_sys::window()
        .and_then(|w| w.performance())
        .map(|p| p.now())
        .unwrap_or(0.0)
}

fn ws_url(room: Option<&str>) -> String {
    let location = window().location();
    let scheme = if location.protocol().ok().as_deref() == Some("https:") {
        "wss"
    } else {
        "ws"
    };
    let host = location.host().unwrap_or_default();
    let query = room
        .map(|r| {
            r.chars()
                .filter(char::is_ascii_alphanumeric)
                .take(8)
                .collect::<String>()
        })
        .filter(|r| !r.is_empty())
        .map(|r| format!("?room={r}"))
        .unwrap_or_default();
    format!("{scheme}://{host}/ws{query}")
}

fn fmt_clock(secs: f32) -> String {
    let s = secs.max(0.0).ceil() as u32;
    format!("{}:{:02}", s / 60, s % 60)
}

impl Handles {
    fn send(self, msg: ClientMsg) {
        self.outbox.with_value(|tx| {
            let _ = tx.unbounded_send(msg);
        });
    }

    fn seconds_until(self, deadline: f64) -> u32 {
        ((deadline - self.clock.get()) / 1000.0).max(0.0).ceil() as u32
    }

    /// Apply one server message. Returns false if the connection should end.
    fn on_message(self, msg: ServerMsg) -> bool {
        match msg {
            ServerMsg::Welcome {
                you,
                room,
                private,
                host,
            } => {
                self.scene.update_value(|s| s.you = Some(you));
                self.room.set(Some(RoomInfo {
                    you,
                    code: room,
                    private,
                    host,
                }));
            }
            ServerMsg::Lobby {
                players,
                starts_in,
                waiting_for_host,
            } => {
                self.scene.update_value(Scene::clear);
                self.stage.set(Stage::Lobby {
                    players,
                    starts_in,
                    waiting_for_host,
                });
            }
            ServerMsg::RoundStart {
                players,
                playing,
                countdown,
                round_secs,
            } => {
                self.scene.update_value(|s| s.start_round(players));
                self.input.update_value(Input::release_all);
                self.answered.set(None);
                self.hud.set(Hud {
                    countdown,
                    time_left: round_secs,
                    ..Hud::default()
                });
                self.stage.set(Stage::Round { playing });
            }
            ServerMsg::Snapshot {
                countdown,
                time_left,
                players,
                coins,
            } => {
                let you = self.scene.with_value(|s| s.you);
                let tallies: Vec<u32> = players.iter().map(|p| p.coins).collect();
                let standing = ranks(&tallies);
                let mine = players.iter().position(|p| Some(p.id) == you);
                self.hud.set(Hud {
                    countdown,
                    time_left,
                    coins: mine.map(|i| tallies[i]).unwrap_or(0),
                    rank: mine.map(|i| standing[i]).unwrap_or(0),
                    field: players.len(),
                });
                self.scene
                    .update_value(|s| s.push(now_ms(), players, coins));
            }
            ServerMsg::AskAttribution { standings, seconds } => {
                let played = matches!(self.stage.get_untracked(), Stage::Round { playing: true });
                self.input.update_value(Input::release_all);
                self.stage.set(Stage::Attribution {
                    standings,
                    deadline: now_ms() + seconds as f64 * 1000.0,
                    played,
                });
            }
            ServerMsg::Reveal { rows, seconds } => {
                let you = self.room.get_untracked().map(|r| r.you);
                if rows.iter().any(|r| Some(r.id) == you) {
                    self.session.me.update(|me| {
                        if let Some(me) = me {
                            me.rounds_played += 1;
                        }
                    });
                }
                self.stage.set(Stage::Reveal {
                    rows,
                    deadline: now_ms() + seconds as f64 * 1000.0,
                });
            }
            ServerMsg::Error { message } => {
                self.stage.set(Stage::Failed(message));
                return false;
            }
        }
        true
    }
}

fn connect(
    h: Handles,
    room: Option<String>,
    mut outgoing: mpsc::UnboundedReceiver<ClientMsg>,
    alive: Arc<AtomicBool>,
) {
    let ws = match WebSocket::open(&ws_url(room.as_deref())) {
        Ok(ws) => ws,
        Err(err) => {
            h.stage
                .set(Stage::Failed(format!("Could not connect: {err}")));
            return;
        }
    };
    let (mut sink, mut stream) = ws.split();

    // Writer: ends when the page drops the outbox, which closes the socket.
    spawn_local(async move {
        while let Some(msg) = outgoing.next().await {
            let Ok(text) = serde_json::to_string(&msg) else {
                continue;
            };
            if sink.send(Message::Text(text)).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });

    // Reader. Frames can still arrive after the page is gone; drop them then,
    // because the page's signals have been disposed.
    spawn_local(async move {
        while let Some(frame) = stream.next().await {
            if !alive.load(Ordering::Relaxed) {
                return;
            }
            match frame {
                Ok(Message::Text(text)) => match serde_json::from_str::<ServerMsg>(&text) {
                    Ok(msg) => {
                        if !h.on_message(msg) {
                            return;
                        }
                    }
                    Err(err) => leptos::logging::warn!("bad server message: {err}"),
                },
                Ok(Message::Bytes(_)) => {}
                Err(_) => break,
            }
        }
        if !alive.load(Ordering::Relaxed) {
            return;
        }
        let _ = h.stage.try_update(|stage| {
            if !matches!(stage, Stage::Failed(_)) {
                *stage = Stage::Failed("Lost the connection to the table.".into());
            }
        });
    });
}

/// requestAnimationFrame loop: poll input, then draw.
fn frame(
    canvas: HtmlCanvasElement,
    ctx: CanvasRenderingContext2d,
    h: Handles,
    alive: Arc<AtomicBool>,
) {
    if !alive.load(Ordering::Relaxed) {
        return;
    }
    let now = now_ms();
    let racing = matches!(h.stage.get_untracked(), Stage::Round { playing: true });
    if racing {
        let me = h.scene.try_with_value(|s| s.my_position(now)).flatten();
        if let Some(Some((dx, dy))) = h.input.try_update_value(|i| i.poll(me, now)) {
            h.send(ClientMsg::Input { dx, dy });
        }
    }
    let text_scale = (ARENA_SIZE as f64 / canvas.client_width().max(1) as f64).clamp(1.0, 2.2);
    h.scene.try_with_value(|s| draw(&ctx, s, now, text_scale));
    request_animation_frame(move || frame(canvas, ctx, h, alive));
}

fn arena_point(canvas: &HtmlCanvasElement, ev: &PointerEvent) -> (f64, f64) {
    let rect = canvas.get_bounding_client_rect();
    let scale = ARENA_SIZE as f64;
    (
        (ev.client_x() as f64 - rect.left()) / rect.width().max(1.0) * scale,
        (ev.client_y() as f64 - rect.top()) / rect.height().max(1.0) * scale,
    )
}

#[component]
pub fn Play() -> impl IntoView {
    let session = Session::get();
    let room_param = use_query_map().get_untracked().get("room");
    let (tx, rx) = mpsc::unbounded::<ClientMsg>();
    let h = Handles {
        session,
        stage: RwSignal::new(Stage::Connecting),
        hud: RwSignal::new(Hud::default()),
        room: RwSignal::new(None),
        answered: RwSignal::new(None),
        clock: RwSignal::new(now_ms()),
        scene: StoredValue::new(Scene::default()),
        input: StoredValue::new(Input::default()),
        outbox: StoredValue::new(tx.clone()),
    };
    let alive = Arc::new(AtomicBool::new(true));
    let canvas_ref = NodeRef::<html::Canvas>::new();

    // Tear-down: stop the frame loop and close the socket.
    {
        let alive = alive.clone();
        on_cleanup(move || {
            alive.store(false, Ordering::Relaxed);
            tx.close_channel();
        });
    }

    if let Ok(handle) =
        set_interval_with_handle(move || h.clock.set(now_ms()), Duration::from_millis(250))
    {
        on_cleanup(move || handle.clear());
    }

    // Connect once the session cookie exists (the App requests it on load).
    let pending = Rc::new(RefCell::new(Some(rx)));
    let alive_for_socket = alive.clone();
    Effect::new(move |_| {
        if !session.loaded.get() {
            return;
        }
        let Some(rx) = pending.borrow_mut().take() else {
            return;
        };
        if session.me.get_untracked().is_none() {
            h.stage.set(Stage::Failed(
                "Could not start a session. Reload the page.".into(),
            ));
            return;
        }
        connect(h, room_param.clone(), rx, alive_for_socket.clone());
    });

    // Keyboard.
    let key_down = window_event_listener(ev::keydown, move |e| {
        let movement = h
            .input
            .try_update_value(|i| i.set_key(&e.code(), true))
            .unwrap_or(false);
        if movement && matches!(h.stage.get_untracked(), Stage::Round { .. }) {
            e.prevent_default();
        }
    });
    let key_up = window_event_listener(ev::keyup, move |e| {
        h.input.try_update_value(|i| i.set_key(&e.code(), false));
    });
    let blur = window_event_listener(ev::blur, move |_| {
        h.input.try_update_value(Input::release_all);
    });
    on_cleanup(move || {
        key_down.remove();
        key_up.remove();
        blur.remove();
    });

    // Canvas setup and frame loop.
    canvas_ref.on_load(move |canvas: HtmlCanvasElement| {
        let dpr = window().device_pixel_ratio().max(1.0);
        let px = (ARENA_SIZE as f64 * dpr).round() as u32;
        canvas.set_width(px);
        canvas.set_height(px);
        let Some(ctx) = canvas
            .get_context("2d")
            .ok()
            .flatten()
            .and_then(|c| c.dyn_into::<CanvasRenderingContext2d>().ok())
        else {
            h.stage
                .set(Stage::Failed("This browser cannot draw the arena.".into()));
            return;
        };
        let _ = ctx.scale(dpr, dpr);
        frame(canvas, ctx, h, alive);
    });

    let pointer_down = move |ev: PointerEvent| {
        let Some(canvas) = canvas_ref.get_untracked() else {
            return;
        };
        ev.prevent_default();
        let _ = canvas.set_pointer_capture(ev.pointer_id());
        let point = arena_point(&canvas, &ev);
        h.input.update_value(|i| i.pointer = Some(point));
    };
    let pointer_move = move |ev: PointerEvent| {
        let Some(canvas) = canvas_ref.get_untracked() else {
            return;
        };
        if h.input.with_value(|i| i.pointer.is_some()) {
            let point = arena_point(&canvas, &ev);
            h.input.update_value(|i| i.pointer = Some(point));
        }
    };
    let pointer_up = move |_: PointerEvent| h.input.update_value(|i| i.pointer = None);

    // After the race the arena steps aside so the question and reveal get the full width.
    let race_over = move || {
        matches!(
            h.stage.get(),
            Stage::Attribution { .. } | Stage::Reveal { .. }
        )
    };

    view! {
        <section class="play">
            <div class="hud" aria-live="polite">{move || hud_view(h)}</div>
            <div class="table" class:hidden=race_over>
                <canvas
                    node_ref=canvas_ref
                    class="arena"
                    aria-label="Race arena"
                    on:pointerdown=pointer_down
                    on:pointermove=pointer_move
                    on:pointerup=pointer_up
                    on:pointercancel=pointer_up
                ></canvas>
                {move || overlay_view(h)}
            </div>
            {move || attribution_view(h)}
            {move || reveal_view(h)}
            <p class="controls-hint" class:hidden=race_over>
                "Move with WASD or the arrow keys, or press and hold where you want to go."
            </p>
        </section>
    }
}

fn hud_view(h: Handles) -> impl IntoView {
    let room_tag = h.room.get().filter(|r| r.private).map(|r| {
        view! { <span class="tag">"Room " {r.code}</span> }
    });
    let body = match h.stage.get() {
        Stage::Round { playing: true } => {
            let hud = h.hud.get();
            view! {
                <span class="clock">{fmt_clock(hud.time_left)}</span>
                <span>"Coins " <strong>{hud.coins}</strong></span>
                <span>"Rank " <strong>{hud.rank}</strong> " of " {hud.field}</span>
            }
            .into_any()
        }
        Stage::Round { playing: false } => {
            view! { <span>"Spectating. You are in the next race."</span> }.into_any()
        }
        Stage::Lobby { .. } => view! { <span>"At the table"</span> }.into_any(),
        Stage::Attribution { .. } => view! { <span>"Race over"</span> }.into_any(),
        Stage::Reveal { .. } => view! { <span>"The reveal"</span> }.into_any(),
        Stage::Connecting => view! { <span>"Connecting"</span> }.into_any(),
        Stage::Failed(_) => view! { <span>"Disconnected"</span> }.into_any(),
    };
    view! { {room_tag} {body} }
}

fn lobby_view(
    h: Handles,
    players: Vec<PlayerInfo>,
    starts_in: Option<f32>,
    waiting_for_host: bool,
) -> AnyView {
    let room = h.room.get();
    let you = room.as_ref().map(|r| r.you);
    let names = players
        .into_iter()
        .map(|p| {
            let me = Some(p.id) == you;
            view! { <li class:me=me>{p.name}{me.then_some(" (you)")}</li> }
        })
        .collect_view();

    let status = match (waiting_for_host, starts_in) {
        (false, Some(t)) => view! { <p class="big">"Next race in " {t.max(0.0).ceil() as u32} "s"</p> }.into_any(),
        (false, None) => view! { <p class="big">"Waiting for players"</p> }.into_any(),
        (true, _) if room.as_ref().is_some_and(|r| r.host) => view! {
            <button class="button primary" on:click=move |_| h.send(ClientMsg::Start)>"Start the race"</button>
        }
        .into_any(),
        (true, _) => view! { <p class="big">"Waiting for the host to start"</p> }.into_any(),
    };

    let share = room.filter(|r| r.private).map(|r| {
        let link = format!(
            "{}/play?room={}",
            window().location().origin().unwrap_or_default(),
            r.code
        );
        let copy_link = link.clone();
        view! {
            <div class="share">
                <p class="kicker">"Private room"</p>
                <p class="code">{r.code}</p>
                <button class="button small" on:click=move |_| {
                    let _ = window().navigator().clipboard().write_text(&copy_link);
                }>"Copy invite link"</button>
                <p class="fineprint">{link}</p>
            </div>
        }
    });

    view! {
        <div class="overlay">
            <div class="card">
                {share}
                {status}
                <p class="kicker">"At the table"</p>
                <ul class="names">{names}</ul>
                <p class="fineprint">"Empty seats are filled with bots, and bots are labelled."</p>
            </div>
        </div>
    }
    .into_any()
}

fn attribution_view(h: Handles) -> Option<AnyView> {
    let Stage::Attribution {
        standings,
        deadline,
        played,
    } = h.stage.get()
    else {
        return None;
    };
    if !played {
        return Some(
            view! { <div class="card standalone"><p class="big">"Next race soon"</p></div> }
                .into_any(),
        );
    }
    let you = h.room.get().map(|r| r.you);
    let field = standings.len();
    let mine = standings.iter().find(|s| Some(s.id) == you).cloned();
    let headline = mine
        .map(|s| {
            format!(
                "You finished #{} of {field} with {} coins.",
                s.rank, s.coins
            )
        })
        .unwrap_or_else(|| "Race over.".into());
    let table = standings
        .into_iter()
        .map(|s| {
            let me = Some(s.id) == you;
            view! {
                <li class:me=me>
                    <span class="rank">"#" {s.rank}</span>
                    <span class="who">{s.name}{s.bot.then_some(" (bot)")}</span>
                    <span class="num">{s.coins}</span>
                </li>
            }
        })
        .collect_view();

    let question = move || match h.answered.get() {
        Some(choice) => view! {
            <p class="filed">"Filed: " {choice.label()} ". Waiting for the others ("
                {h.seconds_until(deadline)} "s)."</p>
        }
        .into_any(),
        None => {
            let buttons = Attribution::ALL
                .into_iter()
                .map(|choice| {
                    view! {
                        <button class="button" on:click=move |_| {
                            h.answered.set(Some(choice));
                            h.send(ClientMsg::Attribute { choice });
                        }>{choice.label()}</button>
                    }
                })
                .collect_view();
            view! {
                <p class="question">"Before anything is revealed: what decided your result?"</p>
                <div class="choices">{buttons}</div>
                <p class="fineprint">{h.seconds_until(deadline)} "s to answer"</p>
            }
            .into_any()
        }
    };

    Some(
        view! {
            <div class="card standalone">
                <p class="big">{headline}</p>
                <ol class="standings">{table}</ol>
                {question}
            </div>
        }
        .into_any(),
    )
}

fn overlay_view(h: Handles) -> Option<AnyView> {
    Some(match h.stage.get() {
        Stage::Connecting => view! {
            <div class="overlay"><div class="card"><p class="big">"Finding a table"</p></div></div>
        }
        .into_any(),
        Stage::Lobby {
            players,
            starts_in,
            waiting_for_host,
        } => lobby_view(h, players, starts_in, waiting_for_host),
        Stage::Round { playing } => {
            let countdown = h.hud.get().countdown;
            if countdown > 0.0 {
                let hint = if playing {
                    "Collect the most coins in 60 seconds."
                } else {
                    "You joined mid-race. Watch this one."
                };
                view! {
                    <div class="overlay clear">
                        <p class="countdown">{countdown.ceil() as u32}</p>
                        <p class="hint">{hint}</p>
                    </div>
                }
                .into_any()
            } else {
                return None;
            }
        }
        Stage::Attribution { .. } | Stage::Reveal { .. } => return None,
        Stage::Failed(message) => view! {
            <div class="overlay">
                <div class="card">
                    <p class="big">{message}</p>
                    <button class="button primary" on:click=|_| {
                        let _ = window().location().reload();
                    }>"Rejoin"</button>
                </div>
            </div>
        }
        .into_any(),
    })
}

fn reveal_view(h: Handles) -> Option<AnyView> {
    let Stage::Reveal { rows, deadline } = h.stage.get() else {
        return None;
    };
    let you = h.room.get().map(|r| r.you);
    let mine = rows.iter().find(|r| Some(r.id) == you);
    let verdict = mine.map(|row| copy::verdict(row, &rows));
    let insight = copy::insight(&rows);
    let registered = h.session.registered();

    let body = rows
        .iter()
        .cloned()
        .map(|r| {
            let me = Some(r.id) == you;
            let rigged = r.advantage.is_rigged();
            view! {
                <tr class:me=me class:rigged=rigged>
                    <td class="num">"#" {r.rank}</td>
                    <td>{r.name}{r.bot.then_some(" (bot)")}{me.then_some(" (you)")}</td>
                    <td class="num">{r.coins}</td>
                    <td>
                        <span class="edge" class:none=!rigged>{copy::edge_label(r.advantage)}</span>
                        <span class="explain">{rigged.then(|| r.advantage.explain())}</span>
                    </td>
                    <td>{r.attribution.map(|a| a.label()).unwrap_or(if r.bot { "" } else { "No answer" })}</td>
                </tr>
            }
        })
        .collect_view();

    let next = move || {
        let s = h.seconds_until(deadline);
        if s > 0 {
            format!("Next race in {s}s.")
        } else {
            "Next race starting.".into()
        }
    };

    Some(
        view! {
            <article class="reveal">
                <div class="reveal-head">
                    <span class="stamp">"Rigged"</span>
                    <h2>"Here is who had help"</h2>
                </div>
                {verdict.map(|v| view! { <p class="verdict">{v}</p> })}
                <div class="scroll">
                    <table>
                        <thead>
                            <tr><th>"Rank"</th><th>"Player"</th><th>"Coins"</th><th>"Hidden edge"</th><th>"Answer"</th></tr>
                        </thead>
                        <tbody>{body}</tbody>
                    </table>
                </div>
                {insight.map(|i| view! { <p class="insight">{i}</p> })}
                <aside class="theory">
                    <h3>{copy::THEORY_TITLE}</h3>
                    <p>{copy::THEORY}</p>
                </aside>
                <div class="actions">
                    <span class="next">{next}</span>
                    {if registered {
                        view! { <a class="button" href="/ledger">"Open your ledger"</a> }.into_any()
                    } else {
                        view! { <a class="button primary" href="/account">"Sign up to keep this on your ledger"</a> }.into_any()
                    }}
                </div>
            </article>
        }
        .into_any(),
    )
}

# Rigged

A 60-second coin race for up to eight players. Same arena, same coins, same rules,
except half the field is secretly dealt an edge. When the race ends, every player says
what decided their result (skill, strategy, luck, or a rigged game) before anything is
revealed. Then the reveal shows who had which edge and what each of them said.

It is a game about self-serving attribution, the habit of explaining wins with our own
qualities and losses with circumstance, and it lives on a nahaq.com subdomain.

## Stack

| Layer | Choice | Why |
| --- | --- | --- |
| Client | Leptos 0.8 (CSR), compiled to WASM with Trunk | Fine-grained signals, no virtual DOM, small bundle |
| Server | Axum 0.8 on Tokio | REST under `/api`, game rooms over `/ws`, serves the client |
| Database | Postgres via SQLx 0.9 | Migrations embedded in the binary, run on start |
| Shared | `rigged-shared` crate | Protocol, rules and API types compiled into both sides |
| Hosting | Docker Compose: Postgres, app, Caddy | Caddy handles HTTPS and WebSocket proxying |

```
crates/
  shared/   rules.rs (arena, advantages), protocol.rs (WebSocket messages), api.rs (REST payloads)
  server/   main.rs, auth.rs, stats.rs, game/{mod.rs, room.rs, bots.rs}, migrations/
  web/      main.rs, api.rs, session.rs, copy.rs, game/mod.rs (canvas + input), pages/
scripts/    smoke_test.py (plays real rounds over WebSockets)
deploy/     Caddyfile
```

## How it works

- **Server-authoritative.** Clients send only a movement direction. Each room is one Tokio
  task ticking at 20 Hz that owns all of its state and receives commands over a channel, so
  there is no locking on the game path. Snapshots are serialised once per tick and shared
  between all clients in the room.
- **Hidden edges.** At the start of each race, half the field (humans and bots alike) is
  dealt one of: Speed (+30%), Magnet (2x pickup radius), Head start (8 coins), Coin rain
  (about a third of spawns land nearby). Clients never receive this until the reveal, which
  is also why there is no client-side prediction: the client cannot know its own speed.
- **Rendering.** The client draws on a canvas at 60 fps, interpolating between the last two
  snapshots. Keyboard (WASD or arrows) or press and hold where you want to go.
- **Bots fill empty seats** up to six players and are always labelled as bots.
- **Guests and signup.** Every visitor gets a guest account and a session cookie on first
  load. Signing up sets a username and password on that same account, so guest races carry
  over. Sessions are random 256-bit tokens; only their SHA-256 is stored. Passwords are
  Argon2id. Login failures are rate limited per username.

### Signup perks

- **The Ledger:** every race you ran, which ones you had an edge in, your average rank with
  and without one, and what you said decided each result.
- **Private rooms:** a five-letter code to share. The host starts the race.
- **Guest history kept** when you sign up.

### Privacy

No email, no analytics, no third-party requests. Fonts are self-hosted (Fraunces and IBM
Plex, SIL Open Font License, in `crates/web/assets/fonts`) instead of loaded from Google
Fonts. Guests idle for 30 days are deleted; their race rows stay, anonymised, so the global
numbers on the home page remain correct.

## Run locally

Prerequisites: Rust 1.88+, Docker (for Postgres), Python 3 (for the smoke test).

```sh
rustup target add wasm32-unknown-unknown
cargo install --locked trunk

docker run -d --name rigged-db -p 5432:5432 \
  -e POSTGRES_USER=rigged -e POSTGRES_PASSWORD=rigged -e POSTGRES_DB=rigged \
  postgres:17-alpine

# terminal 1: API + game server on :3000
DATABASE_URL=postgres://rigged:rigged@localhost/rigged cargo run -p rigged-server

# terminal 2: client on :8080, proxying /api and /ws to :3000
cd crates/web && trunk serve --open
```

Smoke test (plays a public and a private round, about 90 seconds):

```sh
pip install websockets
python3 scripts/smoke_test.py http://127.0.0.1:3000
```

## Deploy to play.nahaq.com

1. Get a small Linux VPS with Docker installed (1 vCPU and 2 GB RAM is plenty).
2. At the DNS provider for nahaq.com, add an `A` record for `play` pointing at the
   server's IPv4 address (and `AAAA` for IPv6 if it has one).
3. On the server:

   ```sh
   git clone <your repo> rigged && cd rigged
   cp .env.example .env    # set RIGGED_DOMAIN and a long POSTGRES_PASSWORD
   docker compose up -d --build
   ```

Caddy requests the TLS certificate on first start once DNS resolves. Ports 80 and 443 must
be open. The first build takes several minutes because it compiles Trunk; later builds reuse
that layer.

## Configuration

| Variable | Default | Meaning |
| --- | --- | --- |
| `DATABASE_URL` | required | Postgres connection string |
| `BIND_ADDR` | `0.0.0.0:3000` | Listen address |
| `STATIC_DIR` | `dist` | Directory with the Trunk build |
| `COOKIE_SECURE` | `false` | Set the Secure cookie flag (true behind HTTPS) |
| `ALLOWED_ORIGIN` | unset | If set, WebSocket handshakes must come from this origin |
| `RUST_LOG` | `rigged_server=info` | Log filter |

## Tuning

Game constants live in `crates/shared/src/rules.rs` (arena size, speeds, round length, field
size, advantage strengths). Coin density is `coin_target` in `crates/server/src/game/room.rs`.
With the current values a race ends around 40 to 80 coins per player.

## API

| Method | Path | Notes |
| --- | --- | --- |
| POST | `/api/session` | Current user; creates a guest on first visit |
| GET | `/api/me` | Current user |
| POST | `/api/signup` | `{username, password}`; upgrades the guest |
| POST | `/api/login` | `{username, password}` |
| POST | `/api/logout` | |
| GET | `/api/ledger` | Registered only |
| GET | `/api/global` | Public aggregate numbers |
| POST | `/api/rooms` | Registered only; returns `{code}` |
| GET | `/ws?room=CODE` | WebSocket; omit `room` for matchmaking |

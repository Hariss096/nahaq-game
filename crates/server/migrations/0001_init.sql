-- Every visitor gets a row: guests have no username or password.
-- Signing up fills those in, so guest rounds carry over.
create table users (
    id            uuid primary key,
    username      text,
    display_name  text not null,
    password_hash text,
    is_guest      boolean not null default true,
    created_at    timestamptz not null default now(),
    last_seen_at  timestamptz not null default now(),
    constraint registered_has_credentials
        check (is_guest or (username is not null and password_hash is not null))
);

create unique index users_username_lower on users (lower(username)) where username is not null;
create index users_guest_last_seen on users (last_seen_at) where is_guest;

-- Only a SHA-256 of the cookie token is stored.
create table sessions (
    token_hash bytea primary key,
    user_id    uuid not null references users (id) on delete cascade,
    created_at timestamptz not null default now(),
    expires_at timestamptz not null
);

create index sessions_user on sessions (user_id);
create index sessions_expires on sessions (expires_at);

create table rounds (
    id         uuid primary key,
    room_code  text not null,
    private    boolean not null,
    field_size integer not null,
    started_at timestamptz not null,
    ended_at   timestamptz not null
);

-- One row per human in a round. When a stale guest is deleted the row is
-- kept with user_id = null so the global numbers stay intact.
create table round_players (
    id          bigint generated always as identity primary key,
    round_id    uuid not null references rounds (id) on delete cascade,
    user_id     uuid references users (id) on delete set null,
    advantage   text not null,
    coins       integer not null,
    rank        integer not null,
    attribution text,
    constraint advantage_known
        check (advantage in ('none', 'speed', 'magnet', 'head_start', 'coin_rain')),
    constraint attribution_known
        check (attribution is null or attribution in ('skill', 'strategy', 'luck', 'rigged'))
);

create index round_players_user on round_players (user_id);
create index round_players_round on round_players (round_id);

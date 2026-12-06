# syntax=docker/dockerfile:1

# ---- build: WASM client with Trunk, server with cargo --------------------
FROM rust:1-bookworm AS build
RUN rustup target add wasm32-unknown-unknown
# Cached as its own layer; Trunk fetches wasm-bindgen and wasm-opt itself.
RUN cargo install --locked trunk@0.22.2

WORKDIR /app
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/target \
    cd crates/web && trunk build --release \
    && cd /app && cargo build --release -p rigged-server \
    && cp target/release/rigged-server /usr/local/bin/rigged-server

# ---- runtime -------------------------------------------------------------
FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 rigged
COPY --from=build /usr/local/bin/rigged-server /usr/local/bin/rigged-server
COPY --from=build /app/dist /srv/rigged/dist
ENV STATIC_DIR=/srv/rigged/dist \
    BIND_ADDR=0.0.0.0:3000 \
    RUST_LOG=rigged_server=info
USER rigged
EXPOSE 3000
CMD ["rigged-server"]

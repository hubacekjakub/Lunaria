# syntax=docker/dockerfile:1

# Stage 1: Build pure-Rust `terrain-wasm` + release `planner-api` binary
FROM rust:1.88-bookworm AS rust-builder
WORKDIR /app

RUN rustup target add wasm32-unknown-unknown \
    && curl -sSf https://rustwasm.github.io/wasm-pack/installer/init.sh | sh

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY shaders ./shaders
COPY data ./data

RUN wasm-pack build crates/terrain-wasm --target web --out-dir ../../web/src/lib/wasm-pkg \
    && cargo build --release -p planner-api

# Stage 2: Build static Svelte 5 + MapLibre + Three.js frontend
FROM node:22-bookworm-slim AS web-builder
WORKDIR /app/web

COPY web/package.json web/package-lock.json ./
RUN npm ci

COPY web/ ./
COPY shaders/ /app/shaders/
COPY --from=rust-builder /app/web/src/lib/wasm-pkg ./src/lib/wasm-pkg
RUN npm run build

# Stage 3: Minimal runtime container serving static web/dist + Range-served packs + REST API
FROM debian:bookworm-slim AS runtime
WORKDIR /app

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

COPY --from=rust-builder /app/target/release/planner-api /usr/local/bin/planner-api
COPY data/localities.toml /app/data/localities.toml
COPY --from=web-builder /app/web/dist /app/web/dist
COPY web/public/packs /app/web/public/packs

ENV LUNARIA_BIND=0.0.0.0:8080 \
    LUNARIA_CONFIG=/app/data/localities.toml \
    LUNARIA_PACKS_DIR=/app/web/public/packs \
    LUNARIA_STATIC_DIR=/app/web/dist

EXPOSE 8080
CMD ["/usr/local/bin/planner-api"]

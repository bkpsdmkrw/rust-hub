# BKPSDM HUB — Dockerfile multi-stage
#
# Build:
#   docker build -t bkpsdm-hub .
#
# Run:
#   docker run -p 8000:8000 --env-file .env bkpsdm-hub

# ── 1. Frontend: Svelte 5 + Inertia via Vite ──────────────────────────────
FROM node:22-bookworm-slim AS frontend

WORKDIR /app

COPY package.json package-lock.json ./
RUN npm ci

COPY resources/ ./resources/
COPY packages/ ./packages/
COPY svelte.config.js vite.config.ts tsconfig.json ./
COPY vendor/ui-kit/ ./vendor/ui-kit/

RUN npm run build

# ── 2. Backend: Rust + laravel-rust ───────────────────────────────────────
FROM rust:1.99-bookworm AS builder

WORKDIR /app

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates pkg-config libssl-dev libpq-dev \
    && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml Cargo.lock ./
COPY src/ ./src/
COPY database/ ./database/
COPY resources/views/ ./resources/views/
COPY vendor/ui-kit/packages/rust/ ./vendor/ui-kit/packages/rust/
COPY --from=frontend /app/public/build/ /app/public/build/

RUN cargo build --release

# ── 3. Runtime: minimal ────────────────────────────────────────────────────
FROM debian:trixie-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates libssl3 tzdata \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /app/target/release/hub /usr/local/bin/hub
COPY --from=builder /app/public/build/ /app/public/build/
COPY --from=builder /app/resources/views/ /app/resources/views/

RUN useradd --create-home --shell /usr/sbin/nologin hub
USER hub
WORKDIR /app
EXPOSE 8000

ENTRYPOINT ["/usr/local/bin/hub"]

# syntax=docker/dockerfile:1.4
# =============================================================================
# Multi-stage Dockerfile for Tempo - Triathlon Training Dashboard
# =============================================================================
# This image contains:
#   - Built Rust backend binary (tempo)
#   - Built frontend static assets served by nginx on port 8080
#   - nginx proxying /api and /health to the backend on port 3000
#
# Usage:
#   docker compose up -d
#
# Do NOT mount a host directory over /app/dist: it would hide the frontend
# built into the image. The compose file mounts only a config volume.
# =============================================================================

# -----------------------------------------------------------------------------
# Stage 1: Rust backend
# -----------------------------------------------------------------------------
# Bump this tag if cargo complains about the lockfile version or a crate's
# minimum Rust version.
FROM rust:1-bookworm AS rust-builder

WORKDIR /build/backend

# Copy manifests and sources. Cargo.lock lives in backend/, not the repo root.
COPY backend/Cargo.toml backend/Cargo.lock ./
COPY backend/src ./src/

# Cache the crate registry and git checkouts between builds. target/ is
# deliberately not a cache mount so the binary stays in the image layer
# and can be copied out in the next stage.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    cargo build --release --bin tempo

# -----------------------------------------------------------------------------
# Stage 2: Frontend static assets
# -----------------------------------------------------------------------------
FROM node:20-bookworm AS frontend-builder

WORKDIR /build/frontend

# Install dependencies first for better layer caching
COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci

# Copy the source and build (node_modules/dist are excluded via .dockerignore)
COPY frontend/ ./
RUN npm run build

# -----------------------------------------------------------------------------
# Stage 3: Runtime image
# -----------------------------------------------------------------------------
FROM debian:bookworm-slim AS tempo-runtime

# curl for the health check, nginx to serve the frontend and proxy the API
RUN apt-get update && \
    apt-get install -y --no-install-recommends \
        curl \
        ca-certificates \
        nginx \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app

# Backend binary and frontend assets from the builder stages
COPY --from=rust-builder /build/backend/target/release/tempo ./bin/tempo
COPY --from=frontend-builder /build/frontend/dist ./dist

# Config templates only. Secrets come from the environment at runtime.
COPY .env.example /app/.env.example
COPY tricoach.example.toml /app/tricoach.example.toml

# nginx listens on 8080 and proxies /api to the backend on 127.0.0.1:3000
COPY nginx.conf /etc/nginx/conf.d/default.conf

# Startup script: runs the API and nginx together
COPY <<'EOF' /usr/local/bin/run-tempo.sh
#!/bin/bash
set -e

# Saved settings live on a mounted volume so they survive container restarts.
CONFIG_PATH="${CONFIG_PATH:-/app/config/tricoach.toml}"
mkdir -p "$(dirname "$CONFIG_PATH")"

/app/bin/tempo serve --host 0.0.0.0 --port 3000 --config "$CONFIG_PATH" &
BACKEND_PID=$!
echo "Backend running on port 3000 (PID: $BACKEND_PID)"

nginx -g 'daemon off;' &
NGINX_PID=$!
echo "Frontend running on port 8080 (PID: $NGINX_PID)"

# Stop both processes on shutdown
trap 'kill $BACKEND_PID $NGINX_PID 2>/dev/null; exit' INT TERM

# Exit (so Docker can restart the container) as soon as either process dies
wait -n
kill $BACKEND_PID $NGINX_PID 2>/dev/null || true
exit 1
EOF

RUN chmod +x /usr/local/bin/run-tempo.sh

EXPOSE 3000 8080

HEALTHCHECK --interval=30s --timeout=10s --start-period=15s --retries=3 \
    CMD curl -f http://localhost:3000/health || exit 1

CMD ["/usr/local/bin/run-tempo.sh"]

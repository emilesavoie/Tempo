# syntax=docker/dockerfile:1.4
# =============================================================================
# Multi-stage Dockerfile for Tempo - Triathlon Training Dashboard
# =============================================================================
# This image contains:
#   - Built Rust backend binary (tempo)
#   - Built frontend static assets
#   - Minimal runtime dependencies
#
# Usage:
#   docker build -t tempo:latest .
#   docker run -p 3000:3000 -p 8080:8080 \
#       --env-file=.env \
#       -v $(pwd)/tricoach.toml:/app/tricoach.toml \
#       tempo:latest
#
# Do NOT mount the whole project over /app: it would hide the binary in
# /app/bin and the frontend in /app/dist.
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

# Copy the source and build (node_modules is excluded via .dockerignore)
COPY frontend/ ./
RUN npm run build

# -----------------------------------------------------------------------------
# Stage 3: Runtime image
# -----------------------------------------------------------------------------
FROM debian:bookworm-slim AS tempo-runtime

# curl for the health check, python3 to serve the static frontend
RUN apt-get update && \
    apt-get install -y --no-install-recommends \
        curl \
        ca-certificates \
        python3 \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app

# Backend binary and frontend assets from the builder stages
COPY --from=rust-builder /build/backend/target/release/tempo ./bin/tempo
COPY --from=frontend-builder /build/frontend/dist ./dist

# Config templates only. Real config (.env, tricoach.toml) is provided at
# runtime via --env-file and a bind mount, so secrets never end up in the image.
COPY .env.example /app/.env.example
COPY tricoach.example.toml /app/tricoach.example.toml

# Startup script: runs the API and the static file server together
COPY <<'EOF' /usr/local/bin/run-tempo.sh
#!/bin/bash
set -e

# Load /app/.env if it was mounted into the container
if [ -f /app/.env ]; then
    set -a
    . /app/.env
    set +a
fi

BACKEND_PORT="${BACKEND_PORT:-3000}"
FRONTEND_PORT="${FRONTEND_PORT:-8080}"

# Backend API
/app/bin/tempo serve --host 0.0.0.0 --port "$BACKEND_PORT" &
BACKEND_PID=$!
echo "Backend running on port $BACKEND_PORT (PID: $BACKEND_PID)"

# Frontend static files
python3 -m http.server "$FRONTEND_PORT" --directory /app/dist &
FRONTEND_PID=$!
echo "Frontend served on port $FRONTEND_PORT (PID: $FRONTEND_PID)"

# Stop both processes on shutdown
trap 'kill $BACKEND_PID $FRONTEND_PID 2>/dev/null; exit' INT TERM

# Exit (so Docker can restart the container) as soon as either process dies
wait -n
kill $BACKEND_PID $FRONTEND_PID 2>/dev/null || true
exit 1
EOF

RUN chmod +x /usr/local/bin/run-tempo.sh

EXPOSE 3000 8080

HEALTHCHECK --interval=30s --timeout=10s --start-period=10s --retries=3 \
    CMD curl -f http://localhost:3000/health || exit 1

CMD ["/usr/local/bin/run-tempo.sh"]
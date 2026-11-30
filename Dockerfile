# =============================================================================
# Multi-stage Dockerfile for Tempo - Triathlon Training Dashboard
# =============================================================================
# This image contains:
#   - Built Rust backend binary (tempo)
#   - Built frontend static assets
#   - All production dependencies
#
# Usage:
#   docker build -t tempo:latest .
#   docker run -p 3000:3000 -p 8080:8080 -v $(pwd):/app tempo
#   docker run -p 3000:3000 -p 8080:8080 --env-file=.env tempo
# =============================================================================

# Stage 1: Build Rust backend binary with minimal dependencies
FROM rust:1.81-bookworm AS rust-builder

WORKDIR /build

# Copy and build the backend
COPY backend/Cargo.toml Cargo.lock ./backend/
COPY backend/src ./backend/src/
RUN --mount=type=cache,target=/root/.cargo \
    cd backend && \
    cargo build --release --bin tempo

# Stage 2: Build frontend static assets
FROM node:20-bookworm AS frontend-builder

WORKDIR /build/frontend

# Copy package files first for better caching
COPY frontend/package*.json ./

# Install dependencies (this is where @tabler/icons-react, etc. are installed)
RUN npm ci

# Copy the actual source code
COPY frontend/ ./

# Build frontend production assets
RUN npm run build

# Stage 3: Final runtime image with all components
FROM debian:bookworm-slim AS tempo-runtime

# Install curl for health checks and python3 for simple static file serving
RUN apt-get update && \
    apt-get install -y --no-install-recommends \
        curl \
        ca-certificates \
        python3-minimal \
        && rm -rf /var/lib/apt/lists/*

WORKDIR /app

# Copy built backend binary from rust-builder stage
COPY --from=rust-builder /build/backend/target/release/tempo ./bin/tempo

# Copy built frontend assets from frontend-builder stage
COPY --from=frontend-builder /build/frontend/dist ./dist

# Copy configuration files (these are templates, user provides .env at runtime)
COPY .env.example /app/.env.example
COPY tricoach.toml /app/tricoach.toml 2>/dev/null || true
COPY tricoach.example.toml /app/tricoach.example.toml

# Create a startup script that launches both backend and frontend
RUN << 'EOF' > /usr/local/bin/run-tempo.sh && chmod +x /usr/local/bin/run-tempo.sh
#!/bin/bash
set -e

# Export environment variables from .env file if it exists
if [ -f /app/.env ]; then
    set -a
    source /app/.env
    set +a
fi

# Also check for .env in current working directory (for docker run --env-file usage)
if [ -f .env ]; then
    # Export variables from this .env file if not already loaded
    grep -v '^#' .env | xargs -0 env 2>/dev/null || true
fi

# Run backend API server in background
./bin/tempo serve --host "${BACKEND_HOST:-0.0.0.0}" --port "${BACKEND_PORT:-3000}" &
BACKEND_PID=$!

echo "Backend running on port ${BACKEND_PORT:-3000} (PID: $BACKEND_PID)"

# Wait a moment for backend to be ready
sleep 2

# Serve frontend static files using python
python3 -m http.server "${FRONTEND_PORT:-8080}" --directory /app/dist &
FRONTEND_PID=$!

echo "Frontend served on port ${FRONTEND_PORT:-8080} (PID: $FRONTEND_PID)"

# Keep running until interrupted
trap "kill $BACKEND_PID 2>/dev/null; kill $FRONTEND_PID 2>/dev/null; exit" EXIT INT TERM
wait
EOF

EXPOSE 3000 8080

HEALTHCHECK --interval=30s --timeout=10s --start-period=5s --retries=3 \
    CMD curl -f http://localhost:3000/health || exit 1

CMD ["/usr/local/bin/run-tempo.sh"]

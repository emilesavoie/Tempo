#!/bin/bash
# tempo-start - Start both backend and frontend servers
# Usage: ./tempo-start.sh [env-file]
# If no env file is provided, uses .env or falls back to defaults

set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

# Load environment variables if available
if [ -f ".env" ]; then
    export $(cat .env | grep -v '^#' | xargs)
    echo "✅ Loaded .env file"
elif [ -f ".env.example" ]; then
    echo "⚠️  No .env file found. Using defaults (set INTERVALS_API_KEY manually in backend if needed)"
fi

# Check for intervals.icu API key
if [ -z "$INTERVALS_API_KEY" ]; then
    echo "❌ INTERVALS_API_KEY is not set. You must provide your intervals.icu API key."
    echo "   Copy .env.example to .env and add your API key, or set the env var directly."
    exit 1
fi

echo ""
echo "🚀 Starting Tempo servers..."
echo ""
echo "Backend will be available at: http://localhost:3000"
echo "Dashboard endpoint: http://localhost:3000/api/dashboard"
echo "Health check: http://localhost:3000/health"
echo ""

# Terminal 1: Backend API server (runs in background)
export PATH="$HOME/.cargo/bin:$PATH"
cd backend
echo "📦 Starting backend server..."
cargo run --bin tempo -- serve --host "${BACKEND_HOST:-127.0.0.1}" --port "${BACKEND_PORT:-3000}" &
BACKEND_PID=$!
cd ..
echo "   Backend PID: $BACKEND_PID"

# Wait a moment for backend to initialize
sleep 2

# Terminal 2: Frontend dev server
FRONTEND_DIR="$SCRIPT_DIR/frontend"
if [ -d "$FRONTEND_DIR/node_modules" ]; then
    echo ""
    echo "🎨 Starting frontend dev server..."
    cd "$FRONTEND_DIR" && npm run dev -- --host 0.0.0.0 &
    FRONTEND_PID=$!
    cd "$SCRIPT_DIR"
    echo "   Frontend PID: $FRONTEND_PID"
else
    echo ""
    echo "⚠️  Running 'npm install' first..."
    cd "$FRONTEND_DIR" && npm install && npm run dev -- --host 0.0.0.0 &
    FRONTEND_PID=$!
    cd "$SCRIPT_DIR"
    echo "   Frontend PID: $FRONTEND_PID"
fi

echo ""
echo "=========================================="
echo "✅ Tempo is running!"
echo "=========================================="
echo ""
echo "Backend API:     http://localhost:3000"
echo "Frontend UI:     http://localhost:5173"
echo ""
echo "To stop all servers, press Ctrl+C"
echo "=========================================="

# Function to clean up on exit
cleanup() {
    echo ""
    echo "🛑 Stopping Tempo servers..."
    kill $BACKEND_PID 2>/dev/null || true
    kill $FRONTEND_PID 2>/dev/null || true
    echo "✅ Servers stopped."
}

trap cleanup EXIT INT TERM

# Keep the script running (will be interrupted by Ctrl+C)
wait

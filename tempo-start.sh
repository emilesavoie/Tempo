#!/bin/bash
# tempo-start - Start Tempo deployment via Docker
# Usage: ./tempo-start [options]
#   Options:
#     --env-file <file>   Use a specific .env file (default: .env in current dir)
#     --build             Rebuild the Docker image before starting
#     --foreground        Run in foreground mode (not daemonized)

set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

# Default values
ENV_FILE="${ENV_FILE:-.env}"
BUILD=0
FOREGROUND=0

# Parse arguments
while [[ $# -gt 0 ]]; do
    case $1 in
        --env-file)
            ENV_FILE="$2"
            shift 2
            ;;
        --build)
            BUILD=1
            shift
            ;;
        --foreground)
            FOREGROUND=1
            shift
            ;;
        *)
            echo "Unknown option: $1"
            echo "Usage: $0 [--env-file <file>] [--build] [--foreground]"
            exit 1
            ;;
    esac
done

# Check if .env file exists
if [ ! -f "$ENV_FILE" ]; then
    echo "⚠️  Warning: $ENV_FILE not found. Creating with defaults..."
    cp .env.example "$ENV_FILE"
fi

# Check if Dockerfile exists
if [ ! -f "Dockerfile" ]; then
    echo "❌ Error: Dockerfile not found in $SCRIPT_DIR"
    exit 1
fi

# Check if docker-compose.yml exists
if [ ! -f "docker-compose.yml" ]; then
    echo "❌ Error: docker-compose.yml not found in $SCRIPT_DIR"
    exit 1
fi

# Build the Docker image if requested
if [ $BUILD -eq 1 ]; then
    echo "📦 Building tempo Docker image..."
    docker build -t tempo:latest .
    echo "✅ Image built successfully."
else
    # Check if image already exists and is up-to-date
    if ! docker images --format "{{.Repository}}:{{.Tag}}" | grep -q "tempo:latest"; then
        echo "ℹ️  Docker image 'tempo:latest' not found. Building..."
        docker build -t tempo:latest .
        echo "✅ Image built successfully."
    else
        echo "✅ Using existing tempo:latest image."
    fi
fi

# Start the container
echo ""
echo "🚀 Starting Tempo servers..."
echo ""
echo "App will be available at: http://localhost:8080"
echo "Backend API: http://localhost:3000"
echo "Health check: http://localhost:3000/health"
echo ""

# Let docker compose pick up the chosen env file for interpolation
export ENV_FILE

# Determine the command to run
if [ $FOREGROUND -eq 1 ]; then
    echo "📋 Running in foreground mode..."
    docker compose up
else
    echo "▶️  Running as daemon (background)..."
    docker compose up -d --build
    echo ""
    echo "=========================================="
    echo "✅ Tempo is running!"
    echo "=========================================="
fi

# Print additional helpful info
echo ""
echo "To view logs:"
echo "  docker compose logs -f tempo"
echo ""
echo "To stop Tempo:"
echo "  Ctrl+C (foreground) or: docker compose down"
echo ""

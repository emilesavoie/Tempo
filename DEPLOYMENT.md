# Deployment with Docker

## Quick Start

### Build the Image

```bash
cd /home/user/Tempo
docker build -t tempo:latest .
```

### Run the Container

#### Using the provided bash script (recommended):

```bash
./tempo-start.sh
```

This will automatically:
- Check for your `.env` file
- Build or use the existing Docker image
- Start the Tempo servers in background mode

#### Options:

```bash
# Use a specific .env file
./tempo-start.sh --env-file my.env

# Rebuild the Docker image first
./tempo-start.sh --build

# Run in foreground (no background process)
./tempo-start.sh --foreground

# Combine options
./tempo-start.sh --env-file my.env --build --foreground
```

#### Basic usage (with default ports):

```bash
docker run -p 3000:3000 -p 8080:8080 \
    -v $(pwd):/app \
    tempo
```

The backend API will be available at `http://localhost:3000`  
The frontend will be served at `http://localhost:8080`

#### With docker-compose (recommended):

```bash
cd /home/user/Tempo
docker compose up -d
# Or use the convenience script
./tempo-start.sh
```

## Port Mapping

| Container Port | Purpose | URL |
|---------------|---------|-----|
| 3000 | Backend API | http://localhost:3000 |
| 8080 | Frontend UI | http://localhost:8080 |

## Environment Variables

Create a `.env` file to configure the application:

```bash
cp .env.example .env
nano .env  # Edit with your values
```

Required variables:
- `INTERVALS_API_KEY`: Your intervals.icu API key (required)

Optional variables:
- `INTERVALS_ATHLETE_ID=0` - Athlete ID to use (leave as "0" for owner's account)
- `DASHBOARD_DAYS=28` - Days of history to fetch
- `BACKEND_HOST=0.0.0.0` - Backend bind address

## Using the Bash Script

The provided `tempo-start.sh` script handles all setup and deployment:

```bash
# Start with defaults (creates .env from .env.example if needed)
./tempo-start.sh

# Use a custom .env file
./tempo-start.sh --env-file my.env

# Rebuild the image before starting
./tempo-start.sh --build

# Run in foreground to debug directly
./tempo-start.sh --foreground

# Full control: build fresh and run in foreground
docker build -t tempo:latest .
./tempo-start.sh --build --foreground
```

## Health Check

The container includes a health check that verifies the backend API is responding:

```bash
docker ps --filter "name=tempo" --format "{{.Names}}"
# Check logs for health check status
docker exec tempo curl -f http://localhost:3000/health
```

## Building from Source vs Pre-built

The Dockerfile uses a multi-stage build that:
1. Compiles the Rust backend binary in stage 1
2. Builds frontend static assets in stage 2
3. Assembles everything with minimal runtime dependencies in stage 3

This ensures your container has all dependencies pre-installed and can be deployed anywhere.

## Troubleshooting

### Backend not starting

Ensure `INTERVALS_API_KEY` is set, or check the backend logs for errors:

```bash
docker logs tempo
# Or with the script
./tempo-start.sh --foreground
```

### Frontend not loading

The frontend serves from `/app/dist`. If you need to rebuild after modifying frontend files:

```bash
cd /home/user/Tempo/frontend && npm run build
./tempo-start.sh --build
```

### View container logs

```bash
docker logs tempo
# Or with the script in foreground mode
./tempo-start.sh --foreground
```

### Stop and restart

```bash
# Stop the running container
docker compose down

# Start again
./tempo-start.sh
```

### Reset environment variables

To change `.env` without rebuilding:

```bash
# Edit .env file directly
nano .env

# Restart container (it will pick up new .env)
./tempo-start.sh --build  # Optional: rebuild if Docker detects changes
```

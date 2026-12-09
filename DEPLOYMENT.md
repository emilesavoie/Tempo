# Deployment with Docker

## Quick Start

```bash
cp .env.example .env
# Edit .env and set at least INTERVALS_API_KEY (and GEMINI_API_KEY if you want the coach)
docker compose up -d
```

Then open http://localhost:8080.

## What the container runs

One container runs both processes:

- `tempo serve` on **3000** (Rust API)
- nginx on **8080**, serving the built frontend from `/app/dist` and proxying
  `/api` and `/health` to the backend on `127.0.0.1:3000`

That proxy is why the frontend's relative `/api/...` requests work in
production. Do not mount a host directory over `/app/dist`; it would hide the
assets built into the image.

## Ports

| Port | Purpose | URL |
|---|---|---|
| 8080 | App (frontend + API proxy) | http://localhost:8080 |
| 3000 | Backend API | http://localhost:3000 |

Both host ports can be changed with `FRONTEND_PORT` / `BACKEND_PORT` when
running compose.

## Access from your phone (Tailscale)

The app has no login of its own, so keep it on the tailnet: Tailscale is the
access control. The frontend uses relative `/api/...` calls, so it works
unchanged under any hostname.

### Docker (recommended)

Compose publishes the frontend on `0.0.0.0:8080`, so it is already reachable
from your other tailnet devices at `http://<tailscale-ip>:8080`. To use the
machine's MagicDNS name with a real certificate, put Tailscale's HTTPS proxy in
front of nginx:

```bash
tailscale serve --bg 8080
```

Then open the printed `https://<machine>.<tailnet>.ts.net` URL on the phone.
This keeps the app inside the tailnet; do not open 8080 in the host firewall.

### Dev server

`npm run dev` listens on all interfaces on port 5173 and accepts `.ts.net`
hostnames, so either the raw tailnet IP works directly:

```
http://<tailscale-ip>:5173
```

or serve it over HTTPS with a certificate:

```bash
cd frontend && npm run dev
tailscale serve --bg 5173
```

Notes:

- `tailscale serve` needs HTTPS certificates enabled for the tailnet
  (admin console -> DNS -> HTTPS certificates).
- The backend stays on `127.0.0.1:3000`; only the frontend port needs to be
  reachable, and Vite or nginx proxies `/api` to it.
- Anyone on the tailnet can use the app, since it has no other authentication.

## Environment

The compose service reads `./.env` through `env_file`. Required for dashboard
data:

- `INTERVALS_API_KEY`

Optional:

- `INTERVALS_ATHLETE_ID=0` - athlete to use; `0` means the key's owner
- `DASHBOARD_DAYS=28` - days of history to fetch
- `GEMINI_API_KEY` - enables the AI Coach
- `GEMINI_MODEL=gemini-3.8-flash` - Gemini model to call

Secrets are never baked into the image; `.env` is excluded by `.dockerignore`.

## Settings Persistence

The Settings panel saves through `PUT /api/config` to
`/app/config/tricoach.toml`, which is the `tempo-config` named volume:

```bash
# Inspect the saved config
docker compose exec tempo cat /app/config/tricoach.toml
```

It survives `docker compose down` / `up`. To reset settings, remove the volume:

```bash
docker compose down
docker volume rm tempo_tempo-config
```

(The exact volume name is prefixed with the compose project name, usually the
directory name.)

## Using the Startup Script

`tempo-start.sh` wraps compose:

```bash
./tempo-start.sh                 # use .env, build if the image is missing
./tempo-start.sh --build         # rebuild first
./tempo-start.sh --foreground    # docker compose up, logs in the terminal
./tempo-start.sh --env-file my.env
```

## Health Check

The image health check calls `curl -f http://localhost:3000/health` from inside
the container. Compose reports the result in `docker compose ps`.

## Troubleshooting

### The app loads but shows "Unable to load dashboard"

The frontend is fine; the backend is failing to fetch intervals.icu data. Check
the logs and confirm `INTERVALS_API_KEY` is set:

```bash
docker compose logs -f tempo
```

### AI Coach says it isn't configured

`GEMINI_API_KEY` is missing from the container environment. Add it to `.env`
and restart:

```bash
docker compose up -d
```

### The frontend is blank or shows old assets

The image serves its own `/app/dist`. If you had previously bind-mounted a host
`dist/` directory, remove that mount and rebuild:

```bash
docker compose build --no-cache
docker compose up -d
```

### Rebuild after changing source

```bash
docker compose build
docker compose up -d
```

### Stop

```bash
docker compose down
```

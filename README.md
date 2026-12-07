# Tempo - Triathlon Training Dashboard

Track triathlon training from [intervals.icu](https://intervals.icu/) with a
readiness signal, a deterministic season plan, editable settings, and an AI
coach powered by Gemini.

## Features

### Calendar
- The last 7 days of completed activities with duration, distance, load,
  power and heart rate
- The next 7 days of planned workouts from the intervals.icu calendar
- Every session drawn as an intensity profile: coloured blocks over time,
  from Z1 (blue) through Z5 (red). Completed sessions use their power, heart
  rate or pace streams; planned workouts use intervals.icu's structured steps
- Daily totals for time, distance and upcoming sessions
- One-click shortcuts that hand a prepared question to the AI Coach: analyze a
  completed session, or ask how to execute a planned workout

### Settings
Edit race, weekly available hours, weekly rhythm (gym days, swim sessions,
long bike/run days, rest days) and the weekly ramp cap. Changes are validated
by the backend and written to `tricoach.toml`.

### AI Coach
Ask about training volume, workouts, recovery or periodization. The backend
sends the conversation, the coach's memory, the current plan context and recent
dashboard data to the Gemini API, then returns the answer to the chat UI.

Conversations are saved, so the sidebar lists every earlier chat and you can
reopen one at any point. The coach also keeps a small `memory.md` of durable
facts (race goals, thresholds, injuries, schedule limits) so it still knows
them in a new conversation without replaying old transcripts.

Every Sunday at 22:00 local time the backend asks the coach for a weekly review
and saves it as a conversation titled `Weekly review · <date>`. It compares the
week's completed sessions with what was planned and lists priorities for the
coming week. The job needs `GEMINI_API_KEY`; without one it writes nothing.
Both the review hour and the "today" used elsewhere follow the server's local
clock, so in Docker set `TZ` (for example `TZ=America/Toronto`) in `.env`.
If the server is down at 22:00, a missed review is still written within 24
hours of the scheduled time after it starts.

## Architecture

```
Tempo/
├── backend/                    # Rust + Axum API
│   ├── src/
│   │   ├── api/mod.rs          # HTTP routes (calendar, config, chat)
│   │   ├── chat.rs             # Gemini-backed coach
│   │   ├── config.rs           # tricoach.toml load / save / validate
│   │   ├── history.rs          # saved conversations + coach memory
│   │   ├── planner.rs          # season skeleton (phase + hours)
│   │   ├── readiness.rs        # GO / EASY / REST rules
│   │   ├── weekly.rs           # Sunday-evening review schedule
│   │   └── ...
│   └── Cargo.toml
├── frontend/                   # React 19 + TypeScript + Vite
│   └── src/
│       ├── App.tsx             # calendar shell and navigation
│       ├── chat/ChatInterface.tsx
│       └── settings/SettingsPanel.tsx
├── nginx.conf                  # container frontend + /api proxy
├── Dockerfile
└── docker-compose.yml
```

## Requirements

- Rust with a 2021-edition toolchain (`cargo`)
- Node.js 20.19+ or 22.12+ and npm (Vite 8)
- An intervals.icu API key
- Optional: a Gemini API key for the AI Coach

## Configuration

Copy the template and fill in your key:

```bash
cp .env.example .env
```

| Variable | Purpose |
|---|---|
| `INTERVALS_API_KEY` | intervals.icu API key (required for dashboard data) |
| `INTERVALS_ATHLETE_ID` | Athlete ID; `0` means the key's owner |
| `DASHBOARD_DAYS` | Days of history to fetch (default 28) |
| `BACKEND_HOST` / `BACKEND_PORT` | Backend bind address (default `127.0.0.1:3000`) |
| `GEMINI_API_KEY` | Optional; enables the AI Coach |
| `GEMINI_MODEL` | Optional; defaults to `gemini-3.8-flash` |

The training plan lives in `tricoach.toml` at the repo root (copy from
`tricoach.example.toml`). The Settings panel creates or updates this file.

## Run Locally

The app is two processes: the Rust API on port 3000 and the Vite dev server on
port 5173, which proxies `/api` to the API.

### 1. Configure the environment

```bash
cp .env.example .env
```

Edit `.env` and set at least:

- `INTERVALS_API_KEY` - intervals.icu -> Settings -> Developer Settings
- `GEMINI_API_KEY` - optional, enables the AI Coach
  (https://aistudio.google.com/apikey)
- `GEMINI_MODEL` - optional, defaults to `gemini-3.8-flash`

`INTERVALS_ATHLETE_ID=0` means "the athlete that owns the key". The backend
reads these from its process environment, so export them before starting it;
after editing `.env`, restart the backend.

### 2. Optional: create the plan config

```bash
cp tricoach.example.toml tricoach.toml
```

Skippable: the Settings tab creates `tricoach.toml` the first time you save.
With no config the dashboard still works, but there is no plan and the AI Coach
is told not to assume a race.

### 3. Start the backend

Run from the repo root so the default `--config tricoach.toml` resolves there:

```bash
set -a; . ./.env; set +a
cargo run --manifest-path backend/Cargo.toml -- serve --host 127.0.0.1 --port 3000
```

It is ready when `curl http://127.0.0.1:3000/health` returns
`{"status":"ok"}`.

### 4. Start the frontend

In a second terminal:

```bash
cd frontend
npm install
npm run dev
```

Open http://localhost:5173.

### 5. Use it

- **Calendar** - the last 7 days of activities and the planned workouts
  ahead, straight from intervals.icu, each drawn as a colour-coded intensity
  profile; every session also has a shortcut into the AI Coach for analysis or
  execution details
- **Settings** - save race, weekly hours, rhythm and ramp cap; validated by the
  backend and written to `tricoach.toml` through `PUT /api/config`
- **AI Coach** - ask a question, or read the automatic Sunday 22:00 weekly
  review; needs `GEMINI_API_KEY` in the backend
  environment. Ask it to schedule a session and it designs one, then shows a
  card: nothing reaches your calendar until you press "Add to intervals.icu",
  which writes a planned workout through `POST /api/workouts`

Ctrl+C stops each process.

### If something does not start

| Symptom | Cause |
|---|---|
| `Address already in use` | Port 3000 (backend), 5173 (Vite) or 8080 (Docker) is taken. Stop the other process or pass `--port`. |
| Calendar shows a 401 or "Failed to fetch" | `INTERVALS_API_KEY` is missing, wrong, or not exported into the backend's environment. |
| AI Coach says it is not configured | `GEMINI_API_KEY` is empty in the backend's environment; add it to `.env` and restart the backend. |
| AI Coach fails with `operation timed out` | The Gemini call took longer than the backend's 180s limit. Gemini 3 models think before answering; the backend asks for the `low` thinking level. Check the backend log for the `AI Coach answered in ...s` line. |

## Run with Docker

One container runs both the API and nginx:

```bash
cp .env.example .env      # then edit it
docker compose up -d --build
# or: ./tempo-start.sh --build
```

| URL | Purpose |
|---|---|
| http://localhost:8080 | App (nginx serves the built frontend and proxies `/api`) |
| http://localhost:3000 | Backend API directly |

Both host ports must be free; override the host side with `FRONTEND_PORT` /
`BACKEND_PORT` if they are not.

### Access from your phone (Tailscale)

The app is already listening on the tailnet, so a phone on the same Tailscale
network can open `http://<tailscale-ip>:8080` (Docker) or
`http://<tailscale-ip>:5173` (dev server). For a certificate and a MagicDNS
name, put Tailscale's HTTPS proxy in front: `tailscale serve --bg 8080` (or
`5173`), then open the printed `https://<machine>.<tailnet>.ts.net` URL. See
[DEPLOYMENT.md](DEPLOYMENT.md) for details and caveats. Saved settings, conversations and the coach
memory are stored in the `tempo-config` named volume under `/app/config`, so
they survive container restarts. See [DEPLOYMENT.md](DEPLOYMENT.md) for logs and troubleshooting.

## AI Coach

`POST /api/chat/stream` accepts `{"query": "..."}` and, to continue an
existing conversation, `{"query": "...", "conversation_id": "..."}`. When
`GEMINI_API_KEY` is set, the backend calls Gemini's `generateContent` endpoint
and returns the answer as one text body (the route name is historical; it is
not SSE). Without a key the reply explains how to configure one.

The prompt includes the configured race, current phase and target hours, plus
recent fitness (CTL / ATL / TSB), weekly volume, the readiness verdict and the
ten most recent workouts: date, sport, name, duration, distance, load, power or
normalized power, intensity factor, heart rate, and run/swim pace. The model is
instructed to analyse those numbers directly instead of asking for them, to treat
the newest entry as "my last workout" even when it has few metrics (a manually
logged session, say), and never to substitute an older session for it. Gemini 3
requests ask for the `low` thinking level, since thinking tokens count against
the output limit and higher levels blow past the request timeout.

Each exchange is appended to a conversation file, and the last 12 messages (at
most 6,000 characters) are sent back to Gemini with the new question, so the
coach follows a discussion across turns. Older turns are dropped rather than
replayed on every request. To carry facts across conversations, the model may
end a reply with a `[tricoach-memory]...[/tricoach-memory]` block. That block is
stripped from the answer, its lines are appended to `memory.md`, and a bounded
version of that file goes into every prompt. The notes can be read and edited
from the "Coach memory" button in the chat sidebar.

Both files live beside `tricoach.toml` (the `tempo-config` volume in Docker), so
history and memory survive restarts:

| File | Contents |
|---|---|
| `chat-history.json` | Every conversation, newest first (capped at 200) |
| `memory.md` | The coach's durable notes (capped at 200 notes, newest kept) |

Nothing is written to your intervals.icu calendar by chatting.

## CLI

Run from the repo root with `cargo run --manifest-path backend/Cargo.toml --`:

```bash
# Weekly summary from intervals.icu
cargo run --manifest-path backend/Cargo.toml -- summary --days 28

# Rules-based readiness check
cargo run --manifest-path backend/Cargo.toml -- readiness

# Season skeleton (no network needed)
cargo run --manifest-path backend/Cargo.toml -- plan

# Check calendar write access with a labelled test workout
cargo run --manifest-path backend/Cargo.toml -- write-test
```

## API

| Endpoint | Method | Description |
|---|---|---|
| `/health` | GET | Health check |
| `/api/dashboard?days=28` | GET | Weekly training data from intervals.icu |
| `/api/calendar?days=7&ahead=7` | GET | Recent activities and planned workouts, each with an intensity profile |
| `/api/config` | GET | Current config, or `null` if none exists |
| `/api/config` | PUT | Validate, persist and apply a config |
| `/api/chat/stream` | POST | AI Coach reply (plain text body); optional `conversation_id` |
| `/api/chat/conversations` | GET | Saved conversations, newest first |
| `/api/chat/conversations/{id}` | GET | One conversation with its messages |
| `/api/chat/conversations/{id}` | DELETE | Delete a conversation |
| `/api/memory` | GET | The coach's memory file |
| `/api/memory` | PUT | Replace the coach's memory (`{"text": "..."}`) |

## Development Checks

```bash
cd backend && cargo test
cd frontend && npm run build && npm run lint
```

## Tech Stack

- **Backend**: Rust, Axum, Tokio, reqwest
- **Frontend**: React 19, TypeScript, Tailwind CSS 4, Vite, Recharts
- **AI**: Google Gemini (`generateContent`)

## License

Proprietary software. See [LICENSE](LICENSE).

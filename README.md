# tempo

A web app for triathlon training tracking and analysis, powered by the [intervals.icu](https://intervals.icu) API.

**What it does:**
- 📊 **Dashboard** - View your weekly training volume, CTL/ATL/TSB, HRV trends, resting heart rate, and sleep data
- 💚 **Readiness Check** - Daily GO/EASY/REST recommendation based on form, resting HR, and sleep
- 📅 **Season Planning** - Automatic week-by-week plan with Base/Build/Peak/Taper phases
- 🧠 **Smart Analysis** - AI-powered insights about your training status and recovery

---

## Quick Start

### Prerequisites
- Node.js 18+ and Rust toolchain
- An [intervals.icu](https://intervals.icu) account with API key enabled

### Local Development

1. Clone the repo and set up your environment:

   ```bash
   # Set these once (DO NOT commit .env files!)
   export INTERVALS_API_KEY="your-api-key-here"
   export INTERVALS_ATHLETE_ID="0"  # or "i12345" for specific athlete
   ```

2. Start both backend and frontend:

   ```bash
   # Terminal 1 - Backend API server
   cargo run --bin tempo -- serve --host 127.0.0.1 --port 3000

   # Terminal 2 - Frontend dev server
   cd frontend && npm run dev
   ```

3. Open http://localhost:5173 in your browser

### Production Build

```bash
cd backend && cargo build --release
cd ../frontend && npm run build
cp tempo /usr/local/bin/  # or wherever you want it installed
./tempo serve --host 0.0.0.0 --port 8080
```

---

## Project Layout

### Backend (`backend/`)
- **Rust application** using `axum` web framework
- **CLI commands**:
  - `summary` - Fetch and display last N days of wellness + activities as text/JSON
  - `readiness` - Check daily readiness (GO/EASY/REST)
  - `plan <config.toml>` - Generate training season plan
  - `write-test [--send|--cleanup]` - Test calendar event creation/deletion
  - `serve [HOST:PORT]` - Start the HTTP API server

- **Modules**:
  - `summary.rs` - Aggregate wellness/activity data into weekly summaries
  - `readiness.rs` - Rules-based daily readiness scoring
  - `planner.rs` - Generate Base/Build/Peak/Taper season skeleton
  - `calendar.rs` - Calendar event management via intervals.icu API

### Frontend (`frontend/`)
- **React + TypeScript** app built with Vite
- Features:
  - Training volume charts (weekly hours)
  - Sport distribution breakdowns
  - Fitness metrics (CTL, ATL, TSB)
  - Recovery indicators (HRV, resting HR, sleep)
  - Daily readiness verdict

### API Endpoints

| Endpoint | Method | Description |
|----------|--------|-------------|
| `/api/dashboard` | GET | Dashboard data for current period |
| `/health` | GET | Health check endpoint |

### Configuration Files

See `tricoach.example.toml` for season planning config. Place it as `tricoach.toml` in the repo root and reference it with `--config tricoach.toml`.

---

## Features in Detail

### Training Summary
Fetches last 28+ days of:
- Weekly training volume per sport (swim/bike/run)
- CTL/ATL/TSB fitness indicators
- HRV baselines and deviations
- Resting heart rate trends
- Sleep duration averages

### Daily Readiness
Three signals determine your verdict:
1. **Form (TSB)** - Chronic minus acute load
2. **Resting HR** - Deviation from 28-day baseline
3. **Sleep** - Last night's sleep duration

Verdicts:
- 🟢 **GO** - Ready to train normally
- 🟡 **EASY DAY** - Lighter workload recommended
- 🔴 **REST** - Recovery day, no hard sessions

### Season Planning
Configurable weekly targets with automatic recovery weeks every 4th week. Phases are determined by weeks remaining until your race date:
- **Base** (17+ weeks out): Aerobic foundation
- **Build** (5-16 weeks): Race-specific work
- **Peak** (2-4 weeks): High intensity, race rehearsal
- **Taper** (0-1 week): Shed fatigue for race

---

## Environment Variables

| Variable | Description | Default |
|----------|-------------|---------|
| `INTERVALS_API_KEY` | Your intervals.icu API key | Required |
| `INTERVALS_ATHLETE_ID` | Athlete ID, or "0" for key owner | "0" |
| `DASHBOARD_DAYS` | How many days of history to fetch | 28 |
| `BACKEND_HOST` | Server bind address | 127.0.0.1 |
| `BACKEND_PORT` | Server port | 3000 |

---

## Development Notes

### Running Tests

```bash
# Backend tests (offline, no API key needed)
cd backend && cargo test

# Frontend linter check
cd frontend && npm run lint
```

### Build Artifacts

- `/backend/target/release/tempo` - Production binary
- `/frontend/dist/` - Static files for Vite build
- `/tempo.toml` or `tricoach.toml` - Season planning config (NOT tracked in git)

---

## License

MIT License - see LICENSE file for details.

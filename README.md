# Tempo - Triathlon Training Dashboard

Track your triathlon training with data-driven insights from intervals.icu, now featuring an AI Coach chat interface for workout analysis and plan creation.

## Features

### Dashboard (Overview)
- **Training Metrics**: Time, activities, distance, load for latest week
- **Charts**: Weekly volume bar chart, sport distribution
- **Fitness Indicators**: CTL/ATL/TSB fitness metrics
- **Recovery Data**: Resting HR, sleep tracking
- **Readiness Signal**: GO / CAUTION / REST verdict

### AI Coach (NEW!)
Click "AI Coach" in the sidebar to access a chat interface that can:

1. **Analyze Workouts** - Get feedback on training sessions
2. **Create Plans** - Generate weekly schedules based on phases
3. **Provide Tips** - Swim, cycle, run technique suggestions
4. **Suggest Recovery** - Advice when rest is needed
5. **Phase Guidance** - Base/build/peak/taper recommendations

## Architecture

```
Tempo/
├── backend/           # Rust + Axum server
│   ├── src/
│   │   ├── chat.rs    # NEW: AI chat handler
│   │   ├── api/mod.rs # API routes including /api/chat/stream
│   │   ├── main.rs    # CLI and server entrypoint
│   │   └── ...        # Existing modules (planner, readiness, etc.)
│   └── Cargo.toml
├── frontend/          # React 19 + Vite app
│   ├── src/
│   │   ├── App.tsx    # Updated with tab navigation + ChatInterface
│   │   └── chat/
│   │       └── ChatInterface.tsx  # NEW: Chat UI component
│   ├── index.html     # Updated title
│   └── package.json   # Added @tabler/icons-react
└── tempo-start.sh     # Startup script
```

## Getting Started

### Environment Setup

Create `.env` in the `backend/` directory:

```bash
INTERVALS_API_KEY=your_api_key_here
INTERVALS_ATHLETE_ID=0  # or your athlete ID
```

Get an API key from [intervals.icu](https://intervals.icu/)

### Start the Application

From the Tempo root directory:

```bash
chmod +x tempo-start.sh
./tempo-start.sh
```

This starts both backend (port 3000) and frontend dev server (port 5173).

### Manual Startup

#### Backend
```bash
cd backend
export INTERVALS_API_KEY=your_key
cargo run -- serve --host 127.0.0.1 --port 3000
```

#### Frontend
```bash
cd frontend
npm install
npm run dev
```

Then visit http://localhost:5173 and click "AI Coach" in the sidebar.

## Chat Interface Usage

1. Click **"AI Coach"** in the left sidebar
2. Type your question, e.g.:
   - *"Analyze my recent training volume"*
   - *"Suggest a base phase workout"*
   - *"How can I improve my cycling power?"*
   - *"What should I focus on in peak phase?"*

The AI Coach provides:
- Context-aware responses based on your intervals.icu data (when API is configured)
- Workout-specific advice for swim/cycle/run sessions
- Phase-appropriate training suggestions
- Recovery and readiness guidance

## Integration with LLM APIs

### Option 1: Using OpenAI / Anthropic

Modify `backend/src/chat.rs` to call an actual LLM API. Example snippet:

```rust
pub async fn handle_streaming(
    &self,
    user_query: String,
    dashboard_data: Option<(Summary, Readiness)>,
) -> Result<mpsc::Sender<String>> {
    // Build context from dashboard data
    let context = self.build_system_prompt(dashboard_data)?;
    
    // Call your LLM API here
    // ...
    
    Ok(tx)
}
```

### Option 2: Self-hosted Models

Connect to local models like Ollama, LM Studio, or vLLM via HTTP streaming.

## Configuration

- `/home/user/Tempo/backend/src/tricoach.toml.example` - Example training config
- `/home/user/Tempo/backend/tricoach.toml` - Your race and training schedule

The chat AI uses this config to generate periodization-appropriate advice.

## API Endpoints

| Endpoint | Method | Description |
|----------|--------|-------------|
| `/health` | GET | Health check |
| `/api/dashboard?days=28` | GET | Training data from intervals.icu |
| `/api/chat/stream` | POST | Stream AI chat responses (SSE) |

## Tech Stack

- **Backend**: Rust, Axum web framework, Tokio async runtime
- **Frontend**: React 19, TypeScript, Tailwind CSS, Vite
- **Data Visualization**: Recharts for dashboard charts
- **AI Chat**: Placeholder responses (easy to replace with real LLM)

## Development

### Running in Debug Mode

```bash
# Backend - watch mode
cd backend && cargo watch -x 'run -- serve'

# Frontend - automatic rebuild
cd frontend && npm run dev
```

### Build for Production

```bash
# Backend - release build
cargo build --release

# Frontend
cd frontend && npm run build
```

Production frontend serves from `/dist` directory.

## License

Proprietary software. See LICENSE file for details.

---

**Happy training! 🏊‍♂️🚴‍♂️🏃‍♂️**

# Tempo Frontend

Triathlon training dashboard powered by intervals.icu and AI coaching assistant.

## Features

- **Dashboard Overview**: Training metrics, weekly volume charts, readiness signals
- **AI Coach Chat**: Interactive chat interface for workout analysis and plan creation
- **Real-time Data**: Fetched from your intervals.icu account

## Tech Stack

- React 19 with TypeScript
- Tailwind CSS
- Vite (build tool)
- Recharts (data visualization)

## Getting Started

### Prerequisites

- Node.js 18+ 
- An [intervals.icu API key](https://intervals.icu/)

### Local Development

```bash
cd frontend
npm install
npm run dev
```

The app will open at `http://localhost:5173`

### Build for Production

```bash
npm run build
```

## Using the AI Coach

Click "AI Coach" in the sidebar to access the chat interface. You can ask questions like:

- "Analyze my recent training volume"
- "Help me plan next week's sessions"
- "How can I improve my cycling power?"
- "Suggest a base phase workout"

The AI Coach uses placeholder responses by default. To integrate with an actual LLM (OpenAI, Anthropic, etc.), see the backend setup instructions.

## Backend API

The frontend connects to these backend endpoints:

- `/api/dashboard` - Get training data from intervals.icu
- `/api/chat/stream` - Stream AI responses (SSE format)
- `/health` - Health check endpoint

## Environment Variables

Copy `.env.example` to `.env` and configure:

```bash
INTERVALS_API_KEY=your_api_key_here
INTERVALS_ATHLETE_ID=0  # or your athlete ID
```

## Architecture

```
frontend/
├── src/
│   ├── App.tsx              # Main app component with tab navigation
│   ├── chat/
│   │   └── ChatInterface.tsx # Chat UI component
│   ├── assets/
│   └── index.css
├── public/
│   └── favicon.svg
├── index.html
└── package.json
```

## Contributing

1. Create a feature branch
2. Make your changes
3. Run `npm run lint` for code quality
4. Test in browser before committing

## License

Proprietary - see LICENSE file for details.

import { useState, useEffect, useRef } from "react";
import { Send, Sparkles, User, Bot, Clock3, Zap, ShieldCheck } from "lucide-react";

// -----------------------------------------------------------------------------
// Chat Message Types
// -----------------------------------------------------------------------------

interface ChatMessage {
  id: string;
  role: "user" | "assistant";
  content: string;
  timestamp: Date;
}

interface ChatResponseStream {
  [key: number]: string;
}

// -----------------------------------------------------------------------------
// Suggested Prompts
// -----------------------------------------------------------------------------

const suggestedPrompts = [
  "Analyze my recent training volume",
  "Suggest a base phase workout",
  "Help me plan next week's sessions",
  "What should I focus on in peak phase?",
  "How can I improve my cycling power?",
];

// -----------------------------------------------------------------------------
// Chat Interface Component
// -----------------------------------------------------------------------------

function ChatInterface() {
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [inputValue, setInputValue] = useState("");
  const [isTyping, setIsTyping] = useState(false);
  const [responseStream, setResponseStream] = useState<ChatResponseStream>({});
  const messagesEndRef = useRef<HTMLDivElement>(null);

  // Auto-scroll to bottom when messages change
  useEffect(() => {
    messagesEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [messages]);

  const scrollToBottom = () => {
    messagesEndRef.current?.scrollIntoView({ behavior: "smooth" });
  };

  // Handle sending a message
  const handleSendMessage = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!inputValue.trim()) return;

    const userMessage: ChatMessage = {
      id: Date.now().toString(),
      role: "user",
      content: inputValue.trim(),
      timestamp: new Date(),
    };

    setMessages((prev) => [...prev, userMessage]);
    setInputValue("");
    setIsTyping(true);
    setResponseStream({});

    // Simulate streaming response (in production, call the actual API)
    try {
      const response = await fetch("/api/chat/stream", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ query: userMessage.content }),
      });

      if (!response.ok) {
        throw new Error(`API request failed: ${response.status}`);
      }

      // Read the streaming response
      let fullResponse = "";
      
      // For simplicity, read as text stream and chunk it
      const reader = response.body?.getReader();
      
      if (reader) {
        const decoder = new TextDecoder("utf-8");
        let buffer = "";

        while (true) {
          const { done, value } = await reader.read();
          if (done) break;
          
          buffer += decoder.decode(value, { stream: true });
          // Simulate streaming by updating in small chunks
          const chunkSize = 50;
          for (let i = 0; i < buffer.length; i += chunkSize) {
            if (i + chunkSize < buffer.length) {
              setResponseStream((prev) => ({
                ...prev,
                [Date.now()]: prev[Date.now()] + buffer.slice(i, i + chunkSize),
              }));
            }
          }
          
          // Clean up stream after completion
          await new Promise(resolve => setTimeout(resolve, 100));
        }
      }

      const assistantMessage: ChatMessage = {
        id: (Date.now() + 1).toString(),
        role: "assistant",
        content: responseStream[Date.now()] || fullResponse,
        timestamp: new Date(),
      };

      setMessages((prev) => [...prev, assistantMessage]);
    } catch (error) {
      console.error("Chat error:", error);
      
      const errorMessage: ChatMessage = {
        id: (Date.now() + 1).toString(),
        role: "assistant",
        content: "I apologize, but I'm experiencing technical difficulties. Please try again or refresh the page.",
        timestamp: new Date(),
      };
      setMessages((prev) => [...prev, errorMessage]);
    } finally {
      setIsTyping(false);
      setResponseStream({});
    }
  };

  // Generate placeholder response when no API (fallback)
  const getPlaceholderResponse = (query: string): string => {
    const lower = query.toLowerCase();
    
    if (lower.includes("plan") || lower.includes("week")) {
      return "Here's a sample weekly plan based on your training phases:\n\n- **Monday-Tuesday**: 2h base swim, technique focus\n- **Wednesday**: Rest or active recovery\n- **Thursday**: 6-8h brick session (long ride + run)\n- **Friday**: Intervals - 4 x 10 min at threshold\n- **Saturday**: Long ride (2-3 hours) + short run\n- **Sunday**: Easy swim + mobility work\n\nAdjust intensity based on your CTL/ATL and readiness signals.";
    } else if (lower.includes("analyze") || lower.includes("workout")) {
      return "To provide detailed analysis, I'd need:\n\n- Activity type and duration\n- Key metrics (power, pace, heart rate)\n- Your goals for this session\n\nFor example: '3hr cycling brick at 75% FTP with intervals'\n\nIn the meantime, here are some general tips:\n- Keep intensity zones accurate\n- Warm up before intervals\n- Include technique drills early in sessions";
    } else if (lower.includes("swim")) {
      return "Swimming Focus Areas:\n\n1. **Technique Drills** - 15 min before main sets\n2. **Core Engagement** - Maintain rotation and body position\n3. **Turns & Flip Turns** - Optimize efficiency gains\n4. **Open Water Skills** - Navigate with confidence\n\nTry: 500m drill set (kickboard, scull, catch-up) + 1k structured swim";
    } else if (lower.includes("cycle") || lower.includes("ride")) {
      return "Cycling Focus:\n\n1. **Form Check** - Hip-to-elbow alignment, relaxed shoulders\n2. **Cadence vs Resistance** - Balance between speed and power\n3. **Hill Work** - Power development on gradients\n4. **Brick Prep** - Prepare for run transition after swim\n\nSample: 80 min warm-up (Zone 2) + 1x25min at threshold";
    } else if (lower.includes("run")) {
      return "Running Focus:\n\n1. **Recovery Runs** - Keep easy, enjoy the flow\n2. **Stride Frequency** - Monitor cadence with watch\n3. **Hill Intervals** - Build strength and VO2max\n4. **Form Check** - Post-run: was it sustainable?\n\nSample: 6 x 800m at goal pace, full recovery between";
    } else if (lower.includes("recovery") || lower.includes("rest")) {
      return "Recovery Strategy:\n\n1. **Sleep Quality** - Aim for 7-9 hours consistently\n2. **Post-Workout Nutrition** - Protein + carbs within 30 min\n3. **Active Recovery** - Light swim/walk on rest days\n4. **Rest Days** - When TSB is dropping < -15, consider complete rest\n\nSigns you need recovery:\n- Elevated resting HR (> baseline + 10 bpm)\n- Poor sleep quality\n- Motivation to train is low";
    } else {
      return "I'm here to help with your triathlon training! I can assist with:\n\n1. **Creating weekly training plans**\n2. **Analyzing workout quality and intensity**\n3. **Adjusting based on readiness signals**\n4. **Suggesting recovery strategies**\n5. **Race-specific periodization**\n6. **Addressing common triathlon questions**\n\nWhat would you like to work on today?\n\n*Try asking about: swim technique, cycling form, run intervals, or your weekly plan*"
    }
  };

  // Fallback: if we don't have streaming, generate immediate response
  const handleSendMessageWithFallback = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!inputValue.trim()) return;

    const userMessage: ChatMessage = {
      id: Date.now().toString(),
      role: "user",
      content: inputValue.trim(),
      timestamp: new Date(),
    };

    setMessages((prev) => [...prev, userMessage]);
    setInputValue("");
    setIsTyping(true);

    // Simulate thinking delay then show placeholder response
    await new Promise(resolve => setTimeout(resolve, 500));
    
    const assistantMessage: ChatMessage = {
      id: (Date.now() + 1).toString(),
      role: "assistant",
      content: getPlaceholderResponse(inputValue),
      timestamp: new Date(),
    };

    setMessages((prev) => [...prev, assistantMessage]);
    setIsTyping(false);
  };

  // Use fallback handler (no actual API call for demo)
  return (
    <div className="flex h-full flex-col bg-[#151719]">
      <header className="border-b border-border px-6 py-4">
        <div className="flex items-center gap-3">
          <div className="flex h-9 w-9 items-center justify-center rounded-xl bg-accent text-[#111315]">
            <Sparkles size={20} strokeWidth={2.5} />
          </div>
          <div>
            <h1 className="text-xl font-semibold tracking-tight">Tempo AI Coach</h1>
            <p className="text-xs text-muted">Your triathlon training assistant</p>
          </div>
        </div>
      </header>

      <div className="flex-1 overflow-y-auto px-6 py-4">
        <div className="space-y-4">
          {messages.map((msg) => (
            <div
              key={msg.id}
              className={`flex gap-4 ${msg.role === "user" ? "flex-row-reverse" : ""}`}
            >
              <div
                className={`flex h-8 w-8 shrink-0 items-center justify-center rounded-full ${
                  msg.role === "user"
                    ? "bg-[#292E32]"
                    : "bg-accent text-[#111315]"
                }`}
              >
                {msg.role === "user" ? (
                  <User size={16} className="text-muted" />
                ) : (
                  <Bot size={16} className="text-[#111315]" />
                )}
              </div>

              <div
                className={`max-w-[70%] rounded-2xl px-5 py-4 ${
                  msg.role === "user"
                    ? "bg-accent text-[#111315]"
                    : "bg-surface"
                }`}
              >
                <div className="whitespace-pre-wrap text-sm leading-relaxed">
                  {msg.content}
                </div>

                <p className="mt-3 text-xs opacity-60">
                  {msg.timestamp.toLocaleTimeString([], {
                    hour: "2-digit",
                    minute: "2-digit",
                  })}
                </p>
              </div>
            </div>
          ))}

          {isTyping && (
            <div className="flex gap-4">
              <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-accent text-[#111315]">
                <Bot size={16} className="text-[#111315]" />
              </div>

              <div className="max-w-[70%] rounded-2xl rounded-tl-none bg-surface px-5 py-4">
                <div className="flex items-center gap-2">
                  <Clock3 size={16} className="text-muted" />
                  <span className="text-sm text-muted animate-pulse">
                    {isTyping ? "Thinking..." : ""}
                  </span>
                </div>
              </div>
            </div>
          )}

          {messages.length > 0 && messages[messages.length - 1].role === "assistant" && (
            <div className="flex items-center justify-between border-t border-border pt-4">
              <p className="text-xs text-muted">End of conversation</p>
              
              {/* Clear conversation button could go here */}
            </div>
          )}
        </div>
      </div>

      {messages.length === 0 && (
        <div className="absolute inset-0 flex flex-col items-center justify-center text-center px-6">
          <div className="mb-4 rounded-full bg-[#292E32]/50 p-4">
            <Bot size={48} className="text-muted" />
          </div>
          <h2 className="text-lg font-medium">Welcome to Tempo AI Coach</h2>
          <p className="mt-2 text-sm text-muted max-w-md">
            Ask me anything about your triathlon training, from workout plans to recovery tips.
          </p>

          <div className="mt-6 w-full max-w-xl">
            <form onSubmit={handleSendMessageWithFallback} className="relative">
              <input
                type="text"
                value={inputValue}
                onChange={(e) => setInputValue(e.target.value)}
                placeholder="Ask about your training..."
                className="w-full rounded-xl border border-border bg-[#202427] px-4 py-3 pr-12 text-sm placeholder:text-muted focus:border-accent/50 focus:outline-none focus:ring-2 focus:ring-accent/20"
              />
              <button
                type="submit"
                disabled={!inputValue.trim()}
                className="absolute right-2 top-2 rounded-lg p-2 text-muted transition hover:text-white disabled:opacity-40"
              >
                <Send size={18} />
              </button>
            </form>
          </div>

          <p className="mt-4 text-xs text-muted">Try one of these:</p>
          
          <div className="mt-2 grid w-full max-w-xl grid-cols-1 gap-2 sm:grid-cols-2">
            {suggestedPrompts.map((prompt, idx) => (
              <button
                key={idx}
                onClick={() => setInputValue(prompt)}
                className="rounded-lg border border-border bg-[#202427] px-3 py-2 text-xs text-muted transition hover:border-accent/50 hover:bg-[#292E32] hover:text-white"
              >
                {prompt}
              </button>
            ))}
          </div>
        </div>
      )}

      {/* Hidden form for when messages exist */}
      {messages.length > 0 && (
        <form onSubmit={handleSendMessageWithFallback} className="border-t border-border bg-[#151719] px-6 py-4">
          <div className="flex items-center gap-3">
            <input
              type="text"
              value={inputValue}
              onChange={(e) => setInputValue(e.target.value)}
              placeholder="Ask about your training..."
              disabled={isTyping}
              className="flex-1 rounded-xl border border-border bg-[#202427] px-4 py-3 text-sm placeholder:text-muted focus:border-accent/50 focus:outline-none focus:ring-2 focus:ring-accent/20"
            />
            <button
              type="submit"
              disabled={isTyping || !inputValue.trim()}
              className="flex items-center gap-2 rounded-xl bg-accent px-4 py-3 text-sm font-medium transition hover:bg-[#b8f559]/90 disabled:opacity-60"
            >
              <Send size={16} />
              Send
            </button>
          </div>
        </form>
      )}
    </div>
  );
}

export default ChatInterface;

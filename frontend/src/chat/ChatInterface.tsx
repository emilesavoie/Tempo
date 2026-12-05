import { useState, useEffect, useRef } from "react";
import { Send, Sparkles, User, Bot, Clock3 } from "lucide-react";

// -----------------------------------------------------------------------------
// Chat Message Types
// -----------------------------------------------------------------------------

interface ChatMessage {
  id: string;
  role: "user" | "assistant";
  content: string;
  timestamp: Date;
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

function ChatInterface({ active = true }: { active?: boolean }) {
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [inputValue, setInputValue] = useState("");
  const [isTyping, setIsTyping] = useState(false);
  const messagesEndRef = useRef<HTMLDivElement>(null);

  // Auto-scroll to the newest message, including when the tab is reopened.
  useEffect(() => {
    if (!active) return;
    messagesEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [messages, isTyping, active]);

  const appendMessage = (role: ChatMessage["role"], content: string) => {
    setMessages((prev) => [
      ...prev,
      {
        id: `${Date.now()}-${role}`,
        role,
        content,
        timestamp: new Date(),
      },
    ]);
  };

  // Send the question to the backend, which talks to Gemini when configured.
  const sendMessage = async (raw: string) => {
    const text = raw.trim();
    if (!text || isTyping) return;

    appendMessage("user", text);
    setInputValue("");
    setIsTyping(true);

    try {
      const response = await fetch("/api/chat/stream", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ query: text }),
      });

      const reply = await response.text();

      if (!response.ok) {
        throw new Error(reply || `Request failed with status ${response.status}`);
      }

      appendMessage("assistant", reply);
    } catch (err) {
      appendMessage(
        "assistant",
        err instanceof Error
          ? `I couldn't reach the AI Coach: ${err.message}`
          : "I couldn't reach the AI Coach. Check that the backend is running.",
      );
    } finally {
      setIsTyping(false);
    }
  };

  const handleSubmit = (event: React.FormEvent) => {
    event.preventDefault();
    void sendMessage(inputValue);
  };

  return (
    <div className={`h-full flex-col bg-[#151719] ${active ? "flex" : "hidden"}`}>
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
                    Thinking...
                  </span>
                </div>
              </div>
            </div>
          )}

          <div ref={messagesEndRef} />
        </div>
      </div>

      {messages.length === 0 && (
        <div className="border-t border-border px-6 py-6">
          <div className="mx-auto flex w-full max-w-xl flex-col items-center text-center">
            <div className="mb-4 rounded-full bg-[#292E32]/50 p-4">
              <Bot size={40} className="text-muted" />
            </div>
            <h2 className="text-lg font-medium">Welcome to Tempo AI Coach</h2>
            <p className="mt-2 max-w-md text-sm text-muted">
              Ask me anything about your triathlon training, from workout plans
              to recovery tips.
            </p>

            <form onSubmit={handleSubmit} className="relative mt-6 w-full">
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

            <p className="mt-4 text-xs text-muted">Try one of these:</p>

            <div className="mt-2 grid w-full grid-cols-1 gap-2 sm:grid-cols-2">
              {suggestedPrompts.map((prompt, idx) => (
                <button
                  key={idx}
                  type="button"
                  onClick={() => void sendMessage(prompt)}
                  className="rounded-lg border border-border bg-[#202427] px-3 py-2 text-xs text-muted transition hover:border-accent/50 hover:bg-[#292E32] hover:text-white"
                >
                  {prompt}
                </button>
              ))}
            </div>
          </div>
        </div>
      )}

      {messages.length > 0 && (
        <form
          onSubmit={handleSubmit}
          className="border-t border-border bg-[#151719] px-6 py-4"
        >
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

import { useState, useEffect, useRef } from "react";
import { Send, Sparkles, User, Bot, Clock3 } from "lucide-react";

// -----------------------------------------------------------------------------
// Chat Message Types
// -----------------------------------------------------------------------------

interface WorkoutProposal {
  date: string;
  type: string;
  name: string;
  duration_min: number | null;
  description: string;
}

interface ChatMessage {
  id: string;
  role: "user" | "assistant";
  content: string;
  timestamp: Date;
  /** Set when the coach designed a session the athlete can add to the calendar. */
  proposal?: WorkoutProposal;
  proposalState?: "saved" | "dismissed";
}

type ChatResponse = {
  reply: string;
  proposal?: WorkoutProposal;
};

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
// Proposed workout card
// -----------------------------------------------------------------------------

function formatProposalDate(date: string): string {
  const [year, month, day] = date.split("-").map(Number);
  if (!year || !month || !day) return date;

  return new Date(year, month - 1, day).toLocaleDateString(undefined, {
    weekday: "long",
    month: "short",
    day: "numeric",
  });
}

function ProposalCard({
  proposal,
  state,
  saving,
  onConfirm,
  onDismiss,
}: {
  proposal: WorkoutProposal;
  state?: "saved" | "dismissed";
  saving: boolean;
  onConfirm: () => void;
  onDismiss: () => void;
}) {
  return (
    <div className="mt-3 rounded-xl border border-border bg-[#141416] p-4 text-left">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className="text-sm font-medium">{proposal.name}</p>
        <span className="rounded-md bg-[#26262A] px-2 py-1 text-[11px] uppercase tracking-wide text-muted">
          {proposal.type}
        </span>
      </div>

      <p className="mt-1 text-xs text-muted">
        {formatProposalDate(proposal.date)}
        {proposal.duration_min ? ` · ${proposal.duration_min} min` : ""}
      </p>

      <pre className="mt-3 max-h-40 overflow-y-auto whitespace-pre-wrap rounded-lg bg-[#0A0A0B] p-3 text-xs leading-relaxed text-[#A1A1A6]">
        {proposal.description}
      </pre>

      {state === "saved" ? (
        <p className="mt-3 text-xs text-accent">
          Added to your intervals.icu calendar.
        </p>
      ) : state === "dismissed" ? (
        <p className="mt-3 text-xs text-muted">Discarded.</p>
      ) : (
        <div className="mt-3 flex items-center gap-2">
          <button
            type="button"
            onClick={onConfirm}
            disabled={saving}
            className="rounded-lg bg-accent px-3 py-2 text-xs font-semibold text-[#0A0A0B] transition hover:bg-white/90 disabled:opacity-60"
          >
            {saving ? "Adding..." : "Add to intervals.icu"}
          </button>
          <button
            type="button"
            onClick={onDismiss}
            disabled={saving}
            className="rounded-lg border border-border px-3 py-2 text-xs text-muted transition hover:bg-[#26262A] disabled:opacity-60"
          >
            Discard
          </button>
        </div>
      )}
    </div>
  );
}

// -----------------------------------------------------------------------------
// Chat Interface Component
// -----------------------------------------------------------------------------

function ChatInterface({ active = true }: { active?: boolean }) {
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [inputValue, setInputValue] = useState("");
  const [isTyping, setIsTyping] = useState(false);
  const [savingProposal, setSavingProposal] = useState<string | null>(null);
  const messagesEndRef = useRef<HTMLDivElement>(null);

  // Auto-scroll to the newest message, including when the tab is reopened.
  useEffect(() => {
    if (!active) return;
    messagesEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [messages, isTyping, active]);

  const appendMessage = (
    role: ChatMessage["role"],
    content: string,
    proposal?: WorkoutProposal,
  ) => {
    setMessages((prev) => [
      ...prev,
      {
        id: `${Date.now()}-${role}-${prev.length}`,
        role,
        content,
        timestamp: new Date(),
        proposal,
      },
    ]);
  };

  const updateMessage = (id: string, patch: Partial<ChatMessage>) => {
    setMessages((prev) =>
      prev.map((message) =>
        message.id === id ? { ...message, ...patch } : message,
      ),
    );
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

      if (!response.ok) {
        const detail = await response.text();
        throw new Error(detail || `Request failed with status ${response.status}`);
      }

      const body: ChatResponse = await response.json();
      appendMessage("assistant", body.reply, body.proposal);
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

  // Nothing reaches intervals.icu until the athlete clicks the card's button.
  const confirmWorkout = async (
    message: ChatMessage,
    proposal: WorkoutProposal,
  ) => {
    setSavingProposal(message.id);

    try {
      const response = await fetch("/api/workouts", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(proposal),
      });

      if (!response.ok) {
        const detail = await response.text();
        throw new Error(detail || `Request failed with status ${response.status}`);
      }

      updateMessage(message.id, { proposalState: "saved" });
      appendMessage(
        "assistant",
        `Added "${proposal.name}" to your intervals.icu calendar for ${formatProposalDate(
          proposal.date,
        )}.`,
      );
    } catch (err) {
      appendMessage(
        "assistant",
        err instanceof Error
          ? `I couldn't add that workout: ${err.message}`
          : "I couldn't add that workout to intervals.icu.",
      );
    } finally {
      setSavingProposal(null);
    }
  };

  const handleSubmit = (event: React.FormEvent) => {
    event.preventDefault();
    void sendMessage(inputValue);
  };

  return (
    <div className={`h-full flex-col bg-[#0A0A0B] ${active ? "flex" : "hidden"}`}>
      <header className="border-b border-border px-6 py-4">
        <div className="flex items-center gap-3">
          <div className="flex h-9 w-9 items-center justify-center rounded-xl bg-accent text-[#0A0A0B]">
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
                    ? "bg-[#26262A]"
                    : "bg-accent text-[#0A0A0B]"
                }`}
              >
                {msg.role === "user" ? (
                  <User size={16} className="text-muted" />
                ) : (
                  <Bot size={16} className="text-[#0A0A0B]" />
                )}
              </div>

              <div
                className={`max-w-[70%] rounded-2xl px-5 py-4 ${
                  msg.role === "user"
                    ? "bg-accent text-[#0A0A0B]"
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

                {msg.proposal && (
                  <ProposalCard
                    proposal={msg.proposal}
                    state={msg.proposalState}
                    saving={savingProposal === msg.id}
                    onConfirm={() => {
                      if (msg.proposal) void confirmWorkout(msg, msg.proposal);
                    }}
                    onDismiss={() =>
                      updateMessage(msg.id, { proposalState: "dismissed" })
                    }
                  />
                )}
              </div>
            </div>
          ))}

          {isTyping && (
            <div className="flex gap-4">
              <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-accent text-[#0A0A0B]">
                <Bot size={16} className="text-[#0A0A0B]" />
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
            <div className="mb-4 rounded-full bg-[#26262A]/50 p-4">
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
                className="w-full rounded-xl border border-border bg-[#141416] px-4 py-3 pr-12 text-sm placeholder:text-muted focus:border-accent/50 focus:outline-none focus:ring-2 focus:ring-accent/20"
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
                  className="rounded-lg border border-border bg-[#141416] px-3 py-2 text-xs text-muted transition hover:border-accent/50 hover:bg-[#26262A] hover:text-white"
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
          className="border-t border-border bg-[#0A0A0B] px-6 py-4"
        >
          <div className="flex items-center gap-3">
            <input
              type="text"
              value={inputValue}
              onChange={(e) => setInputValue(e.target.value)}
              placeholder="Ask about your training..."
              disabled={isTyping}
              className="flex-1 rounded-xl border border-border bg-[#141416] px-4 py-3 text-sm placeholder:text-muted focus:border-accent/50 focus:outline-none focus:ring-2 focus:ring-accent/20"
            />
            <button
              type="submit"
              disabled={isTyping || !inputValue.trim()}
              className="flex items-center gap-2 rounded-xl bg-accent px-4 py-3 text-sm font-medium transition hover:bg-white/90 disabled:opacity-60"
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

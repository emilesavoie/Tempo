import { useState, useEffect, useRef, useCallback } from "react";
import {
  Send,
  Sparkles,
  User,
  Bot,
  Clock3,
  Plus,
  MessageSquare,
  Trash2,
  BookOpen,
  Gauge,
  RefreshCw,
  X,
} from "lucide-react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import remarkBreaks from "remark-breaks";

// The coach answers in markdown, so its bubbles are rendered rather than shown
// as raw text. Links open in a new tab so reading one does not close the app.
const markdownComponents: Components = {
  a: (props) => <a {...props} target="_blank" rel="noreferrer" />,
};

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
  /** Set on a failure that only needs another attempt, e.g. Gemini was busy. */
  retryable?: boolean;
  /** The question to send again when the athlete clicks Retry. */
  retryQuery?: string;
}

/** A conversation as stored by the backend. */
interface StoredMessage {
  role: "user" | "assistant";
  content: string;
  at: string;
  proposal?: WorkoutProposal;
}

interface ConversationSummary {
  id: string;
  title: string;
  updated_at: string;
  message_count: number;
}

interface Conversation {
  id: string;
  title: string;
  created_at: string;
  updated_at: string;
  messages: StoredMessage[];
}

type ChatResponse = {
  reply: string;
  /** True when the backend failed temporarily and asking again may work. */
  retryable?: boolean;
  proposal?: WorkoutProposal;
  conversation_id?: string;
  title?: string;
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

function formatWhen(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return "";

  return date.toLocaleString(undefined, {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

/** Gemini usage as measured by the backend, plus the limit Google reports. */
type QuotaStatus = {
  configured: boolean;
  model: string;
  requests_last_minute: number;
  requests_last_24h: number;
  minute_limit: number | null;
  day_limit: number | null;
  limit_scope: "minute" | "day" | null;
  limited_until: string | null;
  last_used_at: string | null;
};

/** Re-renders once a second while a reset time is in the future. */
function useCountdown(until: string | null): string {
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    if (!until) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [until]);

  if (!until) return "";
  const seconds = Math.max(0, Math.round((new Date(until).getTime() - now) / 1000));
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);

  if (hours > 0) return `${hours}h ${String(minutes).padStart(2, "0")}m`;
  if (minutes > 0) return `${minutes}m ${String(seconds % 60).padStart(2, "0")}s`;
  return `${seconds}s`;
}

function QuotaMeter({ used, limit }: { used: number; limit: number | null }) {
  if (!limit) return null;

  const percent = Math.min(100, Math.round((used / limit) * 100));
  const tone =
    percent >= 90 ? "bg-red-400" : percent >= 70 ? "bg-amber-400" : "bg-accent";

  return (
    <span className="block h-1.5 w-20 overflow-hidden rounded-full bg-[#26262A]">
      <span className={`block h-full ${tone}`} style={{ width: `${percent}%` }} />
    </span>
  );
}

/** The chat header's Gemini quota readout. The counts are Tempo's own; Google's
 * limit and reset time appear once a 429 reports them. */
function QuotaBadge({ quota }: { quota: QuotaStatus }) {
  const countdown = useCountdown(quota.limited_until);
  if (!quota.configured) return null;

  const detail = [
    quota.model,
    `${quota.requests_last_minute} request(s) in the last minute`,
    `${quota.requests_last_24h} in the last 24 hours`,
    quota.minute_limit ? `Google reports ${quota.minute_limit} requests/minute` : "",
    quota.day_limit ? `${quota.day_limit} requests/day` : "",
    quota.last_used_at ? `Last request ${formatWhen(quota.last_used_at)}` : "No requests yet",
  ]
    .filter(Boolean)
    .join(" · ");

  if (quota.limited_until) {
    return (
      <div
        className="flex items-center gap-2 rounded-lg border border-amber-400/40 bg-amber-400/10 px-3 py-2"
        title={detail}
      >
        <Gauge size={15} className="shrink-0 text-amber-400" />
        <span className="text-[11px] leading-tight text-amber-200">
          Gemini limit reached
          {quota.limit_scope === "day" ? " for today" : ""}
          <br />
          <span className="text-amber-300/80">
            resets in {countdown || "a moment"}
          </span>
        </span>
      </div>
    );
  }

  return (
    <div className="flex flex-col items-end gap-1.5" title={detail}>
      <div className="flex items-center gap-1.5 text-[11px] text-muted">
        <Gauge size={13} />
        <span className="tabular-nums">
          {quota.requests_last_minute}
          {quota.minute_limit ? `/${quota.minute_limit}` : ""} req/min
        </span>
        <span className="text-[#3A3A3F]">·</span>
        <span className="tabular-nums">
          {quota.requests_last_24h}
          {quota.day_limit ? `/${quota.day_limit}` : ""} in 24h
        </span>
      </div>

      {(quota.minute_limit || quota.day_limit) && (
        <div className="flex items-center gap-2">
          <QuotaMeter used={quota.requests_last_minute} limit={quota.minute_limit} />
          <QuotaMeter used={quota.requests_last_24h} limit={quota.day_limit} />
        </div>
      )}
    </div>
  );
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

function ChatInterface({
  active = true,
  prompt = null,
  onPromptHandled,
}: {
  active?: boolean;
  /** A question prepared elsewhere, e.g. by the calendar's shortcut buttons. */
  prompt?: { id: number; text: string } | null;
  onPromptHandled?: () => void;
}) {
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [inputValue, setInputValue] = useState("");
  const [isTyping, setIsTyping] = useState(false);
  const [savingProposal, setSavingProposal] = useState<string | null>(null);
  const [conversationId, setConversationId] = useState<string | null>(null);
  const [conversations, setConversations] = useState<ConversationSummary[]>([]);
  const [loadingConversation, setLoadingConversation] = useState(false);
  const [memoryOpen, setMemoryOpen] = useState(false);
  const [memoryDraft, setMemoryDraft] = useState("");
  const [memorySaving, setMemorySaving] = useState(false);
  const [memoryError, setMemoryError] = useState<string | null>(null);
  const [quota, setQuota] = useState<QuotaStatus | null>(null);
  const messagesEndRef = useRef<HTMLDivElement>(null);
  // Prompt ids already sent, so re-renders never send one twice.
  const handledPrompt = useRef<number | null>(null);

  // Auto-scroll to the newest message, including when the tab is reopened.
  useEffect(() => {
    if (!active) return;
    messagesEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [messages, isTyping, active]);

  // The header's quota readout. Chatting still works when it is unavailable.
  const refreshQuota = useCallback(async () => {
    try {
      const response = await fetch("/api/ai/quota");
      if (!response.ok) return;
      setQuota(await response.json());
    } catch {
      // Leave the last reading on screen.
    }
  }, []);

  const refreshConversations = useCallback(async () => {
    try {
      const response = await fetch("/api/chat/conversations");
      if (!response.ok) return;
      setConversations(await response.json());
    } catch {
      // The list is a convenience; chatting still works without it.
    }
  }, []);

  // Load the saved conversations on mount, and again when the chat becomes
  // visible: the Sunday review may have been written while it was hidden.
  useEffect(() => {
    if (!active) return;
    let cancelled = false;

    fetch("/api/chat/conversations")
      .then((response) => (response.ok ? response.json() : []))
      .then((list: ConversationSummary[]) => {
        if (!cancelled) setConversations(list);
      })
      .catch(() => {
        // The list is optional; chatting still works without it.
      });

    return () => {
      cancelled = true;
    };
  }, [active]);

  // Poll the quota while the chat is visible, so the counters and the reset
  // countdown stay current even when nothing is being sent.
  useEffect(() => {
    if (!active) return;
    const initial = window.setTimeout(() => void refreshQuota(), 0);
    const timer = window.setInterval(() => void refreshQuota(), 15_000);
    return () => {
      window.clearTimeout(initial);
      window.clearInterval(timer);
    };
  }, [active, refreshQuota]);

  const appendMessage = (
    role: ChatMessage["role"],
    content: string,
    proposal?: WorkoutProposal,
    retryable = false,
    retryQuery?: string,
  ) => {
    setMessages((prev) => [
      ...prev,
      {
        id: `${Date.now()}-${role}-${prev.length}`,
        role,
        content,
        timestamp: new Date(),
        proposal,
        retryable,
        retryQuery,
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

  // Reopen a stored conversation.
  const loadConversation = async (id: string) => {
    if (isTyping) return;
    setLoadingConversation(true);

    try {
      const response = await fetch(`/api/chat/conversations/${id}`);
      if (!response.ok) throw new Error(`Request failed with status ${response.status}`);

      const body: Conversation = await response.json();
      setConversationId(body.id);
      setMessages(
        body.messages.map((message, index) => ({
          id: `${body.id}-${index}`,
          role: message.role,
          content: message.content,
          timestamp: new Date(message.at),
          proposal: message.proposal,
        })),
      );
    } catch {
      // Leave the current view alone if the conversation cannot be loaded.
    } finally {
      setLoadingConversation(false);
    }
  };

  const startNewChat = () => {
    if (isTyping) return;
    setConversationId(null);
    setMessages([]);
    setInputValue("");
  };

  const deleteConversation = async (id: string) => {
    if (isTyping) return;
    if (!window.confirm("Delete this conversation?")) return;

    try {
      await fetch(`/api/chat/conversations/${id}`, { method: "DELETE" });
      if (conversationId === id) startNewChat();
      await refreshConversations();
    } catch {
      // Nothing to do: the list will show the conversation again on refresh.
    }
  };

  // Ask the backend for a reply. `replaceId` swaps a failed reply in place, so
  // a retry does not leave the question or the error on screen twice.
  const requestReply = async (
    text: string,
    conversation: string | null,
    replaceId?: string,
  ) => {
    setIsTyping(true);

    try {
      const response = await fetch("/api/chat/stream", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ query: text, conversation_id: conversation }),
      });

      if (!response.ok) {
        const detail = await response.text();
        throw new Error(detail || `Request failed with status ${response.status}`);
      }

      const body: ChatResponse = await response.json();

      if (replaceId) {
        updateMessage(replaceId, {
          content: body.reply,
          proposal: body.proposal,
          retryable: body.retryable ?? false,
        });
      } else {
        appendMessage(
          "assistant",
          body.reply,
          body.proposal,
          body.retryable ?? false,
          text,
        );
      }

      if (body.conversation_id) setConversationId(body.conversation_id);
      void refreshConversations();
    } catch (err) {
      const content =
        err instanceof Error
          ? `I couldn't reach the AI Coach: ${err.message}`
          : "I couldn't reach the AI Coach. Check that the backend is running.";

      if (replaceId) {
        updateMessage(replaceId, { content, retryable: true });
      } else {
        appendMessage("assistant", content, undefined, true, text);
      }
    } finally {
      setIsTyping(false);
      void refreshQuota();
    }
  };

  // Send the question to the backend, which keeps the conversation on disk and
  // talks to Gemini when configured. `fresh` starts a new conversation instead
  // of continuing the open one; the calendar shortcuts use it so each analysis
  // gets its own chat.
  const sendMessage = async (raw: string, { fresh = false } = {}) => {
    const text = raw.trim();
    if (!text || isTyping) return;

    // The old id has to be dropped before the request is built; the state
    // update would come too late to affect this send.
    const conversation = fresh ? null : conversationId;
    if (fresh) {
      setConversationId(null);
      setMessages([]);
    }

    appendMessage("user", text);
    setInputValue("");
    await requestReply(text, conversation);
  };

  // A temporary failure keeps the question on screen; ask it again.
  const retryMessage = (message: ChatMessage) => {
    if (isTyping || !message.retryQuery) return;
    void requestReply(message.retryQuery, conversationId, message.id);
  };

  // A question handed over by the calendar's "Analyze" or "How to execute"
  // buttons. It waits for the current reply to finish before sending.
  useEffect(() => {
    if (!prompt || handledPrompt.current === prompt.id || isTyping) return;

    handledPrompt.current = prompt.id;
    onPromptHandled?.();
    void sendMessage(prompt.text, { fresh: true });
  });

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

  // The coach's long-term memory is a plain notes file; show and edit it.
  const openMemory = async () => {
    setMemoryOpen(true);
    setMemoryError(null);

    try {
      const response = await fetch("/api/memory");
      if (!response.ok) throw new Error("load failed");
      const body: { text: string } = await response.json();
      setMemoryDraft(body.text ?? "");
    } catch {
      setMemoryError("Could not load the coach memory.");
    }
  };

  const saveMemory = async () => {
    setMemorySaving(true);
    setMemoryError(null);

    try {
      const response = await fetch("/api/memory", {
        method: "PUT",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ text: memoryDraft }),
      });

      if (!response.ok) {
        const detail = await response.text();
        throw new Error(detail || `Request failed with status ${response.status}`);
      }

      setMemoryOpen(false);
    } catch (err) {
      setMemoryError(
        err instanceof Error ? err.message : "Could not save the coach memory.",
      );
    } finally {
      setMemorySaving(false);
    }
  };

  const handleSubmit = (event: React.FormEvent) => {
    event.preventDefault();
    void sendMessage(inputValue);
  };

  const currentTitle =
    conversations.find((conversation) => conversation.id === conversationId)
      ?.title ?? "New conversation";

  return (
    <div className={`h-full bg-[#0A0A0B] ${active ? "flex" : "hidden"}`}>
      {/* Saved conversations */}
      <aside className="flex w-52 shrink-0 flex-col border-r border-border bg-[#0A0A0B] md:w-60">
        <div className="border-b border-border p-3">
          <button
            type="button"
            onClick={startNewChat}
            disabled={isTyping}
            className="flex w-full items-center justify-center gap-2 rounded-lg border border-border bg-[#141416] px-3 py-2 text-xs font-medium transition hover:border-accent/50 hover:bg-[#26262A] disabled:opacity-50"
          >
            <Plus size={14} />
            New chat
          </button>
        </div>

        <div className="flex-1 overflow-y-auto px-2 py-3">
          <p className="px-2 pb-2 text-[10px] font-semibold tracking-[0.18em] text-muted">
            CONVERSATIONS
          </p>

          {conversations.length === 0 ? (
            <p className="px-2 text-xs leading-relaxed text-muted">
              No saved conversations yet.
            </p>
          ) : (
            <ul className="space-y-1">
              {conversations.map((conversation) => (
                <li key={conversation.id} className="group relative">
                  <button
                    type="button"
                    onClick={() => void loadConversation(conversation.id)}
                    className={`w-full rounded-lg px-2 py-2 pr-8 text-left transition ${
                      conversation.id === conversationId
                        ? "bg-[#26262A] text-accent"
                        : "text-[#A1A1A6] hover:bg-[#141416] hover:text-white"
                    }`}
                  >
                    <span className="flex items-start gap-1.5">
                      <MessageSquare size={12} className="mt-0.5 shrink-0" />
                      <span className="min-w-0">
                        <span className="block truncate text-xs">
                          {conversation.title}
                        </span>
                        <span className="mt-0.5 block text-[10px] text-muted">
                          {formatWhen(conversation.updated_at)}
                        </span>
                      </span>
                    </span>
                  </button>

                  <button
                    type="button"
                    onClick={() => void deleteConversation(conversation.id)}
                    title="Delete conversation"
                    className="absolute right-1 top-2 rounded p-1 text-muted opacity-0 transition hover:text-white group-hover:opacity-100 focus:opacity-100"
                  >
                    <Trash2 size={12} />
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>

        <div className="border-t border-border p-3">
          <button
            type="button"
            onClick={() => void openMemory()}
            className="flex w-full items-center gap-2 rounded-lg px-2 py-2 text-xs text-muted transition hover:bg-[#141416] hover:text-white"
          >
            <BookOpen size={14} />
            Coach memory
          </button>
        </div>
      </aside>

      <div className="flex min-w-0 flex-1 flex-col">
        <header className="flex flex-wrap items-center justify-between gap-3 border-b border-border px-6 py-4">
          <div className="flex min-w-0 items-center gap-3">
            <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-accent text-[#0A0A0B]">
              <Sparkles size={20} strokeWidth={2.5} />
            </div>
            <div className="min-w-0">
              <h1 className="text-xl font-semibold tracking-tight">
                Tempo AI Coach
              </h1>
              <p className="truncate text-xs text-muted">{currentTitle}</p>
            </div>
          </div>

          {quota && <QuotaBadge quota={quota} />}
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
                  {msg.role === "assistant" ? (
                    <div className="space-y-2 text-sm leading-relaxed [&_a]:underline [&_a]:underline-offset-2 [&_blockquote]:border-l-2 [&_blockquote]:border-border [&_blockquote]:pl-3 [&_blockquote]:text-muted [&_code]:rounded [&_code]:bg-[#0A0A0B] [&_code]:px-1 [&_code]:py-0.5 [&_code]:text-[13px] [&_em]:italic [&_h1]:text-base [&_h1]:font-semibold [&_h2]:text-sm [&_h2]:font-semibold [&_h3]:text-sm [&_h3]:font-semibold [&_hr]:border-border [&_li]:my-0.5 [&_ol]:list-decimal [&_ol]:pl-5 [&_pre]:overflow-x-auto [&_pre]:rounded-lg [&_pre]:bg-[#0A0A0B] [&_pre]:p-3 [&_pre_code]:bg-transparent [&_pre_code]:p-0 [&_strong]:font-semibold [&_table]:w-full [&_td]:py-1 [&_td]:pr-3 [&_th]:py-1 [&_th]:pr-3 [&_th]:text-left [&_ul]:list-disc [&_ul]:pl-5">
                      <ReactMarkdown
                        remarkPlugins={[remarkGfm, remarkBreaks]}
                        components={markdownComponents}
                      >
                        {msg.content}
                      </ReactMarkdown>
                    </div>
                  ) : (
                    <div className="whitespace-pre-wrap text-sm leading-relaxed">
                      {msg.content}
                    </div>
                  )}

                  <p className="mt-3 text-xs opacity-60">
                    {msg.timestamp.toLocaleTimeString([], {
                      hour: "2-digit",
                      minute: "2-digit",
                    })}
                  </p>

                  {msg.retryable && msg.retryQuery && (
                    <button
                      type="button"
                      onClick={() => retryMessage(msg)}
                      disabled={isTyping}
                      className="mt-3 flex items-center gap-1.5 rounded-lg border border-border px-3 py-1.5 text-xs text-[#C7C7CC] transition hover:border-accent/50 hover:text-white disabled:opacity-50"
                    >
                      <RefreshCw
                        size={13}
                        className={isTyping ? "animate-spin" : ""}
                      />
                      Retry
                    </button>
                  )}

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

            {loadingConversation && (
              <div className="flex items-center gap-2 px-1 text-xs text-muted">
                <Clock3 size={14} className="animate-pulse" />
                Loading conversation...
              </div>
            )}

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

      {/* Coach memory editor */}
      {memoryOpen && (
        <div className="fixed inset-0 z-40 flex items-center justify-center bg-black/60 p-4">
          <div className="w-full max-w-lg rounded-xl border border-border bg-[#131315] p-5">
            <div className="flex items-start justify-between gap-4">
              <div>
                <h2 className="font-semibold">Coach memory</h2>
                <p className="mt-1 text-xs text-muted">
                  Facts the coach keeps across conversations. Edit or remove
                  anything that is wrong.
                </p>
              </div>
              <button
                type="button"
                onClick={() => setMemoryOpen(false)}
                className="text-muted transition hover:text-white"
              >
                <X size={16} />
              </button>
            </div>

            <textarea
              value={memoryDraft}
              onChange={(e) => setMemoryDraft(e.target.value)}
              rows={12}
              spellCheck={false}
              placeholder="No notes yet. Ask the coach something and it will save what matters."
              className="mt-4 w-full resize-y rounded-lg border border-border bg-[#0A0A0B] p-3 text-xs leading-relaxed text-[#C7C7CC] placeholder:text-muted focus:border-accent/50 focus:outline-none"
            />

            {memoryError && (
              <p className="mt-2 text-xs text-muted">{memoryError}</p>
            )}

            <div className="mt-4 flex justify-end gap-2">
              <button
                type="button"
                onClick={() => setMemoryOpen(false)}
                className="rounded-lg border border-border px-3 py-2 text-xs text-muted transition hover:bg-[#26262A]"
              >
                Cancel
              </button>
              <button
                type="button"
                onClick={() => void saveMemory()}
                disabled={memorySaving}
                className="rounded-lg bg-accent px-3 py-2 text-xs font-semibold text-[#0A0A0B] transition hover:bg-white/90 disabled:opacity-60"
              >
                {memorySaving ? "Saving..." : "Save memory"}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

export default ChatInterface;

import { useEffect, useState, type ReactNode } from "react";
import {
  Activity,
  Bike,
  CalendarDays,
  Clock3,
  Dumbbell,
  Footprints,
  HeartPulse,
  ListChecks,
  RefreshCw,
  Route,
  Settings,
  Sparkles,
  UserRound,
  ChevronDown,
  Bell,
  Waves,
} from "lucide-react";

import { IconAi } from "@tabler/icons-react";

import "./index.css";
import ChatInterface from "./chat/ChatInterface";
import SettingsPanel from "./settings/SettingsPanel";

// -----------------------------------------------------------------------------
// API types
// -----------------------------------------------------------------------------

/** One coloured block of a session: `seconds` at a zone from 1 to 5. */
type IntensitySlice = {
  seconds: number;
  zone: number;
};

type IntensityProfile = {
  segments: IntensitySlice[];
};

/** A completed session, as intervals.icu returns it. Every field can be
 * missing: Strava hides most of them, and manual entries have no metrics. */
type CalendarActivity = {
  start_date_local: string | null;
  name: string | null;
  type: string | null;
  moving_time: number | null;
  distance: number | null;
  icu_training_load: number | null;
  average_watts: number | null;
  average_heartrate: number | null;
  icu_intensity: number | null;
  source: string | null;
  _note: string | null;
  /** Built from the activity's streams; absent when there is nothing to draw. */
  profile?: IntensityProfile | null;
};

/** A workout planned on the intervals.icu calendar. */
type PlannedWorkout = {
  id: number | null;
  start_date_local: string | null;
  type: string | null;
  name: string | null;
  description: string | null;
  moving_time: number | null;
  /** Built from the structured steps of the workout. */
  profile?: IntensityProfile | null;
};

type CalendarData = {
  as_of: string;
  activities: CalendarActivity[];
  planned: PlannedWorkout[];
};

/** A question the calendar hands to the coach. The id makes each request
 * unique, so clicking the same shortcut twice still sends twice. */
type CoachPrompt = {
  id: number;
  text: string;
};

// -----------------------------------------------------------------------------
// Helpers
// -----------------------------------------------------------------------------

const sportConfig = {
  bike: { label: "Cycling", icon: Bike },
  run: { label: "Running", icon: Footprints },
  swim: { label: "Swimming", icon: Waves },
  other: { label: "Workout", icon: Dumbbell },
} as const;

/** One colour per training zone, easy (blue) to hardest (red). */
const ZONE_COLORS: Record<number, string> = {
  1: "#38BDF8",
  2: "#22C55E",
  3: "#FACC15",
  4: "#FB923C",
  5: "#EF4444",
};

const ZONE_LEGEND = [
  { zone: 1, label: "Z1 Easy" },
  { zone: 2, label: "Z2 Endurance" },
  { zone: 3, label: "Z3 Tempo" },
  { zone: 4, label: "Z4 Threshold" },
  { zone: 5, label: "Z5 VO2" },
];

function sportOf(kind: string | null) {
  const key = (kind ?? "").toLowerCase();

  if (key === "swim" || key === "openwaterswim") return sportConfig.swim;
  if (key.includes("ride") || key === "cycling") return sportConfig.bike;
  if (key.includes("run")) return sportConfig.run;

  return sportConfig.other;
}

/** Shifts a `YYYY-MM-DD` date by whole days without timezone surprises. */
function addDays(date: string, days: number): string {
  const [year, month, day] = date.split("-").map(Number);
  const shifted = new Date(Date.UTC(year, month - 1, day + days));

  return shifted.toISOString().slice(0, 10);
}

/** The date part of an intervals.icu local timestamp. `slice` is deliberate:
 * `new Date()` would shift the session to the previous day west of UTC. */
function dayOf(timestamp: string | null): string | null {
  return timestamp ? timestamp.slice(0, 10) : null;
}

function formatDay(date: string): { weekday: string; day: string; month: string } {
  const [year, month, day] = date.split("-").map(Number);
  const value = new Date(year, month - 1, day);

  return {
    weekday: value.toLocaleDateString("en-CA", { weekday: "short" }),
    day: String(day),
    month: value.toLocaleDateString("en-CA", { month: "short" }),
  };
}

function formatFullDate(date: string): string {
  const [year, month, day] = date.split("-").map(Number);

  return new Date(year, month - 1, day).toLocaleDateString("en-CA", {
    weekday: "long",
    month: "long",
    day: "numeric",
  });
}

function formatDuration(seconds: number | null): string {
  if (!seconds) return "";
  const totalMinutes = Math.round(seconds / 60);

  if (totalMinutes < 60) return `${totalMinutes}m`;

  const hours = Math.floor(totalMinutes / 60);
  const minutes = totalMinutes % 60;

  return minutes === 0 ? `${hours}h` : `${hours}h ${minutes}m`;
}

function formatDistance(metres: number | null): string {
  if (!metres) return "";
  return `${(metres / 1000).toFixed(1)} km`;
}

/** The one-line stats under an activity's name, skipping what is missing. */
function activityMetrics(activity: CalendarActivity): string {
  return [
    formatDuration(activity.moving_time),
    formatDistance(activity.distance),
    activity.icu_training_load ? `load ${Math.round(activity.icu_training_load)}` : "",
    activity.average_watts ? `${Math.round(activity.average_watts)} W` : "",
    activity.average_heartrate ? `${Math.round(activity.average_heartrate)} bpm` : "",
  ]
    .filter(Boolean)
    .join(" · ");
}

function stravaHidden(activity: CalendarActivity): boolean {
  return (
    activity._note !== null ||
    (activity.source ?? "").toLowerCase() === "strava"
  );
}

function analyzePrompt(activity: CalendarActivity): string {
  const sport = sportOf(activity.type).label.toLowerCase();
  const date = dayOf(activity.start_date_local) ?? "an unknown date";
  const metrics = activityMetrics(activity);

  return `Analyze my ${sport} session "${activity.name ?? "Untitled session"}" on ${date}${
    metrics ? ` (${metrics})` : ""
  }. What went well, and what should I change next time?`;
}

function executionPrompt(workout: PlannedWorkout): string {
  const sport = sportOf(workout.type).label.toLowerCase();
  const date = dayOf(workout.start_date_local) ?? "an unknown date";
  const duration = formatDuration(workout.moving_time);
  const steps = workout.description
    ? `\n\nPlanned steps:\n${workout.description.slice(0, 800)}`
    : "";

  return `How should I execute the planned ${sport} workout "${
    workout.name ?? "Untitled session"
  }" on ${date}${duration ? ` (${duration})` : ""}? Cover target effort, pacing and fuelling.${steps}`;
}

type DayGroup = {
  date: string;
  activities: CalendarActivity[];
  planned: PlannedWorkout[];
};

/** One row per day, from a week ago through the week ahead. Days without a
 * session are kept, so the calendar still reads as a calendar. */
function groupByDay(data: CalendarData): DayGroup[] {
  const groups = new Map<string, DayGroup>();
  const first = addDays(data.as_of, -6);
  const last = addDays(data.as_of, 7);

  for (let date = first; date <= last; date = addDays(date, 1)) {
    groups.set(date, { date, activities: [], planned: [] });
  }

  for (const activity of data.activities) {
    const date = dayOf(activity.start_date_local);
    if (date) groups.get(date)?.activities.push(activity);
  }

  for (const workout of data.planned) {
    const date = dayOf(workout.start_date_local);
    if (date) groups.get(date)?.planned.push(workout);
  }

  return [...groups.values()];
}

// -----------------------------------------------------------------------------
// Components
// -----------------------------------------------------------------------------

function Sidebar({
  activeTab,
  setActiveTab,
}: {
  activeTab: string;
  setActiveTab: (id: string) => void;
}) {
  const navigation = [
    { label: "Calendar", icon: CalendarDays, id: "calendar" },
    { label: "AI Coach", icon: IconAi, id: "chat" },
  ];

  return (
    <aside className="fixed inset-y-0 left-0 z-20 hidden w-64 flex-col border-r border-border bg-[#0A0A0B] px-5 py-6 lg:flex">
      <div className="flex items-center gap-3 px-2">
        <div className="flex h-9 w-9 items-center justify-center rounded-xl bg-accent text-[#0A0A0B]">
          <Activity size={21} strokeWidth={2.5} />
        </div>
        <span className="text-2xl font-bold tracking-tight">tempo</span>
      </div>

      <div className="mt-12">
        <p className="mb-4 px-3 text-[10px] font-semibold tracking-[0.18em] text-muted">
          WORKSPACE
        </p>

        <nav className="space-y-1">
          {navigation.map((item) => (
            <button
              key={item.label}
              onClick={() => setActiveTab(item.id)}
              className={`flex w-full items-center gap-3 rounded-lg px-3 py-3 text-sm transition ${
                activeTab === item.id
                  ? "bg-[#26262A] font-medium text-accent"
                  : "text-[#A1A1A6] hover:bg-[#141416] hover:text-white"
              }`}
            >
              <item.icon size={18} />
              {item.label}
            </button>
          ))}
        </nav>
      </div>

      <div className="mt-auto space-y-2">
        <button
          onClick={() => setActiveTab("settings")}
          className={`flex w-full items-center gap-3 rounded-lg px-3 py-3 text-sm transition ${
            activeTab === "settings"
              ? "bg-[#26262A] font-medium text-accent"
              : "text-muted hover:bg-[#141416] hover:text-white"
          }`}
        >
          <Settings size={18} />
          Settings
        </button>

        <div className="flex items-center gap-3 border-t border-border px-2 pt-5">
          <div className="flex h-9 w-9 items-center justify-center rounded-full bg-[#26262A]">
            <UserRound size={18} />
          </div>
          <div className="min-w-0 flex-1">
            <p className="truncate text-sm font-medium">Athlete</p>
            <p className="text-xs text-muted">Personal account</p>
          </div>
          <ChevronDown size={16} className="text-muted" />
        </div>
      </div>
    </aside>
  );
}

/** The intensity of a session over time, as a strip of coloured blocks. */
function IntensityBar({
  profile,
  className = "",
}: {
  profile?: IntensityProfile | null;
  className?: string;
}) {
  const segments = profile?.segments ?? [];
  const total = segments.reduce((sum, segment) => sum + segment.seconds, 0);

  if (!(total > 0)) return null;

  return (
    <div
      className={`flex h-2.5 w-full max-w-md overflow-hidden rounded-full bg-[#26262A] ${className}`}
      role="img"
      aria-label="Training intensity over time"
    >
      {segments.map((segment, index) => {
        const zone = Math.min(Math.max(Math.round(segment.zone), 1), 5);

        return (
          <div
            key={index}
            className="shrink-0"
            style={{
              width: `${(segment.seconds / total) * 100}%`,
              backgroundColor: ZONE_COLORS[zone],
            }}
            title={`Z${zone} · ${formatDuration(segment.seconds)}`}
          />
        );
      })}
    </div>
  );
}

function ZoneLegend() {
  return (
    <div className="flex flex-wrap items-center gap-x-4 gap-y-2 text-[10px] text-muted">
      <span className="font-semibold uppercase tracking-[0.14em]">
        Intensity
      </span>
      {ZONE_LEGEND.map(({ zone, label }) => (
        <span key={zone} className="flex items-center gap-1.5">
          <span
            className="h-2 w-2 rounded-full"
            style={{ backgroundColor: ZONE_COLORS[zone] }}
          />
          {label}
        </span>
      ))}
    </div>
  );
}

function CoachButton({
  onClick,
  icon: Icon,
  children,
}: {
  onClick: () => void;
  icon: typeof Sparkles;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      className="flex shrink-0 items-center gap-1.5 rounded-lg border border-border px-2.5 py-1.5 text-[11px] text-[#C7C7CC] transition hover:border-accent/50 hover:text-white"
    >
      <Icon size={13} />
      {children}
    </button>
  );
}

function ActivityRow({
  activity,
  onAskCoach,
}: {
  activity: CalendarActivity;
  onAskCoach: (prompt: string) => void;
}) {
  const sport = sportOf(activity.type);
  const metrics = activityMetrics(activity);
  const hidden = stravaHidden(activity);

  return (
    <div className="flex flex-wrap items-start justify-between gap-3 rounded-lg border border-border bg-[#0A0A0B] px-4 py-3">
      <div className="flex min-w-0 items-start gap-3">
        <div className="mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-[#26262A] text-[#C7C7CC]">
          <sport.icon size={15} />
        </div>
        <div className="min-w-0">
          <p className="truncate text-sm font-medium">
            {activity.name ?? `${sport.label} session`}
          </p>
          <p className="mt-0.5 text-xs text-muted">
            {metrics || "Completed"}
          </p>
          {hidden && (
            <p className="mt-1 text-[11px] text-muted">
              Strava hides this session's details from the API.
            </p>
          )}
          <IntensityBar profile={activity.profile} className="mt-2" />
        </div>
      </div>

      <CoachButton
        icon={Sparkles}
        onClick={() => onAskCoach(analyzePrompt(activity))}
      >
        Analyze
      </CoachButton>
    </div>
  );
}

function PlannedRow({
  workout,
  onAskCoach,
}: {
  workout: PlannedWorkout;
  onAskCoach: (prompt: string) => void;
}) {
  const sport = sportOf(workout.type);
  const duration = formatDuration(workout.moving_time);

  return (
    <div className="flex flex-wrap items-start justify-between gap-3 rounded-lg border border-dashed border-[#3A3A3F] bg-[#141416] px-4 py-3">
      <div className="flex min-w-0 items-start gap-3">
        <div className="mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-[#26262A] text-muted">
          <sport.icon size={15} />
        </div>
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-2">
            <p className="truncate text-sm font-medium">
              {workout.name ?? `${sport.label} session`}
            </p>
            <span className="rounded bg-[#26262A] px-1.5 py-0.5 text-[9px] font-semibold uppercase tracking-[0.12em] text-muted">
              Planned
            </span>
          </div>
          <p className="mt-0.5 text-xs text-muted">
            {[duration, sport.label].filter(Boolean).join(" · ")}
          </p>
          {workout.profile ? (
            <IntensityBar profile={workout.profile} className="mt-2" />
          ) : (
            workout.description && (
              <p className="mt-1 line-clamp-2 whitespace-pre-wrap text-[11px] leading-relaxed text-muted">
                {workout.description}
              </p>
            )
          )}
        </div>
      </div>

      <CoachButton
        icon={ListChecks}
        onClick={() => onAskCoach(executionPrompt(workout))}
      >
        How to execute
      </CoachButton>
    </div>
  );
}

function DayRow({
  day,
  today,
  onAskCoach,
}: {
  day: DayGroup;
  today: string;
  onAskCoach: (prompt: string) => void;
}) {
  const label = formatDay(day.date);
  const isToday = day.date === today;
  const isEmpty = day.activities.length === 0 && day.planned.length === 0;

  return (
    <div
      className={`flex gap-4 border-b border-border px-5 py-4 last:border-b-0 ${
        isToday ? "bg-[#141416]" : ""
      }`}
    >
      <div className="w-14 shrink-0">
        <p
          className={`text-[10px] font-semibold uppercase tracking-[0.14em] ${
            isToday ? "text-accent" : "text-muted"
          }`}
        >
          {isToday ? "Today" : label.weekday}
        </p>
        <p className="mt-1 text-xl font-semibold tabular-nums">{label.day}</p>
        <p className="text-[10px] text-muted">{label.month}</p>
      </div>

      <div className="min-w-0 flex-1 space-y-2">
        {day.activities.map((activity, index) => (
          <ActivityRow
            key={`activity-${index}`}
            activity={activity}
            onAskCoach={onAskCoach}
          />
        ))}

        {day.planned.map((workout, index) => (
          <PlannedRow
            key={`planned-${index}`}
            workout={workout}
            onAskCoach={onAskCoach}
          />
        ))}

        {isEmpty && <p className="py-2 text-xs text-muted">Rest day.</p>}
      </div>
    </div>
  );
}

function CalendarView({
  data,
  loading,
  error,
  onRefresh,
  onAskCoach,
}: {
  data: CalendarData | null;
  loading: boolean;
  error: string | null;
  onRefresh: () => void;
  onAskCoach: (prompt: string) => void;
}) {
  const days = data ? groupByDay(data) : [];

  return (
    <div className="mx-auto max-w-[1100px] space-y-6 px-6 py-8 lg:px-10">
      <div className="flex flex-wrap items-end justify-between gap-4">
        <div>
          <p className="text-xs font-medium uppercase tracking-[0.15em] text-muted">
            {data ? formatFullDate(data.as_of) : "PERSONAL PERFORMANCE"}
          </p>
          <h1 className="mt-2 text-3xl font-semibold tracking-tight">
            Calendar
          </h1>
          <p className="mt-2 text-sm text-muted">
            The last 7 days of training, and what's planned next.
          </p>
          <div className="mt-4">
            <ZoneLegend />
          </div>
        </div>

        <button
          onClick={onRefresh}
          disabled={loading}
          className="flex items-center gap-2 rounded-lg border border-border bg-surface px-4 py-2.5 text-xs text-muted transition hover:text-white disabled:opacity-40"
        >
          <RefreshCw size={14} className={loading ? "animate-spin" : ""} />
          Refresh
        </button>
      </div>

      {loading && !data ? (
        <div className="flex min-h-72 items-center justify-center gap-3 text-sm text-muted">
          <RefreshCw size={18} className="animate-spin" />
          Loading your calendar...
        </div>
      ) : error && !data ? (
        <div className="rounded-xl border border-border bg-surface p-6">
          <h2 className="font-semibold">Unable to load your calendar</h2>
          <p className="mt-2 text-sm text-muted">{error}</p>
          <button
            onClick={onRefresh}
            className="mt-5 rounded-lg border border-border px-4 py-2 text-sm hover:bg-[#26262A]"
          >
            Try again
          </button>
        </div>
      ) : data ? (
        <>
          {error && (
            <p className="text-xs text-muted">
              Refresh failed. Showing the last successfully loaded data.
            </p>
          )}

          <section className="overflow-hidden rounded-xl border border-border bg-surface">
            {days.map((day) => (
              <DayRow
                key={day.date}
                day={day}
                today={data.as_of}
                onAskCoach={onAskCoach}
              />
            ))}
          </section>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
            <div className="rounded-xl border border-border bg-surface p-4">
              <div className="flex items-center gap-2 text-xs text-muted">
                <Clock3 size={14} />
                Last 7 days
              </div>
              <p className="mt-2 text-lg font-semibold tabular-nums">
                {formatDuration(
                  data.activities.reduce(
                    (sum, activity) => sum + (activity.moving_time ?? 0),
                    0,
                  ),
                ) || "0m"}
              </p>
            </div>

            <div className="rounded-xl border border-border bg-surface p-4">
              <div className="flex items-center gap-2 text-xs text-muted">
                <Route size={14} />
                Distance
              </div>
              <p className="mt-2 text-lg font-semibold tabular-nums">
                {formatDistance(
                  data.activities.reduce(
                    (sum, activity) => sum + (activity.distance ?? 0),
                    0,
                  ),
                ) || "0 km"}
              </p>
            </div>

            <div className="rounded-xl border border-border bg-surface p-4">
              <div className="flex items-center gap-2 text-xs text-muted">
                <HeartPulse size={14} />
                Planned sessions
              </div>
              <p className="mt-2 text-lg font-semibold tabular-nums">
                {data.planned.length}
              </p>
            </div>
          </div>

          <footer className="border-t border-border py-6 text-center text-xs text-muted">
            TEMPO · PERSONAL PERFORMANCE TRACKING
          </footer>
        </>
      ) : null}
    </div>
  );
}

// -----------------------------------------------------------------------------
// Main App
// -----------------------------------------------------------------------------

const TAB_TITLES: Record<string, string> = {
  calendar: "Calendar",
  chat: "AI Coach",
  settings: "Settings",
};

function App() {
  const [activeTab, setActiveTab] = useState<string>("calendar");
  const [data, setData] = useState<CalendarData | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [refreshKey, setRefreshKey] = useState(0);
  // Bumped so each calendar shortcut is a distinct request for the chat.
  const [coachPrompt, setCoachPrompt] = useState<CoachPrompt | null>(null);

  useEffect(() => {
    const controller = new AbortController();

    async function fetchCalendar() {
      setLoading(true);
      setError(null);

      try {
        const response = await fetch("/api/calendar?days=7&ahead=7", {
          signal: controller.signal,
        });

        if (!response.ok) {
          const message = await response.text();
          throw new Error(
            message || `Request failed with status ${response.status}`,
          );
        }

        const result: CalendarData = await response.json();
        setData(result);
      } catch (err) {
        if (err instanceof Error && err.name === "AbortError") return;

        setError(
          err instanceof Error ? err.message : "Unable to load your calendar.",
        );
      } finally {
        if (!controller.signal.aborted) {
          setLoading(false);
        }
      }
    }

    fetchCalendar();

    return () => controller.abort();
  }, [refreshKey]);

  // Hand a prepared question to the coach and switch to its tab.
  const askCoach = (text: string) => {
    setCoachPrompt({ id: Date.now(), text });
    setActiveTab("chat");
  };

  return (
    <div className="min-h-screen bg-background text-[#F5F5F5]">
      <Sidebar activeTab={activeTab} setActiveTab={setActiveTab} />

      <main className="min-h-screen lg:pl-64">
        <header className="flex h-16 items-center justify-between border-b border-border px-6 lg:px-10">
          <span className="text-sm text-muted">
            Personal performance /{" "}
            <span className="text-white">
              {TAB_TITLES[activeTab] ?? "Calendar"}
            </span>
          </span>

          {activeTab !== "chat" && activeTab !== "settings" && (
            <div className="flex items-center gap-4">
              <button className="text-muted transition hover:text-white">
                <Bell size={19} />
              </button>
              <div className="flex h-8 w-8 items-center justify-center rounded-full bg-[#26262A]">
                <UserRound size={16} />
              </div>
            </div>
          )}
        </header>

        {/* The chat stays mounted while another tab is open so the
            conversation and any in-flight reply survive a tab switch. */}
        <ChatInterface
          active={activeTab === "chat"}
          prompt={coachPrompt}
          onPromptHandled={() => setCoachPrompt(null)}
        />

        {activeTab === "chat" ? null : activeTab === "settings" ? (
          <SettingsPanel />
        ) : (
          <CalendarView
            data={data}
            loading={loading}
            error={error}
            onRefresh={() => setRefreshKey((key) => key + 1)}
            onAskCoach={askCoach}
          />
        )}
      </main>
    </div>
  );
}

export default App;

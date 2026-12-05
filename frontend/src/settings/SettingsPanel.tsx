import { useEffect, useState } from "react";
import { Plus, RefreshCw, Save, Trash2 } from "lucide-react";

const WEEKDAYS = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"] as const;
type Day = (typeof WEEKDAYS)[number];

type Race = { name: string; date: string };
type HoursEntry = { from: string; hours: number };
type RhythmEntry = {
  from: string;
  gym_days: Day[];
  swim_sessions: number;
  swim_preferred_days: Day[];
  long_bike_day: Day;
  long_run_day: Day;
  rest_days: Day[];
};
type Safety = { max_weekly_ramp_pct: number };
type TrainingConfig = {
  race: Race;
  hours: HoursEntry[];
  rhythm: RhythmEntry[];
  safety: Safety;
};

const inputClass =
  "w-full rounded-lg border border-border bg-[#202427] px-3 py-2 text-sm text-white focus:border-accent/50 focus:outline-none focus:ring-2 focus:ring-accent/20";

function today(): string {
  return new Date().toISOString().slice(0, 10);
}

function blankConfig(): TrainingConfig {
  return {
    race: { name: "", date: "" },
    hours: [{ from: today(), hours: 6 }],
    rhythm: [],
    safety: { max_weekly_ramp_pct: 30 },
  };
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function text(value: unknown, fallback = ""): string {
  return typeof value === "string" ? value : fallback;
}

function number(value: unknown, fallback = 0): number {
  return typeof value === "number" && Number.isFinite(value) ? value : fallback;
}

function normalizeDays(value: unknown): Day[] {
  if (!Array.isArray(value)) return [];
  const days = value
    .filter((day): day is string => typeof day === "string")
    .map((day) => day.toLowerCase())
    .filter((day): day is Day => (WEEKDAYS as readonly string[]).includes(day));
  return [...new Set(days)];
}

function normalizeConfig(value: unknown): TrainingConfig {
  const raw = isObject(value) ? value : {};
  const race = isObject(raw.race) ? raw.race : {};
  const safety = isObject(raw.safety) ? raw.safety : {};

  const hours = Array.isArray(raw.hours)
    ? raw.hours.filter(isObject).map((entry) => ({
        from: text(entry.from),
        hours: number(entry.hours),
      }))
    : [];

  const rhythm = Array.isArray(raw.rhythm)
    ? raw.rhythm.filter(isObject).map((entry) => ({
        from: text(entry.from),
        gym_days: normalizeDays(entry.gym_days),
        swim_sessions: Math.max(0, Math.round(number(entry.swim_sessions))),
        swim_preferred_days: normalizeDays(entry.swim_preferred_days),
        long_bike_day: normalizeDays([entry.long_bike_day])[0] ?? "sat",
        long_run_day: normalizeDays([entry.long_run_day])[0] ?? "sun",
        rest_days: normalizeDays(entry.rest_days),
      }))
    : [];

  return {
    race: { name: text(race.name), date: text(race.date) },
    hours,
    rhythm,
    safety: { max_weekly_ramp_pct: number(safety.max_weekly_ramp_pct, 30) },
  };
}

function DayPicker({
  label,
  value,
  onChange,
}: {
  label: string;
  value: Day[];
  onChange: (days: Day[]) => void;
}) {
  const toggle = (day: Day) => {
    onChange(
      value.includes(day)
        ? value.filter((selected) => selected !== day)
        : [...value, day],
    );
  };

  return (
    <div>
      <p className="text-xs text-muted">{label}</p>
      <div className="mt-1.5 flex flex-wrap gap-1">
        {WEEKDAYS.map((day) => (
          <button
            key={day}
            type="button"
            onClick={() => toggle(day)}
            className={`rounded-md px-2 py-1 text-[11px] uppercase tracking-wide transition ${
              value.includes(day)
                ? "bg-accent font-semibold text-[#111315]"
                : "border border-border text-muted hover:text-white"
            }`}
          >
            {day}
          </button>
        ))}
      </div>
    </div>
  );
}

function Card({
  title,
  description,
  children,
}: {
  title: string;
  description: string;
  children: React.ReactNode;
}) {
  return (
    <section className="rounded-xl border border-border bg-surface p-5">
      <h2 className="font-semibold">{title}</h2>
      <p className="mt-1 text-sm text-muted">{description}</p>
      <div className="mt-5 space-y-4">{children}</div>
    </section>
  );
}

function SettingsPanel() {
  const [config, setConfig] = useState<TrainingConfig | null>(null);
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;

    async function load() {
      try {
        const response = await fetch("/api/config");
        if (!response.ok) {
          throw new Error((await response.text()) || "Could not load settings.");
        }
        const body: unknown = await response.json();
        if (!cancelled) {
          setConfig(body === null ? blankConfig() : normalizeConfig(body));
        }
      } catch (err) {
        if (!cancelled) {
          setError(
            err instanceof Error ? err.message : "Could not load settings.",
          );
          setConfig(blankConfig());
        }
      } finally {
        if (!cancelled) setLoading(false);
      }
    }

    void load();
    return () => {
      cancelled = true;
    };
  }, []);

  function update(patch: Partial<TrainingConfig>) {
    setConfig((current) => (current ? { ...current, ...patch } : current));
    setSaved(null);
  }

  function updateHours(index: number, patch: Partial<HoursEntry>) {
    if (!config) return;
    update({
      hours: config.hours.map((entry, i) =>
        i === index ? { ...entry, ...patch } : entry,
      ),
    });
  }

  function updateRhythm(index: number, patch: Partial<RhythmEntry>) {
    if (!config) return;
    update({
      rhythm: config.rhythm.map((entry, i) =>
        i === index ? { ...entry, ...patch } : entry,
      ),
    });
  }

  async function save() {
    if (!config) return;
    setSaving(true);
    setError(null);
    setSaved(null);

    try {
      if (!config.race.name.trim()) throw new Error("Give the race a name.");
      if (!config.race.date) throw new Error("Pick a race date.");
      if (config.hours.length === 0) {
        throw new Error("Add at least one weekly-hours entry.");
      }
      for (const entry of config.hours) {
        if (!entry.from) throw new Error("Every hours entry needs a start date.");
        if (!(entry.hours > 0)) {
          throw new Error("Weekly hours must be greater than zero.");
        }
      }
      for (const entry of config.rhythm) {
        if (!entry.from) throw new Error("Every rhythm entry needs a start date.");
      }

      const response = await fetch("/api/config", {
        method: "PUT",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(config),
      });

      if (!response.ok) {
        throw new Error((await response.text()) || "Could not save settings.");
      }

      const savedConfig: unknown = await response.json();
      setConfig(normalizeConfig(savedConfig));
      setSaved("Settings saved to tricoach.toml.");
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not save settings.");
    } finally {
      setSaving(false);
    }
  }

  if (loading) {
    return (
      <div className="flex min-h-72 items-center justify-center gap-3 text-sm text-muted">
        <RefreshCw size={18} className="animate-spin" />
        Loading settings...
      </div>
    );
  }

  if (!config) {
    return (
      <div className="mx-auto max-w-[1100px] px-6 py-8 lg:px-10">
        <div className="rounded-xl border border-red-400/30 bg-red-400/5 p-6">
          <h2 className="font-semibold text-red-400">
            Unable to load settings
          </h2>
          <p className="mt-2 text-sm text-muted">{error}</p>
        </div>
      </div>
    );
  }

  return (
    <div className="mx-auto max-w-[1100px] space-y-6 px-6 py-8 lg:px-10">
      <div>
        <p className="text-xs font-medium uppercase tracking-[0.15em] text-muted">
          Personal performance
        </p>
        <h1 className="mt-2 text-3xl font-semibold tracking-tight">Settings</h1>
        <p className="mt-2 text-sm text-muted">
          Race, available hours and weekly rhythm. Saving writes these to
          tricoach.toml, which the planner and AI Coach read.
        </p>
      </div>

      <Card
        title="Race"
        description="The date anchors every phase in the season plan."
      >
        <div className="grid gap-4 sm:grid-cols-2">
          <label className="block">
            <span className="text-xs text-muted">Race name</span>
            <input
              type="text"
              value={config.race.name}
              onChange={(event) =>
                update({ race: { ...config.race, name: event.target.value } })
              }
              placeholder="Ironman 70.3 Maine"
              className={`mt-1.5 ${inputClass}`}
            />
          </label>

          <label className="block">
            <span className="text-xs text-muted">Race date</span>
            <input
              type="date"
              value={config.race.date}
              onChange={(event) =>
                update({ race: { ...config.race, date: event.target.value } })
              }
              className={`mt-1.5 ${inputClass}`}
            />
          </label>
        </div>
      </Card>

      <Card
        title="Weekly hours"
        description="The latest entry whose start date has passed applies. Add a new one whenever your available time changes."
      >
        {config.hours.map((entry, index) => (
          <div
            key={index}
            className="grid grid-cols-[1fr_140px_40px] items-end gap-3"
          >
            <label className="block">
              <span className="text-xs text-muted">From</span>
              <input
                type="date"
                value={entry.from}
                onChange={(event) =>
                  updateHours(index, { from: event.target.value })
                }
                className={`mt-1.5 ${inputClass}`}
              />
            </label>

            <label className="block">
              <span className="text-xs text-muted">Hours / week</span>
              <input
                type="number"
                min={0.5}
                max={40}
                step={0.5}
                value={entry.hours}
                onChange={(event) =>
                  updateHours(index, { hours: Number(event.target.value) })
                }
                className={`mt-1.5 ${inputClass}`}
              />
            </label>

            <button
              type="button"
              onClick={() =>
                update({
                  hours: config.hours.filter((_, i) => i !== index),
                })
              }
              disabled={config.hours.length === 1}
              title="Remove entry"
              className="mb-0.5 flex h-9 w-9 items-center justify-center rounded-lg border border-border text-muted transition hover:border-red-400/40 hover:text-red-400 disabled:opacity-30"
            >
              <Trash2 size={15} />
            </button>
          </div>
        ))}

        <button
          type="button"
          onClick={() =>
            update({ hours: [...config.hours, { from: today(), hours: 6 }] })
          }
          className="flex items-center gap-2 rounded-lg border border-border px-3 py-2 text-sm text-muted transition hover:bg-[#292E32] hover:text-white"
        >
          <Plus size={15} />
          Add hours change
        </button>
      </Card>

      <Card
        title="Weekly rhythm"
        description="Optional. With no entries, Tempo assumes 2 swims, a long bike on Saturday and a long run on Sunday. Long sessions cannot fall on rest days."
      >
        {config.rhythm.length === 0 && (
          <p className="text-sm text-muted">Using the default rhythm.</p>
        )}

        {config.rhythm.map((entry, index) => (
          <div
            key={index}
            className="rounded-lg border border-border bg-[#151719] p-4"
          >
            <div className="grid gap-4 sm:grid-cols-3">
              <label className="block">
                <span className="text-xs text-muted">From</span>
                <input
                  type="date"
                  value={entry.from}
                  onChange={(event) =>
                    updateRhythm(index, { from: event.target.value })
                  }
                  className={`mt-1.5 ${inputClass}`}
                />
              </label>

              <label className="block">
                <span className="text-xs text-muted">Swim sessions</span>
                <input
                  type="number"
                  min={0}
                  max={7}
                  value={entry.swim_sessions}
                  onChange={(event) =>
                    updateRhythm(index, {
                      swim_sessions: Number(event.target.value),
                    })
                  }
                  className={`mt-1.5 ${inputClass}`}
                />
              </label>

              <div className="flex items-end justify-end">
                <button
                  type="button"
                  onClick={() =>
                    update({
                      rhythm: config.rhythm.filter((_, i) => i !== index),
                    })
                  }
                  className="flex items-center gap-2 rounded-lg border border-border px-3 py-2 text-sm text-muted transition hover:border-red-400/40 hover:text-red-400"
                >
                  <Trash2 size={15} />
                  Remove
                </button>
              </div>
            </div>

            <div className="mt-4 grid gap-4 sm:grid-cols-2">
              <label className="block">
                <span className="text-xs text-muted">Long bike day</span>
                <select
                  value={entry.long_bike_day}
                  onChange={(event) =>
                    updateRhythm(index, {
                      long_bike_day: event.target.value as Day,
                    })
                  }
                  className={`mt-1.5 ${inputClass}`}
                >
                  {WEEKDAYS.map((day) => (
                    <option key={day} value={day}>
                      {day}
                    </option>
                  ))}
                </select>
              </label>

              <label className="block">
                <span className="text-xs text-muted">Long run day</span>
                <select
                  value={entry.long_run_day}
                  onChange={(event) =>
                    updateRhythm(index, {
                      long_run_day: event.target.value as Day,
                    })
                  }
                  className={`mt-1.5 ${inputClass}`}
                >
                  {WEEKDAYS.map((day) => (
                    <option key={day} value={day}>
                      {day}
                    </option>
                  ))}
                </select>
              </label>
            </div>

            <div className="mt-4 grid gap-4 sm:grid-cols-3">
              <DayPicker
                label="Gym days"
                value={entry.gym_days}
                onChange={(gym_days) => updateRhythm(index, { gym_days })}
              />
              <DayPicker
                label="Preferred swim days"
                value={entry.swim_preferred_days}
                onChange={(swim_preferred_days) =>
                  updateRhythm(index, { swim_preferred_days })
                }
              />
              <DayPicker
                label="Rest days"
                value={entry.rest_days}
                onChange={(rest_days) => updateRhythm(index, { rest_days })}
              />
            </div>
          </div>
        ))}

        <button
          type="button"
          onClick={() =>
            update({
              rhythm: [
                ...config.rhythm,
                {
                  from: today(),
                  gym_days: [],
                  swim_sessions: 2,
                  swim_preferred_days: [],
                  long_bike_day: "sat",
                  long_run_day: "sun",
                  rest_days: [],
                },
              ],
            })
          }
          className="flex items-center gap-2 rounded-lg border border-border px-3 py-2 text-sm text-muted transition hover:bg-[#292E32] hover:text-white"
        >
          <Plus size={15} />
          Add rhythm change
        </button>
      </Card>

      <Card
        title="Safety"
        description="Caps how far the plan can jump above the last full week you actually trained."
      >
        <label className="block max-w-xs">
          <span className="text-xs text-muted">
            Max weekly ramp (% — 0 disables the cap)
          </span>
          <input
            type="number"
            min={0}
            max={100}
            value={config.safety.max_weekly_ramp_pct}
            onChange={(event) =>
              update({
                safety: {
                  max_weekly_ramp_pct: Number(event.target.value),
                },
              })
            }
            className={`mt-1.5 ${inputClass}`}
          />
        </label>
      </Card>

      <div className="flex flex-wrap items-center gap-4 border-t border-border pt-5">
        <button
          type="button"
          onClick={() => void save()}
          disabled={saving}
          className="flex items-center gap-2 rounded-xl bg-accent px-4 py-2.5 text-sm font-medium text-[#111315] transition hover:bg-[#b8f559]/90 disabled:opacity-60"
        >
          {saving ? (
            <RefreshCw size={16} className="animate-spin" />
          ) : (
            <Save size={16} />
          )}
          {saving ? "Saving..." : "Save settings"}
        </button>

        {saved && <p className="text-sm text-accent">{saved}</p>}
        {error && <p className="text-sm text-red-400">{error}</p>}
      </div>
    </div>
  );
}

export default SettingsPanel;

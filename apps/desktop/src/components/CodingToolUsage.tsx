import { useEffect, useRef, useState } from "react";
import {
  refreshCodingToolUsage,
  type CodingToolQuotaWindow,
  type CodingToolUsageReading,
  type CodingToolUsageResponse,
} from "../api";
import type { HarnessConfig } from "../harnessTypes";
import Button from "./Button";
import HarnessIcon from "./HarnessIcon";

const percentage = new Intl.NumberFormat(undefined, { style: "percent", maximumFractionDigits: 1 });
const fullDateTime = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });
const sameYearDateTime = new Intl.DateTimeFormat(undefined, {
  month: "short",
  day: "numeric",
  hour: "numeric",
  minute: "2-digit",
});
const timeOnly = new Intl.DateTimeFormat(undefined, { timeStyle: "short" });

type RemainingTone = "ok" | "low" | "critical";

function windowLabel(minutes: number | null): string {
  if (minutes === null) return "Quota window";
  if (minutes % 1440 === 0) return `${minutes / 1440}-day window`;
  if (minutes % 60 === 0) return `${minutes / 60}-hour window`;
  return `${minutes}-minute window`;
}

function shortWindowLabel(minutes: number): string {
  if (minutes % 1440 === 0) return `${minutes / 1440}d`;
  if (minutes % 60 === 0) return `${minutes / 60}h`;
  return `${minutes}m`;
}

function remainingTone(percent: number): RemainingTone {
  if (percent <= 10) return "critical";
  if (percent <= 25) return "low";
  return "ok";
}

function parseValidDate(value: string | number | null): Date | null {
  if (value === null) return null;
  if (typeof value === "number" && !Number.isFinite(value)) return null;
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? null : date;
}

function normalizePercent(value: number): number {
  return Number.isFinite(value) ? Math.max(0, Math.min(100, value)) : 0;
}

function formatCompactDateTime(date: Date, options?: { todayPrefix?: boolean }): string {
  const now = new Date();
  const sameYear = date.getFullYear() === now.getFullYear();
  const sameDay = sameYear && date.getMonth() === now.getMonth() && date.getDate() === now.getDate();
  if (sameDay) {
    const formatted = timeOnly.format(date);
    return options?.todayPrefix ? `Today, ${formatted}` : formatted;
  }
  if (sameYear) return sameYearDateTime.format(date);
  return fullDateTime.format(date);
}

function readingForTool(usage: CodingToolUsageResponse | null, toolId: string): CodingToolUsageReading | null {
  if (!usage) return null;
  if (toolId === "codex") return usage.codex ?? null;
  if (toolId === "antigravity") return usage.antigravity ?? null;
  if (toolId === "copilot") return usage.copilot ?? null;
  if (toolId === "claude-code") return usage["claude-code"] ?? null;
  return null;
}

function QuotaWindow({ window }: { window: CodingToolQuotaWindow }) {
  if (window.unlimited) {
    return (
      <li className="settings-tool-usage-window settings-tool-usage-window--unlimited">
        <div className="settings-tool-usage-window-header">
          <span className="settings-tool-usage-window-label">
            <span className="settings-tool-usage-window-title">{window.bucket}</span>
          </span>
          <span className="settings-tool-usage-window-value settings-tool-usage-window-value--unlimited">
            Unlimited
          </span>
        </div>
      </li>
    );
  }

  const reset = window.resetsAt === null ? null : parseValidDate(window.resetsAt * 1000);
  const showBucket = window.bucket !== "codex" && window.bucket !== "claude-code";
  const primaryLabel = showBucket ? window.bucket : windowLabel(window.minutes);
  const periodBadge = showBucket && window.minutes !== null ? shortWindowLabel(window.minutes) : null;
  const clampedPercent = normalizePercent(window.remainingPercent);
  const tone = remainingTone(clampedPercent);
  const barLabel = periodBadge ? `${primaryLabel} (${periodBadge}) remaining` : `${primaryLabel} remaining`;

  return (
    <li className="settings-tool-usage-window">
      <div className="settings-tool-usage-window-header">
        <span className="settings-tool-usage-window-label">
          <span className="settings-tool-usage-window-title">{primaryLabel}</span>
          {periodBadge && <span className="settings-tool-usage-window-period">{periodBadge}</span>}
        </span>
        <span className={`settings-tool-usage-window-value settings-tool-usage-window-value--${tone}`}>
          {percentage.format(clampedPercent / 100)} remaining
        </span>
      </div>
      <div
        className="settings-tool-usage-bar"
        role="progressbar"
        aria-label={barLabel}
        aria-valuenow={clampedPercent}
        aria-valuemin={0}
        aria-valuemax={100}
      >
        <span
          className={`settings-tool-usage-bar-fill settings-tool-usage-bar-fill--${tone}`}
          style={{ width: `${clampedPercent}%` }}
        />
      </div>
      {reset && (
        <span className="settings-tool-usage-reset">
          Resets{" "}
          <time dateTime={reset.toISOString()} title={fullDateTime.format(reset)}>
            {formatCompactDateTime(reset, { todayPrefix: true })}
          </time>
        </span>
      )}
    </li>
  );
}

export default function CodingToolUsage({ tools }: { tools: readonly HarnessConfig[] }) {
  const [usage, setUsage] = useState<CodingToolUsageResponse | null>(null);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const request = useRef<AbortController | null>(null);
  useEffect(() => () => request.current?.abort(), []);

  async function refresh() {
    if (request.current) return;
    const controller = new AbortController();
    request.current = controller;
    setBusy(true);
    setFailed(false);
    try {
      const url = await window.orkworks.getBackendUrl();
      const result = await refreshCodingToolUsage(url, controller.signal);
      if (!controller.signal.aborted) {
        const next = { ...result };
        // A server-side stale reading is only useful if this mounted panel
        // actually saw that reading. Never resurrect data after an IPC/HTTP
        // failure, a settings remount or a workspace change.
        for (const id of ["codex", "copilot", "antigravity", "claude-code"] as const) {
          const reading = next[id];
          if (reading?.stale) {
            const previous = usage?.[id];
            if (id === "antigravity" || id === "claude-code" ||
                !previous || previous.observedAt !== reading.observedAt ||
                JSON.stringify(previous.windows) !== JSON.stringify(reading.windows)) {
              next[id] = null;
            }
          }
        }
        setUsage(next);
        const failedQuota = tools.some((tool) => readingForTool(result, tool.id)?.stale);
        const anyFresh = tools.some((tool) => {
          const reading = readingForTool(next, tool.id);
          return reading !== null && !reading.stale;
        });
        setFailed(failedQuota && !anyFresh);
      }
    } catch {
      if (!controller.signal.aborted) {
        setUsage(null);
        setFailed(true);
      }
    } finally {
      request.current = null;
      if (!controller.signal.aborted) setBusy(false);
    }
  }

  if (tools.length === 0) return null;

  const entries = tools.map((tool) => ({ tool, reading: readingForTool(usage, tool.id) }));
  const orderedEntries = [
    ...entries.filter((entry) => entry.reading !== null),
    ...entries.filter((entry) => entry.reading === null),
  ];

  return (
    <section className="settings-tool-usage" aria-labelledby="settings-tool-usage-title">
      <div className="settings-tool-usage-heading">
        <h4 id="settings-tool-usage-title">Usage</h4>
        <Button variant="secondary" size="sm" disabled={busy} onClick={() => void refresh()}>
          Refresh
        </Button>
      </div>
      <div aria-live="polite">
        {busy && <p className="settings-tool-usage-status">Refreshing usage…</p>}
        {failed && <p className="settings-tool-usage-status settings-tool-usage-status--error">Couldn’t refresh usage. Try again.</p>}
        {usage === null && !busy && !failed && (
          <p className="settings-tool-usage-empty">Select Refresh to check remaining allowance.</p>
        )}
        {usage !== null && (
          <ul
            className={`settings-tool-usage-tools${busy ? " settings-tool-usage-tools--refreshing" : ""}`}
            aria-busy={busy || undefined}
          >
            {orderedEntries.map(({ tool, reading }) => {
              const observed = reading ? parseValidDate(reading.observedAt) : null;
              return (
                <li
                  key={tool.id}
                  className={`settings-tool-usage-tool${reading ? "" : " settings-tool-usage-tool--unavailable"}`}
                >
                  <div className="settings-tool-usage-tool-name">
                    <HarnessIcon tool={tool.name} size={15} />
                    <strong>{tool.name}</strong>
                  </div>
                  {reading ? (
                    <>
                      {reading.stale && <span className="settings-tool-usage-status--error">Stale — refresh failed</span>}
                      {reading.windows.length > 0 && (
                        <ul className="settings-tool-usage-windows">
                          {reading.windows.map((window, index) => (
                            <QuotaWindow key={`${window.bucket}-${index}`} window={window} />
                          ))}
                        </ul>
                      )}
                      {observed && (
                        <span className="settings-tool-usage-checked">
                          Last checked{" "}
                          <time dateTime={reading.observedAt} title={fullDateTime.format(observed)}>
                            {formatCompactDateTime(observed)}
                          </time>
                        </span>
                      )}
                    </>
                  ) : (
                    <span className="settings-tool-usage-unavailable">Usage unavailable</span>
                  )}
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </section>
  );
}

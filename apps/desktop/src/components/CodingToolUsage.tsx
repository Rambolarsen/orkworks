import { useEffect, useRef, useState } from "react";
import { refreshCodingToolUsage, type CodingToolQuotaWindow, type CodingToolUsageResponse } from "../api";
import type { HarnessConfig } from "../harnessTypes";
import Button from "./Button";

const percentage = new Intl.NumberFormat(undefined, { style: "percent", maximumFractionDigits: 1 });
const dateTime = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });

function windowLabel(minutes: number | null): string {
  if (minutes === null) return "Quota window";
  if (minutes % 1440 === 0) return `${minutes / 1440}-day window`;
  if (minutes % 60 === 0) return `${minutes / 60}-hour window`;
  return `${minutes}-minute window`;
}

function QuotaWindow({ window }: { window: CodingToolQuotaWindow }) {
  const reset = window.resetsAt === null ? null : new Date(window.resetsAt * 1000);
  if (window.unlimited) {
    return <li>{window.bucket} · Unlimited</li>;
  }
  const showWindowLabel =
    window.minutes !== null || window.bucket === "codex" || window.bucket === "claude-code";
  const showBucket = window.bucket !== "codex" && window.bucket !== "claude-code";
  return (
    <li>
      {showBucket ? `${window.bucket} · ` : ""}
      {showWindowLabel ? `${windowLabel(window.minutes)} · ` : ""}
      {percentage.format(window.remainingPercent / 100)} remaining
      {reset ? <> · Resets <time dateTime={reset.toISOString()}>{dateTime.format(reset)}</time></> : null}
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
    setUsage(null);
    try {
      const url = await window.orkworks.getBackendUrl();
      const result = await refreshCodingToolUsage(url, controller.signal);
      if (!controller.signal.aborted) setUsage(result);
    } catch {
      if (!controller.signal.aborted) setFailed(true);
    } finally {
      request.current = null;
      if (!controller.signal.aborted) setBusy(false);
    }
  }

  if (tools.length === 0) return null;
  return (
    <section className="settings-tool-usage" aria-labelledby="settings-tool-usage-title">
      <div className="settings-tool-usage-heading">
        <h4 id="settings-tool-usage-title">Usage</h4>
        <Button variant="secondary" size="sm" disabled={busy} onClick={() => void refresh()}>
          Refresh
        </Button>
      </div>
      <div aria-live="polite">
        {busy && <p className="settings-config-status">Refreshing usage…</p>}
        {failed && <p className="settings-config-status">Couldn’t refresh usage. Try again.</p>}
        <ul className="settings-tool-usage-tools">
          {tools.map((tool) => {
            const reading =
              tool.id === "codex"
                ? usage?.codex ?? null
                : tool.id === "antigravity"
                  ? usage?.antigravity ?? null
                  : tool.id === "copilot"
                    ? usage?.copilot ?? null
                    : tool.id === "claude-code"
                      ? usage?.["claude-code"] ?? null
                      : null;
            return (
              <li key={tool.id}>
                <strong>{tool.name}</strong>
                {reading ? <>
                  <ul>
                    {reading.windows.map((window, index) => (
                      <QuotaWindow key={`${window.bucket}-${index}`} window={window} />
                    ))}
                  </ul>
                  <span className="settings-config-status">
                    Last checked <time dateTime={reading.observedAt}>{dateTime.format(new Date(reading.observedAt))}</time>
                  </span>
                </> : <span className="settings-config-status"> · Usage unavailable</span>}
              </li>
            );
          })}
        </ul>
      </div>
    </section>
  );
}

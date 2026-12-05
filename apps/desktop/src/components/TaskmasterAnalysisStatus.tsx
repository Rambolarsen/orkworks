import { useEffect, useState } from "react";
import { formatAnalysisDuration } from "../taskmasterAnalysisFeedback.ts";
import {
  formatTaskmasterManualRequest,
  formatTaskmasterProposalCounts,
  type TaskmasterRunAttempt,
  type TaskmasterRunOutcome,
  type TaskmasterRunStatus,
} from "../taskmasterSettings.ts";

type AnalysisStatusProps = Readonly<{
  status: TaskmasterRunStatus | null;
  requesting: boolean;
  pending: boolean;
  error?: string;
}>;

interface AnalysisPresentation {
  title: string;
  detail: string;
  tone: "idle" | "running" | TaskmasterRunOutcome["state"];
  timing?: string | null;
  source?: TaskmasterRunAttempt | TaskmasterRunOutcome;
}

function presentActiveAttempt(active: TaskmasterRunAttempt, now: number): AnalysisPresentation {
  const queued = active.state === "queued";
  const elapsed = formatAnalysisDuration(active.startedAt ?? active.queuedAt, now);
  const timingLabel = queued ? "Queued for" : "Elapsed";
  return {
    title: queued ? "Brain analysis queued" : "Analyzing workspace…",
    detail: queued
      ? "Waiting to start. Results refresh automatically."
      : "Analysis is running. Recommendations will appear here when it finishes.",
    tone: "running",
    timing: elapsed ? `${timingLabel} ${elapsed}` : null,
    source: active,
  };
}

function outcomeMessage(outcome: TaskmasterRunOutcome) {
  if (outcome.state === "succeeded") {
    const detail = formatTaskmasterProposalCounts(outcome) || "Analysis finished successfully.";
    return {
      title: "Brain analysis complete",
      detail: outcome.errorSummary ? `${detail} · ${outcome.errorSummary}` : detail,
    };
  }
  const failed = outcome.state === "failed";
  const fallback = failed
    ? "Analysis could not finish. Review status and prerequisites before retrying."
    : "Analysis stopped before finishing. You can run it again.";
  return {
    title: failed ? "Brain analysis failed" : "Brain analysis interrupted",
    detail: outcome.errorSummary || fallback,
  };
}

function presentOutcome(outcome: TaskmasterRunOutcome): AnalysisPresentation {
  const completed = new Date(outcome.completedAt);
  const completedAt = completed.getTime();
  const elapsed = formatAnalysisDuration(outcome.startedAt, completedAt);
  const duration = elapsed ? ` · Took ${elapsed}` : "";
  return {
    ...outcomeMessage(outcome),
    tone: outcome.state,
    timing: Number.isFinite(completedAt) ? `Finished ${completed.toLocaleString()}${duration}` : null,
    source: outcome,
  };
}

export function presentAnalysisStatus({ status, requesting, pending, error }: AnalysisStatusProps, now: number): AnalysisPresentation {
  if (error && !requesting) {
    return { title: "Analysis status unavailable", detail: error, tone: "failed" };
  }
  if (requesting || pending) {
    return {
      title: requesting ? "Requesting Brain analysis…" : "Brain analysis requested",
      detail: "Waiting for analysis status. Results refresh automatically.",
      tone: "running",
    };
  }
  if (status?.activeAttempt) return presentActiveAttempt(status.activeAttempt, now);

  const outcome = status?.latestOutcome;
  const manual = status?.latestManualRequest;
  if (manual && (!outcome || Date.parse(manual.completedAt) >= Date.parse(outcome.completedAt))) {
    const cached = manual.disposition === "cached";
    return {
      title: cached ? "Previous analysis reused" : "Analysis did not start",
      detail: formatTaskmasterManualRequest(manual),
      tone: cached ? "succeeded" : "idle",
    };
  }
  if (outcome) return presentOutcome(outcome);

  return {
    title: "Brain analysis",
    detail: status ? "No analysis has run for this workspace." : "Loading analysis status…",
    tone: "idle",
  };
}

export default function TaskmasterAnalysisStatus(props: AnalysisStatusProps) {
  const [now, setNow] = useState(Date.now);
  const active = props.status?.activeAttempt;
  const busy = props.requesting || (!props.error && (props.pending || Boolean(active)));
  useEffect(() => {
    if (!busy) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [busy, active?.id]);

  const { title, detail, timing, tone, source } = presentAnalysisStatus(props, now);
  return <section className={`taskmaster-analysis-feedback taskmaster-analysis-feedback--${tone}`} aria-label="Brain analysis status" role="status" aria-live="polite">
    <div className="taskmaster-analysis-feedback-heading">
      <span className={`taskmaster-analysis-indicator${busy ? " taskmaster-analysis-indicator--busy" : ""}`} aria-hidden="true" />
      <strong>{title}</strong>
      {timing && <span className="taskmaster-analysis-timing">{timing}</span>}
    </div>
    <p>{detail}</p>
    {source && <p className="taskmaster-analysis-meta">{source.provider} / {source.model} · {source.trigger === "manual" ? "Manual analysis" : "Background analysis"}</p>}
  </section>;
}

import { useCallback } from "react";
import { nextRelativeTimeRefreshMs, relativeTime } from "../labels";
import { useStableRelativeTimeNow } from "../useStableRelativeTimeNow";
import type { PeonDiagnostics, SessionInfo } from "../api";
import { hasLivePeonSession, isPeonInferenceFailure } from "../peonHealthMonitor";

// Raw error summaries can contain provider output. Keep Settings to known causes.
function attemptReason(diagnostic: PeonDiagnostics): string {
  if (diagnostic.schedulerState === "failed") {
    if (diagnostic.reason === "timeout" || /\b(?:timed out|timeout)\b/i.test(diagnostic.errorSummary ?? "")) {
      return "The provider timed out. Check the connection or try another model.";
    }
    if (diagnostic.reason === "provider_exhausted") return "The provider request failed. Check the Peon provider below.";
    return "The provider request failed. Check Session details for diagnostics.";
  }
  switch (diagnostic.reason) {
    case "privacy_awaiting_acknowledgement": return "The attempt needed workspace approval.";
    case "privacy_changed_route_or_scope": return "The provider or workspace scope changed. Check the current approval above.";
    case "privacy_revoked": return "Approval had been revoked.";
    case "privacy_recovery_unavailable": return "Stored permissions need recovery.";
    case "privacy_proxy_unqualified": return "A proxy prevented endpoint verification.";
    case "privacy_discarded_after_send": return "The result was discarded after the authorization changed.";
    default: return "Peon could not verify permission for the attempt.";
  }
}

function LastSuccess({ timestamp }: { timestamp: string }) {
  const now = useStableRelativeTimeNow(useCallback(
    (current: Date) => nextRelativeTimeRefreshMs(timestamp, current), [timestamp],
  ));
  return <time dateTime={timestamp} title={new Date(timestamp).toLocaleString()}>{relativeTime(timestamp, now)}</time>;
}

export function renderPeonHealth(sessions: readonly SessionInfo[] | null) {
  if (!sessions) return <div className="peon-health"><strong>Peon health</strong> <p>Session activity unavailable.</p></div>;
  let active = 0;
  let failed = 0;
  let blocked = 0;
  let running = 0;
  let last: string | null = null;
  const reasons = new Set<string>();
  for (const session of sessions) {
    if (!hasLivePeonSession(session)) continue;
    active++;
    const diagnostic = session.peonDiagnostics;
    if (!diagnostic) continue;
    const success = diagnostic.lastSuccessfulInferenceAt;
    if (success && Date.parse(success) > (last ? Date.parse(last) : -Infinity)) last = success;
    switch (diagnostic.schedulerState) {
      case "in_flight": running++; break;
      case "failed":
        if (isPeonInferenceFailure(diagnostic)) {
          failed++;
          reasons.add(attemptReason(diagnostic));
        }
        break;
      case "blocked": blocked++; reasons.add(attemptReason(diagnostic)); break;
    }
  }

  if (!active) return <p className="peon-health">No active sessions</p>;
  const issues = [failed && `${failed} failed`, blocked && `${blocked} blocked`].filter(Boolean).join(" · ");
  return <details className="peon-health" open={Boolean(issues)}>
    <summary data-health={issues ? "attention" : last ? "success" : "unknown"}>
      <strong><span className="sr-only">Peon health · </span>{active} active session{active === 1 ? "" : "s"}</strong>
      {issues ? <span className="peon-health-reason"> · {issues}</span> :
        last ? <> · Last success <LastSuccess key={last} timestamp={last} /></> : " · No success recorded"}
    </summary>
    <p>{last
      ? <>Last successful inference across active sessions · <time dateTime={last}>{new Date(last).toLocaleString()}</time></>
      : "No successful inference recorded for active sessions."}</p>
    {(running > 0 || issues) && <p>
      Latest attempts · {[running && `${running} in progress`, issues].filter(Boolean).join(" · ")}
    </p>}
    {[...reasons].map(reason => <p className="peon-health-reason" key={reason}>{reason}</p>)}
  </details>;
}

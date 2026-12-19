import type { PeonDiagnostics, SessionInfo } from "../api";
import { isSessionAlive } from "../sessionRuntimeState";

// Raw error summaries can contain provider output. Keep Settings to known causes.
function attemptReason(diagnostic: PeonDiagnostics): string {
  if (diagnostic.schedulerState === "failed") {
    if (diagnostic.reason === "timeout" || /\b(?:timed out|timeout)\b/i.test(diagnostic.errorSummary ?? "")) {
      return "The provider timed out. Check the connection or try another model.";
    }
    if (diagnostic.reason === "provider_exhausted") return "No provider succeeded. Verify the Peon provider below.";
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

export function renderPeonHealth(sessions: readonly SessionInfo[] | null) {
  if (!sessions) return <div className="peon-health"><strong>Peon health</strong> <p>Session activity unavailable.</p></div>;
  let active = 0;
  let failed = 0;
  let blocked = 0;
  let running = 0;
  let last: string | null = null;
  const reasons = new Set<string>();
  for (const session of sessions) {
    if (!isSessionAlive(session) || session.sessionState === "closed" || session.memoryState !== "live") continue;
    active++;
    const diagnostic = session.peonDiagnostics;
    if (!diagnostic) continue;
    const success = diagnostic.lastSuccessfulInferenceAt;
    if (success && Date.parse(success) > (last ? Date.parse(last) : -Infinity)) last = success;
    switch (diagnostic.schedulerState) {
      case "in_flight": running++; break;
      case "failed": failed++; reasons.add(attemptReason(diagnostic)); break;
      case "blocked": blocked++; reasons.add(attemptReason(diagnostic)); break;
    }
  }

  return <div className="peon-health">
    <strong>Peon health · {active ? `${active} active session${active === 1 ? "" : "s"}` : "No active sessions"}</strong>
    {active > 0 && <p>{last
      ? <>Last successful inference across active sessions · <time dateTime={last}>{new Date(last).toLocaleString()}</time></>
      : "No successful inference recorded for active sessions."}</p>}
    {(running + failed + blocked > 0) && <p>
      Latest attempts · {[running && `${running} in progress`, failed && `${failed} failed`, blocked && `${blocked} blocked`].filter(Boolean).join(" · ")}
    </p>}
    {[...reasons].map(reason => <p className="peon-health-reason" key={reason}>{reason}</p>)}
  </div>;
}

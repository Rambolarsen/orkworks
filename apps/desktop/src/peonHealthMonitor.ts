import type { PeonDiagnostics, SessionInfo } from "./api.ts";
import { isSessionAlive } from "./sessionRuntimeState.ts";

const FAILURE_WINDOW = 10 * 60_000;
// Match the output inference deadline in runtime/peon_runtime.rs.
const ATTEMPT_DEADLINE = 120_000;

export function hasLivePeonSession(session: SessionInfo): boolean {
  return isSessionAlive(session) && session.sessionState !== "closed" && session.memoryState === "live";
}

// The scheduler can fail before it has a provider to call.
export function isPeonInferenceFailure(diagnostic: PeonDiagnostics): boolean {
  return diagnostic.schedulerState === "failed" && diagnostic.reason !== "provider_not_applied";
}

// One monitor per workspace. Only retain the two latest observed failed start
// times per live session. attemptCount also counts successes and cancelled work.
export function createPeonHealthMonitor() {
  let failures = new Map<string, number[]>();
  return (sessions: readonly SessionInfo[], now: number) => {
    const retained = new Map<string, number[]>();
    let repeated = false;
    let delayed = false;
    let deadline = Infinity;
    for (const session of sessions) {
      const d = session.peonDiagnostics;
      if (!hasLivePeonSession(session) || !d || d.schedulerState === "completed" || d.schedulerState === "blocked") continue;
      const key = JSON.stringify([session.id, session.created_at]);
      const success = Date.parse(d.lastSuccessfulInferenceAt ?? "");
      const cutoff = Math.max(now - FAILURE_WINDOW, Number.isFinite(success) ? success : -Infinity);
      const times = (failures.get(key) ?? []).filter(time => time > cutoff && time <= now);
      const start = Date.parse(d.lastAttemptAt ?? "");
      if (isPeonInferenceFailure(d) && start > cutoff && start <= now && start > (times.at(-1) ?? -Infinity)) {
        times.push(start);
        if (times.length > 2) times.shift();
      }
      if (times.length) {
        retained.set(key, times);
        deadline = Math.min(deadline, times[0] + FAILURE_WINDOW);
        if (times.length === 2) repeated = true;
      }
      if (d.schedulerState === "in_flight" && start <= now) {
        if (start + ATTEMPT_DEADLINE <= now) delayed = true;
        else deadline = Math.min(deadline, start + ATTEMPT_DEADLINE);
      }
    }
    failures = retained;
    const message = repeated
      ? "Peon failed twice in the last 10 minutes for an active session."
      : delayed ? "A Peon check has been running for at least 2 minutes." : null;
    return { message, nextCheckAt: Number.isFinite(deadline) ? deadline : null };
  };
}

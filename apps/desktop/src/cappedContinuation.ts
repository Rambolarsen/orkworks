import type { ProviderRuntimeEntry, SessionInfo } from "./api.ts";
import type { HarnessConfig } from "./harnessTypes.ts";
import { isHistoricalSession } from "./sessionRuntimeState.ts";

export type CapacitySession = Pick<SessionInfo,
  "id" | "lifecycle" | "sessionState" | "harnessId" | "harness" | "atUsageLimit" |
  "usageLimitInherited" | "usageLimitLatchedAt" | "capacityCheckPending">;
type Tool = Pick<HarnessConfig, "id" | "name" | "retired">;
type Runtime = Pick<ProviderRuntimeEntry, "id" | "harnessId" | "effectiveState">;

function live(session: CapacitySession) {
  return session.lifecycle === "alive" && !isHistoricalSession(session);
}

// Reconcile against live observations. A reset hint or an old timestamp alone
// cannot establish that the tool has recovered.
export function cappedContinuation(
  predecessorId: string, sessions: readonly CapacitySession[],
  detected: readonly Tool[], providers: readonly Runtime[] | null,
) {
  const source = sessions.find(s => s.id === predecessorId);
  if (!source || !live(source) || !source.atUsageLimit || source.capacityCheckPending) return null;
  const sourceId = source.harnessId ?? source.harness;
  const excluded = new Set(["generic-shell", sourceId]);
  let detectedAt = source.usageLimitInherited ? undefined : source.usageLimitLatchedAt;
  for (const session of sessions) {
    if (!live(session) || !(session.atUsageLimit || session.capacityCheckPending)) continue;
    const id = session.harnessId ?? session.harness;
    excluded.add(id);
    if (source.usageLimitInherited && id === sourceId && !session.usageLimitInherited
      && session.atUsageLimit && !session.capacityCheckPending && session.usageLimitLatchedAt) {
      const stamp = Date.parse(session.usageLimitLatchedAt);
      if (Number.isFinite(stamp) && (!detectedAt || stamp > Date.parse(detectedAt))) {
        detectedAt = session.usageLimitLatchedAt;
      }
    }
  }
  for (const provider of providers ?? []) {
    if (["capped", "disabled", "checking_capacity"].includes(provider.effectiveState)) {
      excluded.add(provider.harnessId ?? provider.id);
    }
  }
  const candidates = providers === null ? [] : detected.filter(tool => !tool.retired && !excluded.has(tool.id));
  const preferredId = sourceId === "codex" ? "claude-code" : "codex";
  const alternative = candidates.find(tool => tool.id === preferredId) ?? candidates[0];
  return { alternative, candidates, detectedAt, inherited: source.usageLimitInherited, sourceId };
}

// Only offer the shortcut while the source tool is still selected. A manual
// choice belongs to the normal Start action, including its model and effort.
export function claudeStartTarget<T extends Tool>(
  predecessorId: string, sessions: readonly CapacitySession[],
  detected: readonly T[], providers: readonly Runtime[] | null, selectedId: string,
): T | undefined {
  if (selectedId !== "codex") return undefined;
  const advice = cappedContinuation(predecessorId, sessions, detected, providers);
  if (advice?.sourceId !== "codex" || advice.alternative?.id !== "claude-code") return undefined;
  return detected.find(tool => tool === advice.alternative);
}
